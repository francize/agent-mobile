//! Session isolation (`--session <name>`) and lightweight state store.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionInfo {
    pub id: String,
    pub name: String,
    pub created_at: u64,
    pub last_used: u64,
    #[serde(default)]
    pub device_serial: Option<String>,
    #[serde(default)]
    pub stream_enabled: bool,
    #[serde(default)]
    pub meta: HashMap<String, Value>,
}

pub struct SessionStore {
    root: PathBuf,
}

impl SessionStore {
    pub fn default_root() -> PathBuf {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".agent-mobile")
            .join("sessions")
    }

    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        let _ = fs::create_dir_all(&root);
        Self { root }
    }

    pub fn path_for(&self, name: &str) -> PathBuf {
        self.root
            .join(format!("{}.json", encode_session_component(name)))
    }

    pub fn state_dir(&self, name: &str) -> PathBuf {
        self.root.join(encode_session_component(name))
    }

    fn now() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }

    fn with_session_lock<T>(
        &self,
        name: &str,
        operation: impl FnOnce() -> std::io::Result<T>,
    ) -> std::io::Result<T> {
        fs::create_dir_all(&self.root)?;
        let lock_path = self
            .root
            .join(format!(".{}.lock", encode_session_component(name)));
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(lock_path)?;
        fs2::FileExt::lock_exclusive(&lock)?;
        let result = operation();
        let unlock_result = fs2::FileExt::unlock(&lock);
        match (result, unlock_result) {
            (Ok(value), Ok(())) => Ok(value),
            (Err(error), _) | (Ok(_), Err(error)) => Err(error),
        }
    }

    fn read_unlocked(&self, name: &str) -> std::io::Result<Option<SessionInfo>> {
        let path = self.path_for(name);
        if !path.exists() {
            return Ok(None);
        }
        let data = fs::read_to_string(path)?;
        serde_json::from_str::<SessionInfo>(&data)
            .map(Some)
            .map_err(std::io::Error::other)
    }

    fn save_unlocked(&self, info: &SessionInfo) -> std::io::Result<()> {
        fs::create_dir_all(&self.root)?;
        let data = serde_json::to_string_pretty(info).unwrap_or_else(|_| "{}".into());
        fs::write(self.path_for(&info.name), data)
    }

    pub fn get_or_create(&self, name: &str) -> std::io::Result<SessionInfo> {
        self.with_session_lock(name, || {
            if let Some(mut info) = self.read_unlocked(name)? {
                info.last_used = Self::now();
                self.save_unlocked(&info)?;
                return Ok(info);
            }
            let info = SessionInfo {
                id: uuid::Uuid::new_v4().to_string(),
                name: name.to_string(),
                created_at: Self::now(),
                last_used: Self::now(),
                device_serial: None,
                stream_enabled: false,
                meta: HashMap::new(),
            };
            self.save_unlocked(&info)?;
            Ok(info)
        })
    }

    pub fn get(&self, name: &str) -> std::io::Result<Option<SessionInfo>> {
        self.with_session_lock(name, || self.read_unlocked(name))
    }

    pub fn save(&self, info: &SessionInfo) -> std::io::Result<()> {
        self.with_session_lock(&info.name, || self.save_unlocked(info))
    }

    pub fn list(&self) -> Vec<SessionInfo> {
        let mut out = Vec::new();
        let Ok(rd) = fs::read_dir(&self.root) else {
            return out;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            if let Ok(data) = fs::read_to_string(&p) {
                if let Ok(info) = serde_json::from_str::<SessionInfo>(&data) {
                    out.push(info);
                }
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    pub fn save_state(&self, session: &str, key: &str, value: &Value) -> std::io::Result<()> {
        let dir = self.state_dir(session);
        fs::create_dir_all(&dir)?;
        fs::write(
            dir.join(format!("{}.json", encode_session_component(key))),
            serde_json::to_vec_pretty(value)?,
        )
    }

    pub fn load_state(&self, session: &str, key: &str) -> std::io::Result<Value> {
        let path = self
            .state_dir(session)
            .join(format!("{}.json", encode_session_component(key)));
        let data = fs::read_to_string(path)?;
        Ok(serde_json::from_str(&data).unwrap_or(Value::Null))
    }

    pub fn daemon_port_file(root: &Path) -> PathBuf {
        root.join("daemon.port")
    }
}

/// Encode an arbitrary session name as one safe filesystem component.
pub fn encode_session_component(name: &str) -> String {
    if name.is_empty() {
        return "%00".into();
    }
    let windows_reserved = matches!(
        name.to_ascii_lowercase().as_str(),
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
    );
    let mut encoded = String::with_capacity(name.len());
    for byte in name.as_bytes() {
        let preserve =
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(*byte, b'-' | b'_');
        if preserve && !(windows_reserved && encoded.is_empty()) {
            encoded.push(*byte as char);
        } else {
            encoded.push('%');
            encoded.push_str(&format!("{byte:02X}"));
        }
    }
    encoded
}

pub fn daemon_dir_for(root: &Path, session: &str) -> PathBuf {
    root.join("daemons").join(encode_session_component(session))
}

/// Resolve idle timeout from env `AGENT_MOBILE_IDLE_TIMEOUT_MS` (default 30 min).
pub fn idle_timeout_ms() -> u64 {
    std::env::var("AGENT_MOBILE_IDLE_TIMEOUT_MS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(30 * 60 * 1000)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn session_roundtrip() {
        let dir = tempdir().unwrap();
        let store = SessionStore::new(dir.path());
        let s = store.get_or_create("demo").unwrap();
        assert_eq!(s.name, "demo");
        let list = store.list();
        assert_eq!(list.len(), 1);
        let s2 = store.get_or_create("demo").unwrap();
        assert_eq!(s.id, s2.id);
    }

    #[test]
    fn session_paths_cannot_escape_the_store() {
        let dir = tempdir().unwrap();
        let store = SessionStore::new(dir.path());
        let state = store.state_dir("../../outside");
        assert!(state.starts_with(dir.path()));
        assert!(!state.to_string_lossy().contains("../"));
        assert_eq!(encode_session_component("simple-name"), "simple-name");
    }

    #[test]
    fn session_components_remain_distinct_on_case_insensitive_filesystems() {
        let upper = encode_session_component("Foo");
        let lower = encode_session_component("foo");
        assert_ne!(upper.to_ascii_lowercase(), lower.to_ascii_lowercase());
        assert_ne!(
            encode_session_component("CON").to_ascii_lowercase(),
            encode_session_component("con").to_ascii_lowercase()
        );
        assert_ne!(encode_session_component("con"), "con");
    }

    #[test]
    fn state_keys_cannot_escape_the_session_directory() {
        let dir = tempdir().unwrap();
        let store = SessionStore::new(dir.path());
        store
            .save_state("safe", "../outside", &serde_json::json!({"ok": true}))
            .unwrap();

        assert!(!dir.path().join("outside.json").exists());
        assert_eq!(
            store.load_state("safe", "../outside").unwrap(),
            serde_json::json!({"ok": true})
        );
    }
}
