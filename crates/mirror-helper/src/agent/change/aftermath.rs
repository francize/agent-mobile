//! What the actions did, for as long as it may still end by itself: a toast goes away, “Saved” becomes “Ready” again,
//! a banner that was closed comes back. That is no habit of the screen. Taken for one, the same action would seem to do
//! nothing the next time.
//!
//! But an action can also meet something that blinks. What has changed by itself again, with no action that explains
//! it, is not explained by one any more.

use std::collections::{HashMap, HashSet};

use mirror_input::{Area, Role};

use super::super::observe::{Screen, content, one_line};
use super::pairs::{Pairs, is_in_place};
use super::restless::{Restless, kind};
use super::{Slot, changes, is_still};

/// So often it is a habit. Once it may have been slow to load.
const AGAIN: u32 = 2;

/// Of one screen: controls go by their number there.
#[derive(Clone, Default)]
pub struct Aftermath {
    /// What an action changed, and what it was before.
    slots: HashMap<(usize, Slot), Held>,
    /// What an action brought, and whether that is an answer that may go on. Another page is none.
    came: HashMap<usize, bool>,
    /// What an action took away, by role and words, and where it was.
    went: HashMap<(Role, String), Vec<Area>>,
    /// Those of them that have said something else since, without an action. Once is an answer that goes on, such as
    /// “Saving…” and “Saved”. What does so again without standing still in between runs by itself.
    passed: HashSet<usize>,
    /// How often something changed while no action explained it, and whether that was only in its numbers.
    runs: HashMap<(usize, Slot, bool), u32>,
    /// How often something came like that, by role and words.
    blinks: HashMap<(Role, String), u32>,
}

/// What nobody did, and what is no habit all the same.
#[derive(Default)]
pub struct Ended {
    /// On the screen as it is now.
    pub slots: HashSet<(usize, Slot)>,
    pub came: HashSet<usize>,
    /// On the screen before.
    pub went: HashSet<usize>,
}

#[derive(Clone)]
enum Held {
    Text(Option<String>),
    State(bool),
    Place(Area),
}

impl Held {
    fn of(screen: &Screen, control: usize, slot: Slot) -> Self {
        let one = &screen.controls[control];
        match slot {
            Slot::Text(at) => Self::Text(screen.texts(control).nth(at).map(one_line)),
            Slot::Texts => Self::Text(Some(one.label.clone())),
            Slot::Content => Self::Text(content(screen.node(control)).map(Into::into)),
            Slot::State => Self::State(one.checked == Some(true)),
            Slot::Place => Self::Place(screen.area(control)),
        }
    }

    fn is_like(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Text(one), Self::Text(other)) => one == other,
            (Self::State(one), Self::State(other)) => one == other,
            (Self::Place(one), Self::Place(other)) => is_still(*one, *other),
            _ => false,
        }
    }
}

impl Aftermath {
    /// What is known to change anyway, nobody did.
    pub fn after_an_action(
        &self,
        old: &Screen,
        new: &Screen,
        pairs: &Pairs,
        restless: &Restless,
    ) -> Self {
        let mut all = self.passed_on(pairs);
        for pair in pairs.same.iter().filter(|pair| pair.sure) {
            for (slot, only_numbers) in changes(old, new, pair) {
                if !restless.is(pair.old, slot, only_numbers) {
                    let was = Held::of(old, pair.old, slot);
                    all.slots.insert((pair.new, slot), was);
                }
            }
        }
        for &one in &pairs.came {
            all.comes_back(new, one);
        }
        let came = pairs.came.iter().copied();
        let came = came.filter(|&one| !restless.blinks(new, one));
        let is_answer = !pairs.are_of_another_page();
        all.came.extend(came.map(|one| (one, is_answer)));
        if !is_answer {
            all.went.clear();
            all.blinks.clear();
            return all;
        }
        for &one in pairs.went.iter().filter(|&&one| !restless.blinks(old, one)) {
            let places = all.went.entry(kind(old, one)).or_default();
            places.push(old.area(one));
        }
        all
    }

