//! Device-side USBMux framing. All sequence counters are session-local.
//! The USB thread owns the transport. Service clients use bounded duplex streams.
use super::{Bulk, Connect};
use anyhow::{Result, bail, ensure};
use bytes::{Buf, BytesMut};
use std::{
    collections::BTreeMap,
    pin::Pin,
    task::{Context, Poll, Waker},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, DuplexStream, ReadBuf},
    sync::{mpsc, oneshot},
};

const SYN: u8 = 2;
const RST: u8 = 4;
const ACK: u8 = 16;
const FIN: u8 = 1;
const WINDOW: usize = 128 * 1024;
const MAX_FRAME: usize = 1024 * 1024;
const VERSION: u32 = 0;
const SETUP: u32 = 2;
const TCP: u32 = 6;

#[derive(Default)]
struct Framing {
    version: u32,
    sent: u16,
    received: u16,
}

fn word(data: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(data[at..at + 4].try_into().unwrap())
}
fn short(data: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([data[at], data[at + 1]])
}

impl Framing {
    fn encode(&mut self, kind: u32, body: &[u8]) -> Vec<u8> {
        let mut frame = Vec::with_capacity(16 + body.len());
        frame.extend(kind.to_be_bytes());
        let len = body.len() + if self.version == 2 { 16 } else { 8 };
        frame.extend((len as u32).to_be_bytes());
        if self.version == 2 {
            frame.extend(0xfeedfaceu32.to_be_bytes());
            frame.extend(self.sent.to_be_bytes());
            frame.extend(self.received.to_be_bytes());
            self.sent = self.sent.wrapping_add(1);
        }
        frame.extend(body);
        frame
    }

    fn decode(&mut self, pending: &mut BytesMut) -> Result<Option<(u32, BytesMut)>> {
        if pending.len() < 8 {
            return Ok(None);
        }
        let header = if self.version == 2 { 16 } else { 8 };
        let len = word(pending, 4) as usize;
        ensure!(
            (header..=MAX_FRAME).contains(&len),
            "Bad USBMux frame length"
        );
        if pending.len() < len {
            return Ok(None);
        }
        let mut frame = pending.split_to(len);
        let kind = word(&frame, 0);
        if header == 16 {
            ensure!(
                matches!(word(&frame, 8), 0xfaceface | 0xfeedface),
                "Invalid USBMux magic"
            );
            self.received = short(&frame, 14);
        }
        frame.advance(header);
        Ok(Some((kind, frame)))
    }
}

struct Channel {
    local: u16,
    remote: u16,
    sent: u32,
    received: u32,
    credit: u32,
    pending: BytesMut,
    opening: Option<oneshot::Sender<DuplexStream>>,
    socket: Option<DuplexStream>,
    finished: bool,
    // Re-advertise capacity after backpressure clears.
    advertised: u16,
}

impl Channel {
    fn new(local: u16, request: Connect) -> Self {
        Self {
            local,
            remote: request.port,
            sent: 0,
            received: 0,
            credit: 0,
            pending: BytesMut::new(),
            opening: Some(request.reply),
            socket: None,
            finished: false,
            advertised: 0,
        }
    }
    fn packet(&mut self, flags: u8, data: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(20 + data.len());
        bytes.extend(self.local.to_be_bytes());
        bytes.extend(self.remote.to_be_bytes());
        bytes.extend(self.sent.to_be_bytes());
        bytes.extend(self.received.to_be_bytes());
        bytes.extend([0x50, flags]);
        self.advertised = ((WINDOW - self.pending.len()) >> 8) as u16;
        bytes.extend(self.advertised.to_be_bytes());
        bytes.extend([0; 4]);
        bytes.extend(data);
        self.sent = self
            .sent
            .wrapping_add(data.len() as u32 + u32::from(flags & SYN != 0));
        bytes
    }

