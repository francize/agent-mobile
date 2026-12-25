//! Encoded frames on their way to the Skydive session.

use skydive_session::VideoFrame;
use tokio::sync::mpsc;

const QUEUE: usize = 4;

/// Never waits. A decoder cannot use anything between a lost frame and the next key frame,
/// so after a drop everything up to that key frame goes too.
pub struct VideoLane {
    tx: mpsc::Sender<VideoFrame>,
    gate: Gate,
}

#[derive(Clone, Copy, PartialEq)]
enum Gate {
    Open,
    /// Waiting for a key frame. `asked`: the encoder already knows.
    NeedKey {
        asked: bool,
    },
}

impl VideoLane {
    pub fn new() -> (Self, mpsc::Receiver<VideoFrame>) {
        let (tx, rx) = mpsc::channel(QUEUE);
        (
            Self {
                tx,
                gate: Gate::NeedKey { asked: false },
            },
            rx,
        )
    }

    /// True when the app must be asked for a key frame.
    pub fn push(&mut self, frame: VideoFrame) -> bool {
        let blocked = self.gate != Gate::Open && !frame.key;
        if !blocked && self.tx.try_send(frame).is_ok() {
            self.gate = Gate::Open;
            return false;
        }
        let asked = blocked && self.gate == Gate::NeedKey { asked: true };
        self.gate = Gate::NeedKey { asked: true };
        !asked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ts_ns: u64, key: bool) -> VideoFrame {
        VideoFrame {
            ts_ns,
            key,
            data: bytes::Bytes::new(),
        }
    }

    fn drain(rx: &mut mpsc::Receiver<VideoFrame>) -> Vec<u64> {
        std::iter::from_fn(|| rx.try_recv().ok())
            .map(|f| f.ts_ns)
            .collect()
    }

    #[test]
    fn a_stream_starts_with_a_key_frame() {
        let (mut lane, mut rx) = VideoLane::new();
        assert!(lane.push(frame(1, false)), "asks once");
        assert!(!lane.push(frame(2, false)));
        assert!(!lane.push(frame(3, true)));
        assert!(!lane.push(frame(4, false)));
        assert_eq!(drain(&mut rx), [3, 4]);
    }

    #[test]
    fn overflow_drops_until_the_next_key_frame() {
        let (mut lane, mut rx) = VideoLane::new();
        for ts in 0..4 {
            assert!(!lane.push(frame(ts, ts == 0)));
        }
        assert!(lane.push(frame(4, false)), "overflow asks for a key frame");
        assert_eq!(drain(&mut rx), [0, 1, 2, 3]);
        assert!(
            !lane.push(frame(5, false)),
            "there is room, but no key frame yet"
        );
        assert!(!lane.push(frame(6, true)));
        assert!(!lane.push(frame(7, false)));
        assert_eq!(drain(&mut rx), [6, 7]);
    }

    #[test]
    fn a_lost_key_frame_is_asked_for_again() {
        let (mut lane, mut rx) = VideoLane::new();
        for ts in 0..4 {
            lane.push(frame(ts, ts == 0));
        }
        assert!(lane.push(frame(4, false)));
        assert!(lane.push(frame(5, true)));
        assert!(!lane.push(frame(6, false)));
        drain(&mut rx);
        assert!(!lane.push(frame(7, true)));
        assert_eq!(drain(&mut rx), [7]);
    }
}
