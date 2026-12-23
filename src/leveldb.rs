//! Just enough LevelDB to look up a key and to add a few to a closed database.
//!
//! Changes are appended to the write-ahead log, which the app replays when it
//! next opens the database. Nothing that is already stored gets rewritten.
//! Format: <https://github.com/google/leveldb/tree/main/doc>

use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use crate::Error;

const BLOCK: usize = 32 * 1024;
const HEADER: usize = 7;
const FOOTER: usize = 48;
const TABLE_MAGIC: u64 = 0xdb47_7524_8b80_fb57;
const COMPARATOR: &[u8] = b"leveldb.BytewiseComparator";

// Log record types. A record that does not fit in a block is split.
const FULL: u8 = 1;
const FIRST: u8 = 2;
const MIDDLE: u8 = 3;
const LAST: u8 = 4;

/// The newest version of a key: its sequence number, and `None` if it was deleted.
type Version = (u64, Option<Vec<u8>>);
/// Sequence number, key, and the new value or `None` for a removal.
type Change<'a> = (u64, &'a [u8], Option<&'a [u8]>);
/// Key and value in a table block.
type Entry<'a> = (Vec<u8>, &'a [u8]);

struct Table {
    path: PathBuf,
    smallest: Vec<u8>,
    largest: Vec<u8>,
}

struct Log {
    path: PathBuf,
    records: Vec<Vec<u8>>,
    /// Where the next record goes. Anything after it is a write that was cut off.
    end: usize,
}

pub struct Database {
    tables: Vec<Table>,
    /// Oldest first, never empty. The last one may not exist yet.
    logs: Vec<Log>,
    last_sequence: u64,
}

impl Database {
    pub fn open(dir: &Path) -> Result<Self, Error> {
        let current = fs::read_to_string(dir.join("CURRENT"))?;
        let manifest = current.trim_end();
        if !manifest.starts_with("MANIFEST-") || manifest.contains(['/', '\\']) {
            return Err(Error::Damaged);
        }
        let manifest = Manifest::parse(&fs::read(dir.join(manifest))?)?;

        let tables = manifest
            .tables
            .into_iter()
            .map(|((_, number), (smallest, largest))| {
                let new = dir.join(format!("{number:06}.ldb"));
                let old = dir.join(format!("{number:06}.sst"));
                Table {
                    path: if new.exists() { new } else { old },
                    smallest,
                    largest,
                }
            })
            .collect();

        let mut numbers = Vec::new();
        for entry in fs::read_dir(dir)? {
            let name = entry?.file_name();
            let number = name.to_str().and_then(|name| name.strip_suffix(".log"));
            if let Some(number) = number.and_then(|number| number.parse::<u64>().ok())
                && (number >= manifest.log_number || number == manifest.previous_log)
            {
                numbers.push(number);
            }
        }
        if numbers.is_empty() {
            numbers.push(manifest.log_number);
        }
        numbers.sort_unstable();

        let mut last_sequence = manifest.last_sequence;
        let mut logs = Vec::new();
        for number in numbers {
            let path = dir.join(format!("{number:06}.log"));
            let bytes = match fs::read(&path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
                result => result?,
            };
            let (records, end) = read_log(&bytes)?;
            for record in &records {
                for (sequence, ..) in batch(record)? {
                    last_sequence = last_sequence.max(sequence);
                }
            }
            logs.push(Log { path, records, end });
        }
        Ok(Self {
            tables,
            logs,
            last_sequence,
        })
    }

    pub fn get(&self, key: &[u8]) -> Result<Option<Vec<u8>>, Error> {
        let mut newest: Option<Version> = None;
        let mut offer = |version: Version| {
            if newest.as_ref().is_none_or(|newest| version.0 >= newest.0) {
                newest = Some(version);
            }
        };
        for table in &self.tables {
            if (table.smallest.as_slice()..=table.largest.as_slice()).contains(&key)
                && let Some(version) = search_table(&fs::read(&table.path)?, key)?
            {
                offer(version);
            }
        }
        for record in self.logs.iter().flat_map(|log| &log.records) {
            for (sequence, found, value) in batch(record)? {
                if found == key {
                    offer((sequence, value.map(<[u8]>::to_vec)));
                }
            }
        }
        Ok(newest.and_then(|(_, value)| value))
    }

