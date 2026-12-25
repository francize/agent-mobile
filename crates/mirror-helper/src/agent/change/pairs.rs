//! Which control of the new screen was which of the old one. Only what is in the picture.
//!
//! A pair is sure when something names the control, and nothing else fits as well:
//! 1. its text, its first text or its id, when only one control on each screen has it,
//! 2. its row, when the text next to it, or the first text of its cell, is in a sure pair,
//! 3. its place next to a sure pair, when it moved as that did. There it may have another text
//!    now, or be one of several with the same text, if there are as many as before.
//!
//! What is left with the same text becomes a pair too, or it would seem to come and to go. But
//! it may belong to another row, so nobody can tell from it what changed.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;

use mirror_input::{Area, Role};

use super::super::observe::{Bands, STILL, Screen, is_plain, same_line, visible};
use super::{is_still, same_words};

/// With fewer controls than this without a counterpart, it is still the same page.
const ANOTHER_PAGE: usize = 5;
/// Anything wider is a row, not something in a row.
const NARROW: f64 = 0.4;

const OLD: usize = 0;
const NEW: usize = 1;

pub struct Pair {
    pub old: usize,
    pub new: usize,
    /// False: another control looks the same, and this may be that one.
    pub sure: bool,
}

pub struct Pairs {
    /// In the order of the old screen.
    pub same: Vec<Pair>,
    pub went: Vec<usize>,
    pub came: Vec<usize>,
}

impl Pairs {
    /// `ticking`: controls of the old screen with a text that changes by itself.
    pub fn after_an_action(old: &Screen, new: &Screen, ticking: &HashSet<usize>) -> Self {
        let mut matching = Matching::new(old, new);
        matching.by_place(ticking, |_, _| true);
        matching.run(false)
    }

    /// Nothing was done between the two. A number is then the one that was in its place, on
    /// however much of the page they run.
    pub fn without_an_action(old: &Screen, new: &Screen) -> Self {
        Matching::new(old, new).run(true)
    }

    pub fn are_of_another_page(&self) -> bool {
        self.came.len().max(self.went.len()) >= ANOTHER_PAGE
    }
}

/// Id, role and text.
type Key<'a> = (Option<&'a str>, Role, &'a str);
/// Of the old and of the new screen, each in its order.
type Group = [Vec<usize>; 2];

/// What tells the row of a control, if anything does.
#[derive(Clone, Copy, Default)]
struct Row {
    /// The node next to it or above it.
    beside: Option<usize>,
    /// The control with the text on the same line.
    line: Option<usize>,
    /// The control with the first text of the same cell.
    cell: Option<usize>,
}

/// For every control what is before it and what is after it.
type Around<T> = Vec<[Option<T>; 2]>;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Bound {
    /// A sure pair, by its old control.
    Pair(usize),
    /// A text that is not on the other screen.
    New,
}

struct Matching<'a> {
    screens: [&'a Screen<'a>; 2],
    areas: [Vec<Area>; 2],
    seen: Group,
    /// For every control the one on the other screen, and whether that is sure.
    partners: [Vec<Option<(usize, bool)>>; 2],
}

impl<'a> Matching<'a> {
    fn new(old: &'a Screen<'a>, new: &'a Screen<'a>) -> Self {
        let screens = [old, new];
        let areas = screens.map(|screen| {
            let all = 0..screen.controls.len();
            all.map(|one| screen.area(one)).collect::<Vec<Area>>()
        });
        let seen = |areas: &Vec<Area>| {
            let all = 0..areas.len();
            all.filter(|&one| !areas[one].is_empty()).collect()
        };
        Self {
            screens,
            seen: areas.each_ref().map(seen),
            areas,
            partners: screens.map(|screen| vec![None; screen.controls.len()]),
        }
    }

    fn run(mut self, by_itself: bool) -> Pairs {
        let ticking = self.count_sure();
        self.by_name();
        self.doubt();
        let rows = [OLD, NEW].map(|side| self.rows(side));
        self.by_row(&rows);
        let new_texts = [OLD, NEW].map(|side| self.with_a_new_text(side));
        // More is new than known. Then what is in the same place is a coincidence.
        let known = self.count_sure().saturating_sub(ticking);
        let mut both = new_texts.iter().map(HashSet::len);
        let another_page = both.any(|new| new >= ANOTHER_PAGE && new > known);
        let screens = self.screens;
        let same_number = |old: usize, new: usize| {
            let [was, is] = [&screens[OLD].controls[old], &screens[NEW].controls[new]];
            by_itself && same_words(&was.label, &is.label)
        };
        self.by_place(&new_texts[OLD], |old, new| {
            new_texts[NEW].contains(&new) && (!another_page || same_number(old, new))
        });
        self.by_row(&rows);
        if !another_page {
            self.by_order();
        }
        self.by_text(&rows);
        if !another_page {
            self.by_place(&self.open(OLD).collect(), |_, _| true);
        }
        self.result()
    }