    /// Nothing was done between the two screens.
    pub fn after_a_wait(&self, old: &Screen, new: &Screen, pairs: &Pairs) -> (Self, Ended) {
        let mut all = self.passed_on(pairs);
        let mut ended = Ended::default();
        let mut others = HashSet::new();
        for pair in &pairs.same {
            for (slot, only_numbers) in changes(old, new, pair) {
                others.insert(pair.new);
                if all.ends(new, pair.new, slot, only_numbers) {
                    ended.slots.insert((pair.new, slot));
                }
            }
        }
        all.stood_still_but(&others);
        // As many are another page that was slow to come.
        if pairs.are_of_another_page() {
            return (all, ended);
        }
        let came = pairs.came.iter().copied();
        ended.came = came
            .filter(|&one| all.comes_back(new, one) && !self.is_blinking(new, one))
            .collect();
        let went = pairs.went.iter().copied();
        ended.went = went
            .filter(|&one| self.came.contains_key(&one) && !self.is_blinking(old, one))
            .collect();
        let by_itself = pairs.came.iter().filter(|one| !ended.came.contains(one));
        let kinds: HashSet<_> = by_itself.map(|&one| kind(new, one)).collect();
        for kind in kinds {
            *all.blinks.entry(kind).or_default() += 1;
        }
        (all, ended)
    }

    fn is_blinking(&self, screen: &Screen, control: usize) -> bool {
        let times = self.blinks.get(&kind(screen, control));
        times.is_some_and(|&times| times >= AGAIN)
    }

    /// An answer that stands still has come to its end, and that of the next action may go on as well.
    pub fn stood_still_but(&mut self, others: &HashSet<usize>) {
        self.passed.retain(|one| others.contains(one));
    }

    fn ends(&mut self, screen: &Screen, control: usize, slot: Slot, only_numbers: bool) -> bool {
        let times = self.runs.entry((control, slot, only_numbers)).or_default();
        if *times >= AGAIN {
            return false;
        }
        let was = self.slots.get(&(control, slot));
        let is_back = was.is_some_and(|was| was.is_like(&Held::of(screen, control, slot)));
        // Numbers and places go on for longer than any answer does.
        let is_answer = !only_numbers && slot != Slot::Place;
        let is_ours = was.is_some() || self.came.get(&control) == Some(&true);
        let goes_on = !is_back && is_answer && is_ours && self.passed.insert(control);
        if !goes_on {
            self.slots.remove(&(control, slot));
        }
        if is_back {
            self.passed.remove(&control);
        }
        let ends = is_back || goes_on;
        *times += u32::from(!ends);
        ends
    }

    fn comes_back(&mut self, screen: &Screen, control: usize) -> bool {
        let area = screen.area(control);
        let Some(places) = self.went.get_mut(&kind(screen, control)) else {
            return false;
        };
        let place = places.iter().position(|&place| is_in_place(place, area));
        place.map(|place| places.swap_remove(place)).is_some()
    }

    fn passed_on(&self, pairs: &Pairs) -> Self {
        let sure = pairs.same.iter().filter(|pair| pair.sure);
        let partners: HashMap<usize, usize> = sure.map(|pair| (pair.old, pair.new)).collect();
        let now = |old: &usize| partners.get(old).copied();
        let (slots, came, runs) = (self.slots.iter(), self.came.iter(), self.runs.iter());
        Self {
            slots: slots
                .filter_map(|((control, slot), was)| Some(((now(control)?, *slot), was.clone())))
                .collect(),
            came: came
                .filter_map(|(one, &is_answer)| Some((now(one)?, is_answer)))
                .collect(),
            went: self.went.clone(),
            passed: self.passed.iter().filter_map(now).collect(),
            runs: runs
                .filter_map(|((control, slot, numbers), &times)| {
                    Some(((now(control)?, *slot, *numbers), times))
                })
                .collect(),
            blinks: self.blinks.clone(),
        }
    }
}
