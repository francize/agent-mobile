//! Per-serial advisory device lease (ADR 0009 decision 3). Arbitrates only
//! between public MCP server processes in this phase.

use fs2::FileExt;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

pub struct DeviceLease {
    _file: File,
    path: PathBuf,
}

impl DeviceLease {
    pub fn path_for(home: &Path, serial: &str) -> PathBuf {
        home.join("leases").join(format!(
            "{}.lock",
            crate::session::encode_session_component(serial)
        ))
    }

    /// Acquire the lease or fail immediately when another process holds it.
    pub fn acquire(home: &Path, serial: &str) -> Result<Self, String> {
        let path = Self::path_for(home, serial);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)
            .map_err(|error| error.to_string())?;
        file.try_lock_exclusive().map_err(|_| {
            format!("device {serial} is leased by another agent-mobile mcp process")
        })?;
        Ok(Self { _file: file, path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_lease_on_same_serial_fails_until_first_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let first = DeviceLease::acquire(dir.path(), "serial/with slash").unwrap();
        assert!(DeviceLease::acquire(dir.path(), "serial/with slash").is_err());
        assert!(DeviceLease::acquire(dir.path(), "other").is_ok());
        drop(first);
        assert!(DeviceLease::acquire(dir.path(), "serial/with slash").is_ok());
    }
}
