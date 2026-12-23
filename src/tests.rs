//! Databases here are written and read back by another LevelDB implementation.

use rusty_leveldb::{DB, Options};
use tempfile::TempDir;

use super::*;

struct Profile {
    _temp: TempDir,
    storage: Storage,
}

impl Profile {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("leveldb"));
        Self {
            _temp: temp,
            storage,
        }
    }

    fn open(&self) -> DB {
        let options = Options {
            // Small, so a few entries are enough to fill table files.
            write_buffer_size: 4096,
            ..Options::default()
        };
        DB::open(&self.storage.dir, options).unwrap()
    }

    fn put(&self, entries: &[(&str, &str)]) {
        let mut database = self.open();
        for (key, value) in entries {
            database
                .put(&storage_key(key), &storage_value(value))
                .unwrap();
        }
        database.flush().unwrap();
        database.close().unwrap();
    }

    /// Moves everything out of the log and into compressed tables.
    fn compact(&self) {
        let mut database = self.open();
        for index in 0..400 {
            let key = storage_key(&format!("filler{index:03}"));
            let value = storage_value(&format!("{index} ").repeat(20));
            database.put(&key, &value).unwrap();
        }
        database.compact_range(b"", b"~").unwrap();
        database.close().unwrap();
        let log = fs::read(self.log()).unwrap();
        assert!(!log.windows(9).any(|part| part == b"isPremium"));
    }

    fn get(&self, key: &str) -> Option<String> {
        let mut database = self.open();
        let value = database.get(&storage_key(key));
        database.close().unwrap();
        decode(&value?)
    }

    fn state(&self) -> State {
        self.storage.state().unwrap()
    }

    fn log(&self) -> PathBuf {
        let files = fs::read_dir(&self.storage.dir).unwrap();
        files
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|kind| kind == "log"))
            .max()
            .unwrap()
    }
}

#[test]
fn removes_the_ads_and_brings_them_back() {
    let profile = Profile::new();
    profile.put(&[("isPremium", "false"), ("other", "kept")]);
    assert_eq!(profile.state(), State::AdsShown);

    profile.storage.set(true).unwrap();
    assert_eq!(profile.state(), State::AdsRemoved);
    assert_eq!(profile.get("isPremium").unwrap(), "true");
    assert_eq!(profile.get("isOWPremium").unwrap(), r#"{"isPremium":true}"#);

    profile.storage.set(false).unwrap();
    assert_eq!(profile.state(), State::AdsShown);
    assert_eq!(profile.get("isPremium").unwrap(), "false");
    assert_eq!(profile.get("other").unwrap(), "kept");
}

#[test]
fn reads_flags_that_moved_into_tables() {
    let profile = Profile::new();
    profile.put(&[("isOWPremium", r#"{"isPremium":true}"#)]);
    profile.compact();
    assert_eq!(profile.state(), State::AdsRemoved);

    // The name is still in the tables, but with the value off.
    profile.storage.set(false).unwrap();
    profile.compact();
    assert_eq!(profile.state(), State::AdsShown);
    assert_eq!(profile.get("filler399").unwrap(), "399 ".repeat(20));

    profile.storage.set(true).unwrap();
    assert_eq!(profile.state(), State::AdsRemoved);
}

#[test]
fn a_deleted_flag_is_off() {
    let profile = Profile::new();
    profile.put(&[("isOWPremium", r#"{"isPremium":true}"#)]);
    let mut database = profile.open();
    database.delete(&storage_key("isOWPremium")).unwrap();
    database.flush().unwrap();
    database.close().unwrap();
    assert_eq!(profile.state(), State::AdsShown);
}

#[test]
fn the_account_flag_alone_also_hides_ads() {
    let profile = Profile::new();
    profile.put(&[("isPremium", "true")]);
    assert_eq!(profile.state(), State::AdsRemoved);
    // The app may reset that one, so asking for it still sets the other.
    profile.storage.set(true).unwrap();
    assert!(profile.get("isOWPremium").is_some());
}

#[test]
fn a_value_that_is_not_json_is_off() {
    let profile = Profile::new();
    profile.put(&[("isOWPremium", "{"), ("isPremium", "")]);
    assert_eq!(profile.state(), State::AdsShown);
}

#[test]
fn writes_after_a_cut_off_record() {
    let profile = Profile::new();
    profile.put(&[("other", "kept")]);
    let mut bytes = fs::read(profile.log()).unwrap();
    bytes.extend_from_slice(&[1, 2, 3, 4, 200, 0, 1, 9, 9]);
    fs::write(profile.log(), bytes).unwrap();

    profile.storage.set(true).unwrap();
    assert_eq!(profile.get("isPremium").unwrap(), "true");
    assert_eq!(profile.get("other").unwrap(), "kept");
}

#[test]
fn leaves_a_damaged_database_alone() {
    let profile = Profile::new();
    profile.put(&[("other", "kept")]);
    let mut bytes = fs::read(profile.log()).unwrap();
    bytes[20] ^= 0xff;
    fs::write(profile.log(), &bytes).unwrap();

    assert!(matches!(profile.storage.set(true), Err(Error::Damaged)));
    assert_eq!(fs::read(profile.log()).unwrap(), bytes);
}

#[test]
fn refuses_while_the_database_is_open() {
    let profile = Profile::new();
    profile.put(&[("other", "kept")]);
    let lock = File::create(profile.storage.dir.join("LOCK")).unwrap();
    lock.lock().unwrap();
    assert!(matches!(profile.storage.set(true), Err(Error::Running)));
    drop(lock);
    profile.storage.set(true).unwrap();
}

#[test]
fn needs_a_profile() {
    let profile = Profile::new();
    assert_eq!(profile.state(), State::NotCreated);
    assert!(matches!(profile.storage.set(true), Err(Error::NotCreated)));
    assert!(!profile.storage.dir.exists());
}

#[test]
fn keeps_the_storage_as_it_was_before_the_last_change() {
    let profile = Profile::new();
    profile.put(&[("other", "kept")]);
    profile.storage.set(true).unwrap();
    let backup = Storage::new(profile.storage.backup_dir());
    assert_eq!(backup.state().unwrap(), State::AdsShown);
    // Nothing to do, so the backup stays.
    profile.storage.set(true).unwrap();
    assert_eq!(backup.state().unwrap(), State::AdsShown);
    profile.storage.set(false).unwrap();
    assert_eq!(backup.state().unwrap(), State::AdsRemoved);
}

#[test]
fn reads_utf16_values() {
    let text: Vec<u8> = "true".encode_utf16().flat_map(u16::to_le_bytes).collect();
    assert_eq!(decode(&[&[0], &text[..]].concat()).unwrap(), "true");
}
