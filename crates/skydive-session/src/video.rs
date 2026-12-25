//! Encoded frames from the app to the video track, while streaming.
use crate::{
    Event, VideoFrame,
    peer::{Failure, Wire, written},
    session::Uplink,
};
use tokio::{
    sync::{mpsc, watch},
    time::{Duration, Instant},
};

const NOMINAL_FRAME: Duration = Duration::from_nanos(33_333_333);
const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;
/// While waiting for a key frame, ask again at this pace: the app may have dropped it.
const ASK_AGAIN: Duration = Duration::from_secs(1);

/// Decides which frames a decoder at the far end can use.
struct Gate {
    events: mpsc::UnboundedSender<Event>,
    streaming: bool,
    /// The far end has a key frame and every frame since.
    synced: bool,
    last_ns: Option<u64>,
    asked: Instant,
}

impl Gate {
    fn ask(&mut self) {
        self.asked = Instant::now();
        let _ = self.events.send(Event::KeyframeNeeded);
    }

    fn set_streaming(&mut self, on: bool) {
        if on && !self.streaming {
            self.synced = false;
            self.ask();
        }
        self.streaming = on;
    }

    /// How long the frame counts for, or None when it must not be sent.
    fn admit(&mut self, frame: &VideoFrame) -> Option<Duration> {
        if !self.streaming {
            return None;
        }
        let newer = self.last_ns.is_none_or(|last| frame.ts_ns > last);
        // A key frame may restart the clock. A late delta frame would break the picture.
        let usable = well_formed(&frame.data) && (frame.key || (newer && self.synced));
        if !usable {
            self.lose_sync();
            return None;
        }
        let duration = match self.last_ns {
            Some(last) if newer => Duration::from_nanos(frame.ts_ns - last),
            _ => NOMINAL_FRAME,
        };
        self.synced = true;
        self.last_ns = Some(frame.ts_ns);
        Some(duration)
    }

    fn lose_sync(&mut self) {
        if self.synced || self.asked.elapsed() >= ASK_AGAIN {
            self.ask();
        }
        self.synced = false;
    }
}

fn well_formed(data: &[u8]) -> bool {
    (5..=MAX_FRAME_BYTES).contains(&data.len()) && data.starts_with(&[0, 0, 0, 1])
}

