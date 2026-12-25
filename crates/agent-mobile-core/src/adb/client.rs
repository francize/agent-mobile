//! ADB client talking to the local adb server on :5037.

use super::codec::{
    decode_status, encode_command, encode_localabstract, encode_shell, encode_sync_open,
    parse_devices_list, parse_hex_len, AdbStatus, DeviceLine,
};
use super::sync::{
    decode_packet_header, decode_stat_response, encode_data_chunk, encode_done, encode_recv,
    encode_send, encode_stat, SYNC_DATA_MAX,
};
use super::{DEFAULT_ADB_HOST, DEFAULT_ADB_PORT};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::Command;
use std::time::Duration;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AdbError {
    #[error("adb server connection failed: {0}")]
    Connect(String),
    #[error("adb protocol error: {0}")]
    Protocol(String),
    #[error("adb command failed: {0}")]
    Command(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("adb not found on PATH; install Android platform-tools")]
    AdbNotOnPath,
}

/// Thin client over the ADB wire protocol to the local adb server.
pub struct AdbClient {
    host: String,
    port: u16,
}

impl Default for AdbClient {
    fn default() -> Self {
        Self {
            host: DEFAULT_ADB_HOST.into(),
            port: DEFAULT_ADB_PORT,
        }
    }
}

impl AdbClient {
    pub fn new(host: impl Into<String>, port: u16) -> Self {
        Self {
            host: host.into(),
            port,
        }
    }

    fn connect(&self) -> Result<TcpStream, AdbError> {
        let addr = format!("{}:{}", self.host, self.port);
        match TcpStream::connect_timeout(
            &addr
                .parse()
                .map_err(|e| AdbError::Connect(format!("{e}")))?,
            Duration::from_secs(3),
        ) {
            Ok(s) => {
                s.set_read_timeout(Some(Duration::from_secs(20)))?;
                s.set_write_timeout(Some(Duration::from_secs(20)))?;
                Ok(s)
            }
            Err(e) => {
                // try start-server once
                self.try_start_server()?;
                TcpStream::connect_timeout(
                    &addr
                        .parse()
                        .map_err(|e| AdbError::Connect(format!("{e}")))?,
                    Duration::from_secs(5),
                )
                .map_err(|e2| AdbError::Connect(format!("{e}; after start-server: {e2}")))
                .and_then(|s| {
                    s.set_read_timeout(Some(Duration::from_secs(20)))?;
                    s.set_write_timeout(Some(Duration::from_secs(20)))?;
                    Ok(s)
                })
            }
        }
    }

    fn try_start_server(&self) -> Result<(), AdbError> {
        // Capture adb's "* daemon started successfully" banner: callers such
        // as the stdio MCP server must keep stdout protocol-only.
        let status = Command::new("adb")
            .arg("start-server")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map_err(|_| AdbError::AdbNotOnPath)?;
        if !status.success() {
            return Err(AdbError::Command("adb start-server failed".into()));
        }
        std::thread::sleep(Duration::from_millis(300));
        Ok(())
    }

    fn read_exact(stream: &mut TcpStream, n: usize) -> Result<Vec<u8>, AdbError> {
        let mut buf = vec![0u8; n];
        stream.read_exact(&mut buf)?;
        Ok(buf)
    }

    fn check_status(stream: &mut TcpStream) -> Result<(), AdbError> {
        let header = Self::read_exact(stream, 4)?;
        match decode_status(&header, None).map_err(AdbError::Protocol)? {
            AdbStatus::Ok => Ok(()),
            AdbStatus::Fail(_) => {
                // FAIL is followed by 4 hex digits length + body
                let len_buf = Self::read_exact(stream, 4)?;
                let len = parse_hex_len(&len_buf).map_err(AdbError::Protocol)?;
                let body = Self::read_exact(stream, len)?;
                let msg = String::from_utf8_lossy(&body).into_owned();
                Err(AdbError::Command(msg))
            }
        }
    }

    fn send_cmd_raw(stream: &mut TcpStream, cmd: &str) -> Result<(), AdbError> {
        let frame = encode_command(cmd);
        stream.write_all(&frame)?;
        Self::check_status(stream)
    }

    /// Host command that returns a length-prefixed payload then closes.
    pub fn host_command(&self, cmd: &str) -> Result<String, AdbError> {
        let mut stream = self.connect()?;
        Self::send_cmd_raw(&mut stream, cmd)?;
        let len_buf = Self::read_exact(&mut stream, 4)?;
        let len = parse_hex_len(&len_buf).map_err(AdbError::Protocol)?;
        let body = Self::read_exact(&mut stream, len)?;
        Ok(String::from_utf8_lossy(&body).into_owned())
    }

    pub fn devices(&self) -> Result<Vec<DeviceLine>, AdbError> {
        let payload = self.host_command("host:devices")?;
        Ok(parse_devices_list(&payload))
    }

    pub fn devices_long(&self) -> Result<Vec<DeviceLine>, AdbError> {
        let payload = self.host_command("host:devices-l")?;
        Ok(parse_devices_list(&payload))
    }

    /// Open transport to a device and return the live stream (caller owns it).
    pub fn transport(&self, serial: &str) -> Result<TcpStream, AdbError> {
        let mut stream = self.connect()?;
        let cmd = format!("host:transport:{}", serial);
        // After transport, status is OKAY but no length payload.
        let frame = encode_transport_cmd(&cmd);
        stream.write_all(&frame)?;
        Self::check_status(&mut stream)?;
        Ok(stream)
    }

