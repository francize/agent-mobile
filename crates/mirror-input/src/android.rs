//! An Android phone. One small program runs on it for as long as the connection lasts: its
//! picture comes up, touches go down. The program is built from android/src.

use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_mobile_core::adb::{DEFAULT_ADB_HOST, DEFAULT_ADB_PORT};
use bytes::Bytes;
use futures_util::future::BoxFuture;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, ReadHalf, WriteHalf};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Instant, MissedTickBehavior, interval, sleep, timeout};
use tracing::{debug, warn};

use crate::adb::Adb;
use crate::lane::{Lane, Picture};
use crate::orientation::{Orientation, PanelPoint};
use crate::owner::{Aim, Phone};
use crate::packet::{AGENT_SCREEN, CONNECT, DEVICE, Packet, SCREEN, device, screen};
use crate::types::{Button, Unavailable};

/// Built by android/build.sh. `make lint` builds it again where an Android SDK is installed,
/// and fails when the bytes differ.
const PROGRAM: &[u8] = include_bytes!("../../../android/agent-mobile.jar");
const FOLDER: &str = "/data/local/tmp";

const BRING_UP: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_millis(30);
/// For a phone that does not hang up after we did.
const LINGER: Duration = Duration::from_secs(1);
/// The phone has given up by then.
const STUCK: Duration = Duration::from_secs(10);
/// The phone cancels a gesture after one silent second, and ends the program after ten.
const PING: Duration = Duration::from_millis(250);
/// A lift that was written this long before the end has surely arrived.
const ARRIVAL: Duration = Duration::from_millis(500);

/// Why there is no picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AndroidFailure {
    pub reason: Unavailable,
    /// Never contains the serial.
    pub detail: String,
    /// Worth another try.
    pub transient: bool,
}

/// The program on the phone. Cheap to clone. It ends with the last clone.
#[derive(Clone)]
pub struct AndroidLink {
    packets: mpsc::UnboundedSender<Outgoing>,
    shared: Arc<Shared>,
}

struct Outgoing {
    wire: Bytes,
    written: Option<oneshot::Sender<()>>,
}

struct Shared {
    window: Mutex<Lane>,
    agent: Mutex<Lane>,
    answers: Mutex<Answers>,
    finger: Mutex<Finger>,
    lost: watch::Sender<bool>,
}

#[derive(Default)]
struct Answers {
    last: u32,
    waiting: HashMap<u32, oneshot::Sender<bool>>,
}

enum Finger {
    Up,
    Down,
    Lifted(Instant),
}

impl AndroidLink {
    /// `stale`: the last program on this phone may have died with a finger down.
    pub async fn open(serial: &str, stale: bool) -> Result<Self, AndroidFailure> {
        let adb = Adb {
            server: (DEFAULT_ADB_HOST, DEFAULT_ADB_PORT),
            serial,
        };
        match timeout(BRING_UP, start(&adb, stale)).await {
            Ok(Ok(stream)) => Ok(Self::over(stream)),
            Ok(Err(error)) => Err(failure(&error)),
            Err(_) => Err(AndroidFailure {
                reason: Unavailable::Error,
                detail: "the program on the phone does not answer".into(),
                transient: true,
            }),
        }
    }