    fn result(self) -> Pairs {
        let pair = |old: usize| {
            let (new, sure) = self.partners[OLD][old]?;
            Some(Pair { old, new, sure })
        };
        Pairs {
            same: self.seen[OLD].iter().filter_map(|&old| pair(old)).collect(),
            went: self.open(OLD).collect(),
            came: self.open(NEW).collect(),
        }
    }

    fn by_name(&mut self) {
        let is_name = |key: &Key| !key.2.is_empty() || key.1 == Role::Keyboard;
        let texts = self.groups(|side, one| Some(self.key(side, one)).filter(is_name));
        self.join_the_only_ones(&texts);
        let first_texts = self.groups(|side, one| {
            let &first = self.screens[side].controls[one].texts.first()?;
            let (id, role, _) = self.key(side, one);
            Some((id, role, self.screens[side].folded(first))).filter(is_name)
        });
        self.join_the_only_ones(&first_texts);
        let ids = self.groups(|side, one| {
            let (id, role, _) = self.key(side, one);
            Some((id?, role))
        });
        self.join_the_only_ones(&ids);
    }

    fn join_the_only_ones(&mut self, groups: &[Group]) {
        for [old, new] in groups {
            if let (&[old], &[new]) = (&old[..], &new[..]) {
                self.join(old, new, true);
            }
        }
    }

    fn by_row(&mut self, rows: &[Vec<Row>; 2]) {
        let tells: [fn(&Row) -> Option<usize>; 2] = [|row| row.line, |row| row.cell];
        for tells in tells {
            let groups = self.groups(|side, one| {
                let row = self.pair(side, tells(&rows[side][one])?)?;
                Some((self.open_key(side, one)?, row))
            });
            for [old, new] in groups.iter().filter(|[old, new]| old.len() == new.len()) {
                self.join_all(old, new, true);
            }
        }
    }

    fn rows(&self, side: usize) -> Vec<Row> {
        let screen = self.screens[side];
        let nodes = screen.tree.nodes.iter().enumerate();
        let mut first_texts: HashMap<usize, usize> = HashMap::new();
        for (index, _) in nodes.filter(|(_, node)| is_plain(node.role)) {
            let cell = screen.cell(index).filter(|&cell| cell != index);
            if let Some(cell) = cell.filter(|_| !screen.folded(index).is_empty()) {
                first_texts.entry(cell).or_insert(index);
            }
        }
        let mut rows = vec![Row::default(); screen.controls.len()];
        for one in self.open(side) {
            let node = screen.controls[one].node;
            let cell = screen.cell(node).filter(|&cell| cell != node);
            let area = self.area(side, one);
            let beside = screen.beside_node(one);
            let in_line = |&text: &usize| {
                same_line(area, visible(screen.tree.nodes[text].area))
                    && (cell.is_none() || screen.cell(text) == cell)
            };
            let owner = |text: usize| screen.owner(text).filter(|&owner| owner != one);
            rows[one] = Row {
                beside,
                line: beside.filter(in_line).and_then(owner),
                cell: cell
                    .and_then(|cell| first_texts.get(&cell).copied())
                    .and_then(owner),
            };
        }
        rows
    }

    /// Those with a text that no open control on the other screen has.
    fn with_a_new_text(&self, side: usize) -> HashSet<usize> {
        let other = OLD + NEW - side;
        let known: HashSet<Key> = self.open(other).map(|one| self.key(other, one)).collect();
        self.open(side)
            .filter(|&one| !known.contains(&self.key(side, one)))
            .collect()
    }

    /// Finds each of these where it is expected with another text, next to the same pair as
    /// before.
    fn by_place(&mut self, which_ones: &HashSet<usize>, may: impl Fn(usize, usize) -> bool) {
        let around = [OLD, NEW].map(|side| self.around(side, |one| self.pair(side, one)));
        let mut lines = vec![Vec::new(); Bands::COUNT];
        for new in self.open(NEW) {
            for line in Bands::span(self.area(NEW, new)) {
                lines[line].push(new);
            }
        }
        let open = self.open(OLD).filter(|old| which_ones.contains(old));
        for old in open.collect::<Vec<usize>>() {
            let from = self.area(OLD, old);
            let neighbours = around[OLD][old].iter().enumerate();
            let places = neighbours.flat_map(|(which, &pair)| {
                let moved = Some(self.moved_like(pair, from)).filter(|&place| place != from);
                let places = moved.into_iter().chain([from]);
                places.map(move |place| (which, pair, place))
            });
            let there = |(which, pair, place): (usize, Option<usize>, Area)| {
                let near = lines[Bands::span(place)].iter().flatten().copied();
                let fits = |&new: &usize| {
                    self.is_open(NEW, new)
                        && is_in_place(place, self.area(NEW, new))
                        && around[NEW][new][which] == pair
                        && self.has_another_text(old, new)
                        && may(old, new)
                };
                near.filter(fits).min()
            };
            if let Some(new) = places.into_iter().find_map(there) {
                self.join(old, new, true);
            }
        }
    }

