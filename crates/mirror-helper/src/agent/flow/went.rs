//! Whether the content followed the finger, from what the phone tells before and after.

use std::collections::HashMap;

use mirror_input::{Area, Node, Role, Tree};

use super::track::{Track, inside};
use crate::agent::change::without_numbers;
use crate::agent::find::fold;
use crate::agent::observe::{STILL, content, visible};

/// How far the content went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Went {
    Nowhere,
    /// Less than half as far as the finger. The content ends there, or it goes card by card.
    ALittle,
    AllTheWay,
    /// What the phone tells of it is no proof of anything.
    Unclear,
}

impl Track {
    /// Whether the content followed the finger.
    pub fn went(&self, before: &Tree, after: &Tree) -> Went {
        let content = inside(before, self.scroller);
        let is_seen =
            |index: &usize| content[*index] && !visible(before.nodes[*index].area).is_empty();
        let seen = (0..before.nodes.len()).filter(is_seen);
        let (blank, texts): (Vec<usize>, Vec<usize>) =
            seen.partition(|&index| text(&before.nodes[index]).is_empty());
        if let Some(went) = self.of_texts(before, after, &texts) {
            return went;
        }
        // Pictures without a name only tell that they are not where they were.
        let has_moved = |&index: &usize| {
            let one = &before.nodes[index];
            !self.fills(one.area) && !after.nodes.iter().any(|now| is_like(one, now))
        };
        match blank.iter().any(has_moved) {
            true => Went::AllTheWay,
            false => Went::Unclear,
        }
    }

    /// `None`: none of them says anything about it. A clock runs on where it is, and a text that
    /// is there twice does not tell which way it went.
    fn of_texts(&self, before: &Tree, after: &Tree, texts: &[usize]) -> Option<Went> {
        let (old, new) = (Texts::of(before), Texts::of(after));
        let mut ways: Vec<Way> = Vec::new();
        let (mut stayed, mut gone, mut ticked) = (Vec::new(), Vec::new(), 0);
        for &index in texts {
            let one = &before.nodes[index];
            let now = old.only(one).and(new.only(one));
            let way = now.and_then(|now| self.way(one.area, after.nodes[now].area));
            if let Some(way) = way {
                ways.push(way);
                continue;
            }
            let mut like = after.nodes.iter().filter(|now| is_like(one, now));
            let same = |now: &Node| text(now) == text(one);
            match like.next() {
                None => gone.push(index),
                // Longer than what can be seen of it, so it can have moved.
                Some(_) if self.fills(one.area) => {}
                Some(now) if same(now) || like.any(same) => stayed.push(index),
                Some(_) => ticked += 1,
            }
        }
        if !ways.is_empty() {
            return Some(self.furthest(&ways));
        }
        let still = stayed.len() + ticked;
        match (gone.is_empty(), still == 0) {
            (true, true) => None,
            // Rows with nothing but other numbers can be other rows.
            (true, false) if ticked > stayed.len() => Some(Went::Unclear),
            (true, false) => Some(Went::Nowhere),
            // Pages often have the same buttons in the same places.
            (false, false) if self.is_one_thing(before, &gone, &stayed) => Some(Went::Unclear),
            (false, _) => Some(Went::AllTheWay),
        }
    }

    fn furthest(&self, ways: &[Way]) -> Went {
        let finger = (self.show.at(self.from) - self.show.at(self.to)).abs();
        let exact = ways.iter().filter_map(|way| match way {
            Way::Exactly(way) => Some(*way),
            Way::AtLeast => None,
        });
        match exact.reduce(f64::max) {
            Some(way) if way < finger / 2.0 => Went::ALittle,
            _ => Went::AllTheWay,
        }
    }

    /// `None`: not in the direction of the finger.
    fn way(&self, was: Area, is: Area) -> Option<Way> {
        let (was, is) = (self.show.along(was), self.show.along(is));
        let (start, end) = self.show.along(self.area);
        let is_cut = |edge: f64| edge <= start + STILL || edge >= end - STILL;
        let forward = |was: f64, is: f64| {
            if self.show.is_ahead() {
                was - is
            } else {
                is - was
            }
        };
        let edges = [(was.0, is.0), (was.1, is.1)];
        let moved = edges.iter().filter(|(was, is)| forward(*was, *is) > STILL);
        let exact = moved
            .clone()
            .filter(|(was, is)| !is_cut(*was) && !is_cut(*is));
        let exact = exact.map(|(was, is)| forward(*was, *is)).reduce(f64::max);
        let at_least = moved.map(|_| Way::AtLeast).next();
        exact.map(Way::Exactly).or(at_least)
    }

    /// Everything that is gone was one thing, such as a banner. That can as well have changed by
    /// itself.
    fn is_one_thing(&self, tree: &Tree, gone: &[usize], stayed: &[usize]) -> bool {
        let parent = |&node: &usize| tree.nodes[node].parent;
        let around = std::iter::successors(Some(gone[0]), parent);
        let mut around = around.take_while(|&node| node > self.scroller);
        let holds = |node: usize| {
            let held = inside(tree, node);
            let has = |other: &usize| *other == node || held[*other];
            gone.iter().all(has) && !stayed.iter().any(has)
        };
        gone.len() == 1 || around.any(holds)
    }
}

/// How far one thing went.
enum Way {
    Exactly(f64),
    /// Further than can be seen, because it is cut off at an end of what scrolls.
    AtLeast,
}

/// What a node says, or nothing.
fn text(node: &Node) -> String {
    let texts = [Some(node.label.as_str()), content(node)];
    fold(&texts.into_iter().flatten().collect::<Vec<_>>().join(" "))
}

/// Where each text is. `None`: in several places.
struct Texts(HashMap<(Role, String), Option<usize>>);

impl Texts {
    fn of(tree: &Tree) -> Self {
        let mut all = HashMap::new();
        for (index, node) in tree.nodes.iter().enumerate() {
            let text = text(node);
            if text.is_empty() || visible(node.area).is_empty() {
                continue;
            }
            let place = all.entry((node.role, text));
            place.and_modify(|one| *one = None).or_insert(Some(index));
        }
        Self(all)
    }

    fn only(&self, node: &Node) -> Option<usize> {
        self.0.get(&(node.role, text(node))).copied().flatten()
    }
}

/// In the same place with the same words. Numbers may run on, and then the text can grow to
/// one side or to both.
fn is_like(a: &Node, b: &Node) -> bool {
    let (was, is) = (a.area, b.area);
    let near = |a: f64, b: f64| (a - b).abs() < STILL;
    let in_line = near(was.1, is.1) && near(was.3, is.3);
    let in_place = near(was.0, is.0) || near(was.2, is.2) || near(was.center().0, is.center().0);
    in_line
        && in_place
        && a.role == b.role
        && without_numbers(&text(a)) == without_numbers(&text(b))
}

/// Whether nothing happened but that a clock went on.
pub fn is_quiet(before: &Tree, after: &Tree) -> bool {
    let state = |node: &Node| (node.checked, node.enabled, node.focused, node.password);
    let pairs = || before.nodes.iter().zip(&after.nodes);
    before.app == after.app
        && before.landscape == after.landscape
        && before.nodes.len() == after.nodes.len()
        && pairs().all(|(a, b)| is_like(a, b) && state(a) == state(b))
}

#[cfg(test)]
#[path = "went_tests.rs"]
mod tests;
