//! One Opus packet every 20 ms for the whole session: the microphone when it is on, silence
//! otherwise. Turning it on or off never renegotiates and never fails the session.
use crate::{
    ErrorCode, Event,
    capture::{self, FRAME_SAMPLES, SAMPLE_RATE},
    peer::{Failure, Wire, written},
    session::Uplink,
};
use opus::{Application, Channels, Encoder};
use std::sync::Arc;
use tokio::{
    runtime::Handle,
    sync::{
        mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
        watch,
    },
    task::{JoinHandle, spawn_blocking},
    time::{Duration, Instant, MissedTickBehavior, interval},
};

const FRAME: Duration = Duration::from_millis(20);
const SILENCE: [i16; FRAME_SAMPLES] = [0; FRAME_SAMPLES];
const LONGEST_PACKET: usize = 1500;
/// Opening the device, then the wait for its first or next samples.
const MIC_TIMEOUT: Duration = Duration::from_secs(3);
/// Older samples are dropped, so speech is never more than 100 ms late.
const BACKLOG_FRAMES: usize = 4;
/// One level per 60 ms.
const LEVEL_FRAMES: u32 = 3;

/// Keeps the device open until dropped.
pub(crate) type Device = Box<dyn Send>;
/// Opens the input device, which then sends 20 ms frames of 48 kHz mono. Called off the runtime.
pub(crate) type OpenMic =
    Arc<dyn Fn(UnboundedSender<Vec<i16>>) -> anyhow::Result<Device> + Send + Sync>;

/// The default input device of this Mac.
pub(crate) fn microphone() -> OpenMic {
    Arc::new(|frames| Ok(Box::new(capture::open(frames)?)))
}

enum State {
    Off,
    Opening(JoinHandle<anyhow::Result<Device>>),
    On(Device),
}

struct Mic {
    open: OpenMic,
    state: State,
    frames: UnboundedReceiver<Vec<i16>>,
    /// Start of the current wait for the device.
    since: Instant,
    /// The user's wish when last looked at.
    wanted: bool,
}

impl Mic {
    fn new(open: OpenMic) -> Self {
        Self {
            open,
            state: State::Off,
            frames: unbounded_channel().1,
            since: Instant::now(),
            wanted: false,
        }
    }

    fn start(&mut self) {
        let (sender, frames) = unbounded_channel();
        let open = self.open.clone();
        self.frames = frames;
        self.since = Instant::now();
        self.state = State::Opening(spawn_blocking(move || open(sender)));
    }

    /// Stopping a device can block. One that is still opening is closed as soon as it is open.
    fn stop(&mut self) {
        if let State::On(device) = std::mem::replace(&mut self.state, State::Off)
            && let Ok(runtime) = Handle::try_current()
        {
            runtime.spawn_blocking(move || drop(device));
        }
    }

    /// True once, when the device has just opened.
    async fn opened(&mut self) -> Result<bool, &'static str> {
        let State::Opening(task) = &mut self.state else {
            return Ok(false);
        };
        if !task.is_finished() {
            return Ok(false);
        }
        match task.await {
            Ok(Ok(device)) => {
                self.state = State::On(device);
                self.since = Instant::now();
                Ok(true)
            }
            Ok(Err(e)) => {
                tracing::warn!("microphone: {e:#}");
                Err("the microphone could not be opened")
            }
            Err(_) => Err("the microphone could not be opened"),
        }
    }

    /// The next frame, or None when there is none yet.
    fn frame(&mut self) -> Result<Option<Vec<i16>>, &'static str> {
        let Ok(mut frame) = self.frames.try_recv() else {
            let silent = self.since.elapsed() >= MIC_TIMEOUT;
            return if silent {
                Err("no sound from the microphone")
            } else {
                Ok(None)
            };
        };
        while self.frames.len() > BACKLOG_FRAMES
            && let Ok(newer) = self.frames.try_recv()
        {
            frame = newer;
        }
        self.since = Instant::now();
        Ok(Some(frame))
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Default)]
struct Meter {
    power: f64,
    frames: u32,
}

impl Meter {
    fn push(&mut self, frame: &[i16]) -> Option<f32> {
        let square = |sample: &i16| (f64::from(*sample) / 32768.0).powi(2);
        self.power += frame.iter().map(square).sum::<f64>() / frame.len().max(1) as f64;
        self.frames += 1;
        if self.frames < LEVEL_FRAMES {
            return None;
        }
        let mean = std::mem::take(self).power / f64::from(LEVEL_FRAMES);
        Some(mean.sqrt() as f32)
    }
}