    /// For a stream that leads to the program. Must be called within a tokio runtime.
    pub fn over(stream: impl AsyncRead + AsyncWrite + Send + 'static) -> Self {
        let (input, output) = tokio::io::split(stream);
        let (packets, queue) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            window: Mutex::default(),
            agent: Mutex::default(),
            answers: Mutex::default(),
            finger: Mutex::new(Finger::Up),
            lost: watch::Sender::new(false),
        });
        tokio::spawn(write_all(output, queue, shared.clone()));
        tokio::spawn(read_all(input, shared.clone(), packets.downgrade()));
        Self { packets, shared }
    }

    /// The picture for the window. The last call wins.
    pub fn window(&self) -> mpsc::Receiver<Picture> {
        let pictures = lock(&self.shared.window).open();
        self.tell(SCREEN, screen::KEY_FRAME);
        pictures
    }

    /// Skydive's own picture. It ends when the phone cannot encode it.
    pub fn start_agent(&self) -> mpsc::Receiver<Picture> {
        let pictures = lock(&self.shared.agent).open();
        self.tell(AGENT_SCREEN, screen::START);
        pictures
    }

    pub fn stop_agent(&self) {
        lock(&self.shared.agent).close();
        self.tell(AGENT_SCREEN, screen::STOP);
    }

    pub fn agent_key_frame(&self) {
        self.tell(AGENT_SCREEN, screen::KEY_FRAME);
    }

    /// Resolves when the connection is gone.
    pub fn lost(&self) -> BoxFuture<'static, ()> {
        let mut lost = self.shared.lost.subscribe();
        Box::pin(async move {
            let _ = lost.wait_for(|lost| *lost).await;
        })
    }

    /// Whether the finger may still be down on a phone whose program is gone.
    pub fn left_a_finger(&self) -> bool {
        match *lock(&self.shared.finger) {
            Finger::Up => false,
            Finger::Down => true,
            Finger::Lifted(at) => at.elapsed() < ARRIVAL,
        }
    }

    fn tell(&self, kind: u8, event: u8) {
        let wire = Packet::new(kind, event, 0, Bytes::new()).encode();
        let _ = self.packets.send(Outgoing {
            wire,
            written: None,
        });
    }

    /// Returns when it is written. Dropping the future does not take it back.
    async fn write(&self, event: u8, seq: u32, body: String) -> Result<(), String> {
        let (written, done) = oneshot::channel();
        let wire = Packet::new(DEVICE, event, seq, body).encode();
        let _ = self.packets.send(Outgoing {
            wire,
            written: Some(written),
        });
        done.await.map_err(|_| gone())
    }

    /// For the two requests that the phone answers.
    async fn ask(&self, event: u8, body: String) -> Result<bool, String> {
        let (seq, answer) = {
            let mut answers = lock(&self.shared.answers);
            answers.last = answers.last.wrapping_add(1).max(1);
            let (tx, rx) = oneshot::channel();
            let seq = answers.last;
            answers.waiting.insert(seq, tx);
            (seq, rx)
        };
        self.write(event, seq, body).await?;
        answer.await.map_err(|_| gone())
    }

    fn finger(&self, finger: Finger) {
        *lock(&self.shared.finger) = finger;
    }
}

fn gone() -> String {
    "the program on the phone is gone".into()
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Puts the program on the phone, unless it is there already, and connects to it.
async fn start(adb: &Adb<'_>, stale: bool) -> std::io::Result<TcpStream> {
    let jar = format!("{FOLDER}/agent-mobile-{:016x}.jar", fingerprint(PROGRAM));
    let size = adb.exec(&format!("stat -c %s {jar} 2>/dev/null")).await?;
    if size.trim() != PROGRAM.len().to_string() {
        adb.push(PROGRAM, &jar).await?;
    }
    let name = format!(
        "agent-mobile-{:016x}",
        RandomState::new().build_hasher().finish()
    );
    let stale = if stale { " stale" } else { "" };
    // The shell ends at once, and its hang-up signal is often faster than `setsid`.
    adb.exec(&format!(
        "for old in {FOLDER}/agent-mobile-*.jar; do [ $old = {jar} ] || rm -f $old; done; \
         trap '' HUP; CLASSPATH={jar} setsid app_process / agentmobile.Agent {name}{stale} \
         </dev/null >/dev/null 2>&1 &"
    ))
    .await?;
    loop {
        match adb.connect(&name).await {
            // What adb says of a socket that nobody has opened. Anything else is about the phone.
            Err(error) if error.to_string() == "closed" => {
                debug!("not listening yet: {error}");
                sleep(RETRY).await;
            }
            other => return other,
        }
    }
}

/// FNV-1a. The name of the file changes with its content.
fn fingerprint(data: &[u8]) -> u64 {
    data.iter().fold(0xCBF2_9CE4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01B3)
    })
}

