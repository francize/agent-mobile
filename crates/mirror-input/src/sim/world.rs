//! What the simulated phone remembers, and how it changes. Its clock is tokio's.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use tokio::time::Instant;

use super::fields::Input;
use super::finger::Finger;
use super::journal::Journal;
use super::pages::Page;
use super::screen::{Act, Point};
use crate::apps::AppInfo;
use crate::tree::Field;

pub(super) const DEMO: &str = "com.example.demo";
pub(super) const SETTINGS: &str = "com.example.settings";
pub(super) const SHOP: &str = "com.example.shop";

pub(super) const EYES_OPEN: &str = "eyes open";
pub(super) const EYES_AT_REST: &str = "eyes at rest";
pub(super) const EYES_CLOSED: &str = "eyes closed";

const LOADING: Duration = Duration::from_millis(300);
const FROZEN: Duration = Duration::from_secs(3);
/// Two presses of Home within this time open the app switcher of an iPhone.
const DOUBLE_PRESS: Duration = Duration::from_millis(350);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Front {
    Home,
    Switcher,
    App(String),
}

#[derive(Debug, Clone)]
pub(super) struct Installed {
    pub info: AppInfo,
    /// It ends as soon as it starts.
    pub quits: bool,
}

/// An installation waits for a person.
#[derive(Debug)]
pub(super) struct Question {
    pub id: u64,
    pub name: String,
    pub answer: Option<bool>,
}

/// The app "Demo". It forgets all of this when it is stopped.
#[derive(Debug, Default)]
pub(super) struct Demo {
    pub page: Page,
    pub count: u32,
    pub wifi: bool,
    pub editing: Option<&'static str>,
    pub loaded: u32,
    pub loading: Option<Instant>,
    pub texts: BTreeMap<Input, String>,
    pub submits: u32,
    pub chosen: Option<usize>,
    pub scroll: f64,
    pub strokes: VecDeque<Vec<Point>>,
    pub double_taps: u32,
    pub last_tap: Option<Instant>,
    /// Of the photo.
    pub menu: bool,
    pub photo: Option<&'static str>,
    pub delivered: bool,
    pub complains: bool,
    pub agreed: bool,
    pub welcome: Option<String>,
}

impl Demo {
    pub fn text(&self, input: Input) -> &str {
        self.texts.get(&input).map_or("", String::as_str)
    }
}

pub(super) struct World {
    pub android: bool,
    pub born: Instant,
    /// The moment that is being looked at.
    pub now: Instant,
    pub installed: Vec<Installed>,
    pub front: Front,
    /// The one that was used last comes first.
    pub running: Vec<String>,
    pub locked: bool,
    /// The person holds it sideways. Not every app turns with it.
    pub sideways: bool,
    pub demo: Demo,
    pub bluetooth: bool,
    pub wlan: bool,
    /// What the shop was opened with.
    pub link: Option<String>,
    frozen: Option<Instant>,
    pub focus: Option<Input>,
    /// In the field with the focus. The next text takes its place.
    pub all_selected: bool,
    /// Oldest first. The person sees them one after the other.
    questions: Vec<Question>,
    asked: u64,
    /// Whether somebody reads the screen, as the log says it.
    eyes: &'static str,
    /// How often they were closed.
    pub closings: u32,
    pub journal: Journal,
    pub files: HashMap<String, Arc<Vec<u8>>>,
    pub clipboard: String,
    pub keys: Vec<u16>,
    pub finger: Option<Finger>,
    home_pressed: Option<Instant>,
    /// Grows with every change of the screen. A clock does not count.
    pub changes: u64,
    pub changed_at: Instant,
    pub readings: VecDeque<(u64, Vec<Option<Input>>)>,
}

impl World {
    pub fn new(android: bool, sideways: bool) -> Self {
        let now = Instant::now();
        let app = |name: &str, id: &str, system| Installed {
            info: AppInfo {
                name: name.into(),
                id: id.into(),
                version: Some("1.0".into()),
                system,
            },
            quits: false,
        };
        Self {
            android,
            born: now,
            now,
            installed: vec![
                app("Demo", DEMO, false),
                app("Settings", SETTINGS, true),
                app("Shop", SHOP, false),
            ],
            front: Front::Home,
            running: Vec::new(),
            locked: false,
            sideways,
            demo: Demo::default(),
            bluetooth: false,
            wlan: false,
            link: None,
            frozen: None,
            focus: None,
            all_selected: false,
            questions: Vec::new(),
            asked: 0,
            eyes: EYES_CLOSED,
            closings: 0,
            journal: Journal::new(now),
            files: HashMap::new(),
            clipboard: String::new(),
            keys: Vec::new(),
            finger: None,
            home_pressed: None,
            changes: 0,
            changed_at: now,
            readings: VecDeque::new(),
        }
    }

