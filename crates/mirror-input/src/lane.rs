//! One of the two pictures an Android phone sends, on its way to whoever shows it.

use bytes::{BufMut, Bytes, BytesMut};
use tokio::sync::mpsc::{self, error::TrySendError};

use crate::packet::{Packet, SCREEN, screen};

const QUEUE: usize = 8;
const KEY: u8 = 1;
const CONFIG: u8 = 2;

/// Size of the encoded picture, and which turn of the phone it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PictureFormat {
    pub width: u32,
    pub height: u32,
    pub turn: u32,
}

impl PictureFormat {
    fn parse(body: &[u8]) -> Option<Self> {
        let short =
            |at: usize| Some(u32::from(*body.get(at)?) | u32::from(*body.get(at + 1)?) << 8);
        Some(Self {
            width: short(9).filter(|w| *w > 0)?,
            height: short(11).filter(|h| *h > 0)?,
            turn: short(5)? | u32::from(*body.get(7)?) << 16,
        })
    }

    fn body(&self) -> Bytes {
        let mut body = [0; 32];
        body[5..8].copy_from_slice(&self.turn.to_le_bytes()[..3]);
        body[9..11].copy_from_slice(&(self.width as u16).to_le_bytes());
        body[11..13].copy_from_slice(&(self.height as u16).to_le_bytes());
        Bytes::copy_from_slice(&body)
    }
}

/// One encoded frame. It needs nothing but the frames since the last key frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub format: PictureFormat,
    pub key: bool,
    /// Clock of the phone.
    pub pts_us: u64,
    /// H.264 with start codes. A key frame begins with its parameter sets.
    pub data: Bytes,
}

/// Turns pictures into the bytes for the app, in the phone's own message format.
#[derive(Debug, Default)]
pub struct Shown(Option<PictureFormat>);

impl Shown {
    pub fn encode(&mut self, picture: &Picture) -> Vec<Bytes> {
        let mut out = Vec::with_capacity(2);
        if self.0.replace(picture.format) != Some(picture.format) {
            out.push(Packet::new(SCREEN, screen::FORMAT, 0, picture.format.body()).encode());
        }
        let mut body = BytesMut::with_capacity(9 + picture.data.len());
        body.put_u8(if picture.key { KEY } else { 0 });
        body.put_u64_le(picture.pts_us);
        body.put_slice(&picture.data);
        out.push(Packet::new(SCREEN, screen::FRAME, 0, body.freeze()).encode());
        out
    }
}

/// Never waits: the connection also carries the answers to touches. A decoder cannot use
/// anything between a lost frame and the next key frame, so all of that is dropped.
#[derive(Default)]
pub(crate) struct Lane {
    format: Option<PictureFormat>,
    /// Of the encoder that runs now. The phone sends them once, before the first frame.
    sets: Bytes,
    out: Option<mpsc::Sender<Picture>>,
    /// For a key frame. The phone has been asked for it.
    waiting: bool,
}

impl Lane {
    /// The caller asks the phone for the key frame that everything starts with.
    pub fn open(&mut self) -> mpsc::Receiver<Picture> {
        let (tx, rx) = mpsc::channel(QUEUE);
        self.out = Some(tx);
        self.waiting = true;
        rx
    }

    pub fn close(&mut self) {
        self.out = None;
    }

    /// A new encoder starts.
    pub fn format(&mut self, body: &[u8]) {
        self.format = PictureFormat::parse(body);
        self.sets = Bytes::new();
    }

