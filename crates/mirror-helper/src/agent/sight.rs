//! The eyes of one connected phone, from the moment a person agreed until nobody may look any more.
//!
//! On an iPhone they are a program that takes a second or more to start and is in front for a moment, the Runner. So
//! it starts once, in the background, and whoever wants to look waits for it. It never starts without `begin`, and
//! after `end` nothing of it is left on the phone. On an Android phone they keep other automation tools from reading,
//! so they are given back whenever nobody may look.

use std::ops::Deref;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mirror_input::{Eyes, EyesError, Mark, NodeKey, Seen, Tree, Typed};
use tokio::sync::watch;
use tokio::time::timeout;

type Soon<'a> = Pin<Box<dyn Future<Output = ()> + Send + 'a>>;

/// How long a start that was called off may go on before it is called off once more.
const AGAIN: Duration = Duration::from_millis(200);

/// What starts and ends on one phone, one after the other in the order it was asked for. Two connections to the same
/// phone share one, or the end of the last Runner would also end the next.
#[derive(Clone, Default)]
pub struct Lane(Arc<Mutex<Option<watch::Receiver<()>>>>);

/// Dropping it lets the next one begin.
struct Turn {
    before: Option<watch::Receiver<()>>,
    _over: watch::Sender<()>,
}

impl Lane {
    fn line_up(&self) -> Turn {
        let (_over, last) = watch::channel(());
        let before = self.0.lock().unwrap().replace(last);
        Turn { before, _over }
    }

    /// Everything that was asked for so far is done.
    pub async fn idle(&self) {
        let last = self.0.lock().unwrap().clone();
        is_over(last).await;
    }
}

impl Turn {
    fn has_come(&self) -> bool {
        let before = self.before.as_ref();
        before.is_none_or(|before| before.has_changed().is_err())
    }

    async fn comes(&self) {
        is_over(self.before.clone()).await;
    }
}

/// Nobody ever sends anything. The sender goes away.
async fn is_over(work: Option<watch::Receiver<()>>) {
    if let Some(mut work) = work {
        while work.changed().await.is_ok() {}
    }
}

/// The last owner of a Runner waits until it is gone from the phone. That must not hold up whoever happens to be the
/// last, so a thread of its own does it.
struct Owned(Option<Arc<dyn Eyes>>);

impl Deref for Owned {
    type Target = dyn Eyes;

    fn deref(&self) -> &Self::Target {
        &**self.0.as_ref().expect("only `drop` takes it")
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        let eyes = self.0.take();
        std::thread::spawn(move || drop(eyes));
    }
}

pub struct Sight {
    eyes: Arc<Owned>,
    lane: Lane,
    /// `None`: nothing of it runs on the phone.
    life: Mutex<Option<Life>>,
}

/// From the first `begin` to `end`.
#[derive(Default)]
struct Life {
    course: Arc<Course>,
    /// `None`: nobody may look.
    opening: Option<Opening>,
}

/// Each side writes its own before it reads the other. So a start that the end does not know of never begins.
#[derive(Default)]
struct Course {
    has_begun: AtomicBool,
    has_ended: AtomicBool,
}

/// `None` until it is over. It goes away without an answer when it is called off.
type Opening = watch::Receiver<Option<Result<(), EyesError>>>;

/// `begin`, `pause` and `end` return at once. They need a tokio runtime.
impl Sight {
    pub fn new(eyes: Arc<dyn Eyes>, lane: Lane) -> Self {
        Self {
            eyes: Arc::new(Owned(Some(eyes))),
            lane,
            life: Mutex::default(),
        }
    }

    /// A person agreed. Also when it runs already: then this makes sure that it still does.
    pub fn begin(&self) {
        let mut life = self.life.lock().unwrap();
        let life = life.get_or_insert_default();
        let is_on_its_way = |opening: &Opening| opening.borrow().is_none();
        if !life.opening.as_ref().is_some_and(is_on_its_way) {
            life.opening = Some(self.open_eyes(&life.course));
        }
    }

