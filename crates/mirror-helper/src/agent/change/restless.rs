//! What changes on a screen without any action, such as a clock, as far as the readings so far have shown it.
//!
//! What changed once while nobody did anything counts for an action that follows at once. It may also have been
//! something that was slow to load, so it is soon forgotten. What changed again is a habit, and stays known from one
//! reading to the next: calls may follow each other faster than a clock ticks. What only ends that which an action did
//! is none, see `aftermath`.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use mirror_input::{Area, Role, Tree};
use tokio::time::Instant;

use super::super::find::Hit;
use super::super::observe::{Screen, content, is_same};
use super::aftermath::Aftermath;
use super::pairs::{Pair, Pairs, is_in_place};
use super::{
    Change, Slot, changes, compare, differences, front_app, has_time, is_still, without_numbers,
};

/// What stood still for longer has lost its habit. No clock does.
const MEMORY: Duration = Duration::from_secs(2);
/// Nobody can have seen a change and answered it within this.
const AT_ONCE: Duration = Duration::from_millis(300);
/// Every clock has ticked within this.
const TICK: Duration = Duration::from_secs(1);

/// What is known of a screen for as long as nothing is done to it.
#[derive(Clone)]
pub struct Known {
    tree: Tree,
    /// When this was read.
    at: Instant,
    /// The first reading that showed every clock of this one. Nothing was done since.
    since: Instant,
    restless: Restless,
}

impl Known {
    /// A new reading. Nothing was done since the `earlier` one.
    pub fn later(earlier: Option<&Self>, tree: Tree, at: Instant) -> Self {
        let first = (Restless::default(), true);
        let (restless, has_new_time) = earlier.map_or(first, |earlier| {
            let known = &earlier.restless;
            known.after_a_wait(&earlier.tree, &tree, at)
        });
        let watched = earlier.filter(|_| !has_new_time);
        Self {
            tree,
            at,
            since: watched.map_or(at, |earlier| earlier.since),
            restless,
        }
    }

    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    /// What an action did, and what is known then.
    pub fn after_an_action(&self, tree: Tree, hit: Option<&Hit>, at: Instant) -> (Change, Self) {
        let (mut change, restless) = compare(&self.tree, &tree, hit, &self.restless, at);
        change.may_run &= self.at.duration_since(self.since) < TICK;
        let known = Self {
            tree,
            at,
            since: at,
            restless,
        };
        (change, known)
    }
}

/// Something of a control that changed while nobody did anything.
#[derive(Debug, Clone, Copy)]
struct Habit {
    /// Only the numbers did, and then other words there are an effect. The other way round as well: after
    /// “Loading” became “Count 5”, another number is news.
    only_numbers: bool,
    seen: Seen,
}

/// Something that came or went while nobody did anything.
#[derive(Debug, Clone, Copy)]
struct Blink {
    area: Area,
    seen: Seen,
}

#[derive(Debug, Clone, Copy)]
struct Seen {
    /// The reading that showed the last change.
    at: Instant,
    again: bool,
}

impl Seen {
    /// Although nothing changed until `now`.
    fn still_counts(&self, now: Instant) -> bool {
        let time = if self.again { MEMORY } else { AT_ONCE };
        now.duration_since(self.at) <= time
    }
}

/// Of one screen: controls go by their number there.
#[derive(Clone, Default)]
pub struct Restless {
    /// A control and which of its texts.
    slots: HashMap<(usize, Slot), Habit>,
    /// By role and words.
    blinking: HashMap<(Role, String), Vec<Blink>>,
    aftermath: Aftermath,
}

impl Restless {
    pub fn is(&self, control: usize, slot: Slot, only_numbers: bool) -> bool {
        let habit = self.slots.get(&(control, slot));
        habit.is_some_and(|habit| habit.only_numbers == only_numbers)
    }

