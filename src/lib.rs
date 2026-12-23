//! Reading and changing the premium flags in Porofessor's local storage.
//!
//! Porofessor hides its ads when either flag is true:
//! - `isOWPremium` holds `{"isPremium":true}`. Only the Overwolf version writes
//!   it, so in the standalone app it stays as we set it.
//! - `isPremium` holds `true`. The app refreshes it from the account.

use std::{
    ffi::OsString,
    fmt,
    fs::{self, File, OpenOptions, TryLockError},
    io,
    path::{Path, PathBuf},
};

use leveldb::Database;

mod leveldb;
#[cfg(test)]
mod tests;

const OVERWOLF: &str = "isOWPremium";
const ACCOUNT: &str = "isPremium";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    /// Porofessor has not been opened yet, so there is nothing to change.
    NotCreated,
    AdsShown,
    AdsRemoved,
}

#[derive(Debug)]
pub enum Error {
    NotCreated,
    Running,
    Damaged,
    /// The database uses something this program does not know.
    Unsupported,
    Io(io::Error),
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::NotCreated => {
                f.write_str("Open Porofessor once so it creates its files, quit it, then try again.")
            }
            Self::Running => f.write_str("Quit Porofessor from its tray icon, then try again."),
            Self::Damaged => f.write_str(
                "Porofessor's storage is damaged. Open Porofessor so it can repair it, \
                 quit it, then try again.",
            ),
            Self::Unsupported => f.write_str(
                "Porofessor stores its data in a way this version of PorofessorPatch does not know.",
            ),
            Self::Io(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for Error {}

/// The `Local Storage\leveldb` folder of a Porofessor profile.
#[derive(Clone, Debug)]
pub struct Storage {
    dir: PathBuf,
}

impl Storage {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn state(&self) -> Result<State, Error> {
        if !self.exists() {
            return Ok(State::NotCreated);
        }
        let database = Database::open(&self.dir)?;
        Ok(if overwolf_flag(&database)? || account_flag(&database)? {
            State::AdsRemoved
        } else {
            State::AdsShown
        })
    }

    /// Removes the ads or brings them back. Keeps a copy of the storage as it was.
    pub fn set(&self, remove_ads: bool) -> Result<(), Error> {
        if !self.exists() {
            return Err(Error::NotCreated);
        }
        // Held until the end, so Porofessor cannot open the database meanwhile.
        let _lock = self.lock()?;
        let database = Database::open(&self.dir)?;
        let done = if remove_ads {
            overwolf_flag(&database)?
        } else {
            !overwolf_flag(&database)? && !account_flag(&database)?
        };
        if done {
            return Ok(());
        }
        self.back_up()?;
        database.append(&[
            (
                storage_key(OVERWOLF),
                storage_value(&format!(r#"{{"isPremium":{remove_ads}}}"#)),
            ),
            (storage_key(ACCOUNT), storage_value(&remove_ads.to_string())),
        ])
    }

    fn exists(&self) -> bool {
        self.dir.join("CURRENT").exists()
    }

    /// The lock Chromium itself holds while it has the database open.
    fn lock(&self) -> Result<File, Error> {
        const SHARING_VIOLATION: i32 = 32;
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(self.dir.join("LOCK"))
            .map_err(|error| match error.raw_os_error() {
                Some(SHARING_VIOLATION) if cfg!(windows) => Error::Running,
                _ => error.into(),
            })?;
        match file.try_lock() {
            Ok(()) => Ok(file),
            Err(TryLockError::WouldBlock) => Err(Error::Running),
            Err(TryLockError::Error(error)) => Err(error.into()),
        }
    }

    pub fn backup_dir(&self) -> PathBuf {
        self.sibling(".porofessorpatch.bak")
    }

    fn back_up(&self) -> Result<(), Error> {
        let new = self.sibling(".porofessorpatch.new");
        remove_dir(&new)?;
        fs::create_dir(&new)?;
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            // The lock file is empty, and locked by us.
            if entry.file_type()?.is_file() && entry.file_name() != "LOCK" {
                fs::copy(entry.path(), new.join(entry.file_name()))?;
            }
        }
        remove_dir(&self.backup_dir())?;
        Ok(fs::rename(new, self.backup_dir())?)
    }

    fn sibling(&self, suffix: &str) -> PathBuf {
        let mut name = OsString::from(&self.dir);
        name.push(suffix);
        name.into()
    }
}

fn remove_dir(dir: &Path) -> io::Result<()> {
    match fs::remove_dir_all(dir) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn overwolf_flag(database: &Database) -> Result<bool, Error> {
    Ok(read(database, OVERWOLF)?.is_some_and(|value| value["isPremium"] == true))
}

fn account_flag(database: &Database) -> Result<bool, Error> {
    Ok(read(database, ACCOUNT)?.is_some_and(|value| value == true))
}

/// `None` if the key is missing or, like in the app, if it is not JSON.
fn read(database: &Database, name: &str) -> Result<Option<serde_json::Value>, Error> {
    let value = database.get(&storage_key(name))?;
    Ok(value.and_then(|value| serde_json::from_str(&decode(&value)?).ok()))
}

/// Chromium puts the origin in front of each key. The 1 marks Latin-1 text.
fn storage_key(name: &str) -> Vec<u8> {
    [b"_file://\0\x01", name.as_bytes()].concat()
}

fn storage_value(ascii: &str) -> Vec<u8> {
    [b"\x01", ascii.as_bytes()].concat()
}

fn decode(value: &[u8]) -> Option<String> {
    match value.split_first()? {
        (0, utf16) => String::from_utf16(
            &utf16
                .as_chunks()
                .0
                .iter()
                .map(|&pair| u16::from_le_bytes(pair))
                .collect::<Vec<_>>(),
        )
        .ok(),
        (1, latin1) => Some(latin1.iter().map(|&byte| char::from(byte)).collect()),
        _ => None,
    }
}