    /// Stores all entries or none. The caller must hold the database lock.
    pub fn append(self, entries: &[(Vec<u8>, Vec<u8>)]) -> Result<(), Error> {
        let mut record = (self.last_sequence + 1).to_le_bytes().to_vec();
        record.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        for (key, value) in entries {
            record.push(1);
            for part in [key, value] {
                put_varint(&mut record, part.len() as u64);
                record.extend_from_slice(part);
            }
        }

        let log = self.logs.last().ok_or(Error::Damaged)?;
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&log.path)?;
        let result = write_at(&mut file, log.end, &frame(&record, log.end));
        if result.is_err() {
            let _ = file.set_len(log.end as u64);
        }
        Ok(result?)
    }
}

fn write_at(file: &mut File, end: usize, bytes: &[u8]) -> io::Result<()> {
    file.set_len(end as u64)?;
    file.seek(SeekFrom::Start(end as u64))?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[derive(Default)]
struct Manifest {
    log_number: u64,
    previous_log: u64,
    last_sequence: u64,
    /// Smallest and largest key by level and file number.
    tables: BTreeMap<(u64, u64), (Vec<u8>, Vec<u8>)>,
}

impl Manifest {
    fn parse(bytes: &[u8]) -> Result<Self, Error> {
        let mut manifest = Self::default();
        let (records, _) = read_log(bytes)?;
        if records.is_empty() {
            return Err(Error::Damaged);
        }
        for record in records {
            let mut input = Input(&record);
            // Removals come first: moving a file to another level lists both.
            let mut added = Vec::new();
            while !input.0.is_empty() {
                match input.varint()? {
                    1 if input.prefixed()? == COMPARATOR => {}
                    2 => manifest.log_number = input.varint()?,
                    3 => drop(input.varint()?),
                    4 => manifest.last_sequence = input.varint()?,
                    5 => {
                        input.varint()?;
                        input.prefixed()?;
                    }
                    6 => {
                        let file = (input.varint()?, input.varint()?);
                        manifest.tables.remove(&file);
                    }
                    7 => {
                        let file = (input.varint()?, input.varint()?);
                        input.varint()?;
                        let smallest = split_key(input.prefixed()?)?.0.to_vec();
                        let largest = split_key(input.prefixed()?)?.0.to_vec();
                        added.push((file, (smallest, largest)));
                    }
                    9 => manifest.previous_log = input.varint()?,
                    _ => return Err(Error::Unsupported),
                }
            }
            manifest.tables.extend(added);
        }
        Ok(manifest)
    }
}

/// Returns the complete records and the offset just after them.
fn read_log(bytes: &[u8]) -> Result<(Vec<Vec<u8>>, usize), Error> {
    let mut records = Vec::new();
    let mut partial: Option<Vec<u8>> = None;
    let (mut at, mut end) = (0, 0);
    while at + HEADER <= bytes.len() {
        let left = BLOCK - at % BLOCK;
        let length = usize::from(u16::from_le_bytes([bytes[at + 4], bytes[at + 5]]));
        let kind = bytes[at + 6];
        // Zeros fill the rest of a block.
        if left < HEADER || kind == 0 && length == 0 {
            at += left;
            if at <= bytes.len() && partial.is_none() {
                end = at;
            }
            continue;
        }
        if HEADER + length > left {
            return Err(Error::Damaged);
        }
        let Some(data) = bytes.get(at + HEADER..at + HEADER + length) else {
            break;
        };
        if masked_crc(&bytes[at + 6..at + HEADER + length]) != le32(&bytes[at..]) {
            return Err(Error::Damaged);
        }
        at += HEADER + length;
        match kind {
            // Either one also ends a split record whose writer never finished it.
            FULL => {
                partial = None;
                records.push(data.to_vec());
            }
            FIRST => partial = Some(data.to_vec()),
            MIDDLE | LAST => {
                let mut record = partial.take().ok_or(Error::Damaged)?;
                record.extend_from_slice(data);
                if kind == LAST {
                    records.push(record);
                } else {
                    partial = Some(record);
                }
            }
            _ => return Err(Error::Damaged),
        }
        if partial.is_none() {
            end = at;
        }
    }
    Ok((records, end))
}

/// Encodes a record for a log that is `offset` bytes long.
fn frame(mut record: &[u8], offset: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut first = true;
    loop {
        let left = BLOCK - (offset + out.len()) % BLOCK;
        if left < HEADER {
            out.resize(out.len() + left, 0);
            continue;
        }
        let (data, rest) = record.split_at(record.len().min(left - HEADER));
        let kind = match (first, rest.is_empty()) {
            (true, true) => FULL,
            (true, false) => FIRST,
            (false, false) => MIDDLE,
            (false, true) => LAST,
        };
        let mut body = vec![kind];
        body.extend_from_slice(data);
        out.extend_from_slice(&masked_crc(&body).to_le_bytes());
        out.extend_from_slice(&(data.len() as u16).to_le_bytes());
        out.extend_from_slice(&body);
        if rest.is_empty() {
            return out;
        }
        record = rest;
        first = false;
    }
}

/// The changes in one log record.
fn batch(record: &[u8]) -> Result<Vec<Change<'_>>, Error> {
    let mut input = Input(record);
    let start = input.u64()?;
    let count = le32(input.take(4)?);
    let mut changes = Vec::new();
    for index in 0..u64::from(count) {
        let kind = input.take(1)?[0];
        let key = input.prefixed()?;
        let value = match kind {
            0 => None,
            1 => Some(input.prefixed()?),
            _ => return Err(Error::Damaged),
        };
        changes.push((start.saturating_add(index), key, value));
    }
    Ok(changes)
}