/// Runs until the transport fails. `uplink.mic` is what the user wants. It is cleared here when
/// the microphone fails, so that a later resume does not open it by surprise.
pub(crate) async fn pump(
    wire: &dyn Wire,
    uplink: &watch::Sender<Uplink>,
    open: OpenMic,
    events: UnboundedSender<Event>,
) -> Failure {
    // One for the whole session, so that voice and silence run into each other.
    let mut encoder = match Encoder::new(SAMPLE_RATE, Channels::Mono, Application::Voip) {
        Ok(encoder) => encoder,
        Err(e) => return cannot_encode(&e),
    };
    let mut mic = Mic::new(open);
    let mut meter = Meter::default();
    let mut tick = interval(FRAME);
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        tick.tick().await;
        let frame = match next_frame(&mut mic, uplink, &events).await {
            Ok(frame) => frame,
            Err(error) => {
                mic.stop();
                mic.wanted = false;
                uplink.send_modify(|u| u.mic = false);
                let error = Some(error.into());
                let _ = events.send(Event::Mic { on: false, error });
                None
            }
        };
        if let Some(level) = frame.as_deref().and_then(|frame| meter.push(frame)) {
            let _ = events.send(Event::Level(level));
        }
        let samples = frame.as_deref().unwrap_or(&SILENCE);
        let packet = match encoder.encode_vec(samples, LONGEST_PACKET) {
            Ok(packet) => packet,
            Err(e) => return cannot_encode(&e),
        };
        if let Err(failure) = written(wire.audio(packet.into(), FRAME)).await {
            return failure;
        }
    }
}

fn cannot_encode(error: &opus::Error) -> Failure {
    tracing::warn!("opus: {error}");
    Failure::new(ErrorCode::Service, "the sound could not be encoded")
}