    fn has_another_text(&self, old: usize, new: usize) -> bool {
        let (was, is) = (self.open_key(OLD, old), self.open_key(NEW, new));
        was.zip(is).is_some_and(|(was, is)| {
            let (same_id, same_role) = (was.0 == is.0, was.1 == is.1);
            same_id && same_role && was.2 != is.2
        })
    }

    /// As many with the same text as before, right after or right before the same pair.
    fn by_order(&mut self) {
        for which in [0, 1] {
            let new_texts = [OLD, NEW].map(|side| self.with_a_new_text(side));
            let bound = |side: usize, one: usize| {
                let is_new = new_texts[side].contains(&one) && !self.key(side, one).2.is_empty();
                let pair = self.pair(side, one).map(Bound::Pair);
                pair.or_else(|| is_new.then_some(Bound::New))
            };
            let around = [OLD, NEW].map(|side| self.around(side, |one| bound(side, one)));
            let groups = self.groups(|side, one| {
                let next_to = around[side][one][which];
                let next_to = Some(next_to).filter(|&it| it != Some(Bound::New))?;
                Some((self.open_key(side, one)?, next_to))
            });
            for [old, new] in groups.iter().filter(|[old, new]| old.len() == new.len()) {
                if self.stays(&around, which, old, new) {
                    self.join_all(old, new, true);
                }
            }
        }
    }

    /// Nothing says that these are others than before, and they moved as what is around them.
    fn stays(
        &self,
        around: &[Around<Bound>; 2],
        which: usize,
        old: &[usize],
        new: &[usize],
    ) -> bool {
        let ends = [(old[0], new[0]), (old[old.len() - 1], new[new.len() - 1])];
        let bounds = [0, 1].map(|which| {
            let (old, new) = ends[which];
            (around[OLD][old][which], around[NEW][new][which])
        });
        let is_known = matches!(bounds[which].0, Some(Bound::Pair(_)));
        let fits = match bounds[1 - which] {
            (None, _) | (_, None) => true,
            (Some(Bound::New), Some(Bound::New)) => is_known,
            (was, is) => was == is,
        };
        let pair = |which: usize| match bounds[which] {
            (Some(Bound::Pair(was)), Some(Bound::Pair(is))) if was == is => Some(was),
            _ => None,
        };
        let follows = |which: usize| {
            let (old, new) = ends[which];
            let place = self.moved_like(pair(which), self.area(OLD, old));
            is_in_place(place, self.area(NEW, new))
        };
        let pairs = [0, 1].map(pair);
        fits && match pairs {
            [None, None] => follows(0),
            pairs => (0..2).any(|which| pairs[which].is_some() && follows(which)),
        }
    }

    /// The same text for a person. Those that are where they were come first.
    fn by_text(&mut self, rows: &[Vec<Row>; 2]) {
        for still in [true, false] {
            let groups = self.groups(|side, one| {
                let beside = rows[side][one].beside;
                let beside = beside.map(|node| self.screens[side].folded(node));
                let Area(left, top, right, bottom) = self.area(side, one);
                let place = [left, top, right, bottom].map(|edge| (edge / STILL).round() as i64);
                Some((self.open_key(side, one)?, beside, still.then_some(place)))
            });
            for [old, new] in &groups {
                self.join_all(old, new, false);
            }
        }
    }

    /// “Like” may be on each screen only once and still be that of two cards. That is so when
    /// it moved, and the text before it on each screen is nowhere before it on the other one.
    fn doubt(&mut self) {
        let new_texts = [OLD, NEW].map(|side| self.with_a_new_text(side));
        let texts = [OLD, NEW].map(|side| self.text_before(side));
        let named: Vec<(usize, usize)> = self.seen[OLD]
            .iter()
            .filter_map(|&old| Some((old, self.partners[OLD][old]?.0)))
            .collect();
        for (old, new) in named {
            let (from, to) = (self.area(OLD, old), self.area(NEW, new));
            let (Some(was), Some(is)) = (texts[OLD][old], texts[NEW][new]) else {
                continue;
            };
            let is_before = |side: usize, text: usize, one: usize| match self.partners[side][text] {
                Some((other, _)) => other < one,
                None => !new_texts[side].contains(&text),
            };
            let same_card = is_before(OLD, was, new) || is_before(NEW, is, old);
            if from.2 - from.0 <= NARROW && !is_still(from, to) && !same_card {
                self.partners[OLD][old] = Some((new, false));
                self.partners[NEW][new] = Some((old, false));
            }
        }
    }