fn search_table(file: &[u8], key: &[u8]) -> Result<Option<Version>, Error> {
    let footer = file.len().checked_sub(FOOTER).ok_or(Error::Damaged)?;
    let mut footer = Input(&file[footer..]);
    if Input(&footer.0[FOOTER - 8..]).u64()? != TABLE_MAGIC {
        return Err(Error::Damaged);
    }
    let _metadata = (footer.varint()?, footer.varint()?);
    let index = read_block(file, &mut footer)?;
    // Each index key is at or after the last key of its block, and before the next one.
    for (last, handle) in entries(&index)? {
        if split_key(&last)?.0 < key {
            continue;
        }
        let block = read_block(file, &mut Input(handle))?;
        let mut newest: Option<Version> = None;
        for (found, value) in entries(&block)? {
            let (found, sequence, live) = split_key(&found)?;
            if found == key && newest.as_ref().is_none_or(|newest| sequence > newest.0) {
                newest = Some((sequence, live.then(|| value.to_vec())));
            }
        }
        return Ok(newest);
    }
    Ok(None)
}

fn read_block(file: &[u8], handle: &mut Input) -> Result<Vec<u8>, Error> {
    let mut size = || usize::try_from(handle.varint()?).map_err(|_| Error::Damaged);
    let (offset, length) = (size()?, size()?);
    let mut input = Input(file.get(offset..).ok_or(Error::Damaged)?);
    let stored = input.0;
    let data = input.take(length)?;
    let compression = input.take(1)?[0];
    if masked_crc(&stored[..=length]) != le32(input.take(4)?) {
        return Err(Error::Damaged);
    }
    match compression {
        0 => Ok(data.to_vec()),
        1 => snap::raw::Decoder::new()
            .decompress_vec(data)
            .map_err(|_| Error::Damaged),
        _ => Err(Error::Unsupported),
    }
}

/// Each key only stores what differs from the one before it.
fn entries(block: &[u8]) -> Result<Vec<Entry<'_>>, Error> {
    let count = block.len().checked_sub(4).ok_or(Error::Damaged)?;
    let restarts = le32(&block[count..]) as usize;
    let end = restarts
        .checked_mul(4)
        .and_then(|size| count.checked_sub(size))
        .ok_or(Error::Damaged)?;
    let mut input = Input(&block[..end]);
    let mut key = Vec::new();
    let mut entries = Vec::new();
    while !input.0.is_empty() {
        let (shared, rest, value) = (input.varint()?, input.varint()?, input.varint()?);
        if shared > key.len() as u64 {
            return Err(Error::Damaged);
        }
        key.truncate(shared as usize);
        key.extend_from_slice(input.take(rest)?);
        entries.push((key.clone(), input.take(value)?));
    }
    Ok(entries)
}