    /// Everything goes through here, so that nothing that was due is missed.
    pub fn act<T>(&mut self, act: impl FnOnce(&mut Self) -> T) -> T {
        let now = Instant::now();
        if let Some(due) = self.demo.loading.take_if(|due| *due <= now) {
            self.act_at(due, |world| world.demo.loaded += 1);
        }
        let held = self.finger.as_ref().and_then(Finger::long_press);
        if let Some(due) = held.filter(|due| *due <= now) {
            self.act_at(due, Self::long_press);
        }
        self.act_at(now, act)
    }

    fn act_at<T>(&mut self, now: Instant, act: impl FnOnce(&mut Self) -> T) -> T {
        self.now = now;
        let before = self.screen();
        let result = act(self);
        if self.screen() != before {
            self.changes += 1;
            self.changed_at = now;
        }
        result
    }

    pub fn landscape(&self) -> bool {
        let turns = !self.locked && self.is_front(DEMO);
        self.sideways && turns
    }

    /// Gives what the phone shows then. When the app stays as it is, so does the phone.
    pub fn turn(&mut self, landscape: bool) -> bool {
        let before = std::mem::replace(&mut self.sideways, landscape);
        if self.landscape() != landscape {
            self.sideways = before;
        }
        self.landscape()
    }

    /// Whether the app that is seen does not answer now.
    pub fn is_frozen(&self) -> bool {
        let seen = self.is_front(SHOP) && !self.is_covered();
        seen && self.frozen.is_some_and(|until| self.now < until)
    }

    pub fn is_front(&self, id: &str) -> bool {
        matches!(&self.front, Front::App(front) if front == id)
    }

    /// Whether the lock screen or the installer lies over the app in front.
    pub fn is_covered(&self) -> bool {
        self.locked || self.question().is_some()
    }

    /// Nothing on the screen shows this, so the log of Settings does.
    pub fn set_eyes(&mut self, eyes: &'static str) {
        if self.eyes != eyes {
            self.eyes = eyes;
            self.journal.log(SETTINGS, self.now, "I", eyes);
        }
    }

    pub fn are_eyes_closed(&self) -> bool {
        self.eyes == EYES_CLOSED
    }

    pub fn close_eyes(&mut self) {
        self.closings += 1;
        self.set_eyes(EYES_CLOSED);
    }

    pub fn rest_eyes(&mut self) {
        if self.eyes == EYES_OPEN {
            self.set_eyes(EYES_AT_REST);
        }
    }

    // Questions of the installer

    /// Gives the number to look for the answer with.
    pub fn ask_person(&mut self, name: String) -> u64 {
        self.leave();
        self.asked += 1;
        self.questions.push(Question {
            id: self.asked,
            name,
            answer: None,
        });
        self.asked
    }

    /// The one on the screen.
    pub fn question(&self) -> Option<&Question> {
        self.questions.iter().find(|asked| asked.answer.is_none())
    }

    pub fn answer_to(&self, id: u64) -> Option<bool> {
        let question = self.questions.iter().find(|asked| asked.id == id);
        question.and_then(|asked| asked.answer)
    }

    pub fn forget_question(&mut self, id: u64) {
        self.questions.retain(|asked| asked.id != id);
    }

    fn answer(&mut self, id: u64, answer: bool) {
        if let Some(asked) = self.questions.iter_mut().find(|asked| asked.id == id) {
            asked.answer = Some(answer);
        }
    }

    // Apps

    pub fn app(&self, id: &str) -> Option<&Installed> {
        self.installed.iter().find(|app| app.info.id == id)
    }

    /// False: there is no such app.
    pub fn launch(&mut self, id: &str) -> bool {
        let Some(app) = self.app(id) else {
            return false;
        };
        let quits = app.quits;
        self.journal.log(id, self.now, "I", "started");
        if quits {
            self.crash(id);
            return true;
        }
        self.running.retain(|running| running != id);
        self.running.insert(0, id.into());
        self.show(Front::App(id.into()));
        true
    }

    /// The next start begins from scratch.
    pub fn stop(&mut self, id: &str) {
        self.running.retain(|running| running != id);
        // First, because the app still gets what the finger has drawn.
        if self.is_front(id) {
            self.show(Front::Home);
        }
        match id {
            DEMO => self.demo = Demo::default(),
            SHOP => (self.link, self.frozen) = (None, None),
            _ => {}
        }
    }

