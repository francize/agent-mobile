//! What the simulated phone makes of a finger: taps, long presses, scrolling and strokes.

use std::time::Duration;

use tokio::time::Instant;

use super::pages::{LIST, LIST_END, PAPER, Page};
use super::screen::{Act, Point, covers};
use super::world::{DEMO, Demo, World};

const LONG_PRESS: Duration = Duration::from_millis(500);
/// From the end of the first tap to the start of the second.
const DOUBLE_TAP: Duration = Duration::from_millis(300);
/// A finger that moved less has not moved.
const SLOP: f64 = 0.015;
/// How far up the lock screen goes away.
const UNLOCK: f64 = 0.3;
/// As many as the page "Strokes" can show.
const STROKES: usize = 20;

#[derive(Debug)]
pub(super) struct Finger {
    start: Point,
    at: Point,
    began: Instant,
    moved: bool,
    held: bool,
    /// What it was put on is no longer there, and nothing else gets the rest of its way.
    cut_off: bool,
    /// Of the thing it was put on.
    act: Option<Act>,
    /// Where the list was, for a finger on the list.
    scroll: Option<f64>,
    /// For a finger on the paper.
    path: Option<Vec<Point>>,
}

impl Finger {
    /// When it becomes a long press.
    pub fn long_press(&self) -> Option<Instant> {
        let takes_it = matches!(self.act, Some(Act::Photo | Act::Parcel));
        let waits = !self.moved && !self.held && !self.cut_off;
        (takes_it && waits).then(|| self.began + LONG_PRESS)
    }
}

impl World {
    pub fn touch(&mut self, contact: bool, at: Point) {
        if self.finger.is_some() {
            self.drag(at);
        } else if contact {
            self.put_down(at);
        }
        if !contact {
            self.lift();
        }
    }

    fn put_down(&mut self, at: Point) {
        let seen = self.is_front(DEMO) && !self.is_covered();
        let on = |page, area| seen && self.demo.page == page && covers(area, at);
        self.finger = Some(Finger {
            start: at,
            at,
            began: self.now,
            moved: false,
            held: false,
            cut_off: false,
            act: self.screen().act(at),
            scroll: on(Page::List, LIST).then_some(self.demo.scroll),
            path: on(Page::Drawing, PAPER).then(|| vec![at]),
        });
    }

    fn drag(&mut self, at: Point) {
        let Some(finger) = &mut self.finger else {
            return;
        };
        if finger.at == at || finger.cut_off {
            return;
        }
        finger.at = at;
        let (across, down) = (at.0 - finger.start.0, at.1 - finger.start.1);
        finger.moved |= across.hypot(down) > SLOP;
        if let Some(path) = &mut finger.path {
            path.push(at);
        }
        if let Some(scroll) = finger.scroll.filter(|_| finger.moved) {
            self.demo.scroll = (scroll - down).clamp(0.0, LIST_END);
        }
    }

    /// No tap comes of it any more. What it has drawn stays.
    pub fn cut_off(&mut self) {
        let Some(finger) = &mut self.finger else {
            return;
        };
        finger.cut_off = true;
        if let Some(path) = finger.path.take() {
            self.demo.note(path);
        }
    }

    pub fn cancel(&mut self) {
        self.cut_off();
        self.finger = None;
    }

    /// Nobody is there any more who could lift anything.
    pub fn let_go(&mut self) {
        self.cancel();
        self.keys.clear();
    }

    pub fn long_press(&mut self) {
        if let Some(finger) = &mut self.finger {
            finger.held = true;
            self.demo.menu = finger.act == Some(Act::Photo);
        }
    }

    fn lift(&mut self) {
        let Some(finger) = self.finger.take().filter(|finger| !finger.cut_off) else {
            return;
        };
        if self.locked {
            self.locked = finger.start.1 - finger.at.1 < UNLOCK;
        } else if let Some(path) = finger.path {
            self.demo.note(path);
        } else if finger.held {
            let carries = finger.act == Some(Act::Parcel);
            self.demo.delivered |= carries && self.screen().is_over("box", finger.at);
        } else if !finger.moved {
            // Something else may have come under the finger.
            let under = self.screen().act(finger.at);
            if let Some(act) = under.filter(|act| finger.act.as_ref() == Some(act)) {
                self.tap(act, finger.began);
            }
        }
    }
}

impl Demo {
    fn note(&mut self, path: Vec<Point>) {
        self.strokes.push_back(path);
        if self.strokes.len() > STROKES {
            self.strokes.pop_front();
        }
    }

    pub fn tap_twice(&mut self, began: Instant, now: Instant) {
        let quick = |last: Instant| began - last <= DOUBLE_TAP;
        match self.last_tap.take().is_some_and(quick) {
            true => self.double_taps += 1,
            false => self.last_tap = Some(now),
        }
    }
}
