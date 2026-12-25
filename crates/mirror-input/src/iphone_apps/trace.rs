//! The log lines of one process, as `os_trace_relay` sends them while they are written.
//!
//! The library has a client for it too. That one ends our whole process when a packet is
//! shorter than expected, so the few messages are read here.

use std::borrow::Cow;
use std::time::{Duration, UNIX_EPOCH};

use idevice::provider::UsbmuxdProvider;
use idevice::{Idevice, IdeviceError, IdeviceService};
use plist::{Dictionary, Value};

use crate::apps::LogLine;

const MAX_PACKET: usize = 1 << 20;
/// The helper shows the first 1000 letters, after it struck out what was typed as a secret. One that
/// begins there has to be whole for that, and more than 3000 cannot be typed on an iPhone in time.
const MAX_TEXT: usize = 4000;
const LOG_PACKET: u8 = 2;
const FAULT: u8 = 0x11;

pub(super) struct TraceRelay {
    connection: Idevice,
    pid: u32,
}

impl IdeviceService for TraceRelay {
    fn service_name() -> Cow<'static, str> {
        "com.apple.os_trace_relay".into()
    }

    async fn from_stream(connection: Idevice) -> Result<Self, IdeviceError> {
        Ok(Self { connection, pid: 0 })
    }
}

impl TraceRelay {
    pub async fn start(phone: &UsbmuxdProvider, pid: u32) -> Result<Self, IdeviceError> {
        let relay = Self::connect(phone).await?;
        relay.follow(pid).await
    }

    async fn follow(mut self, pid: u32) -> Result<Self, IdeviceError> {
        self.pid = pid;
        self.connection.send_raw(&question(pid)?).await?;
        // One byte for the kind of answer.
        self.connection.read_raw(1).await?;
        let size: [u8; 4] = self.read().await?;
        let answer = self.read_body(u32::from_be_bytes(size)).await?;
        let answer: Dictionary = plist::from_bytes(&answer)?;
        match answer.get("Status").and_then(Value::as_string) {
            Some("RequestSuccessful") => Ok(self),
            _ => Err(unexpected("the phone does not hand out its log")),
        }
    }

    /// `None` for a packet without a line of this process. Every error is final.
    pub async fn next(&mut self) -> Result<Option<LogLine>, IdeviceError> {
        let [kind] = self.read().await?;
        if kind != LOG_PACKET {
            return Err(unexpected("not a log packet"));
        }
        let size: [u8; 4] = self.read().await?;
        let packet = self.read_body(u32::from_le_bytes(size)).await?;
        let line = read_line(&packet).filter(|(pid, _)| *pid == self.pid);
        Ok(line.map(|(_, line)| line))
    }

    async fn read<const N: usize>(&mut self) -> Result<[u8; N], IdeviceError> {
        let bytes = self.connection.read_raw(N).await?;
        bytes.try_into().map_err(|_| unexpected("too few bytes"))
    }

    async fn read_body(&mut self, size: u32) -> Result<Vec<u8>, IdeviceError> {
        match usize::try_from(size) {
            Ok(size) if size <= MAX_PACKET => self.connection.read_raw(size).await,
            _ => Err(unexpected("a packet of the log is too large")),
        }
    }
}

fn unexpected(what: &str) -> IdeviceError {
    IdeviceError::UnexpectedResponse(what.into())
}

/// Everything this process writes, down to debug lines.
fn question(pid: u32) -> Result<Vec<u8>, IdeviceError> {
    let mut request = Dictionary::new();
    request.insert("Request".into(), "StartActivity".into());
    request.insert("Pid".into(), i64::from(pid).into());
    request.insert("MessageFilter".into(), 0xffff.into());
    request.insert("StreamFlags".into(), 0x3c.into());
    let mut body = Vec::new();
    plist::to_writer_binary(&mut body, &request)?;
    let size = u32::try_from(body.len()).map_err(|_| IdeviceError::IntegerOverflow)?;
    Ok([&size.to_be_bytes()[..], &body].concat())
}

