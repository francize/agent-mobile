//! Messages of the program that runs on an Android phone, see android/src.
//! u32 length, u8 type, u8 event, u32 seq, body. Little endian. The length counts from the
//! type on.

use std::io::{ErrorKind, Result};

use bytes::{BufMut, Bytes, BytesMut};
use tokio::io::{AsyncRead, AsyncReadExt};

/// Type, event and seq.
const HEAD: usize = 6;
const LONGEST: usize = 16 * 1024 * 1024;
/// The phone closes the connection when a body is longer.
pub(crate) const LONGEST_REQUEST: usize = 64 * 1024 - HEAD;

pub(crate) const CONNECT: u8 = 0;
pub(crate) const SCREEN: u8 = 1;
pub(crate) const DEVICE: u8 = 3;
/// Skydive's own picture. Its events are those of `SCREEN`.
pub(crate) const AGENT_SCREEN: u8 = 6;
/// The controls on the screen. Bodies are JSON.
pub(crate) const TREE: u8 = 7;

pub(crate) mod screen {
    pub const ERROR: u8 = 0;
    pub const FORMAT: u8 = 2;
    pub const FRAME: u8 = 3;
    pub const START: u8 = 4;
    pub const STOP: u8 = 6;
    pub const KEY_FRAME: u8 = 12;
}

pub(crate) mod device {
    pub const TOUCH_DOWN: u8 = 1;
    pub const TOUCH_UP: u8 = 2;
    pub const TOUCH_MOVE: u8 = 3;
    pub const KEYCODE: u8 = 6;
    pub const TOUCH_CANCEL: u8 = 19;
    pub const PASTE_TEXT: u8 = 20;
    pub const TARGET: u8 = 21;
    pub const BOUND_KEY: u8 = 22;
    pub const BOUND_PASTE: u8 = 23;
    pub const DRAFT: u8 = 24;
    pub const VIRTUAL_ACTION: u8 = 25;
    pub const VIRTUAL_DOWN: u8 = 26;
    pub const VIRTUAL_REVOKE: u8 = 27;
    pub const VIRTUAL_WAIT: u8 = 28;
}

/// Each is answered with its own event, or with `ERROR`. Only `CANCEL` is no question: it has the
/// seq of one that nobody waits for any more. See TreeMessage.java.
pub(crate) mod tree {
    pub const ERROR: u8 = 0;
    pub const READ: u8 = 1;
    pub const MARK: u8 = 2;
    pub const SETTLED: u8 = 3;
    pub const SET_TEXT: u8 = 4;
    pub const SUBMIT: u8 = 5;
    pub const TURN: u8 = 6;
    pub const REST: u8 = 7;
    pub const SELECT: u8 = 8;
    pub const CANCEL: u8 = 9;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Packet {
    pub kind: u8,
    pub event: u8,
    pub seq: u32,
    pub body: Bytes,
}

impl Packet {
    pub fn new(kind: u8, event: u8, seq: u32, body: impl Into<Bytes>) -> Self {
        Self {
            kind,
            event,
            seq,
            body: body.into(),
        }
    }

    pub fn encode(&self) -> Bytes {
        let mut out = BytesMut::with_capacity(4 + HEAD + self.body.len());
        out.put_u32_le((HEAD + self.body.len()) as u32);
        out.put_u8(self.kind);
        out.put_u8(self.event);
        out.put_u32_le(self.seq);
        out.put_slice(&self.body);
        out.freeze()
    }

    /// Not cancel safe.
    pub async fn read(from: &mut (impl AsyncRead + Unpin)) -> Result<Self> {
        let length = from.read_u32_le().await? as usize;
        if !(HEAD..=LONGEST).contains(&length) {
            return Err(ErrorKind::InvalidData.into());
        }
        let kind = from.read_u8().await?;
        let event = from.read_u8().await?;
        let seq = from.read_u32_le().await?;
        let mut body = vec![0; length - HEAD];
        from.read_exact(&mut body).await?;
        Ok(Self::new(kind, event, seq, body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_packet_survives_the_wire() {
        let packet = Packet::new(DEVICE, device::PASTE_TEXT, 7, "你好");
        let wire = packet.encode();
        assert_eq!(&wire[..10], [12, 0, 0, 0, 3, 20, 7, 0, 0, 0]);
        assert_eq!(Packet::read(&mut &wire[..]).await.unwrap(), packet);
        assert!(Packet::read(&mut &wire[..wire.len() - 1]).await.is_err());
    }

    #[tokio::test]
    async fn an_impossible_length_is_an_error() {
        for length in [0, 5, LONGEST as u32 + 1, u32::MAX] {
            let mut wire = length.to_le_bytes().to_vec();
            wire.extend([0; 64]);
            assert!(Packet::read(&mut &wire[..]).await.is_err(), "{length}");
        }
    }
}
