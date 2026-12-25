//! What on the screen a finger can scroll, and the way it takes for that.

use std::collections::HashMap;

use mirror_input::{Area, Role, Tree};
use serde::Deserialize;

use crate::agent::find::Place;
use crate::agent::observe::{STILL, Screen, same_line, visible};
use crate::agent::path::Point;

/// Which part of the content is to come into view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Show {
    Below,
    Above,
    Left,
    Right,
}

/// From, to.
pub type Span = (f64, f64);

impl Show {
    fn is_sideways(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    /// Towards larger numbers.
    pub fn is_ahead(self) -> bool {
        matches!(self, Self::Below | Self::Right)
    }

    pub fn opposite(self) -> &'static str {
        match self {
            Self::Below => "above",
            Self::Above => "below",
            Self::Left => "right",
            Self::Right => "left",
        }
    }

    pub fn along(self, Area(left, top, right, bottom): Area) -> Span {
        match self.is_sideways() {
            true => (left, right),
            false => (top, bottom),
        }
    }

    fn across(self, Area(left, top, right, bottom): Area) -> Span {
        match self.is_sideways() {
            true => (top, bottom),
            false => (left, right),
        }
    }

    /// Where a point is in this direction.
    pub fn at(self, (x, y): Point) -> f64 {
        if self.is_sideways() { x } else { y }
    }

    fn point(self, along: f64, across: f64) -> Point {
        match self.is_sideways() {
            true => (along, across),
            false => (across, along),
        }
    }

    /// Closer to the edge of the picture, a finger belongs to the phone and not to the app. That is a length on the
    /// glass, so it is more of a picture that is only half as high. On an iPhone 14 Plus in landscape, a finger from
    /// 0.09 pulled the notifications down.
    fn edges(self, landscape: bool) -> Span {
        match (self.is_sideways(), landscape) {
            (true, _) => (0.1, 0.9),
            (false, false) => (0.06, 0.95),
            (false, true) => (0.13, 0.89),
        }
    }
}

/// Shorter ones are not worth a finger.
const SHORTEST: f64 = 0.1;
/// Lies on top of what scrolls. Anything longer is a page.
const BAR: f64 = 0.3;
/// Kept free at both ends of the way, so that something of the last screen stays in view.
const MARGIN: f64 = 0.08;
/// Less of a control than this is hard to hit.
const SLIVER: f64 = 0.03;

/// Where across the content the finger goes.
pub const MIDDLE: f64 = 0.5;
/// For the second try, when something in the middle took the finger for itself.
pub const ASIDE: f64 = 0.25;

pub struct Track {
    pub from: Point,
    pub to: Point,
    /// The node that scrolls.
    pub scroller: usize,
    /// The part of the picture that it takes.
    pub area: Area,
    /// What no bar covers.
    clear: Span,
    /// Across the way of the finger.
    lane: f64,
    pub show: Show,
}

/// Whether a finger can get at a control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sight {
    Free,
    /// Hardly any of it, where the content comes in.
    Sliver,
    /// Its text is there, but only in a longer number.
    InNumber,
    UnderBar,
}

impl Track {
    /// `None`: nothing says that it scrolls.
    pub fn find(tree: &Tree, show: Show, lane: f64) -> Option<Self> {
        let scroller = scroller(tree, show)?;
        let area = visible(tree.nodes[scroller].area);
        let (left, right) = show.across(area);
        let lane = left + (right - left) * lane;
        let edges = show.edges(tree.landscape);
        // Closer to the edge a finger can tap, but not start to scroll.
        let away = |clear: Span| (clear.0.max(edges.0), clear.1.min(edges.1));
        let length = |(start, end): Span| end - start;
        // Not every node that looks like a bar is one, but a finger on the keyboard types.
        let mut clear = clear(tree, scroller, show, lane, BAR);
        if length(away(clear)) < SHORTEST {
            clear = self::clear(tree, scroller, show, lane, 0.0);
        }
        let free = away(clear);
        let length = length(free);
        if length < SHORTEST {
            return None;
        }
        let near = show.point(free.0 + length * MARGIN, lane);
        let far = show.point(free.1 - length * MARGIN, lane);
        let (from, to) = match show.is_ahead() {
            true => (far, near),
            false => (near, far),
        };
        Some(Self {
            from,
            to,
            scroller,
            area,
            clear,
            lane,
            show,
        })
    }