    /// Nobody may look until the next `begin`. What is slow to start stays.
    pub fn pause(&self) {
        let mut life = self.life.lock().unwrap();
        let opening = life.as_mut().and_then(|life| life.opening.take());
        if opening.is_none() {
            return;
        }
        let (eyes, turn) = (self.eyes.clone(), self.lane.line_up());
        tokio::spawn(async move {
            turn.comes().await;
            eyes.rest().await;
        });
    }

    /// Nothing stays on the phone, see `Lane::idle`. A start that is on its way gives up.
    pub fn end(&self) {
        let Some(life) = self.life.lock().unwrap().take() else {
            return;
        };
        life.course.has_ended.store(true, Ordering::SeqCst);
        if !life.course.has_begun.load(Ordering::SeqCst) {
            return;
        }
        let (eyes, turn) = (self.eyes.clone(), self.lane.line_up());
        tokio::spawn(async move {
            while !turn.has_come() {
                eyes.close().await;
                let _ = timeout(AGAIN, turn.comes()).await;
            }
            eyes.close().await;
        });
    }

    fn open_eyes(&self, course: &Arc<Course>) -> Opening {
        let (tell, opening) = watch::channel(None);
        let (eyes, turn) = (self.eyes.clone(), self.lane.line_up());
        let course = course.clone();
        tokio::spawn(async move {
            turn.comes().await;
            course.has_begun.store(true, Ordering::SeqCst);
            if !course.has_ended.load(Ordering::SeqCst) {
                let opened = eyes.open().await;
                tell.send_replace(Some(opened));
            }
        });
        opening
    }

    /// Until the phone can be looked at. When the last start failed, whoever looks next tries once more.
    async fn ready(&self) -> Result<(), EyesError> {
        let mut answer = {
            let mut life = self.life.lock().unwrap();
            let life = life.as_mut().ok_or(EyesError::NotConnected)?;
            let opening = life.opening.as_mut().ok_or(EyesError::NotConnected)?;
            if matches!(&*opening.borrow(), Some(Err(_))) {
                *opening = self.open_eyes(&life.course);
            }
            opening.clone()
        };
        let answer = answer.wait_for(Option::is_some).await;
        let answer = answer.ok().and_then(|answer| answer.clone());
        answer.unwrap_or(Err(EyesError::NotConnected))
    }
}

impl Eyes for Sight {
    fn check(&self) -> Seen<'_, ()> {
        self.eyes.check()
    }

    fn open(&self) -> Seen<'_, ()> {
        self.begin();
        Box::pin(self.ready())
    }

    fn read(&self) -> Seen<'_, Tree> {
        Box::pin(async {
            self.ready().await?;
            self.eyes.read().await
        })
    }

    fn mark(&self) -> Seen<'_, Mark> {
        Box::pin(async {
            self.ready().await?;
            self.eyes.mark().await
        })
    }

    fn settled(&self, since: Mark) -> Seen<'_, Tree> {
        Box::pin(async move {
            self.ready().await?;
            self.eyes.settled(since).await
        })
    }

    fn set_text<'a>(&'a self, field: NodeKey, text: &'a str) -> Seen<'a, Typed> {
        Box::pin(async move {
            self.ready().await?;
            self.eyes.set_text(field, text).await
        })
    }

    fn type_text<'a>(&'a self, field: NodeKey, text: &'a str) -> Seen<'a, Typed> {
        Box::pin(async move {
            self.ready().await?;
            self.eyes.type_text(field, text).await
        })
    }

    fn select(&self, field: NodeKey, all: bool) -> Seen<'_, bool> {
        Box::pin(async move {
            self.ready().await?;
            self.eyes.select(field, all).await
        })
    }

    fn submit(&self, field: Option<NodeKey>) -> Seen<'_, ()> {
        Box::pin(async move {
            self.ready().await?;
            self.eyes.submit(field).await
        })
    }

    fn turn(&self, landscape: bool) -> Seen<'_, bool> {
        Box::pin(async move {
            self.ready().await?;
            self.eyes.turn(landscape).await
        })
    }

    fn rest(&self) -> Soon<'_> {
        self.pause();
        Box::pin(self.lane.idle())
    }

    fn close(&self) -> Soon<'_> {
        self.end();
        Box::pin(self.lane.idle())
    }
}

#[cfg(test)]
#[path = "sight_tests.rs"]
mod tests;
