//! Pure ADB wire frame encode/decode (no I/O).
//!
//! Wire form: `%04x` hex length prefix + UTF-8 command body.
//! Status replies: `OKAY` / `FAIL` + optional hex-length error payload.

use std::fmt;

/// Result of checking an ADB status reply header (`OKAY` / `FAIL`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdbStatus {
    Ok,
    Fail(String),
}

/// One line from `host:devices` / `host:devices-l`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceLine {
    pub serial: String,
    pub state: String,
    pub extras: String,
}

impl fmt::Display for DeviceLine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.extras.is_empty() {
            write!(f, "{}\t{}", self.serial, self.state)
        } else {
            write!(f, "{}\t{}\t{}", self.serial, self.state, self.extras)
        }
    }
}

/// Encode an ADB command as `%04x` + body bytes.
///
/// Example: `host:version` → `000c` + `host:version`.
pub fn encode_command(cmd: &str) -> Vec<u8> {
    let body = cmd.as_bytes();
    let mut out = Vec::with_capacity(4 + body.len());
    out.extend_from_slice(format!("{:04x}", body.len()).as_bytes());
    out.extend_from_slice(body);
    out
}

/// Encode a host-side command (`host:...`).
pub fn encode_host_command(suffix: &str) -> Vec<u8> {
    encode_command(&format!("host:{}", suffix))
}

/// Decode a 4-byte status (`OKAY` / `FAIL`).
///
/// When `FAIL`, `error_payload` is the optional UTF-8 error body after the
/// 4-byte hex length that follows FAIL (already decoded by the caller).
pub fn decode_status(header: &[u8], error_payload: Option<&[u8]>) -> Result<AdbStatus, String> {
    if header.len() < 4 {
        return Err(format!("status header too short: {} bytes", header.len()));
    }
    match &header[..4] {
        b"OKAY" => Ok(AdbStatus::Ok),
        b"FAIL" => {
            let msg = error_payload
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .unwrap_or_else(|| "unknown failure".into());
            Ok(AdbStatus::Fail(msg))
        }
        other => Err(format!("bad status: {:?}", String::from_utf8_lossy(other))),
    }
}

/// Parse hex length prefix (4 ASCII hex digits) into a usize.
pub fn parse_hex_len(buf: &[u8]) -> Result<usize, String> {
    if buf.len() < 4 {
        return Err("hex length prefix needs 4 bytes".into());
    }
    let s = std::str::from_utf8(&buf[..4]).map_err(|e| e.to_string())?;
    usize::from_str_radix(s, 16).map_err(|e| e.to_string())
}

/// Parse `host:devices` / `host:devices-l` payload into device lines.
pub fn parse_devices_list(payload: &str) -> Vec<DeviceLine> {
    payload
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let serial = parts.next()?.to_string();
            let state = parts.next()?.to_string();
            let extras: Vec<&str> = parts.collect();
            Some(DeviceLine {
                serial,
                state,
                extras: extras.join(" "),
            })
        })
        .collect()
}

/// Encode transport selection: `host:transport:<serial>`.
#[allow(dead_code)]
pub fn encode_transport(serial: &str) -> Vec<u8> {
    encode_command(&format!("host:transport:{}", serial))
}

/// Encode localabstract tunnel open: `localabstract:<name>`.
pub fn encode_localabstract(name: &str) -> Vec<u8> {
    encode_command(&format!("localabstract:{}", name))
}

/// Encode shell service: `shell:<cmd>` (or `shell,v2:...` not used in v1).
pub fn encode_shell(cmd: &str) -> Vec<u8> {
    encode_command(&format!("shell:{}", cmd))
}

/// Encode sync service open: `sync:`.
pub fn encode_sync_open() -> Vec<u8> {
    encode_command("sync:")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_command_length_prefix() {
        let frame = encode_command("host:version");
        assert_eq!(&frame[..4], b"000c");
        assert_eq!(&frame[4..], b"host:version");
        // round-trip length
        let len = parse_hex_len(&frame).unwrap();
        assert_eq!(len, 12);
        assert_eq!(frame.len(), 4 + len);
    }

    #[test]
    fn encode_host_and_transport() {
        let h = encode_host_command("devices");
        assert_eq!(&h[4..], b"host:devices");
        let t = encode_transport("emulator-5554");
        assert!(std::str::from_utf8(&t[4..])
            .unwrap()
            .contains("transport:emulator-5554"));
    }

    #[test]
    fn decode_status_okay_fail() {
        assert_eq!(decode_status(b"OKAY", None).unwrap(), AdbStatus::Ok);
        match decode_status(b"FAIL", Some(b"device offline")).unwrap() {
            AdbStatus::Fail(m) => assert_eq!(m, "device offline"),
            _ => panic!("expected fail"),
        }
        assert!(decode_status(b"WTF?", None).is_err());
    }

    #[test]
    fn parse_devices_list_basic() {
        let payload = "emulator-5554\tdevice\nABC123\toffline\n";
        let lines = parse_devices_list(payload);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].serial, "emulator-5554");
        assert_eq!(lines[0].state, "device");
        assert_eq!(lines[1].state, "offline");
    }

    #[test]
    fn encode_shell_localabstract_sync() {
        assert_eq!(&encode_shell("ls")[4..], b"shell:ls");
        assert_eq!(&encode_localabstract("foo")[4..], b"localabstract:foo");
        assert_eq!(&encode_sync_open()[4..], b"sync:");
    }
}