/// Follows the user's wish. Turning the microphone off is always confirmed. A pause closes the
/// device without a word, as `Paused` already says that nothing is recorded.
async fn next_frame(
    mic: &mut Mic,
    uplink: &watch::Sender<Uplink>,
    events: &UnboundedSender<Event>,
) -> Result<Option<Vec<i16>>, &'static str> {
    let Uplink {
        streaming,
        mic: wanted,
    } = *uplink.borrow();
    if std::mem::replace(&mut mic.wanted, wanted) && !wanted {
        let error = None;
        let _ = events.send(Event::Mic { on: false, error });
    }
    if !(wanted && streaming) {
        mic.stop();
        return Ok(None);
    }
    if matches!(mic.state, State::Off) {
        mic.start();
    }
    if mic.opened().await? {
        let error = None;
        let _ = events.send(Event::Mic { on: true, error });
    }
    mic.frame()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{FakeWire, Medium};
    use std::sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    };
    use tokio::time::{advance, sleep};

    /// A microphone whose samples come from the test.
    #[derive(Default)]
    struct FakeMic {
        frames: Mutex<Option<UnboundedSender<Vec<i16>>>>,
        opened: AtomicUsize,
        closed: AtomicUsize,
    }

    struct FakeDevice(Arc<FakeMic>);

    impl Drop for FakeDevice {
        fn drop(&mut self) {
            self.0.closed.fetch_add(1, Ordering::SeqCst);
        }
    }

    impl FakeMic {
        fn opener(self: &Arc<Self>) -> OpenMic {
            let mic = self.clone();
            Arc::new(move |frames| {
                *mic.frames.lock().unwrap() = Some(frames);
                mic.opened.fetch_add(1, Ordering::SeqCst);
                Ok(Box::new(FakeDevice(mic.clone())))
            })
        }

        fn say(&self, frame: Vec<i16>) {
            let _ = self.frames.lock().unwrap().as_ref().unwrap().send(frame);
        }

        /// Speaks in real time.
        async fn talk(&self, frames: usize) {
            for _ in 0..frames {
                self.say(square(8192));
                sleep(FRAME).await;
            }
        }

        fn counts(&self) -> (usize, usize) {
            let count = |n: &AtomicUsize| n.load(Ordering::SeqCst);
            (count(&self.opened), count(&self.closed))
        }
    }

    /// Packets until the encoder has settled on silence.
    const ENCODER_TAIL: usize = 6;

    /// RMS equals the amplitude.
    fn square(amplitude: i16) -> Vec<i16> {
        let sample = |i: usize| {
            if (i / 48).is_multiple_of(2) {
                amplitude
            } else {
                -amplitude
            }
        };
        (0..960).map(sample).collect()
    }

    struct Rig {
        wire: Arc<FakeWire>,
        uplink: watch::Sender<Uplink>,
        events: UnboundedReceiver<Event>,
        pump: JoinHandle<Failure>,
    }

    impl Rig {
        fn start(open: OpenMic) -> Self {
            let (sender, events) = unbounded_channel();
            let wire = Arc::new(FakeWire::default());
            let uplink = watch::Sender::new(Uplink::default());
            let (far, wishes) = (wire.clone(), uplink.clone());
            Self {
                wire,
                uplink,
                events,
                pump: tokio::spawn(async move { pump(&*far, &wishes, open, sender).await }),
            }
        }

        fn wish(&self, streaming: bool, mic: bool) {
            self.uplink.send_replace(Uplink { streaming, mic });
        }

        /// Packets so far, true where there is sound. Encoded silence stays below 60 bytes.
        fn sounds(&self) -> Vec<bool> {
            let audio = self.wire.audio.lock().unwrap();
            audio.iter().map(|(_, packet)| packet.len() > 80).collect()
        }

        /// The next microphone event.
        async fn mic(&mut self) -> (bool, Option<String>) {
            loop {
                if let Event::Mic { on, error } = self.events.recv().await.unwrap() {
                    return (on, error);
                }
            }
        }

        fn pending(&mut self) -> Vec<Event> {
            std::iter::from_fn(|| self.events.try_recv().ok()).collect()
        }
    }

    #[tokio::test(start_paused = true)]
    async fn silence_flows_all_the_time_and_opens_no_device() {
        let mic = Arc::new(FakeMic::default());
        let mut rig = Rig::start(mic.opener());
        sleep(Duration::from_millis(1010)).await;
        let audio = rig.wire.audio.lock().unwrap().clone();
        assert_eq!(audio.len(), 51);
        assert!(audio.windows(2).all(|pair| pair[1].0 - pair[0].0 == FRAME));
        // Wanted, but the session is not streaming.
        rig.wish(false, true);
        sleep(Duration::from_millis(100)).await;
        assert!(rig.sounds().iter().all(|sound| !sound));
        assert!(rig.pending().is_empty());
        assert_eq!(mic.counts(), (0, 0));
    }

    #[tokio::test(start_paused = true)]
    async fn voice_goes_out_while_on_and_silence_after() {
        let mic = Arc::new(FakeMic::default());
        let mut rig = Rig::start(mic.opener());
        rig.wish(true, true);
        assert_eq!(rig.mic().await, (true, None));
        let before = rig.sounds().len();
        mic.talk(100).await;
        let sounds = rig.sounds();
        assert!(sounds[before + 2..].iter().all(|sound| *sound));
        let levels: Vec<f32> = rig
            .pending()
            .into_iter()
            .map(|event| match event {
                Event::Level(level) => level,
                other => panic!("unexpected {other:?}"),
            })
            .collect();
        // Two seconds.
        assert!((30..=40).contains(&levels.len()), "{}", levels.len());
        assert!(levels.iter().all(|level| (level - 0.25).abs() < 1e-3));

        rig.wish(true, false);
        assert_eq!(rig.mic().await, (false, None));
        let off = rig.sounds().len();
        sleep(Duration::from_millis(500)).await;
        let after = &rig.sounds()[off + ENCODER_TAIL..];
        assert!(after.len() >= 15 && after.iter().all(|sound| !sound));
        assert_eq!(mic.counts(), (1, 1));
    }

    #[tokio::test(start_paused = true)]
    async fn a_microphone_that_cannot_open_is_reported_and_may_be_tried_again() {
        let tries = Arc::new(AtomicUsize::new(0));
        let counter = tries.clone();
        let mut rig = Rig::start(Arc::new(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
            anyhow::bail!("no device")
        }));
        for attempt in 1..=2 {
            rig.wish(true, true);
            let (on, error) = rig.mic().await;
            assert!(!on && error.is_some());
            assert!(!rig.uplink.borrow().mic, "a resume must not open it again");
            sleep(Duration::from_secs(5)).await;
            assert_eq!(tries.load(Ordering::SeqCst), attempt);
        }
        assert!(!rig.pump.is_finished());
        assert!(rig.sounds().len() > 500);
    }

    #[tokio::test(start_paused = true)]
    async fn a_microphone_without_samples_is_turned_off_after_three_seconds() {
        let mic = Arc::new(FakeMic::default());
        let mut rig = Rig::start(mic.opener());
        rig.wish(true, true);
        assert_eq!(rig.mic().await, (true, None));
        // It also counts when the samples stop later.
        mic.talk(10).await;
        let began = Instant::now();
        let (on, error) = rig.mic().await;
        assert!(!on && error.is_some());
        let waited = began.elapsed().as_millis();
        assert!((2900..=3100).contains(&waited), "{waited}");
        sleep(Duration::from_millis(100)).await;
        assert_eq!(mic.counts(), (1, 1));
        assert!(!rig.pump.is_finished());
    }

    #[tokio::test(start_paused = true)]
    async fn a_microphone_stuck_while_opening_does_not_stop_the_packets() {
        let (release, stuck) = std::sync::mpsc::channel::<()>();
        let stuck = Mutex::new(stuck);
        let mic = Arc::new(FakeMic::default());
        let open = mic.opener();
        let mut rig = Rig::start(Arc::new(move |frames| {
            let _ = stuck.lock().unwrap().recv();
            open(frames)
        }));
        rig.wish(true, true);
        // The clock does not advance by itself while a blocking task runs.
        for _ in 0..160 {
            advance(FRAME).await;
            tokio::task::yield_now().await;
        }
        let (on, error) = rig.mic().await;
        assert!(!on && error.is_some());
        assert!(rig.sounds().len() >= 150);
        // Once it does open, it is closed again.
        drop(release);
        while mic.counts() != (1, 1) {
            sleep(FRAME).await;
        }
        assert!(rig.pending().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn a_pause_closes_the_device_and_a_resume_opens_it() {
        let mic = Arc::new(FakeMic::default());
        let mut rig = Rig::start(mic.opener());
        rig.wish(true, true);
        assert_eq!(rig.mic().await, (true, None));
        mic.talk(10).await;
        rig.pending();
        rig.wish(false, true);
        let paused = rig.sounds().len();
        for _ in 0..200 {
            mic.say(square(8192));
            sleep(FRAME).await;
        }
        let silent = &rig.sounds()[paused + ENCODER_TAIL..];
        assert!(silent.len() >= 190 && silent.iter().all(|sound| !sound));
        assert_eq!(mic.counts(), (1, 1));
        assert!(rig.pending().is_empty());
        rig.wish(true, true);
        assert_eq!(rig.mic().await, (true, None));
        assert_eq!(mic.counts(), (2, 1));
    }

    #[tokio::test(start_paused = true)]
    async fn turning_off_is_confirmed_even_while_paused() {
        let mic = Arc::new(FakeMic::default());
        let mut rig = Rig::start(mic.opener());
        rig.wish(true, true);
        assert_eq!(rig.mic().await, (true, None));
        rig.wish(false, true);
        sleep(FRAME * 2).await;
        rig.wish(false, false);
        assert_eq!(rig.mic().await, (false, None));
        rig.wish(true, false);
        sleep(FRAME * 2).await;
        assert!(rig.pending().is_empty());
        assert_eq!(mic.counts(), (1, 1));
    }

    #[tokio::test(start_paused = true)]
    async fn old_speech_is_dropped() {
        let mic = Arc::new(FakeMic::default());
        let mut rig = Rig::start(mic.opener());
        rig.wish(true, true);
        assert_eq!(rig.mic().await, (true, None));
        let before = rig.sounds().len();
        for _ in 0..50 {
            mic.say(square(8192));
        }
        sleep(Duration::from_millis(500)).await;
        let sounds = rig.sounds()[before..]
            .iter()
            .filter(|sound| **sound)
            .count();
        assert!(
            (1..=BACKLOG_FRAMES + 1 + ENCODER_TAIL).contains(&sounds),
            "{sounds}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn the_device_closes_with_the_session() {
        let mic = Arc::new(FakeMic::default());
        let mut rig = Rig::start(mic.opener());
        rig.wish(true, true);
        assert_eq!(rig.mic().await, (true, None));
        rig.pump.abort();
        while mic.counts() != (1, 1) {
            sleep(FRAME).await;
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_stalled_transport_ends_the_pump() {
        let rig = Rig::start(Arc::new(FakeMic::default()).opener());
        sleep(Duration::from_millis(100)).await;
        *rig.wire.stalled.lock().unwrap() = Some(Medium::Audio);
        let failure = rig.pump.await.unwrap();
        assert_eq!(failure.code, ErrorCode::Network);
    }
}
