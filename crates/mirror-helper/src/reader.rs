//! Framing of stdin: one JSON line per command, raw bytes after a `video` line.
//! Runs on its own thread and only ever waits for stdin.

use std::io::{self, BufRead, Read};

use bytes::Bytes;
use serde::Deserialize;
use skydive_session::VideoFrame;
use tokio::sync::mpsc;
use tracing::warn;

use crate::protocol::{Command, MAX_VIDEO};

/// Longest accepted line. Only pasted text comes anywhere near it.
const MAX_LINE: usize = 1024 * 1024;

#[derive(Debug)]
pub enum Inbound {
    Command(Command),
    Video(VideoFrame),
}

/// The channel closes when stdin ends or its framing is lost.
pub fn spawn() -> mpsc::UnboundedReceiver<Inbound> {
    let (tx, rx) = mpsc::unbounded_channel();
    std::thread::Builder::new()
        .name("stdin".into())
        .spawn(move || pump(&mut io::stdin().lock(), &tx))
        .expect("stdin thread");
    rx
}

fn pump(input: &mut impl BufRead, tx: &mpsc::UnboundedSender<Inbound>) {
    let mut line = Vec::new();
    loop {
        match next(input, &mut line) {
            Ok(Some(message)) => {
                if tx.send(message).is_err() {
                    return;
                }
            }
            Ok(None) => return,
            Err(error) => {
                warn!("stdin framing lost, closing: {error}");
                return;
            }
        }
    }
}

/// The next understood message, or `None` at the end of input.
fn next(input: &mut impl BufRead, line: &mut Vec<u8>) -> io::Result<Option<Inbound>> {
    loop {
        match read_line(input, line)? {
            Line::End => return Ok(None),
            Line::TooLong => warn!("skipped a line over {MAX_LINE} bytes"),
            Line::Complete => match parse(line)? {
                Some(Command::Video { ts, key, len }) => {
                    let data = read_payload(input, len)?;
                    return Ok(Some(Inbound::Video(VideoFrame {
                        ts_ns: ts,
                        key,
                        data,
                    })));
                }
                Some(command) => return Ok(Some(Inbound::Command(command))),
                None => {}
            },
        }
    }
}

enum Line {
    Complete,
    TooLong,
    /// End of input. An unfinished last line is dropped.
    End,
}

fn read_line(input: &mut impl BufRead, line: &mut Vec<u8>) -> io::Result<Line> {
    line.clear();
    let limit = MAX_LINE + 1;
    input.by_ref().take(limit as u64).read_until(b'\n', line)?;
    if line.last() == Some(&b'\n') {
        return Ok(Line::Complete);
    }
    if line.len() < limit {
        return Ok(Line::End);
    }
    input.skip_until(b'\n')?;
    Ok(Line::TooLong)
}

#[derive(Deserialize)]
struct Tag {
    t: String,
}

/// `None` for a line to ignore. Never logs the line: it can hold what the user typed.
fn parse(line: &[u8]) -> io::Result<Option<Command>> {
    if line.trim_ascii().is_empty() {
        return Ok(None);
    }
    let error = match serde_json::from_slice(line) {
        Ok(command) => return Ok(Some(command)),
        Err(error) => error,
    };
    match serde_json::from_slice::<Tag>(line) {
        // Its payload length is unknown, so the next line cannot be found.
        Ok(tag) if tag.t == "video" => Err(io::Error::other("bad video header")),
        Ok(tag) => {
            warn!("ignored command {:.32?}: {:?}", tag.t, error.classify());
            Ok(None)
        }
        Err(_) => {
            warn!(
                "ignored a line of {} bytes: {:?}",
                line.len(),
                error.classify()
            );
            Ok(None)
        }
    }
}

fn read_payload(input: &mut impl BufRead, len: u32) -> io::Result<Bytes> {
    if len > MAX_VIDEO {
        return Err(io::Error::other(format!("video payload of {len} bytes")));
    }
    let mut data = vec![0; len as usize];
    input.read_exact(&mut data)?;
    Ok(data.into())
}

#[cfg(test)]
mod tests {
    use std::io::BufReader;

    use super::*;