    // False retires only this port. Never route an old reply to a new client.
    fn receive(&mut self, tcp: &[u8], out: &mut Vec<Vec<u8>>) -> Result<bool> {
        let flags = tcp[13];
        if flags & RST != 0 {
            return Ok(false);
        }
        let seq = word(tcp, 4);
        let ack = word(tcp, 8);
        let offset = usize::from(tcp[12] >> 4) * 4;
        ensure!((20..=tcp.len()).contains(&offset), "Bad USBMux TCP offset");
        ensure!(flags & ACK != 0, "Missing USBMux ACK");
        let flight = self.sent.wrapping_sub(ack);
        ensure!(flight < 0x80000000, "Invalid USBMux acknowledgment");
        self.credit = (u32::from(short(tcp, 14)) << 8).saturating_sub(flight);
        if let Some(reply) = self.opening.take() {
            ensure!(
                flags == (SYN | ACK) && ack == 1 && offset == tcp.len(),
                "Invalid USBMux SYN response"
            );
            self.received = seq.wrapping_add(1);
            let (client, usb) = tokio::io::duplex(WINDOW);
            self.socket = Some(usb);
            out.push(self.packet(ACK, &[]));
            if reply.send(client).is_err() {
                out.push(self.packet(RST, &[]));
                return Ok(false);
            }
            return Ok(true);
        }
        let payload = &tcp[offset..];
        if !payload.is_empty() || flags & (SYN | FIN) != 0 {
            let skipped = self.received.wrapping_sub(seq) as usize;
            if skipped <= payload.len() && !self.finished {
                let fresh = &payload[skipped..];
                ensure!(
                    fresh.len() <= WINDOW - self.pending.len(),
                    "USBMux receive window exceeded"
                );
                self.pending.extend_from_slice(fresh);
                self.finished = flags & FIN != 0;
                self.received = self
                    .received
                    .wrapping_add(fresh.len() as u32 + u32::from(self.finished));
            }
            out.push(self.packet(ACK, &[]));
        }
        Ok(true)
    }

    fn pump(&mut self, out: &mut Vec<Vec<u8>>) -> bool {
        if let Some(reply) = &self.opening {
            if reply.is_closed() {
                out.push(self.packet(RST, &[]));
                return false;
            }
            return true;
        }
        // Called on every bounded USB read, including timeouts. Never park the
        // reader on a service that is busy handling a previous packet.
        let mut cx = Context::from_waker(Waker::noop());
        if !self.pending.is_empty() {
            let stream = Pin::new(self.socket.as_mut().unwrap());
            match stream.poll_write(&mut cx, &self.pending) {
                Poll::Pending => {}
                Poll::Ready(Ok(0) | Err(_)) => {
                    out.push(self.packet(RST, &[]));
                    return false;
                }
                Poll::Ready(Ok(n)) => {
                    self.pending.advance(n);
                    if self.advertised < 128 && self.pending.len() < WINDOW / 2 {
                        out.push(self.packet(ACK, &[]));
                    }
                }
            }
        }
        if self.finished {
            return !self.pending.is_empty();
        }
        if self.credit == 0 {
            return true;
        }
        let mut scratch = [0; 16384];
        let n = scratch.len().min(self.credit as usize);
        let mut buffer = ReadBuf::new(&mut scratch[..n]);
        let stream = Pin::new(self.socket.as_mut().unwrap());
        match stream.poll_read(&mut cx, &mut buffer) {
            Poll::Pending => true,
            Poll::Ready(Ok(())) if !buffer.filled().is_empty() => {
                self.credit -= buffer.filled().len() as u32;
                out.push(self.packet(ACK, buffer.filled()));
                true
            }
            _ => {
                out.push(self.packet(RST, &[]));
                false
            }
        }
    }
}

fn transfer(io: &mut impl Bulk, packet: u16, frame: Vec<u8>) -> Result<()> {
    io.write(&frame)?;
    if frame.len().is_multiple_of(packet as usize) {
        io.write(&[])?
    }
    Ok(())
}