    /// For every control the nearest one before it that only says something.
    fn text_before(&self, side: usize) -> Vec<Option<usize>> {
        let controls = &self.screens[side].controls;
        let mut texts = vec![None; controls.len()];
        let mut last = None;
        for &one in &self.seen[side] {
            texts[one] = last;
            let is_text = is_plain(controls[one].role) && !controls[one].label.is_empty();
            last = is_text.then_some(one).or(last);
        }
        texts
    }

    /// What is right before and right after every control, among those that `bound` knows.
    fn around<T: Copy>(&self, side: usize, bound: impl Fn(usize) -> Option<T>) -> Around<T> {
        let mut around = vec![[None; 2]; self.screens[side].controls.len()];
        let mut last = None;
        for &one in &self.seen[side] {
            around[one][0] = last;
            last = bound(one).or(last);
        }
        last = None;
        for &one in self.seen[side].iter().rev() {
            around[one][1] = last;
            last = bound(one).or(last);
        }
        around
    }

    /// Where this would be now if it moved as the pair did.
    fn moved_like(&self, pair: Option<usize>, area: Area) -> Area {
        let partner = |old: usize| Some((old, self.partners[OLD][old]?.0));
        let Some((old, new)) = pair.and_then(partner) else {
            return area;
        };
        let (from, to) = (self.area(OLD, old), self.area(NEW, new));
        let right = shift((from.0, from.2), (to.0, to.2));
        let down = shift((from.1, from.3), (to.1, to.3));
        Area(area.0 + right, area.1 + down, area.2 + right, area.3 + down)
    }

    fn groups<K: Eq + Hash>(&self, key: impl Fn(usize, usize) -> Option<K>) -> Vec<Group> {
        let mut groups: HashMap<K, Group> = HashMap::new();
        for side in [OLD, NEW] {
            for &one in &self.seen[side] {
                if let Some(key) = key(side, one) {
                    groups.entry(key).or_default()[side].push(one);
                }
            }
        }
        groups.into_values().collect()
    }

    fn join_all(&mut self, old: &[usize], new: &[usize], sure: bool) {
        for (&old, &new) in old.iter().zip(new) {
            self.join(old, new, sure);
        }
    }

    fn join(&mut self, old: usize, new: usize, sure: bool) {
        if self.is_open(OLD, old) && self.is_open(NEW, new) {
            self.partners[OLD][old] = Some((new, sure));
            self.partners[NEW][new] = Some((old, sure));
        }
    }

    /// The sure pair of a control, by its old one.
    fn pair(&self, side: usize, one: usize) -> Option<usize> {
        let (other, _) = self.partners[side][one].filter(|(_, sure)| *sure)?;
        Some(if side == OLD { one } else { other })
    }

    fn count_sure(&self) -> usize {
        let all = self.seen[OLD].iter();
        all.filter(|&&one| self.pair(OLD, one).is_some()).count()
    }

    fn open(&self, side: usize) -> impl Iterator<Item = usize> {
        let all = self.seen[side].iter().copied();
        all.filter(move |&one| self.is_open(side, one))
    }

    fn is_open(&self, side: usize, one: usize) -> bool {
        self.partners[side][one].is_none()
    }

    fn open_key(&self, side: usize, one: usize) -> Option<Key<'a>> {
        self.is_open(side, one).then(|| self.key(side, one))
    }

    fn key(&self, side: usize, one: usize) -> Key<'a> {
        let screen = self.screens[side];
        let control = &screen.controls[one];
        (
            screen.node(one).id.as_deref(),
            control.role,
            &control.folded,
        )
    }

    fn area(&self, side: usize, one: usize) -> Area {
        self.areas[side][one]
    }
}

/// An edge of the picture may have cut one side off, and then the other one tells more.
fn shift(from: (f64, f64), to: (f64, f64)) -> f64 {
    match from.0 <= 0.0 || to.0 <= 0.0 {
        true => to.1 - from.1,
        false => to.0 - from.0,
    }
}

/// They share at least half of the smaller one, in each direction.
pub fn is_in_place(a: Area, b: Area) -> bool {
    let across = a.2.min(b.2) - a.0.max(b.0);
    let narrower = (a.2 - a.0).min(b.2 - b.0);
    same_line(a, b) && across * 2.0 >= narrower
}

#[cfg(test)]
#[path = "pairs_tests.rs"]
mod tests;