    /// Controls with a text that changes.
    pub fn ticking(&self) -> impl Iterator<Item = usize> {
        let slots = self.slots.keys();
        let slots = slots.filter(|(_, slot)| !matches!(slot, Slot::Place | Slot::State));
        slots.map(|&(control, _)| control)
    }

    /// Only the same words in the same place. A new line in a chat is an effect, also when one
    /// from somebody else came right before it.
    pub fn blinks(&self, screen: &Screen, control: usize) -> bool {
        let area = screen.area(control);
        let blinks = self.blinking.get(&kind(screen, control));
        blinks.is_some_and(|all| all.iter().any(|one| is_in_place(one.area, area)))
    }

    /// The agent took this control for something that stays, such as a question that was slow to come, or a button
    /// that has said “Loading” before.
    pub fn aimed_at(&self, screen: &Screen, control: usize) -> Self {
        let mut all = self.clone();
        if self.blinks(screen, control) {
            all.blinking.clear();
        }
        all.slots.retain(|&(one, slot), habit| {
            let came_late = !habit.only_numbers && !habit.seen.again && slot != Slot::Place;
            one != control || !came_late
        });
        all
    }

    /// Nothing was done between the two readings. Also whether `now` shows a time that was not there before.
    pub fn after_a_wait(&self, earlier: &Tree, now: &Tree, at: Instant) -> (Self, bool) {
        if is_same(earlier, now) {
            let mut all = self.recent(at);
            all.aftermath.stood_still_but(&HashSet::new());
            return (all, false);
        }
        // Nothing on it is known.
        if front_app(earlier.app.as_ref(), now.app.as_ref()).is_some() {
            return (Self::default(), true);
        }
        let (old, new) = (Screen::of(earlier), Screen::of(now));
        let pairs = Pairs::without_an_action(&old, &new);
        let mut all = self.passed_on(&old, &new, &pairs, at);
        let (aftermath, ended) = self.aftermath.after_a_wait(&old, &new, &pairs);
        all.aftermath = aftermath;
        let once = Seen { at, again: false };
        for pair in &pairs.same {
            let changes = changes(&old, &new, pair).into_iter();
            let is_habit = |(slot, _): &(Slot, bool)| !ended.slots.contains(&(pair.new, *slot));
            for (slot, only_numbers) in changes.filter(is_habit) {
                let habit = Habit {
                    only_numbers,
                    seen: once,
                };
                // What is there already has changed again.
                for one in who_does_so(&new, pair.new, slot) {
                    all.slots.entry((one, slot)).or_insert(habit);
                }
            }
        }
        all.slots.retain(|one, _| !ended.slots.contains(one));
        all.push_up(&pairs.came, at);
        // As many are another page that was slow to come, and nothing that blinks.
        if !pairs.are_of_another_page() {
            let came = pairs.came.iter().filter(|one| !ended.came.contains(one));
            let went = pairs.went.iter().filter(|one| !ended.went.contains(one));
            let came = came.map(|&one| (&new, one));
            for (screen, control) in came.chain(went.map(|&one| (&old, one))) {
                if !all.blinks(screen, control) {
                    all.blink(screen, control, once);
                }
            }
        }
        (all, has_new_time(&old, &new, &pairs))
    }

    pub fn after_an_action(&self, old: &Screen, new: &Screen, pairs: &Pairs, at: Instant) -> Self {
        Self {
            aftermath: self.aftermath.after_an_action(old, new, pairs, self),
            ..self.passed_on(old, new, pairs, at)
        }
    }

