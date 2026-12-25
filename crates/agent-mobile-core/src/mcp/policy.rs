//! Capability profiles (ADR 0009 decision 4). Startup configuration only; the
//! model never selects a profile. Enforced at the single dispatch point.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Profile {
    Observe,
    Interact,
    Privileged,
}

impl Profile {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "observe" => Some(Self::Observe),
            "interact" => Some(Self::Interact),
            "privileged" => Some(Self::Privileged),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Observe => "observe",
            Self::Interact => "interact",
            Self::Privileged => "privileged",
        }
    }
}

/// Permission tier a tool belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    Observe,
    Interact,
    Privileged,
    /// Host filesystem access; requires `--host-root` in addition to `privileged`.
    HostFs,
    /// Raw device shell; requires `--allow-shell`.
    Shell,
}

#[derive(Debug, Clone)]
pub struct Policy {
    pub profile: Profile,
    pub allow_shell: bool,
    pub host_root: Option<PathBuf>,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            profile: Profile::Observe,
            allow_shell: false,
            host_root: None,
        }
    }
}

impl Policy {
    pub fn permits(&self, tier: Tier) -> bool {
        match tier {
            Tier::Observe => true,
            Tier::Interact => self.profile >= Profile::Interact,
            Tier::Privileged => self.profile >= Profile::Privileged,
            Tier::HostFs => self.profile >= Profile::Privileged && self.host_root.is_some(),
            Tier::Shell => self.allow_shell,
        }
    }

    /// Resolve a host path strictly inside `--host-root`. The root and the
    /// nearest existing ancestor of the candidate are canonicalized so symlink
    /// escapes are rejected; the final component may not exist yet (pull).
    pub fn confine(&self, candidate: &str) -> Result<PathBuf, String> {
        let root = self
            .host_root
            .as_ref()
            .ok_or_else(|| "host filesystem access requires --host-root".to_string())?;
        let root = root
            .canonicalize()
            .map_err(|error| format!("host root unavailable: {error}"))?;
        let raw = Path::new(candidate);
        let joined = if raw.is_absolute() {
            raw.to_path_buf()
        } else {
            root.join(raw)
        };
        let resolved = canonicalize_lenient(&joined)?;
        if !resolved.starts_with(&root) {
            return Err(format!("path escapes host root: {candidate}"));
        }
        Ok(resolved)
    }
}

/// Canonicalize the longest existing prefix (resolving symlinks there) and
/// append the remaining components, which may not contain `..` or `.`.
fn canonicalize_lenient(path: &Path) -> Result<PathBuf, String> {
    use std::path::Component;
    if let Ok(real) = path.canonicalize() {
        return Ok(real);
    }
    let mut existing = path.to_path_buf();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            return Err(format!("invalid path: {}", path.display()));
        };
        tail.push(name.to_os_string());
        if !existing.pop() {
            return Err(format!("invalid path: {}", path.display()));
        }
    }
    let mut resolved = existing
        .canonicalize()
        .map_err(|error| format!("invalid path {}: {error}", path.display()))?;
    for name in tail.into_iter().rev() {
        match Path::new(&name).components().next() {
            Some(Component::Normal(_)) => resolved.push(name),
            _ => return Err(format!("invalid path: {}", path.display())),
        }
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observe_profile_permits_only_observe() {
        let policy = Policy::default();
        assert!(policy.permits(Tier::Observe));
        assert!(!policy.permits(Tier::Interact));
        assert!(!policy.permits(Tier::Privileged));
        assert!(!policy.permits(Tier::HostFs));
        assert!(!policy.permits(Tier::Shell));
    }

    #[test]
    fn privileged_without_host_root_or_shell_flag_denies_those_tiers() {
        let policy = Policy {
            profile: Profile::Privileged,
            ..Policy::default()
        };
        assert!(policy.permits(Tier::Privileged));
        assert!(!policy.permits(Tier::HostFs));
        assert!(!policy.permits(Tier::Shell));
    }

    #[test]
    fn shell_flag_is_independent_of_profile() {
        let policy = Policy {
            allow_shell: true,
            ..Policy::default()
        };
        assert!(policy.permits(Tier::Shell));
        assert!(!policy.permits(Tier::Interact));
    }

    #[test]
    fn confine_rejects_escape_and_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
        let policy = Policy {
            profile: Profile::Privileged,
            allow_shell: false,
            host_root: Some(root.clone()),
        };
        assert!(policy.confine("sub/new.apk").is_ok());
        assert!(policy.confine("../outside/x").is_err());
        assert!(policy.confine(outside.join("x").to_str().unwrap()).is_err());
        #[cfg(unix)]
        assert!(policy.confine("link/x").is_err());
        assert!(policy.confine("sub/../..").is_err());
    }
}
