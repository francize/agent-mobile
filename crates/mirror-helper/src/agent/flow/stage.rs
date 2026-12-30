//! A phone for tests. What it shows is made up from the gestures it has felt and from the time.

use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mirror_input::{
    Area, Eyes, EyesError, Mark, Node, NodeKey, Role, Seen, Tree, Typed, Unsupported,
};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::{Instant, sleep};

use crate::agent::hands::{self, Hands};
use crate::agent::path::Point;
use crate::agent::rig::{Droid, Heard, Rig};
use crate::agent::sample::{Page, node};
use crate::agent::{Kit, PATIENCE, Update};
use crate::protocol::Level;

pub struct Scene {
    /// Where each finger went down and where it was last.
    pub fingers: Vec<(Point, Point)>,
    pub time: Duration,
    /// Since the phone last felt or heard anything.
    pub quiet: Option<Duration>,
    /// 1 for the first one.
    pub reading: usize,
}

impl Scene {
    /// How far the fingers have scrolled something of this length, counted from its start.
    pub fn down(&self, length: f64) -> f64 {
        self.scrolled(length, |(from, to)| from.1 - to.1)
    }

    pub fn right(&self, length: f64) -> f64 {
        self.scrolled(length, |(from, to)| from.0 - to.0)
    }

    fn scrolled(&self, length: f64, way: fn((Point, Point)) -> f64) -> f64 {
        let ways = self.fingers.iter().map(|&finger| way(finger));
        ways.fold(0.0, |at, way| (at + way).clamp(0.0, length))
    }
}

const FAST: Duration = Duration::from_millis(10);
const SETTLES: Duration = Duration::from_millis(300);

type Hangs = fn(&Scene) -> bool;
type Look = dyn Fn(&Scene) -> Result<Tree, EyesError> + Send + Sync;

pub struct Phone {
    droid: Droid,
    look: Box<Look>,
    /// How long one reading takes.
    slow: Duration,
    /// How long it moves on after a gesture.
    settles: Duration,
    /// When it does not answer at all.
    hangs: Hangs,
    began: Instant,
    readings: AtomicUsize,
}

impl Phone {
    pub fn fingers(&self) -> Vec<(Point, Point)> {
        let mut fingers: Vec<(Point, Point)> = Vec::new();
        for heard in self.droid.heard() {
            match (heard, fingers.last_mut()) {
                (Heard::Down(at, _), _) => fingers.push((at, at)),
                (Heard::Move(at) | Heard::Up(at), Some(finger)) => finger.1 = at,
                _ => {}
            }
        }
        fingers
    }

    pub fn timeline(&self) -> Vec<(u128, Heard)> {
        self.droid.timeline()
    }

    pub fn readings(&self) -> usize {
        self.readings.load(Ordering::Relaxed)
    }

    async fn look(&self) -> Result<Tree, EyesError> {
        sleep(self.slow).await;
        let scene = Scene {
            fingers: self.fingers(),
            time: self.began.elapsed(),
            quiet: self.droid.quiet(),
            reading: self.readings.fetch_add(1, Ordering::Relaxed) + 1,
        };
        if (self.hangs)(&scene) {
            std::future::pending::<()>().await;
        }
        (self.look)(&scene)
    }
}

impl Eyes for Phone {
    fn open(&self) -> Seen<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn read(&self) -> Seen<'_, Tree> {
        Box::pin(self.look())
    }
    fn mark(&self) -> Seen<'_, Mark> {
        Box::pin(async { Ok(Mark::default()) })
    }
    fn settled(&self, _: Mark) -> Seen<'_, Tree> {
        Box::pin(async {
            sleep(self.settles).await;
            self.look().await
        })
    }
    fn set_text<'a>(&'a self, _: NodeKey, _: &'a str) -> Seen<'a, Typed> {
        Box::pin(async { Err(EyesError::Unsupported) })
    }
    fn type_text<'a>(&'a self, _: NodeKey, _: &'a str) -> Seen<'a, Typed> {
        Box::pin(async { Err(EyesError::Unsupported) })
    }
    fn submit(&self, _: Option<NodeKey>) -> Seen<'_, ()> {
        Box::pin(async { Err(EyesError::Unsupported) })
    }
    fn turn(&self, _: bool) -> Seen<'_, bool> {
        Box::pin(async { Err(EyesError::Unsupported) })
    }
    fn rest(&self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async {})
    }
    fn close(&self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async {})
    }
}