/// Where things are in a packet. Numbers are little-endian. After the head come the texts,
/// each with a zero at the end: program, library, message, subsystem, category.
mod at {
    pub const PID: usize = 9;
    pub const SECONDS: usize = 55;
    pub const MICROS: usize = 63;
    pub const LEVEL: usize = 68;
    pub const LIBRARY_SIZE: usize = 107;
    pub const MESSAGE_SIZE: usize = 109;
    pub const SUBSYSTEM_SIZE: usize = 117;
    pub const CATEGORY_SIZE: usize = 121;
    pub const TEXTS: usize = 129;
}

/// With the process that wrote it. `None` if the packet is damaged, has no text, or is noise.
fn read_line(packet: &[u8]) -> Option<(u32, LogLine)> {
    let long = |at| Some(u32::from_le_bytes(bytes(packet, at)?));
    let short = |at| Some(usize::from(u16::from_le_bytes(bytes(packet, at)?)));
    let size = |at| usize::try_from(long(at)?).ok();
    let [level] = bytes(packet, at::LEVEL)?;

    let texts = packet.get(at::TEXTS..)?;
    let file_size = texts.iter().position(|byte| *byte == 0)? + 1;
    let (file, texts) = texts.split_at_checked(file_size)?;
    let (library, texts) = texts.split_at_checked(short(at::LIBRARY_SIZE)?)?;
    let (message, texts) = texts.split_at_checked(short(at::MESSAGE_SIZE)?)?;
    let label = texts
        .split_at_checked(size(at::SUBSYSTEM_SIZE)?)
        .and_then(|(subsystem, rest)| Some((subsystem, rest.get(..size(at::CATEGORY_SIZE)?)?)))
        .map(|(subsystem, category)| (text(subsystem), text(category)))
        .filter(|(subsystem, _)| !subsystem.is_empty());
    if level != FAULT && !is_of_app(&text(file), &text(library), label.is_some()) {
        return None;
    }

    let message = text(message);
    if message.is_empty() {
        return None;
    }
    let line = LogLine {
        time: time(long(at::SECONDS)?, long(at::MICROS)?),
        level: level_name(level),
        text: match label {
            Some((subsystem, category)) => format!("[{subsystem}:{category}] {message}"),
            None => message,
        },
    };
    Some((long(at::PID)?, line))
}

/// In its name, the libraries of iOS write about a thousand lines a second while a finger moves, also
/// hundreds of errors that mean nothing. `NSLog` is in Foundation, whoever calls it, and has no label.
fn is_of_app(file: &str, library: &str, has_label: bool) -> bool {
    let folder = file.rfind('/').map(|end| &file[..=end]);
    folder.is_some_and(|folder| library.starts_with(folder))
        || (!has_label && library.ends_with("/Foundation.framework/Foundation"))
}

fn bytes<const N: usize>(packet: &[u8], at: usize) -> Option<[u8; N]> {
    packet.get(at..)?.first_chunk().copied()
}

fn text(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_end_matches('\0').trim();
    match text.char_indices().nth(MAX_TEXT) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text.to_owned(),
    }
}

/// The phone counts in UTC.
fn time(seconds: u32, micros: u32) -> String {
    let millis = Duration::from_millis(u64::from(micros / 1000));
    let since_1970 = Duration::from_secs(seconds.into()) + millis;
    plist::Date::from(UNIX_EPOCH + since_1970).to_xml_format()
}

/// One letter, as on Android. `N` is what an app writes without saying how important it is.
fn level_name(level: u8) -> String {
    let name = match level {
        0 => "N",
        1 => "I",
        2 => "D",
        0x10 => "E",
        FAULT => "F",
        other => return other.to_string(),
    };
    name.into()
}

#[cfg(test)]
#[path = "trace_tests.rs"]
pub(super) mod tests;