/// Splits a stored key into the plain key, its sequence number and whether it is live.
fn split_key(key: &[u8]) -> Result<(&[u8], u64, bool), Error> {
    let (key, tag) = key.split_last_chunk::<8>().ok_or(Error::Damaged)?;
    let tag = u64::from_le_bytes(*tag);
    Ok((key, tag >> 8, tag & 0xff == 1))
}

/// Reads from the front of a slice and fails, rather than panics, at its end.
struct Input<'a>(&'a [u8]);

impl<'a> Input<'a> {
    fn take(&mut self, count: impl TryInto<usize>) -> Result<&'a [u8], Error> {
        let count = count.try_into().map_err(|_| Error::Damaged)?;
        let (taken, rest) = self.0.split_at_checked(count).ok_or(Error::Damaged)?;
        self.0 = rest;
        Ok(taken)
    }

    fn u64(&mut self) -> Result<u64, Error> {
        let bytes = self.take(8)?;
        Ok(u64::from_le_bytes(
            bytes.try_into().map_err(|_| Error::Damaged)?,
        ))
    }

    fn varint(&mut self) -> Result<u64, Error> {
        let mut value = 0;
        for shift in (0..64).step_by(7) {
            let byte = self.take(1)?[0];
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(Error::Damaged)
    }

    fn prefixed(&mut self) -> Result<&'a [u8], Error> {
        let length = self.varint()?;
        self.take(length)
    }
}

fn put_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// The caller makes sure there are four bytes.
fn le32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

/// CRC-32C, rotated and offset the way LevelDB stores it.
fn masked_crc(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut index = 0;
        while index < 256 {
            let mut crc = index as u32;
            let mut bit = 0;
            while bit < 8 {
                crc = if crc & 1 == 1 {
                    crc >> 1 ^ 0x82f6_3b78
                } else {
                    crc >> 1
                };
                bit += 1;
            }
            table[index] = crc;
            index += 1;
        }
        table
    };
    let crc = !bytes.iter().fold(!0, |crc: u32, &byte| {
        crc >> 8 ^ TABLE[usize::from(crc as u8 ^ byte)]
    });
    crc.rotate_right(15).wrapping_add(0xa282_ead8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_matches_the_published_check_value() {
        let masked = masked_crc(b"123456789");
        assert_eq!(
            masked.wrapping_sub(0xa282_ead8).rotate_left(15),
            0xe306_9283
        );
    }

    #[test]
    fn records_survive_every_position_in_a_block() {
        let record: Vec<u8> = (0..100u8).collect();
        for start in (BLOCK - 130..=BLOCK).chain([0]) {
            // One record that ends exactly at `start`, then ours.
            let mut log = Vec::new();
            if start > 0 {
                log = frame(&vec![7; start - HEADER], 0);
                assert_eq!(log.len(), start);
            }
            log.extend(frame(&record, log.len()));
            let (records, end) = read_log(&log).unwrap();
            assert_eq!(records.last(), Some(&record), "at {start}");
            assert_eq!(end, log.len());
        }
        let big = vec![3; 3 * BLOCK];
        assert_eq!(read_log(&frame(&big, 0)).unwrap().0, [big]);
    }

    #[test]
    fn a_write_that_was_cut_off_is_dropped() {
        let whole = frame(b"kept", 0);
        let mut log = whole.clone();
        log.extend(frame(&vec![1; 2 * BLOCK], log.len()));
        for length in (whole.len()..log.len()).step_by(13) {
            let (records, end) = read_log(&log[..length]).unwrap();
            assert_eq!((records.len(), end), (1, whole.len()), "cut at {length}");
        }
        // A power cut can leave zeros instead.
        let mut log = whole.clone();
        log.resize(500, 0);
        assert_eq!(read_log(&log).unwrap().1, whole.len());
    }

    #[test]
    fn a_changed_byte_is_noticed() {
        let mut log = frame(b"some data", 0);
        log[HEADER + 2] ^= 1;
        assert!(matches!(read_log(&log), Err(Error::Damaged)));
    }
}