fn failure(error: &std::io::Error) -> AndroidFailure {
    let detail = error.to_string();
    let says = |word: &str| detail.contains(word);
    let (reason, transient) = if error.kind() == std::io::ErrorKind::ConnectionRefused {
        (Unavailable::DeviceGone, false)
    } else if says("unauthorized") || says("authorizing") {
        (Unavailable::Untrusted, false)
    } else if says("not found") || says("offline") {
        (Unavailable::DeviceGone, true)
    } else {
        (Unavailable::Error, true)
    };
    AndroidFailure {
        reason,
        detail,
        transient,
    }
}

async fn write_all(
    mut out: WriteHalf<impl AsyncWrite + Send>,
    mut queue: mpsc::UnboundedReceiver<Outgoing>,
    shared: Arc<Shared>,
) {
    let mut ping = interval(PING);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let sign_of_life = Packet::new(CONNECT, 1, 0, Bytes::new()).encode();
    loop {
        let next = tokio::select! {
            biased;
            next = queue.recv() => match next {
                Some(next) => next,
                None => break,
            },
            _ = ping.tick() => Outgoing { wire: sign_of_life.clone(), written: None },
        };
        let sent = async {
            out.write_all(&next.wire).await?;
            out.flush().await
        };
        if !matches!(timeout(STUCK, sent).await, Ok(Ok(()))) {
            break;
        }
        if let Some(written) = next.written {
            let _ = written.send(());
        }
    }
    // The program cancels what is still pressed, and ends.
    let _ = timeout(LINGER, out.shutdown()).await;
    shared.lose();
}

async fn read_all(
    input: ReadHalf<impl AsyncRead + Send>,
    shared: Arc<Shared>,
    packets: mpsc::WeakUnboundedSender<Outgoing>,
) {
    let mut input = BufReader::with_capacity(64 * 1024, input);
    let packets = async {
        while let Ok(packet) = Packet::read(&mut input).await {
            let kind = packet.kind;
            if !shared.handle(packet) {
                continue;
            }
            let Some(packets) = packets.upgrade() else {
                break;
            };
            let wire = Packet::new(kind, screen::KEY_FRAME, 0, Bytes::new()).encode();
            let _ = packets.send(Outgoing {
                wire,
                written: None,
            });
        }
    };
    let mut lost = shared.lost.subscribe();
    let hung_up = async {
        let _ = lost.wait_for(|lost| *lost).await;
        // Closing with unread pictures could cost the phone our last words.
        sleep(LINGER).await;
    };
    tokio::select! {
        () = packets => {}
        () = hung_up => {}
    }
    shared.lose();
}

impl Shared {
    /// True when this picture needs a key frame.
    fn handle(&self, packet: Packet) -> bool {
        let lane = match packet.kind {
            SCREEN => &self.window,
            AGENT_SCREEN => &self.agent,
            DEVICE => {
                let waiting = lock(&self.answers).waiting.remove(&packet.seq);
                if let Some(answer) = waiting {
                    let _ = answer.send(packet.body.first() == Some(&1));
                }
                return false;
            }
            _ => return false,
        };
        match packet.event {
            screen::FORMAT => lock(lane).format(&packet.body),
            screen::FRAME => return lock(lane).frame(packet.body),
            screen::ERROR => {
                warn!("phone: {}", String::from_utf8_lossy(&packet.body));
                lock(lane).close();
            }
            _ => {}
        }
        false
    }

    /// Whoever waits for anything from the phone learns that it will not come.
    fn lose(&self) {
        lock(&self.window).close();
        lock(&self.agent).close();
        lock(&self.answers).waiting.clear();
        self.lost.send_replace(true);
    }
}

/// The phone as the owner of the finger sees it.
pub(crate) struct AndroidPhone(pub AndroidLink);