pub struct Stage {
    pub kit: Kit,
    pub phone: Arc<Phone>,
    /// Both have to live as long as the finger is needed.
    _session: mirror_input::ControlSession,
    _updates: UnboundedReceiver<Update>,
}

impl Stage {
    pub async fn new(
        slow: Duration,
        look: impl Fn(&Scene) -> Result<Tree, EyesError> + Send + Sync + 'static,
    ) -> Self {
        Self::with(true, slow, SETTLES, |_| false, look).await
    }

    /// As far as the hands know. Its picture stays upright.
    pub async fn iphone(look: impl Fn(&Scene) -> Tree + Send + Sync + 'static) -> Self {
        let look = move |scene: &Scene| Ok(look(scene));
        Self::with(false, FAST, SETTLES, |_| false, look).await
    }

    /// It answers at once while it answers at all.
    pub async fn hanging(
        hangs: Hangs,
        look: impl Fn(&Scene) -> Result<Tree, EyesError> + Send + Sync + 'static,
    ) -> Self {
        Self::with(true, Duration::ZERO, SETTLES, hangs, look).await
    }

    /// Its screen moves on for this long after a gesture.
    pub async fn moving(
        settles: Duration,
        look: impl Fn(&Scene) -> Tree + Send + Sync + 'static,
    ) -> Self {
        let look = move |scene: &Scene| Ok(look(scene));
        Self::with(true, Duration::ZERO, settles, |_| false, look).await
    }

    async fn with(
        android: bool,
        slow: Duration,
        settles: Duration,
        hangs: Hangs,
        look: impl Fn(&Scene) -> Result<Tree, EyesError> + Send + Sync + 'static,
    ) -> Self {
        let rig = Rig::new().await;
        rig.session.input().grant_agent();
        let (tell, updates) = unbounded_channel();
        let touched = hands::Phone {
            android,
            ..rig.phone()
        };
        let hands = Hands::new(touched, tell);
        let phone = Arc::new(Phone {
            droid: rig.droid,
            look: Box::new(look),
            slow,
            settles,
            hangs,
            began: Instant::now(),
            readings: AtomicUsize::new(0),
        });
        let kit = Kit {
            panel: None,
            hands,
            eyes: phone.clone(),
            bare: phone.clone(),
            secrets: Arc::default(),
            apps: Arc::new(Unsupported),
            seen: Arc::new(Mutex::default()),
            still: Arc::default(),
            earlier: Arc::default(),
            progress: Arc::default(),
            level: Level::Act,
            until: Instant::now() + PATIENCE,
        };
        Self {
            kit,
            phone,
            _session: rig.session,
            _updates: updates,
        }
    }

    /// Reads fast and never fails.
    pub async fn showing(look: impl Fn(&Scene) -> Tree + Send + Sync + 'static) -> Self {
        Self::new(FAST, move |scene| Ok(look(scene))).await
    }
}

pub const LIST: Area = Area(0.0, 0.1, 1.0, 0.9);

/// A page with a title and a list.
pub struct List {
    pub page: Page,
    pub list: usize,
}

impl List {
    pub fn new(area: Area) -> Self {
        let mut page = Page::new();
        page.text("Title", 0.03);
        let list = page.top(Node {
            scrollable: true,
            ..node(Role::List, "", area)
        });
        Self { page, list }
    }

    /// What of it lies in the list is seen, as both kinds of phones tell it.
    pub fn put(&mut self, label: &str, top: f64, height: f64) {
        let Area(left, from, right, to) = self.page.0.nodes[self.list].area;
        let area = Area(left, top.max(from), right, (top + height).min(to));
        if !area.is_empty() {
            let row = Node {
                clickable: true,
                ..node(Role::Cell, label, area)
            };
            self.page.add(Some(self.list), row);
        }
    }

    pub fn rows(area: Area, count: usize, height: f64, scrolled: f64) -> Self {
        let mut list = Self::new(area);
        for row in 0..count {
            let top = area.1 + row as f64 * height - scrolled;
            list.put(&format!("Row {}", row + 1), top, height);
        }
        list
    }
}
