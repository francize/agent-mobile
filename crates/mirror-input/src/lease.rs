//! Advisory lock per phone, so two processes never write to the same one.

use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

/// Held for as long as the value lives. The kernel frees it if the process dies.
#[derive(Debug)]
pub(crate) struct Lease {
    _file: File,
}

#[derive(Debug)]
pub(crate) enum LeaseError {
    Busy,
    Io(io::Error),
}

impl Lease {
    pub fn acquire(udid: &str) -> Result<Self, LeaseError> {
        Self::acquire_in(&directory(), udid)
    }

    fn acquire_in(directory: &Path, udid: &str) -> Result<Self, LeaseError> {
        std::fs::create_dir_all(directory).map_err(LeaseError::Io)?;
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(directory.join(file_name(udid)))
            .map_err(LeaseError::Io)?;
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file }),
            Err(TryLockError::WouldBlock) => Err(LeaseError::Busy),
            Err(TryLockError::Error(error)) => Err(LeaseError::Io(error)),
        }
    }
}

/// Not the temporary directory: macOS cleans it while a lock may still be held.
#[cfg(not(windows))]
fn directory() -> PathBuf {
    std::env::home_dir()
        .map(|home| home.join("Library/Application Support/AgentMobile/locks"))
        .unwrap_or_else(std::env::temp_dir)
}

#[cfg(windows)]
fn directory() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(|local| PathBuf::from(local).join(r"AgentMobile\locks"))
        .unwrap_or_else(std::env::temp_dir)
}

fn file_name(udid: &str) -> String {
    let safe: String = udid
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    format!("{safe}.lock")
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = format!("mirror-input-{name}-{}", std::process::id());
            Self(std::env::temp_dir().join(dir))
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn second_holder_is_busy_until_the_first_lets_go() {
        let dir = Scratch::new("busy");
        let first = Lease::acquire_in(&dir.0, "phone-a").unwrap();
        assert!(matches!(
            Lease::acquire_in(&dir.0, "phone-a"),
            Err(LeaseError::Busy)
        ));
        drop(first);
        assert!(Lease::acquire_in(&dir.0, "phone-a").is_ok());
    }

    #[test]
    fn phones_do_not_block_each_other() {
        let dir = Scratch::new("pair");
        let _a = Lease::acquire_in(&dir.0, "phone-a").unwrap();
        assert!(Lease::acquire_in(&dir.0, "phone-b").is_ok());
    }

    #[test]
    fn unusable_directory_is_an_error_not_busy() {
        let dir = Scratch::new("file");
        std::fs::write(&dir.0, b"").unwrap();
        assert!(matches!(
            Lease::acquire_in(&dir.0, "phone-a"),
            Err(LeaseError::Io(_))
        ));
        std::fs::remove_file(&dir.0).unwrap();
    }

    #[test]
    fn identifiers_cannot_leave_the_directory() {
        assert_eq!(file_name("../a/b"), "---a-b.lock");
    }
}
