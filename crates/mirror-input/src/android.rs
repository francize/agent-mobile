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
use crate::packet::{AGENT_SCREEN, CONNECT, DEVICE, Packet, SCREEN, TREE, device, screen, tree};
use crate::types::{Button, Unavailable};

/// Built by android/build.sh. `make lint` builds it again where an Android SDK is installed,
/// and fails when the bytes differ.
pub(crate) const PROGRAM: &[u8] = include_bytes!("../../../android/agent-mobile.jar");
const FOLDER: &str = "/data/local/tmp";
/// In a folder of its own.
pub(crate) const JAR: &str = "agent-mobile.jar";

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
    control: Mutex<Option<mpsc::WeakUnboundedSender<crate::ControlEvent>>>,
}

#[derive(Default)]
struct Answers {
    last: u32,
    waiting: HashMap<u32, oneshot::Sender<Packet>>,
}

/// Whoever stops waiting takes the entry back, so that a late answer finds nobody.
struct Question<'a> {
    link: &'a AndroidLink,
    kind: u8,
    event: u8,
    seq: u32,
}

impl Drop for Question<'_> {
    fn drop(&mut self) {
        let waited = lock(&self.link.shared.answers).waiting.remove(&self.seq);
        // The phone may be waiting for an app, and would type or press afterwards.
        if waited.is_some() {
            match (self.kind, self.event) {
                (TREE, _) => self.link.post(TREE, tree::CANCEL, self.seq),
                // Direct MCP writes and navigation do not pass through the finger owner.
                (DEVICE, device::VIRTUAL_ACTION) => self.link.cancel_virtual_edit(),
                _ => {}
            }
        }
    }
}

enum Finger {
    Up,
    Down,
    /// Destruction lifts it. Never synthesize its cancel on display zero.
    Virtual,
    Lifted(Instant),
}

impl AndroidLink {
    /// `stale`: the last program on this phone may have died with a finger down.
    pub async fn open(serial: &str, stale: bool) -> Result<Self, AndroidFailure> {
        Self::open_target(serial, stale, false).await
    }

