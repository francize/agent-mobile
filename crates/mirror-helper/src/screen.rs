//! The picture of an Android phone on its way to the app. It does not go through stdout: a
//! slow reader would hold up every other event.

use std::collections::HashSet;
use std::fs::DirBuilder;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use mirror_input::{AndroidFailure, AndroidLink, Shown, Unavailable};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep};
use tracing::warn;

use crate::backend::Backend;
use crate::protocol::{Event, ScreenState};

/// A phone that was just plugged in needs a moment.
const BRING_UP: Duration = Duration::from_secs(20);
const PAUSE: Duration = Duration::from_millis(500);
/// A program that ends sooner than this did not work.
const SHORT_LIFE: Duration = Duration::from_secs(3);
const SHORT_LIVES: u32 = 3;

type Out = mpsc::UnboundedSender<Event>;
type Slot = watch::Sender<Option<AndroidLink>>;

/// At most one at a time.
pub struct Screen {
    out: Out,
    run: Option<Run>,
    pressed: Pressed,
    bound: Arc<AtomicBool>,
}

/// Phones whose program died with a finger down. The next program takes it off, also when that
/// one is started much later.
#[derive(Clone, Default)]
struct Pressed(Arc<Mutex<HashSet<String>>>);

impl Pressed {
    fn has(&self, id: &str) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(id)
    }

    fn set(&self, id: &str, pressed: bool) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match pressed {
            true => all.insert(id.into()),
            false => all.remove(id),
        };
    }
}

struct Run {
    id: String,
    task: JoinHandle<()>,
    link: watch::Receiver<Option<AndroidLink>>,
}

impl Screen {
    pub fn new(out: Out) -> Self {
        Self {
            out,
            run: None,
            pressed: Pressed::default(),
            bound: Arc::default(),
        }
    }

    /// The last call wins.
    pub fn start(&mut self, id: String, backend: Backend, desktop: bool) {
        self.start_with(id, move |id, stale| {
            let backend = backend.clone();
            async move { backend.open_android(&id, stale, desktop).await }
        });
        self.bound.store(desktop, Ordering::Release);
    }

    pub fn select(&self, id: &str, turn: u32, action: &str) {
        if let Some(link) = self.link(id) {
            self.bound.store(true, Ordering::Release);
            link.select(turn, action);
        }
    }

    pub(crate) fn start_with<F>(
        &mut self,
        id: String,
        open: impl Fn(String, bool) -> F + Send + Sync + 'static,
    ) where
        F: Future<Output = Result<AndroidLink, AndroidFailure>> + Send,
    {
        self.end();
        self.bound = Arc::default();
        let bound = self.bound.clone();
        let (slot, link) = watch::channel(None);
        let serial = id.clone();
        let out = self.out.clone();
        let pressed = self.pressed.clone();
        let task = tokio::spawn(async move {
            let open = || open(serial.clone(), pressed.has(&serial));
            let ended = |link: &AndroidLink| pressed.set(&serial, link.left_a_finger());
            keep_open(open, ended, &slot, &out, &bound).await;
        });
        self.run = Some(Run { id, task, link });
    }

    pub fn stop(&mut self) {
        self.end();
        emit(&self.out, ScreenState::Closed);
    }

    /// The program on this phone, while it runs.
    pub fn link(&self, id: &str) -> Option<AndroidLink> {
        let run = self.run.as_ref().filter(|run| run.id == id)?;
        run.link.borrow().clone()
    }

    /// Also while its program is not running.
    pub fn shows(&self, id: &str) -> bool {
        self.run.as_ref().is_some_and(|run| run.id == id)
    }

    pub async fn shutdown(&mut self) {
        if let Some(run) = self.end() {
            let _ = run.task.await;
        }
    }

    fn end(&mut self) -> Option<Run> {
        let run = self.run.take()?;
        run.task.abort();
        // It may have ended this moment, and the task did not get to say so.
        if let Some(link) = &*run.link.borrow() {
            self.pressed.set(&run.id, link.left_a_finger());
        }
        Some(run)
    }
}