    pub fn shell(&self, serial: &str, command: &str) -> Result<String, AdbError> {
        let mut stream = self.transport(serial)?;
        let frame = encode_shell(command);
        stream.write_all(&frame)?;
        Self::check_status(&mut stream)?;
        // shell returns raw bytes until close (no length prefix)
        let mut out = Vec::new();
        stream.read_to_end(&mut out)?;
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    /// Open a localabstract tunnel to a device-side abstract socket.
    pub fn localabstract(&self, serial: &str, name: &str) -> Result<TcpStream, AdbError> {
        let mut stream = self.transport(serial)?;
        let frame = encode_localabstract(name);
        stream.write_all(&frame)?;
        Self::check_status(&mut stream)?;
        Ok(stream)
    }

    /// Forward host TCP port to device localabstract socket.
    /// Uses `adb forward tcp:PORT localabstract:NAME` (returns the host port used).
    pub fn forward_localabstract(
        &self,
        serial: &str,
        local_port: u16,
        abstract_name: &str,
    ) -> Result<u16, AdbError> {
        // Prefer CLI: `tcp:0` lets adb pick a free port and print it.
        let remote = format!("localabstract:{abstract_name}");
        let local = if local_port == 0 {
            "tcp:0".to_string()
        } else {
            format!("tcp:{local_port}")
        };
        let out = Command::new("adb")
            .args(["-s", serial, "forward", &local, &remote])
            .output()
            .map_err(|_| AdbError::AdbNotOnPath)?;
        if !out.status.success() {
            return Err(AdbError::Command(format!(
                "adb forward failed: {}",
                String::from_utf8_lossy(&out.stderr)
            )));
        }
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if local_port != 0 {
            return Ok(local_port);
        }
        // adb prints the allocated port when local is tcp:0
        stdout
            .lines()
            .rev()
            .find_map(|l| l.trim().parse::<u16>().ok())
            .ok_or_else(|| {
                AdbError::Command(format!("adb forward tcp:0 no port in output: {stdout}"))
            })
    }

    /// Remove a host forward (`adb forward --remove tcp:PORT`).
    pub fn remove_forward(&self, serial: &str, local_port: u16) -> Result<(), AdbError> {
        let _ = Command::new("adb")
            .args([
                "-s",
                serial,
                "forward",
                "--remove",
                &format!("tcp:{local_port}"),
            ])
            .output();
        Ok(())
    }

    pub fn push(&self, serial: &str, local: &Path, remote: &str) -> Result<(), AdbError> {
        let data = std::fs::read(local)?;
        self.push_bytes(serial, &data, remote, 0o644)
    }

    /// Push in-memory bytes through the ADB sync protocol.
    pub fn push_bytes(
        &self,
        serial: &str,
        data: &[u8],
        remote: &str,
        mode: u32,
    ) -> Result<(), AdbError> {
        let mut stream = self.transport(serial)?;
        stream.write_all(&encode_sync_open())?;
        Self::check_status(&mut stream)?;
        stream.write_all(&encode_send(remote, mode))?;
        for chunk in data.chunks(SYNC_DATA_MAX) {
            stream.write_all(&encode_data_chunk(chunk))?;
        }
        let mtime = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as u32)
            .unwrap_or(0);
        stream.write_all(&encode_done(mtime))?;
        // response: OKAY or FAIL
        let header = Self::read_exact(&mut stream, 4)?;
        if &header == b"OKAY" {
            Ok(())
        } else {
            Err(AdbError::Command(format!(
                "push failed: {}",
                String::from_utf8_lossy(&header)
            )))
        }
    }

    pub fn pull(&self, serial: &str, remote: &str, local: &Path) -> Result<(), AdbError> {
        let mut stream = self.transport(serial)?;
        stream.write_all(&encode_sync_open())?;
        Self::check_status(&mut stream)?;
        // STAT first (optional) then RECV
        stream.write_all(&encode_stat(remote))?;
        let stat_buf = Self::read_exact(&mut stream, 16)?;
        let (_mode, size, _mtime) = decode_stat_response(&stat_buf).map_err(AdbError::Protocol)?;
        if size == 0 {
            // still try RECV
        }
        stream.write_all(&encode_recv(remote))?;
        let mut file = Vec::new();
        loop {
            let hdr = Self::read_exact(&mut stream, 8)?;
            let (id, len) = decode_packet_header(&hdr).map_err(AdbError::Protocol)?;
            match &id {
                b"DATA" => {
                    let chunk = Self::read_exact(&mut stream, len as usize)?;
                    file.extend_from_slice(&chunk);
                }
                b"DONE" => break,
                b"FAIL" => {
                    let msg = Self::read_exact(&mut stream, len as usize)?;
                    return Err(AdbError::Command(String::from_utf8_lossy(&msg).into()));
                }
                other => {
                    return Err(AdbError::Protocol(format!(
                        "unexpected sync id {:?}",
                        String::from_utf8_lossy(other)
                    )));
                }
            }
        }
        if let Some(parent) = local.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(local, file)?;
        Ok(())
    }

    /// Best-effort server presence check.
    pub fn is_server_up(&self) -> bool {
        let addr = format!("{}:{}", self.host, self.port);
        addr.parse::<std::net::SocketAddr>()
            .ok()
            .and_then(|a| TcpStream::connect_timeout(&a, Duration::from_millis(400)).ok())
            .is_some()
    }
}

fn encode_transport_cmd(cmd: &str) -> Vec<u8> {
    encode_command(cmd)
}