    /// True when the phone must be asked for a key frame.
    pub fn frame(&mut self, mut body: Bytes) -> bool {
        if body.len() < 9 {
            return false;
        }
        let head = body.split_to(9);
        if head[0] & CONFIG != 0 {
            self.sets = body;
            return false;
        }
        let (Some(format), Some(out)) = (self.format, &self.out) else {
            return false;
        };
        let key = head[0] & KEY != 0;
        if self.waiting && !key {
            return false;
        }
        let picture = Picture {
            format,
            key,
            pts_us: u64::from_le_bytes(head[1..9].try_into().expect("eight bytes")),
            data: match key {
                true => [&self.sets[..], &body[..]].concat().into(),
                false => body,
            },
        };
        let sent = out.try_send(picture);
        self.waiting = matches!(sent, Err(TrySendError::Full(_)));
        if matches!(sent, Err(TrySendError::Closed(_))) {
            self.out = None;
        }
        self.waiting
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UPRIGHT: PictureFormat = PictureFormat {
        width: 720,
        height: 1600,
        turn: 0x01_02_03,
    };

    fn frame(flags: u8, pts: u64, data: &'static [u8]) -> Bytes {
        let mut body = BytesMut::new();
        body.put_u8(flags);
        body.put_u64_le(pts);
        body.put_slice(data);
        body.freeze()
    }

    fn drain(rx: &mut mpsc::Receiver<Picture>) -> Vec<Picture> {
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    }

    fn started() -> (Lane, mpsc::Receiver<Picture>) {
        let mut lane = Lane::default();
        lane.format(&UPRIGHT.body());
        lane.frame(frame(CONFIG, 0, b"sets"));
        let rx = lane.open();
        (lane, rx)
    }

    #[test]
    fn the_format_survives_the_wire() {
        assert_eq!(PictureFormat::parse(&UPRIGHT.body()), Some(UPRIGHT));
        assert_eq!(PictureFormat::parse(&[0; 32]), None, "no size");
        assert_eq!(PictureFormat::parse(&[1; 12]), None, "too short");
    }

    #[test]
    fn it_starts_with_a_key_frame_that_brings_its_sets() {
        let (mut lane, mut rx) = started();
        assert!(
            !lane.frame(frame(0, 1, b"p")),
            "the phone was asked already"
        );
        assert!(!lane.frame(frame(KEY, 2, b"idr")));
        assert!(!lane.frame(frame(0, 3, b"p")));
        let seen = drain(&mut rx);
        assert_eq!(seen.len(), 2);
        assert_eq!((seen[0].key, seen[0].pts_us), (true, 2));
        assert_eq!(&seen[0].data[..], b"setsidr");
        assert_eq!(&seen[1].data[..], b"p");
        assert_eq!(seen[0].format, UPRIGHT);
    }

    #[test]
    fn a_new_encoder_brings_new_sets() {
        let (mut lane, mut rx) = started();
        let turned = PictureFormat {
            width: 1600,
            height: 720,
            turn: 4,
        };
        lane.format(&turned.body());
        lane.frame(frame(CONFIG, 0, b"new"));
        lane.frame(frame(KEY, 1, b"idr"));
        let seen = drain(&mut rx);
        assert_eq!(
            (seen[0].format, &seen[0].data[..]),
            (turned, &b"newidr"[..])
        );
    }

    #[test]
    fn a_full_queue_drops_until_the_next_key_frame() {
        let (mut lane, mut rx) = started();
        for pts in 0..QUEUE as u64 {
            assert!(!lane.frame(frame((pts == 0) as u8, pts, b"")));
        }
        assert!(lane.frame(frame(0, 100, b"")), "asks once");
        assert!(!lane.frame(frame(0, 101, b"")));
        assert!(lane.frame(frame(KEY, 102, b"")), "this one was lost too");
        assert_eq!(drain(&mut rx).len(), QUEUE);
        assert!(
            !lane.frame(frame(0, 103, b"")),
            "there is room, but no key frame"
        );
        assert!(!lane.frame(frame(KEY, 104, b"")));
        assert!(!lane.frame(frame(0, 105, b"")));
        let seen: Vec<u64> = drain(&mut rx).iter().map(|p| p.pts_us).collect();
        assert_eq!(seen, [104, 105]);
    }

    #[test]
    fn nobody_watching_is_fine_and_never_asks_the_phone() {
        let (mut lane, rx) = started();
        assert!(!lane.frame(Bytes::from_static(b"short")));
        assert!(!lane.frame(frame(KEY, 1, b"")));
        drop(rx);
        for pts in 2..5 {
            assert!(!lane.frame(frame(0, pts, b"")));
            assert!(!lane.frame(frame(KEY, pts, b"")));
        }
        let mut rx = lane.open();
        lane.close();
        assert!(!lane.frame(frame(KEY, 5, b"")));
        assert!(drain(&mut rx).is_empty());
    }

    #[test]
    fn the_app_hears_of_the_format_only_when_it_changes() {
        let mut shown = Shown::default();
        let mut picture = Picture {
            format: UPRIGHT,
            key: true,
            pts_us: 258,
            data: Bytes::from_static(b"x"),
        };
        let first = shown.encode(&picture);
        assert_eq!(first.len(), 2);
        assert_eq!(first[0][..6], [38, 0, 0, 0, SCREEN, screen::FORMAT]);
        assert_eq!(
            first[1][..],
            [
                16, 0, 0, 0, 1, 3, 0, 0, 0, 0, KEY, 2, 1, 0, 0, 0, 0, 0, 0, b'x'
            ]
        );
        assert_eq!(shown.encode(&picture).len(), 1);
        picture.format.turn += 1;
        assert_eq!(shown.encode(&picture).len(), 2, "turned over, same size");
    }
}