/// Starts the program again when it ends, until it cannot be started.
async fn keep_open<F>(
    open: impl Fn() -> F,
    ended: impl Fn(&AndroidLink),
    slot: &Slot,
    out: &Out,
    bound: &AtomicBool,
) where
    F: Future<Output = Result<AndroidLink, AndroidFailure>>,
{
    let mut short_lives = 0;
    emit(out, ScreenState::Connecting);
    loop {
        let link = match persist(&open).await {
            Ok(link) => link,
            Err(failure) => return unavailable(out, failure.reason, failure.detail),
        };
        // It has taken off what the last one left.
        ended(&link);
        let born = Instant::now();
        slot.send_replace(Some(link.clone()));
        let served = serve(&link, out).await;
        slot.send_replace(None);
        ended(&link);
        if let Err(error) = served {
            return unavailable(out, Unavailable::Error, error.to_string());
        }
        if bound.load(Ordering::Acquire) {
            return unavailable(out, Unavailable::Error, "display session ended".into());
        }
        short_lives = match born.elapsed() < SHORT_LIFE {
            true => short_lives + 1,
            false => 0,
        };
        if short_lives == SHORT_LIVES {
            let detail = "the program on the phone keeps ending";
            return unavailable(out, Unavailable::Error, detail.into());
        }
        emit(out, ScreenState::Connecting);
        sleep(PAUSE).await;
    }
}

async fn persist<F>(open: &impl Fn() -> F) -> Result<AndroidLink, AndroidFailure>
where
    F: Future<Output = Result<AndroidLink, AndroidFailure>>,
{
    let deadline = Instant::now() + BRING_UP;
    loop {
        match open().await {
            Err(failure) if failure.transient && Instant::now() < deadline => {
                warn!("android: {}", failure.detail);
                sleep(PAUSE).await;
            }
            other => return other,
        }
    }
}

/// Until the phone is gone. The app may come back after it hung up.
async fn serve(link: &AndroidLink, out: &Out) -> io::Result<()> {
    let (door, listener) = Door::open()?;
    let _ = out.send(Event::Screen {
        state: ScreenState::Ready,
        socket: Some(door.socket().to_string_lossy().into_owned()),
        reason: None,
        detail: None,
    });
    let clients = async {
        loop {
            let (app, _) = listener.accept().await?;
            show(link, app).await;
        }
    };
    tokio::select! {
        () = link.lost() => Ok(()),
        ended = clients => ended,
    }
}

/// Until either side hangs up. A slow app loses frames, and nothing else waits for it.
async fn show(link: &AndroidLink, mut app: UnixStream) {
    let (mut from_app, mut to_app) = app.split();
    let mut pictures = link.window();
    let mut shown = Shown::default();
    let send = async {
        while let Some(picture) = pictures.recv().await {
            for bytes in shown.encode(&picture) {
                if to_app.write_all(&bytes).await.is_err() {
                    return;
                }
            }
        }
    };
    tokio::select! {
        // It never says anything. A still screen sends nothing either, so this tells first.
        _ = from_app.read_u8() => {}
        () = send => {}
    }
}

/// A socket that only this user can reach. It goes away with the value.
struct Door(PathBuf);

impl Door {
    fn open() -> io::Result<(Self, UnixListener)> {
        let name = RandomState::new().build_hasher().finish();
        let door = Self(std::env::temp_dir().join(format!("agent-mobile-{name:016x}")));
        DirBuilder::new().mode(0o700).create(&door.0)?;
        let listener = UnixListener::bind(door.socket())?;
        Ok((door, listener))
    }

    fn socket(&self) -> PathBuf {
        self.0.join("screen")
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn emit(out: &Out, state: ScreenState) {
    let _ = out.send(Event::Screen {
        state,
        socket: None,
        reason: None,
        detail: None,
    });
}

fn unavailable(out: &Out, reason: Unavailable, detail: String) {
    let _ = out.send(Event::Screen {
        state: ScreenState::Unavailable,
        socket: None,
        reason: Some(reason),
        detail: Some(detail).filter(|detail| !detail.is_empty()),
    });
}

#[cfg(test)]
#[path = "screen_tests.rs"]
mod tests;