pub(super) fn run(
    requests: &mut mpsc::Receiver<Connect>,
    io: &mut impl Bulk,
    packet: u16,
    stop: impl Fn() -> bool,
) -> Result<()> {
    ensure!(
        matches!(packet, 64 | 512 | 1024),
        "Unsupported bulk packet size"
    );
    if stop() || requests.is_closed() {
        return Ok(());
    }
    let mut framing = Framing::default();
    let mut ports = BTreeMap::<u16, Channel>::new();
    let mut next = 1u16;
    let mut pending = BytesMut::new();
    let mut input = vec![0; 64 * 1024];
    let mut out = Vec::new();
    let start = Instant::now();
    let mut version = [0; 12];
    version[3] = 2;
    transfer(io, packet, framing.encode(VERSION, &version))?;
    'session: while !stop() && !requests.is_closed() {
        ensure!(
            framing.version != 0 || start.elapsed() < Duration::from_secs(4),
            "USBMux VERSION timeout"
        );
        let n = io.read(&mut input)?;
        ensure!(n <= input.len(), "Bad USB read length");
        pending.extend_from_slice(&input[..n]);
        while let Some((kind, body)) = framing.decode(&mut pending)? {
            if framing.version == 0 {
                ensure!(
                    kind == VERSION && body.len() >= 12 && matches!(word(&body, 0), 1 | 2),
                    "Bad USBMux VERSION"
                );
                framing.version = word(&body, 0);
                if framing.version == 2 {
                    framing.received = u16::MAX;
                    transfer(io, packet, framing.encode(SETUP, &[7]))?;
                }
                io.negotiated(framing.version);
                continue;
            }
            match kind {
                1 => continue, // Never log device control strings.
                TCP => {
                    ensure!(body.len() >= 20, "Short USBMux TCP packet");
                    let port = short(&body, 2);
                    if let Some(c) = ports.get_mut(&port)
                        && c.remote == short(&body, 0)
                        && !c.receive(&body, &mut out)?
                    {
                        ports.remove(&port);
                    }
                }
                _ => bail!("Unexpected USBMux protocol"),
            }
        }
        if framing.version != 0 {
            while let Ok(request) = requests.try_recv() {
                if request.reply.is_closed() || request.port == 0 || ports.len() >= 16 {
                    continue;
                }
                ensure!(next != 0, "USBMux port space exhausted");
                let mut c = Channel::new(next, request);
                out.push(c.packet(SYN, &[]));
                ports.insert(next, c);
                next = next.wrapping_add(1);
            }
            ports.retain(|_, c| c.pump(&mut out));
        }
        // Once shutdown starts, issue no new service traffic. Retain RSTs
        // from pump() because those ports have already left the map.
        for (sent, segment) in out.iter().enumerate() {
            if stop() || requests.is_closed() {
                out.drain(..sent);
                break 'session;
            }
            transfer(io, packet, framing.encode(TCP, segment))?;
        }
        out.clear();
    }
    if framing.version != 0 {
        // Do not reset a socket whose SYN never left the host.
        for segment in &out {
            if segment[13] == SYN {
                ports.remove(&short(segment, 0));
            }
        }
        out.retain(|segment| segment[13] == RST);
        for channel in ports.values_mut() {
            if !channel.finished {
                out.push(channel.packet(RST, &[]));
            }
        }
        // Best effort on this still-claimed handle. Never repeat VERSION,
        // restart the reader or let one failed write delay all other cleanup.
        let total = out.len();
        let mut sent = 0;
        let deadline = Instant::now() + Duration::from_millis(500);
        for segment in out {
            if Instant::now() >= deadline
                || transfer(io, packet, framing.encode(TCP, &segment)).is_err()
            {
                break;
            }
            sent += 1;
        }
        io.closing(sent, total);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