    /// `place` is on the same screen.
    pub fn sight(&self, tree: &Tree, place: &Place) -> Sight {
        // The bars themselves are fine as they are.
        if !inside(tree, self.scroller)[place.node] {
            return Sight::Free;
        }
        let at = self.show.at(place.at);
        if !(self.clear.0..=self.clear.1).contains(&at) {
            return Sight::UnderBar;
        }
        let (start, end) = self.show.along(place.area);
        let is_cut = match self.show.is_ahead() {
            true => end >= self.clear.1 - STILL,
            false => start <= self.clear.0 + STILL,
        };
        let length = end.min(self.clear.1) - start.max(self.clear.0);
        match is_cut && length < SLIVER {
            true => Sight::Sliver,
            false => Sight::Free,
        }
    }

    /// Something in the way of the finger that is no part of the content and no bar at its end,
    /// such as a dialog. The control that names it.
    pub fn obstacle(&self, screen: &Screen) -> Option<usize> {
        let nodes = &screen.tree.nodes;
        let content = inside(screen.tree, self.scroller);
        let (a, b) = (self.show.at(self.from), self.show.at(self.to));
        let way = (a.min(b), a.max(b));
        let lies_there = |&index: &usize| {
            let area = visible(nodes[index].area);
            let ((start, end), (left, right)) = (self.show.along(area), self.show.across(area));
            let crosses = start < way.1 && end > way.0 && left <= self.lane && self.lane <= right;
            // Whether a whole page is on top is not for sure, but then what it shows is as well.
            let is_page = self.fills(area);
            crosses && !area.is_empty() && !is_page && !content[index]
        };
        let name = |index: usize| {
            let held = inside(screen.tree, index);
            let is_of_it = |&control: &usize| {
                let one = &screen.controls[control];
                (one.node == index || held[one.node]) && !one.label.is_empty()
            };
            (0..screen.controls.len()).find(is_of_it)
        };
        // What comes later in the tree is on top.
        let mut all = (self.scroller + 1..nodes.len()).filter(lies_there);
        all.find_map(name)
    }

    /// It reaches from one end of what scrolls to the other, or beyond.
    pub fn fills(&self, area: Area) -> bool {
        let (start, end) = self.show.along(visible(area));
        let whole = self.show.along(self.area);
        start <= whole.0 + STILL && end >= whole.1 - STILL
    }
}

/// Under the middle of the picture the longest in this direction, and of equal ones the inner
/// one. Otherwise the largest.
fn scroller(tree: &Tree, show: Show) -> Option<usize> {
    let length = |(from, to): Span| to - from;
    let area = |node: usize| visible(tree.nodes[node].area);
    let all = (0..tree.nodes.len()).filter(|&node| tree.nodes[node].scrollable);
    let mut all: Vec<usize> = all
        .filter(|&node| length(show.along(area(node))) >= SHORTEST)
        .collect();
    if show.is_sideways() {
        // A finger that goes sideways over the rows of a list can delete one.
        all.retain(|&node| !is_column(tree, node));
    }
    if show.is_sideways() && all.iter().any(|&node| is_row(tree, node)) {
        all.retain(|&node| is_row(tree, node));
    }
    let middle = |&node: &usize| {
        let Area(left, top, right, bottom) = area(node);
        (left..=right).contains(&0.5) && (top..=bottom).contains(&0.5)
    };
    let hundredths = |node: usize| (length(show.along(area(node))) * 100.0).round() as i64;
    let under = all.iter().copied().filter(middle);
    let size = |node: usize| length(show.along(area(node))) * length(show.across(area(node)));
    under
        .max_by_key(|&node| hundredths(node))
        .or_else(|| all.into_iter().max_by(|&a, &b| size(a).total_cmp(&size(b))))
}

