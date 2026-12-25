//! An Android phone that agrees to every touch and paste and writes down what it hears.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mirror_input::{AndroidLink, ControlEvent, ControlSession, Unsupported};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::hands::{Phone, View};
use super::path::Point;
use super::sight::{Lane, Sight};
use crate::control::Reach;

/// Twice as high as wide.
pub const FRAME: (u32, u32) = (1000, 2000);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Heard {
    /// With the turn of the picture it was aimed at.
    Down(Point, u32),
    Move(Point),
    Up(Point),
    Cancel,
    Key(u32),
    /// With the number of its bytes.
    Paste(usize),
}

type Log = Arc<Mutex<Vec<(Instant, Heard)>>>;

/// The program on the phone.
pub struct Droid {
    log: Log,
    agrees: Arc<AtomicBool>,
    task: JoinHandle<()>,
}

impl Droid {
    pub fn new() -> (Self, AndroidLink) {
        let (far, near) = tokio::io::duplex(1 << 20);
        let log = Log::default();
        let agrees = Arc::new(AtomicBool::new(true));
        let task = tokio::spawn(listen(far, log.clone(), agrees.clone()));
        let droid = Self { log, agrees, task };
        (droid, AndroidLink::over(near))
    }

    pub fn refuse_touches(&self) {
        self.agrees.store(false, Ordering::Relaxed);
    }

    pub fn unplug(&self) {
        self.task.abort();
    }

    /// Everything so far, with its time in milliseconds after the first.
    pub fn timeline(&self) -> Vec<(u128, Heard)> {
        let log = self.log.lock().unwrap();
        let first = log.first().map(|(at, _)| *at);
        let since = |at: Instant| (at - first.unwrap()).as_millis();
        log.iter().map(|(at, heard)| (since(*at), *heard)).collect()
    }

    /// Since it heard anything.
    pub fn quiet(&self) -> Option<Duration> {
        let log = self.log.lock().unwrap();
        log.last().map(|(at, _)| at.elapsed())
    }

    pub fn heard(&self) -> Vec<Heard> {
        self.timeline()
            .into_iter()
            .map(|(_, heard)| heard)
            .collect()
    }
}

/// A control session with it.
pub struct Rig {
    pub session: ControlSession,
    pub events: mpsc::UnboundedReceiver<ControlEvent>,
    pub droid: Droid,
}

impl Rig {
    pub async fn new() -> Self {
        let (droid, link) = Droid::new();
        let (tx, mut events) = mpsc::unbounded_channel();
        let session = ControlSession::android(link, tx);
        while events.recv().await != Some(ControlEvent::Ready) {}
        session.input().set_frame(FRAME.0, FRAME.1);
        Self {
            session,
            events,
            droid,
        }
    }

    /// Neither shows a screen nor has apps. Those tools are tested with the simulated phone.
    pub fn reach(&self) -> Reach {
        Reach {
            eyes: Arc::new(Sight::new(Arc::new(Unsupported), Lane::default())),
            apps: Arc::new(Unsupported),
            android: true,
        }
    }

    pub fn phone(&self) -> Phone {
        Phone {
            input: self.session.input(),
            view: watch::Sender::new(View::new(FRAME)),
            android: true,
        }
    }
}

/// Messages are length, type, event, number, body.
async fn listen(mut far: DuplexStream, log: Log, agrees: Arc<AtomicBool>) {
    const DEVICE: u8 = 3;
    while let Ok(length) = far.read_u32_le().await {
        let mut message = vec![0; length as usize];
        far.read_exact(&mut message).await.unwrap();
        // The others are about the picture, and pings.
        if message[0] != DEVICE {
            continue;
        }
        let heard = understand(message[1], std::str::from_utf8(&message[6..]).unwrap());
        log.lock().unwrap().push((Instant::now(), heard));
        if matches!(heard, Heard::Down(..) | Heard::Paste(_)) {
            let mut answer = vec![7, 0, 0, 0];
            answer.extend(&message[..6]);
            answer.push(agrees.load(Ordering::Relaxed).into());
            far.write_all(&answer).await.unwrap();
        }
    }
}

fn understand(event: u8, body: &str) -> Heard {
    let numbers: Vec<f64> = body.split('_').filter_map(|n| n.parse().ok()).collect();
    let round = |n: f64| (n * 1000.0).round() / 1000.0;
    let point = || (round(numbers[0]), round(numbers[1]));
    match event {
        1 => Heard::Down(point(), numbers[3] as u32),
        2 => Heard::Up(point()),
        3 => Heard::Move(point()),
        6 => Heard::Key(numbers[0] as u32),
        19 => Heard::Cancel,
        20 => Heard::Paste(body.len()),
        other => panic!("message {other}"),
    }
}
