//! Environment self-check (`agent-mobile doctor --json`).

use crate::adb::AdbClient;
use serde::Serialize;
use std::process::Command;

#[derive(Debug, Serialize)]
pub struct DoctorReport {
    pub adb_on_path: bool,
    pub adb_version: Option<String>,
    pub adb_server_up: bool,
    pub device_count: usize,
    pub devices: Vec<String>,
    pub fake_device_mode: bool,
    pub rust_binary: String,
    pub ok: bool,
    pub notes: Vec<String>,
}

pub fn run_doctor() -> DoctorReport {
    let mut notes = Vec::new();
    let adb_on_path = Command::new("adb")
        .arg("version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);

    let adb_version = if adb_on_path {
        Command::new("adb").arg("version").output().ok().map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .next()
                .unwrap_or("")
                .to_string()
        })
    } else {
        notes.push(
            "adb not found on PATH; install Android platform-tools: https://developer.android.com/tools/releases/platform-tools".into(),
        );
        None
    };

    let adb = AdbClient::default();
    let adb_server_up = adb.is_server_up();
    if !adb_server_up && adb_on_path {
        notes.push(
            "adb server not running; will try `adb start-server` on first device command".into(),
        );
    }

    let (device_count, devices) =
        if std::env::var("AGENT_MOBILE_FAKE_DEVICE").ok().as_deref() == Some("1") {
            (1usize, vec!["fake-device-001".into()])
        } else if adb_server_up || adb_on_path {
            match adb.devices() {
                Ok(list) => (
                    list.len(),
                    list.into_iter()
                        .map(|d| format!("{} ({})", d.serial, d.state))
                        .collect(),
                ),
                Err(e) => {
                    notes.push(format!("devices query failed: {e}"));
                    (0, vec![])
                }
            }
        } else {
            (0, vec![])
        };

    let fake_device_mode = std::env::var("AGENT_MOBILE_FAKE_DEVICE").ok().as_deref() == Some("1");

    let ok = adb_on_path || fake_device_mode;

    DoctorReport {
        adb_on_path,
        adb_version,
        adb_server_up: adb_server_up || fake_device_mode,
        device_count,
        devices,
        fake_device_mode,
        rust_binary: "agent-mobile".into(),
        ok,
        notes,
    }
}