    /// Gives out at most three bytes per read, like a pipe under load.
    struct Trickle<'a>(&'a [u8]);

    impl Read for Trickle<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = buf.len().min(3);
            self.0.read(&mut buf[..n])
        }
    }

    fn collect(input: &mut impl BufRead) -> Vec<Inbound> {
        let (tx, mut rx) = mpsc::unbounded_channel();
        pump(input, &tx);
        drop(tx);
        std::iter::from_fn(|| rx.blocking_recv()).collect()
    }

    fn read(input: &[u8]) -> Vec<Inbound> {
        collect(&mut &input[..])
    }

    fn video(payload: &[u8]) -> Vec<u8> {
        let header = format!(
            r#"{{"t":"video","ts":7,"key":true,"len":{}}}"#,
            payload.len()
        );
        [header.as_bytes(), b"\n", payload].concat()
    }

    const HALT: &[u8] = b"{\"t\":\"skydive.halt\"}\n";

    fn assert_halt(message: &Inbound) {
        assert!(
            matches!(message, Inbound::Command(Command::Halt)),
            "{message:?}"
        );
    }

    fn assert_video(message: &Inbound, payload: &[u8]) {
        let Inbound::Video(frame) = message else {
            panic!("{message:?}")
        };
        assert_eq!(
            (frame.ts_ns, frame.key, &frame.data[..]),
            (7, true, payload)
        );
    }

    #[test]
    fn payload_split_over_many_reads() {
        let payload: Vec<u8> = (0..=255).collect();
        let input = [HALT, &video(&payload), HALT].concat();
        let got = collect(&mut BufReader::with_capacity(4, Trickle(&input)));
        assert_eq!(got.len(), 3);
        assert_halt(&got[0]);
        assert_video(&got[1], &payload);
        assert_halt(&got[2]);
    }

    #[test]
    fn payload_bytes_are_never_read_as_lines() {
        let payload = b"\n{\"t\":\"skydive.stop\"}\n\n";
        let got = read(&[&video(payload), HALT].concat());
        assert_eq!(got.len(), 2);
        assert_video(&got[0], payload);
        assert_halt(&got[1]);
    }

    #[test]
    fn empty_payload() {
        let got = read(&[&video(b""), HALT].concat());
        assert_video(&got[0], b"");
        assert_halt(&got[1]);
    }

    #[test]
    fn unknown_and_malformed_lines_are_skipped() {
        let input: &[&[u8]] = &[
            b"{\"t\":\"future.command\",\"x\":1}\n",
            b"not json\n",
            b"\xff\xfe\x00\n",
            b"\n",
            b"[]\n",
            b"{\"t\":\"touch\",\"phase\":\"sideways\",\"x\":0,\"y\":0}\n",
            b"{\"t\":\"touch\",\"phase\":\"down\",\"x\":1e999,\"y\":0}\n",
            b"{\"t\":\"geometry\",\"w\":-1,\"h\":1}\n",
            b"{\"t\":\"skydive.halt\",\"added_later\":true}\r\n",
        ];
        let got = read(&input.concat());
        assert_eq!(got.len(), 1);
        assert_halt(&got[0]);
    }

    #[test]
    fn longest_line_is_accepted_and_a_longer_one_skipped() {
        let text = |line_len: usize| {
            let frame = r#"{"t":"text","text":""}"#.len();
            format!(
                "{{\"t\":\"text\",\"text\":\"{}\"}}\n",
                "a".repeat(line_len - frame)
            )
        };
        let fits = text(MAX_LINE);
        let got = read(&[fits.as_bytes(), text(MAX_LINE + 1).as_bytes(), HALT].concat());
        assert_eq!(got.len(), 2);
        assert!(matches!(&got[0], Inbound::Command(Command::Text { .. })));
        assert_halt(&got[1]);
    }

    #[test]
    fn payload_over_the_limit_ends_the_input() {
        let header = format!(
            "{{\"t\":\"video\",\"ts\":1,\"key\":true,\"len\":{}}}\n",
            MAX_VIDEO + 1
        );
        assert_eq!(read(&[HALT, header.as_bytes(), HALT].concat()).len(), 1);
    }

    #[test]
    fn unreadable_video_header_ends_the_input() {
        let header = b"{\"t\":\"video\",\"ts\":1,\"key\":true,\"len\":5000000000}\n";
        assert_eq!(read(&[HALT, header, HALT].concat()).len(), 1);
    }

    #[test]
    fn end_of_input_inside_a_payload_or_line_drops_it() {
        let cut = video(b"12345");
        let got = read(&[HALT, &cut[..cut.len() - 1]].concat());
        assert_eq!(got.len(), 1);
        let got = read(&[HALT, &HALT[..HALT.len() - 1]].concat());
        assert_eq!(got.len(), 1);
        assert!(read(b"").is_empty());
    }
}