    /// The same for the next screen, whatever happened in between.
    fn passed_on(&self, old: &Screen, new: &Screen, pairs: &Pairs, at: Instant) -> Self {
        let sure = pairs.same.iter().filter(|pair| pair.sure);
        let partners: HashMap<usize, usize> = sure.map(|pair| (pair.old, pair.new)).collect();
        let again = Seen { at, again: true };
        let slots = self.slots.iter().filter_map(|(&(control, slot), &habit)| {
            let &now = partners.get(&control)?;
            let seen = match changed((old, control), (new, now), slot) {
                None => Some(habit.seen).filter(|seen| seen.still_counts(at)),
                Some(numbers) => (numbers == habit.only_numbers).then_some(again),
            };
            Some((
                (now, slot),
                Habit {
                    seen: seen?,
                    ..habit
                },
            ))
        });
        let mut all = Self {
            slots: slots.collect(),
            ..self.recent(at)
        };
        all.push_up(&pairs.came, at);
        for (screen, control) in without_partner(old, new, pairs) {
            if self.blinks(screen, control) {
                all.blink(screen, control, again);
            }
        }
        all
    }

    /// The same screen, some time later.
    fn recent(&self, now: Instant) -> Self {
        let mut all = self.clone();
        all.slots.retain(|_, habit| habit.seen.still_counts(now));
        all.blinking.retain(|_, blinks| {
            blinks.retain(|one| one.seen.still_counts(now));
            !blinks.is_empty()
        });
        all
    }

    /// The next line of a log will push up those that have just come too.
    fn push_up(&mut self, came: &[usize], at: Instant) {
        let places = self
            .slots
            .iter()
            .filter(|((_, slot), _)| *slot == Slot::Place);
        let moved = places
            .map(|(_, &habit)| habit)
            .filter(|habit| habit.seen.at == at);
        let Some(moved) = moved.max_by_key(|habit| habit.seen.again) else {
            return;
        };
        let came = came.iter().map(|&new| ((new, Slot::Place), moved));
        self.slots.extend(came);
    }

    fn blink(&mut self, screen: &Screen, control: usize, seen: Seen) {
        let area = screen.area(control);
        let blinks = self.blinking.entry(kind(screen, control)).or_default();
        blinks.retain(|one| !is_in_place(one.area, area));
        blinks.push(Blink { area, seen });
    }
}

pub fn kind(screen: &Screen, control: usize) -> (Role, String) {
    let one = &screen.controls[control];
    (one.role, without_numbers(&one.folded))
}

/// By their words. Another number there is the same one, some time later.
fn has_new_time(old: &Screen, new: &Screen, pairs: &Pairs) -> bool {
    let times = |screen: &Screen, control: usize| -> HashSet<String> {
        let texts = screen.texts(control).chain(content(screen.node(control)));
        let times = texts.filter(|text| has_time(text));
        times.map(without_numbers).collect()
    };
    let came = pairs.came.iter().any(|&one| !times(new, one).is_empty());
    let is_new = |pair: &Pair| !times(new, pair.new).is_subset(&times(old, pair.old));
    came || pairs.same.iter().any(is_new)
}

/// Whom one that changed by itself speaks for. When a dot below a picture is chosen, the next one will be too.
fn who_does_so(screen: &Screen, control: usize, slot: Slot) -> Vec<usize> {
    if slot != Slot::State {
        return vec![control];
    }
    let like_it = kind(screen, control);
    let all = 0..screen.controls.len();
    all.filter(|&one| kind(screen, one) == like_it).collect()
}

/// What came and what went, each on its screen.
fn without_partner<'a>(
    old: &'a Screen<'a>,
    new: &'a Screen<'a>,
    pairs: &'a Pairs,
) -> impl Iterator<Item = (&'a Screen<'a>, usize)> {
    let came = pairs.came.iter().map(move |&one| (new, one));
    came.chain(pairs.went.iter().map(move |&one| (old, one)))
}

/// `None`: it is as it was. Otherwise whether only the numbers in it are others.
fn changed(was: (&Screen, usize), is: (&Screen, usize), slot: Slot) -> Option<bool> {
    if slot == Slot::Place {
        return (!is_still(was.0.area(was.1), is.0.area(is.1))).then_some(false);
    }
    let differences = differences(was.0, was.1, is.0, is.1);
    let one = differences.into_iter().find(|one| one.slot == slot);
    one.map(|one| one.only_numbers)
}

#[cfg(test)]
#[path = "restless_tests.rs"]
mod tests;