impl AndroidPhone {
    /// As fractions of the picture. The phone knows how many pixels it has.
    fn place(point: PanelPoint) -> String {
        let part = |value: u16| f64::from(value) / f64::from(u16::MAX);
        format!("{:.5}_{:.5}_0", part(point.0), part(point.1))
    }

    async fn press_key(&self, code: u16, down: bool) -> Result<(), String> {
        // The phone presses and releases at once: two edges would go back twice.
        if !down {
            return Ok(());
        }
        self.0.write(device::KEYCODE, 0, code.to_string()).await
    }
}

/// Keyboard page usage to Android key code. These are the keys that Skydive uses.
fn android_keycode(usage: u16) -> Option<u16> {
    Some(match usage {
        0x28 => 66, // Return
        0x29 => 4,  // Escape, which is Back
        0x2A => 67, // Delete
        0x2B => 61, // Tab
        0x2C => 62, // Space
        0x4F => 22, // Right
        0x50 => 21, // Left
        0x51 => 20, // Down
        0x52 => 19, // Up
        _ => return None,
    })
}

impl Phone for AndroidPhone {
    const FRAME_POINTS: bool = true;

    fn press(button: Button) -> Option<(u16, Duration, u8)> {
        let code = match button {
            Button::Back => 4,
            Button::Home => 3,
            Button::AppSwitcher => 187,
            Button::Lock => 223, // SLEEP. POWER would wake a phone that sleeps.
            Button::VolumeUp => 24,
            Button::VolumeDown => 25,
            Button::Siri => return None,
        };
        Some((code, Duration::ZERO, 1))
    }

    fn has_key(usage: u16) -> bool {
        android_keycode(usage).is_some()
    }

    async fn touch(&mut self, contact: bool, point: PanelPoint, _: u64) -> Result<(), String> {
        let place = Self::place(point);
        if contact {
            return self.0.write(device::TOUCH_MOVE, 0, place).await;
        }
        self.0.write(device::TOUCH_UP, 0, place).await?;
        self.0.finger(Finger::Lifted(Instant::now()));
        Ok(())
    }

    async fn down(&mut self, point: PanelPoint, _: u64, aim: Aim) -> Result<bool, String> {
        self.0.finger(Finger::Down);
        let place = format!("{}_{}", Self::place(point), aim.turn);
        if !aim.wait {
            return self
                .0
                .write(device::TOUCH_DOWN, 0, place)
                .await
                .map(|()| true);
        }
        let pressed = self.0.ask(device::TOUCH_DOWN, place).await?;
        if !pressed {
            self.0.finger(Finger::Up);
        }
        Ok(pressed)
    }

    async fn cancel(&mut self, _: PanelPoint, _: u64) -> Result<(), String> {
        self.0.write(device::TOUCH_CANCEL, 0, String::new()).await?;
        self.0.finger(Finger::Lifted(Instant::now()));
        Ok(())
    }

    async fn key(&mut self, usage: u16, down: bool) -> Result<(), String> {
        match android_keycode(usage) {
            Some(code) => self.press_key(code, down).await,
            None => Ok(()),
        }
    }

    async fn button(&mut self, code: u16, down: bool) -> Result<(), String> {
        self.press_key(code, down).await
    }

    async fn paste(&mut self, text: &str) -> Option<Result<bool, String>> {
        Some(self.0.ask(device::PASTE_TEXT, text.to_owned()).await)
    }

    async fn set_clipboard(&mut self, _: &str) -> Result<(), String> {
        Err("the clipboard is part of the paste".into())
    }

    fn landscape(&self) -> BoxFuture<'static, Orientation> {
        Box::pin(async { Orientation::Up })
    }

    fn orientation(&self) -> BoxFuture<'static, Option<Orientation>> {
        Box::pin(async { None })
    }

    fn lost(&self) -> BoxFuture<'static, ()> {
        self.0.lost()
    }
}

#[cfg(test)]
#[path = "android_tests.rs"]
mod tests;