    pub async fn open_target(
        serial: &str,
        stale: bool,
        desktop: bool,
    ) -> Result<Self, AndroidFailure> {
        let adb = Adb {
            server: (DEFAULT_ADB_HOST, DEFAULT_ADB_PORT),
            serial,
        };
        match timeout(BRING_UP, start(&adb, stale, desktop)).await {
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
            control: Mutex::new(None),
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

    pub(crate) fn notices(&self, events: &mpsc::UnboundedSender<crate::ControlEvent>) {
        *lock(&self.shared.control) = Some(events.downgrade());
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
            Finger::Up | Finger::Virtual => false,
            Finger::Down => true,
            Finger::Lifted(at) => at.elapsed() < ARRIVAL,
        }
    }

    fn tell(&self, kind: u8, event: u8) {
        self.post(kind, event, 0);
    }

    fn post(&self, kind: u8, event: u8, seq: u32) {
        let wire = Packet::new(kind, event, seq, Bytes::new()).encode();
        let _ = self.packets.send(Outgoing {
            wire,
            written: None,
        });
    }

    /// Returns when it is written. Dropping the future does not take it back.
    async fn write(&self, event: u8, body: String) -> Result<(), String> {
        self.send(Packet::new(DEVICE, event, 0, body)).await
    }

    async fn send(&self, packet: Packet) -> Result<(), String> {
        let (written, done) = oneshot::channel();
        let wire = packet.encode();
        let _ = self.packets.send(Outgoing {
            wire,
            written: Some(written),
        });
        done.await.map_err(|_| gone())
    }

    /// For the requests that the phone answers. Waits as long as there is a connection. Dropping
    /// the future takes a question about the controls back.
    pub(crate) async fn ask(&self, kind: u8, event: u8, body: String) -> Result<Packet, String> {
        let (tx, answer) = oneshot::channel();
        let seq = {
            let mut answers = lock(&self.shared.answers);
            answers.last = answers.last.wrapping_add(1).max(1);
            let seq = answers.last;
            answers.waiting.insert(seq, tx);
            seq
        };
        let _question = Question {
            link: self,
            kind,
            event,
            seq,
        };
        self.send(Packet::new(kind, event, seq, body)).await?;
        answer.await.map_err(|_| gone())
    }

    /// The phone says whether it did it.
    async fn ask_device(&self, event: u8, body: String) -> Result<bool, String> {
        let answer = self.ask(DEVICE, event, body).await?;
        Ok(answer.body.first() == Some(&1))
    }

    /// Stop a pending virtual edit even while a tool is waiting for the phone.
    pub fn cancel_virtual_edit(&self) {
        self.tell(DEVICE, device::VIRTUAL_REVOKE);
    }

    pub async fn virtual_action(&self, turn: u32, action: &str) -> Result<bool, String> {
        if turn & 0x400000 == 0 {
            return Ok(false);
        }
        if action.starts_with("write:") && turn & 0xf40000 != 0xd00000 {
            return Ok(false);
        }
        self.ask_device(device::VIRTUAL_ACTION, format!("{turn}:{action}"))
            .await
    }

    /// Ordered with input on the same socket. Only a matching format and frame confirm a switch.
    pub fn select(&self, turn: u32, action: &str) {
        let wire = Packet::new(DEVICE, device::TARGET, 0, format!("{turn}:{action}")).encode();
        let _ = self.packets.send(Outgoing {
            wire,
            written: None,
        });
    }

    fn finger(&self, finger: Finger) {
        let mut current = lock(&self.shared.finger);
        *current = match (&*current, finger) {
            (Finger::Virtual, Finger::Lifted(_)) => Finger::Up,
            (_, next) => next,
        };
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

/// Puts a copy of the program on the phone, in a new folder, and says which one. Whoever runs it
/// deletes the folder, and so also the compiled code that Android 8 and 9 put beside the copy.
///
/// Nothing that lay there before is ever run: an agent that may copy files to the phone could
/// have put it there. Nobody knows the new name before it runs, so nobody can replace it, nor
/// put compiled code beside it, which Android would prefer.
pub(crate) async fn place(adb: &Adb<'_>) -> std::io::Result<String> {
    let folder = format!("{FOLDER}/{}", new_name());
    // The phone makes the folder. How old that is, and not the copy, says what is left over.
    adb.push(PROGRAM, &format!("{folder}/{JAR}"), 0).await?;
    Ok(folder)
}

fn new_name() -> String {
    let random = RandomState::new().build_hasher().finish();
    format!("agent-mobile-{random:016x}")
}

/// The command that starts it in the background, where it waits for a connection to `name`.
///
/// Copies that nobody ran or deleted, because a connection ended, go after a day. Until then
/// they may belong to somebody who is about to run them. `+1` is more than 24 hours there, and
/// `+0` would be any age at all. Older versions of ours left files, not folders.
pub(crate) fn run(folder: &str, name: &str, stale: bool, desktop: bool) -> String {
    let stale = if desktop {
        " virtual"
    } else if stale {
        " stale"
    } else {
        ""
    };
    let ours = format!("agent-mobile-{}", "?".repeat(16));
    // The shell ends at once, and its hang-up signal is often faster than `setsid`.
    format!(
        "trap '' HUP; setsid sh -c '\
         CLASSPATH={folder}/{JAR} app_process / agentmobile.Agent {name}{stale}; rm -rf {folder}; \
         find {FOLDER} -maxdepth 1 \\( -name \"{ours}\" -o -name \"{ours}.jar\" \\) \
         -mtime +1 -exec rm -rf {{}} \\;' </dev/null >/dev/null 2>&1 &"
    )
}

/// Starts the program and connects to it.
async fn start(adb: &Adb<'_>, stale: bool, desktop: bool) -> std::io::Result<TcpStream> {
    let folder = place(adb).await?;
    let name = new_name();
    adb.exec(&run(&folder, &name, stale, desktop)).await?;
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

pub(crate) fn failure(error: &std::io::Error) -> AndroidFailure {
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
            DEVICE if packet.event == device::VIRTUAL_WAIT && packet.seq == 0 => {
                if let Some(turn) = std::str::from_utf8(&packet.body)
                    .ok()
                    .and_then(|s| s.parse().ok())
                    && crate::owner::borrows_focus(turn)
                    && let Some(tx) = lock(&self.control)
                        .as_ref()
                        .and_then(|sender| sender.upgrade())
                {
                    let _ = tx.send(crate::ControlEvent::VirtualWait(turn));
                }
                return false;
            }
            DEVICE | TREE => {
                let waiting = lock(&self.answers).waiting.remove(&packet.seq);
                if let Some(answer) = waiting {
                    let _ = answer.send(packet);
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
pub(crate) struct AndroidPhone(pub AndroidLink, pub u32);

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
        if self.1 & 0x400000 != 0 {
            return Ok(());
        }
        if self.1 & 0x040000 != 0 {
            return self
                .0
                .write(device::BOUND_KEY, format!("{}:{code}", self.1))
                .await;
        }
        self.0.write(device::KEYCODE, code.to_string()).await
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
    fn abort_wait(&self) {
        self.0.cancel_virtual_edit();
    }

    fn shown(&mut self, turn: u32) {
        self.1 = turn;
    }
    const FRAME_POINTS: bool = true;
    const TELLS_CANCEL: bool = true;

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
            return self.0.write(device::TOUCH_MOVE, place).await;
        }
        self.0.write(device::TOUCH_UP, place).await?;
        self.0.finger(Finger::Lifted(Instant::now()));
        Ok(())
    }

    async fn down(&mut self, point: PanelPoint, _: u64, aim: Aim) -> Result<bool, String> {
        self.0.finger(if aim.turn & 0x400000 == 0 {
            Finger::Down
        } else {
            Finger::Virtual
        });
        let outside = aim.virtual_mcp();
        let turn = if outside {
            aim.turn & !Aim::MCP
        } else {
            aim.turn
        };
        let place = format!("{}_{}", Self::place(point), turn);
        if !aim.wait {
            return self.0.write(device::TOUCH_DOWN, place).await.map(|()| true);
        }
        let event = if outside {
            device::VIRTUAL_DOWN
        } else {
            device::TOUCH_DOWN
        };
        let pressed = self.0.ask_device(event, place).await?;
        if !pressed {
            self.0.finger(Finger::Up);
        }
        Ok(pressed)
    }

    async fn cancel(&mut self, _: PanelPoint, _: u64) -> Result<(), String> {
        self.0.write(device::TOUCH_CANCEL, String::new()).await?;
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
        if self.1 & 0xf40000 == 0xd00000 {
            return Some(
                self.0
                    .ask_device(device::DRAFT, format!("{}:{text}", self.1))
                    .await,
            );
        }
        if self.1 & 0x400000 != 0 {
            return Some(Ok(false));
        }
        if self.1 & 0x040000 != 0 {
            return Some(
                self.0
                    .ask_device(device::BOUND_PASTE, format!("{}:{text}", self.1))
                    .await,
            );
        }
        Some(self.0.ask_device(device::PASTE_TEXT, text.to_owned()).await)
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