/// Runs until the transport fails. Frames that arrive while not streaming are dropped here, so
/// the app's queue never fills with old pictures.
pub(crate) async fn pump(
    wire: &dyn Wire,
    mut uplink: watch::Receiver<Uplink>,
    mut frames: mpsc::Receiver<VideoFrame>,
    mut refresh: mpsc::Receiver<()>,
    events: mpsc::UnboundedSender<Event>,
) -> Failure {
    let mut gate = Gate {
        events,
        streaming: false,
        synced: false,
        last_ns: None,
        asked: Instant::now(),
    };
    gate.set_streaming(uplink.borrow_and_update().streaming);
    loop {
        tokio::select! {
            biased;
            Ok(()) = uplink.changed() => {
                let streaming = uplink.borrow_and_update().streaming;
                gate.set_streaming(streaming);
            }
            Some(()) = refresh.recv() => {
                if gate.streaming {
                    gate.ask();
                }
            }
            Some(frame) = frames.recv() => {
                let Some(duration) = gate.admit(&frame) else {
                    continue;
                };
                if let Err(failure) = written(wire.video(frame.data, duration)).await {
                    return failure;
                }
            }
            // The app stopped sending. The session decides when to end.
            else => std::future::pending().await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ErrorCode,
        testing::{FakeWire, Medium, frame},
    };
    use std::sync::Arc;
    use tokio::{task::JoinHandle, time::sleep};

    struct Rig {
        wire: Arc<FakeWire>,
        uplink: watch::Sender<Uplink>,
        frames: mpsc::Sender<VideoFrame>,
        refresh: mpsc::Sender<()>,
        events: mpsc::UnboundedReceiver<Event>,
        pump: JoinHandle<Failure>,
    }

    impl Rig {
        fn start(streaming: bool) -> Self {
            let wire = Arc::new(FakeWire::default());
            let uplink = watch::Sender::new(Uplink {
                streaming,
                mic: false,
            });
            let (frames, incoming) = mpsc::channel(4);
            let (refresh, requests) = mpsc::channel(1);
            let (sender, events) = mpsc::unbounded_channel();
            let (far, state) = (wire.clone(), uplink.subscribe());
            Self {
                wire,
                uplink,
                frames,
                refresh,
                events,
                pump: tokio::spawn(
                    async move { pump(&*far, state, incoming, requests, sender).await },
                ),
            }
        }

        async fn stream(&self, streaming: bool) {
            self.uplink.send_modify(|u| u.streaming = streaming);
            settle().await;
        }

        /// Sends frames and returns the tags of those that went out, with their durations.
        async fn feed(&self, frames: &[VideoFrame]) -> Vec<(u8, u64)> {
            for frame in frames {
                self.frames.send(frame.clone()).await.unwrap();
            }
            settle().await;
            let sent = std::mem::take(&mut *self.wire.video.lock().unwrap());
            let tag = |data: &[u8]| data[data.len() - 3];
            sent.iter()
                .map(|(data, duration)| (tag(data), duration.as_millis() as u64))
                .collect()
        }

        fn requests(&mut self) -> usize {
            std::iter::from_fn(|| self.events.try_recv().ok())
                .inspect(|event| assert_eq!(*event, Event::KeyframeNeeded))
                .count()
        }
    }

    async fn settle() {
        sleep(Duration::from_millis(1)).await;
    }

    #[tokio::test(start_paused = true)]
    async fn nothing_leaves_before_streaming() {
        let mut rig = Rig::start(false);
        // More than the queue holds: the app must not block on a session that is not ready.
        let frames: Vec<_> = (1..=9).map(|n| frame(n * 33, true, n as u8)).collect();
        assert_eq!(rig.feed(&frames).await, []);
        rig.refresh.send(()).await.unwrap();
        settle().await;
        assert_eq!(rig.requests(), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn streaming_starts_with_a_key_frame() {
        let mut rig = Rig::start(false);
        rig.stream(true).await;
        assert_eq!(rig.requests(), 1);
        let sent = rig
            .feed(&[
                frame(100, false, 1),
                frame(133, true, 2),
                frame(166, false, 3),
                frame(266, false, 4),
            ])
            .await;
        assert_eq!(sent, [(2, 33), (3, 33), (4, 100)]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_pause_stops_frames_and_a_resume_waits_for_a_key_frame() {
        let mut rig = Rig::start(true);
        settle().await;
        assert_eq!(rig.requests(), 1);
        assert_eq!(
            rig.feed(&[frame(33, true, 1), frame(66, false, 2)])
                .await
                .len(),
            2
        );
        rig.stream(false).await;
        assert_eq!(
            rig.feed(&[frame(99, false, 3), frame(133, true, 4)]).await,
            []
        );
        assert_eq!(rig.requests(), 0);
        rig.stream(true).await;
        assert_eq!(rig.requests(), 1);
        let sent = rig
            .feed(&[
                frame(166, false, 5),
                frame(1066, true, 6),
                frame(1100, false, 7),
            ])
            .await;
        // The clock counts the pause, so media time still matches real time.
        assert_eq!(sent, [(6, 1000), (7, 34)]);
    }

    #[tokio::test(start_paused = true)]
    async fn late_and_malformed_frames_are_dropped_until_the_next_key_frame() {
        for bad in [
            frame(66, false, 9),
            frame(20, false, 9),
            VideoFrame {
                data: vec![0, 0, 0, 2, 0x41, 9, 9, 9].into(),
                ..frame(99, false, 9)
            },
            VideoFrame {
                data: vec![0, 0, 0, 1].into(),
                ..frame(99, true, 9)
            },
        ] {
            let mut rig = Rig::start(true);
            let sent = rig.feed(&[frame(33, true, 1), frame(66, false, 2)]).await;
            assert_eq!(sent.len(), 2);
            assert_eq!(rig.requests(), 1);
            let sent = rig
                .feed(&[
                    bad,
                    frame(133, false, 3),
                    frame(166, true, 4),
                    frame(200, false, 5),
                ])
                .await;
            assert_eq!(sent.iter().map(|(tag, _)| *tag).collect::<Vec<_>>(), [4, 5]);
            assert_eq!(rig.requests(), 1);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_key_frame_may_restart_the_clock() {
        let rig = Rig::start(true);
        let sent = rig
            .feed(&[
                frame(5000, true, 1),
                frame(10, true, 2),
                frame(43, false, 3),
            ])
            .await;
        assert_eq!(sent, [(1, 33), (2, 33), (3, 33)]);
    }

    #[tokio::test(start_paused = true)]
    async fn requests_are_forwarded_and_repeated_once_a_second() {
        let mut rig = Rig::start(true);
        settle().await;
        assert_eq!(rig.requests(), 1);
        for n in 1..=90 {
            rig.feed(&[frame(n * 33, false, 0)]).await;
            sleep(Duration::from_millis(32)).await;
        }
        assert_eq!(rig.requests(), 2);
        rig.feed(&[frame(5000, true, 1)]).await;
        rig.refresh.send(()).await.unwrap();
        settle().await;
        assert_eq!(rig.requests(), 1);
        // A decoder that asks still gets the frames in between.
        assert_eq!(rig.feed(&[frame(5033, false, 2)]).await.len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn only_a_broken_transport_ends_the_pump() {
        let rig = Rig::start(true);
        *rig.wire.stalled.lock().unwrap() = Some(Medium::Video);
        rig.frames.send(frame(33, true, 1)).await.unwrap();
        assert_eq!(rig.pump.await.unwrap().code, ErrorCode::Network);

        let Rig {
            frames,
            refresh,
            pump,
            uplink,
            ..
        } = Rig::start(true);
        drop((frames, refresh, uplink));
        sleep(Duration::from_secs(60)).await;
        assert!(!pump.is_finished());
    }

    /// Over a real connection: the far end learns when each frame was captured, also after a
    /// still screen and after a pause.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn every_frame_carries_its_own_time() {
        let received = Arc::new(crate::loopback::Received::default());
        let link = crate::loopback::connect(received.clone()).await.unwrap();
        let uplink = watch::Sender::new(Uplink {
            streaming: true,
            mic: false,
        });
        let (sender, frames) = mpsc::channel(8);
        let (events, _events) = mpsc::unbounded_channel();
        let (wire, refresh) = (link.wire.clone(), link.refresh);
        let state = uplink.subscribe();
        let pump = tokio::spawn(async move { pump(&*wire, state, frames, refresh, events).await });
        let captured = [0, 33, 533, 566, 60_566, 60_599];
        for (tag, ms) in captured.into_iter().enumerate() {
            sender.send(frame(ms, true, tag as u8)).await.unwrap();
            sleep(Duration::from_millis(30)).await;
        }
        let times = || received.video_times.lock().unwrap().clone();
        let deadline = Instant::now() + Duration::from_secs(5);
        while times().len() < captured.len() && Instant::now() < deadline {
            sleep(Duration::from_millis(20)).await;
        }
        let steps = |all: &[i64]| all.windows(2).map(|w| w[1] - w[0]).collect::<Vec<_>>();
        let seen: Vec<i64> = times().iter().map(|&t| i64::from(t)).collect();
        assert_eq!(seen.len(), captured.len());
        // 90 ticks per millisecond, modulo 2^32.
        for (seen, meant) in steps(&seen)
            .into_iter()
            .zip(steps(&captured.map(|ms| ms as i64 * 90)))
        {
            let seen = seen.rem_euclid(1 << 32);
            assert!((seen - meant).abs() <= 90, "{seen} instead of {meant}");
        }
        pump.abort();
        link.wire.close().await;
    }
}