    fn crash(&mut self, id: &str) {
        self.journal.crash(id, self.now);
        self.stop(id);
    }

    fn show(&mut self, front: Front) {
        self.leave();
        self.front = front;
    }

    /// The page in front goes away, or something is about to cover it. A finger on what covers
    /// it already goes on.
    fn leave(&mut self) {
        self.focus = None;
        self.demo.menu = false;
        if !self.is_covered() {
            self.cut_off();
        }
    }

    // Taps

    pub fn tap(&mut self, act: Act, began: Instant) {
        self.demo.menu = false;
        let demo = &mut self.demo;
        match act {
            Act::Launch(id) => drop(self.launch(&id)),
            Act::Answer(question, answer) => self.answer(question, answer),
            Act::Go(page) => self.go(page),
            Act::Back => self.back(),
            Act::Count => {
                demo.count += 1;
                let text = format!("count is {}", demo.count);
                self.journal.log(DEMO, self.now, "D", &text);
            }
            Act::Load => demo.loading = Some(self.now + LOADING),
            Act::WiFi => demo.wifi = !demo.wifi,
            Act::Edit(name) => demo.editing = Some(name),
            Act::Choose(row) => demo.chosen = Some(row),
            Act::Focus(input) => (self.focus, self.all_selected) = (Some(input), false),
            Act::DoubleTap => demo.tap_twice(began, self.now),
            Act::Menu(done) => demo.photo = Some(done),
            Act::Next | Act::Create => self.continue_sign_up(),
            Act::Agree => demo.agreed = !demo.agreed,
            Act::Bluetooth => self.bluetooth = !self.bluetooth,
            Act::Wlan => self.wlan = !self.wlan,
            Act::Crash => self.crash(SHOP),
            Act::Freeze => self.frozen = Some(self.now + FROZEN),
            Act::Photo | Act::Parcel | Act::Nothing => {}
        }
    }

    fn go(&mut self, page: Page) {
        self.leave();
        self.demo.page = page;
    }

    fn continue_sign_up(&mut self) {
        if self.demo.page == Page::Profile {
            let name = self.demo.text(Input::DisplayName).to_owned();
            self.demo.welcome = self.demo.agreed.then_some(name);
            return;
        }
        self.demo.complains = self.demo.text(Input::Email).is_empty();
        if !self.demo.complains {
            self.go(Page::Profile);
        }
    }

    // Buttons

    pub fn home(&mut self) {
        let last = self.home_pressed.replace(self.now);
        if self.locked {
            return;
        }
        let twice = last.is_some_and(|last| self.now - last <= DOUBLE_PRESS);
        match twice && !self.android {
            true => self.show(Front::Switcher),
            false => self.show(Front::Home),
        }
    }

    pub fn switcher(&mut self) {
        if !self.locked {
            self.show(Front::Switcher);
        }
    }

    pub fn lock(&mut self) {
        self.leave();
        self.locked = true;
    }

    pub fn back(&mut self) {
        if self.locked {
            return;
        }
        if let Some(id) = self.question().map(|asked| asked.id) {
            return self.answer(id, false);
        }
        if std::mem::take(&mut self.demo.menu) {
            return;
        }
        match self.demo.page.parent() {
            Some(page) if self.is_front(DEMO) => self.go(page),
            _ => self.show(Front::Home),
        }
    }

    // Text

    /// An iPhone does not tell its fields apart.
    pub fn kind(&self, input: Input) -> Field {
        match self.android {
            true => input.field(),
            false => Field::Set,
        }
    }

    /// At the cursor, which is always at the end. False: no field has the focus.
    pub fn insert(&mut self, text: &str) -> bool {
        let Some(input) = self.focus else {
            return false;
        };
        let before = match std::mem::take(&mut self.all_selected) {
            true => "",
            false => self.demo.text(input),
        };
        let text = input.keeps(&format!("{before}{text}"));
        self.demo.texts.insert(input, text);
        true
    }

    pub fn delete(&mut self) {
        let all = std::mem::take(&mut self.all_selected);
        if let Some(text) = self.focus.and_then(|input| self.demo.texts.get_mut(&input)) {
            match all {
                true => text.clear(),
                false => drop(text.pop()),
            }
        }
    }

    /// The Return key. False: no field has the focus.
    pub fn submit(&mut self) -> bool {
        match self.focus {
            None => return false,
            Some(Input::Email | Input::NewPassword | Input::DisplayName) => self.continue_sign_up(),
            Some(_) => self.demo.submits += 1,
        }
        true
    }
}