/// What it holds stands side by side.
fn is_row(tree: &Tree, node: usize) -> bool {
    let held = tree.nodes.iter().filter(|one| one.parent == Some(node));
    let mut held = held
        .map(|one| visible(one.area))
        .filter(|area| !area.is_empty());
    let (Some(first), Some(second)) = (held.next(), held.next()) else {
        return false;
    };
    same_line(first, second) && held.all(|area| same_line(first, area))
}

/// What it holds stands one above the other, or rows inside it do. A page that is alone in it
/// can go either way, whatever is on it.
fn is_column(tree: &Tree, node: usize) -> bool {
    let height = |area: Area| area.3 - area.1;
    let half = height(visible(tree.nodes[node].area)) / 2.0;
    let mut within = vec![false; tree.nodes.len()];
    let mut groups: HashMap<usize, Vec<Area>> = HashMap::new();
    for index in node + 1..tree.nodes.len() {
        let (one, Some(parent)) = (&tree.nodes[index], tree.nodes[index].parent) else {
            continue;
        };
        // What scrolls inside it has rows of its own.
        within[index] = parent == node || within[parent] && !tree.nodes[parent].scrollable;
        let area = visible(one.area);
        let is_row = parent == node || one.role == Role::Cell;
        // An iPhone also has the scroll bar there, beside all of the rows.
        if within[index] && is_row && !area.is_empty() && height(area) < half {
            groups.entry(parent).or_default().push(area);
        }
    }
    groups.values().any(|group| {
        let is_alone = |&&area: &&Area| {
            let beside = group.iter().filter(|other| same_line(area, **other));
            beside.count() == 1
        };
        group.iter().filter(is_alone).count() >= 2
    })
}

/// For each node whether it lies in this one.
pub fn inside(tree: &Tree, node: usize) -> Vec<bool> {
    let mut all = vec![false; tree.nodes.len()];
    for index in node + 1..all.len() {
        let parent = tree.nodes[index].parent.filter(|&parent| parent < index);
        all[index] = parent.is_some_and(|parent| parent == node || all[parent]);
    }
    all
}

/// Without the keyboard and the bars at both ends. A bar need not react to a finger to be in
/// its way.
fn clear(tree: &Tree, scroller: usize, show: Show, lane: f64, longest_bar: f64) -> Span {
    let content = inside(tree, scroller);
    let bar = |index: usize| {
        let node = &tree.nodes[index];
        let area = visible(node.area);
        let (across, along) = (show.across(area), show.along(area));
        let is_bar = node.role == Role::Keyboard || along.1 - along.0 <= longest_bar;
        let is_here = (across.0..=across.1).contains(&lane) && !area.is_empty();
        (is_here && is_bar && !content[index]).then_some(along)
    };
    // What comes later in the tree is on top.
    let bars: Vec<Span> = (scroller + 1..tree.nodes.len()).filter_map(bar).collect();
    let mut clear = show.along(visible(tree.nodes[scroller].area));
    let edges = show.edges(tree.landscape);
    // One bar can lie next to another.
    loop {
        let last = clear;
        for &(start, end) in &bars {
            if start <= clear.0.max(edges.0) + STILL && end > clear.0 {
                clear.0 = end;
            }
            if end >= clear.1.min(edges.1) - STILL && start < clear.1 {
                clear.1 = start;
            }
        }
        if clear == last || clear.1 <= clear.0 {
            return clear;
        }
    }
}

#[cfg(test)]
#[path = "track_tests.rs"]
mod tests;
