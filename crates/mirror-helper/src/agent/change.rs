//! What is different between two readings of the screen, in words an agent can check.
//!
//! A new row on top of a list is one new row, and what cannot be told for sure is not told:
//! `pairs` says which control is which. What differs without any action, such as a clock, is
//! told but is no effect.

mod aftermath;
mod pairs;
mod restless;

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use mirror_input::{Area, FrontApp, Role, Tree};
use serde_json::{Value, json};
use tokio::time::Instant;

use super::find::Hit;
use super::observe::{GAPS, STILL, Screen, content, one_line, round};
use super::words;
use pairs::{Pair, Pairs};
pub use restless::Known;
use restless::Restless;

const LINES: usize = 10;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Change {
    pub changed: bool,
    /// The most important first. Also what changes by itself, at the end.
    pub what: Vec<String>,
    /// How many did not fit in.
    pub more: usize,
    /// The new state of the control that was hit. Then `what` starts with it.
    pub state: Option<&'static str>,
    /// Where only a picture can tell. Empty when the tree has the answer.
    pub uncovered: Vec<Area>,
    /// One of the readings ended at its limit, so something may have changed unseen.
    pub cut: bool,
    /// Nothing was read at all.
    pub unread: bool,
    /// Only times are others, and nobody has watched them for long enough to know whether they run anyway.
    pub may_run: bool,
}

impl Change {
    /// The `ok` of an action.
    pub fn result(&self, hit: Option<&Hit>) -> Value {
        let mut result = json!({"sent": true, "changed": self.changed});
        if let Some(hit) = hit {
            result["hit"] = hit.json();
        }
        if !self.what.is_empty() {
            result["what"] = json!(self.what);
        }
        if !self.uncovered.is_empty() {
            result["uncovered"] = json!(self.uncovered);
        }
        result
    }
}

/// `hit` is from `before`. `earlier` is a reading since which nothing was done but wait: what
/// differs between it and `before` changes by itself. `Known` remembers that for longer.
pub fn between(before: &Tree, after: &Tree, hit: Option<&Hit>, earlier: Option<&Tree>) -> Change {
    let at = Instant::now();
    let restless = earlier.map(|earlier| Restless::default().after_a_wait(earlier, before, at).0);
    compare(before, after, hit, &restless.unwrap_or_default(), at).0
}

/// `restless`: of `before`, and it comes back for `after`, which was read `at` this time.
fn compare(
    before: &Tree,
    after: &Tree,
    hit: Option<&Hit>,
    restless: &Restless,
    at: Instant,
) -> (Change, Restless) {
    if let Some(line) = front_app(before.app.as_ref(), after.app.as_ref()) {
        let change = Change {
            changed: true,
            what: vec![line],
            ..Change::default()
        };
        return (change, Restless::default());
    }
    let (old, new) = (Screen::of(before), Screen::of(after));
    let target = hit.and_then(|hit| old.owner(hit.node?));
    let calmer = target.map(|target| restless.aimed_at(&old, target));
    let restless = calmer.as_ref().unwrap_or(restless);
    let compare = Compare {
        old: &old,
        new: &new,
        hit: target,
        at: hit.map(|hit| hit.at),
        restless,
    };
    let pairs = Pairs::after_an_action(&old, &new, &restless.ticking().collect());
    let mut change = compare.change(&pairs);
    if !change.changed {
        let unsure = compare.unsure_area(&pairs);
        let areas = unsure.into_iter().chain(new.uncovered());
        change.uncovered = areas.take(GAPS).map(round).collect();
    }
    let restless = restless.after_an_action(&old, &new, &pairs, at);
    (change, restless)
}

/// Where a node of `before` is in `after`. `None`: it is not there, or could be one of several.
pub fn same(before: &Tree, after: &Tree, node: usize) -> Option<usize> {
    let (old, new) = (Screen::of(before), Screen::of(after));
    let pairs = Pairs::after_an_action(&old, &new, &HashSet::new());
    let is_it = |pair: &&Pair| pair.sure && Some(pair.old) == old.owner(node);
    let pair = pairs.same.iter().find(is_it);
    pair.map(|pair| new.controls[pair.new].node)
}

/// Whether a control of `before` is still there, for whoever waits until it is gone. Other words are another one, but
/// another amount is the same one some time later. Unless several had these words: then its row tells which one it is,
/// or else its number or its place.
pub fn stays(before: &Screen, now: &Screen, control: usize) -> bool {
    if front_app(before.tree.app.as_ref(), now.tree.app.as_ref()).is_some() {
        return false;
    }
    let was = &before.controls[control];
    let like_it = |screen: &Screen| -> Vec<usize> {
        let is_like = |&one: &usize| {
            let is = &screen.controls[one];
            let same_id = screen.node(one).id == before.node(control).id;
            same_id && is.role == was.role && same_but_amounts(&is.label, &was.label)
        };
        let all = 0..screen.controls.len();
        all.filter(|&one| screen.is_visible(one))
            .filter(is_like)
            .collect()
    };
    let (twins, there) = (like_it(before), like_it(now));
    if twins.len() < 2 {
        return !there.is_empty();
    }
    let Some(row) = before.row(control) else {
        let pairs = Pairs::without_an_action(before, now);
        let is_it = |pair: &Pair| pair.old == control && there.contains(&pair.new);
        let same = |&one: &usize| now.controls[one].label == was.label;
        return there.iter().any(same) || pairs.same.iter().any(is_it);
    };
    let rows = twins.iter().filter_map(|&one| before.row(one));
    let is_numbered = rows.filter(|one| same_words(one, row)).count() > 1;
    let is_it = |one: &str| one == row || !is_numbered && same_words(one, row);
    there.iter().any(|&one| now.row(one).is_some_and(is_it))
}

/// For a secret that was typed into this node of `before`. Afterwards neither `between` nor
/// `observe` tells what the field says. When it could be one of several, all of them are quiet.
pub fn hide(before: &mut Tree, after: &mut Tree, field: usize) {
    let the_one = same(before, after, field);
    before.nodes[field].password = true;
    for (index, node) in after.nodes.iter_mut().enumerate() {
        let may_be = the_one.map_or(node.role == Role::TextField, |one| one == index);
        node.password |= may_be;
    }
}

pub fn turned(landscape: bool) -> String {
    format!("The phone is in {}", words::direction(landscape))
}

fn front_app(before: Option<&FrontApp>, after: Option<&FrontApp>) -> Option<String> {
    let name = |app: &FrontApp| match app.name.is_empty() {
        true => app.id.clone(),
        false => app.name.clone(),
    };
    match (before, after) {
        (Some(before), None) => Some(format!("{} is not in front any more", name(before))),
        (before, Some(after)) if before.map(|app| &app.id) != Some(&after.id) => {
            Some(format!("{} opened", name(after)))
        }
        _ => None,
    }
}

/// Which text of a control. A control with several can have a clock among them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Slot {
    Text(usize),
    /// All of them, because their number is another one.
    Texts,
    Content,
    /// Whether it is on or chosen.
    State,
    Place,
}

/// The order is that of the lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    /// A state or a text of a control that stays.
    Other,
    Came,
    Went,
    Moved,
    /// Also without the action.
    Restless,
}

struct Line<'a> {
    kind: Kind,
    of_hit: bool,
    distance: f64,
    is_time: bool,
    /// Written only for the few lines that are told, a new page has thousands.
    text: Box<dyn FnOnce() -> String + 'a>,
    state: Option<&'static str>,
}

impl Line<'_> {
    fn by_itself(self) -> Self {
        let text = self.text;
        Self {
            kind: Kind::Restless,
            text: Box::new(|| format!("{}, which also changes by itself", text())),
            ..self
        }
    }
}

struct Difference {
    slot: Slot,
    line: String,
    only_numbers: bool,
    is_time: bool,
    /// The content of a field. An app may fill it in once, but nothing runs there by itself.
    in_field: bool,
    state: Option<&'static str>,
}

/// Controls without a counterpart.
struct Told {
    sure: Vec<usize>,
    unsure: Vec<usize>,
}

struct Compare<'a> {
    old: &'a Screen<'a>,
    new: &'a Screen<'a>,
    hit: Option<usize>,
    at: Option<(f64, f64)>,
    restless: &'a Restless,
}

impl<'a> Compare<'a> {
    fn change(&self, pairs: &Pairs) -> Change {
        let mut lines = Vec::new();
        self.what_they_say(pairs, true, &mut lines);
        self.focus(pairs, &mut lines);
        let (came, went) = self.came_and_went(pairs);
        lines.extend(came.sure.iter().map(|&new| self.came(new)));
        lines.extend(went.sure.iter().map(|&old| self.went(old)));
        // Both readings got to the end of what they share, and there each found something else.
        if !came.unsure.is_empty() && !went.unsure.is_empty() {
            lines.push(self.goes_on_differently());
        }
        match self.old.tree.landscape == self.new.tree.landscape {
            true => lines.extend(self.moved(pairs)),
            false => lines.push(self.turned()),
        }
        // Nothing went to another place, so those that look alike are the same ones as before.
        if lines.iter().all(|line| line.kind == Kind::Restless) {
            self.what_they_say(pairs, false, &mut lines);
        }
        Change {
            cut: !(self.old.tree.complete && self.new.tree.complete),
            ..summary(lines)
        }
    }

    fn what_they_say(&self, pairs: &Pairs, sure: bool, lines: &mut Vec<Line<'a>>) {
        for pair in pairs.same.iter().filter(|pair| pair.sure == sure) {
            self.differences(pair.old, pair.new, lines);
            lines.extend(self.enabled(pair.old, pair.new));
        }
    }

    /// A reading that was cut has everything up to some place in one of the windows. So a control is new or gone for
    /// sure when the other reading got further than its place in the same window. A keyboard proves nothing about the
    /// app below it.
    fn came_and_went(&self, pairs: &Pairs) -> (Told, Told) {
        let (old, new) = (self.old, self.new);
        let sure = || pairs.same.iter().filter(|pair| pair.sure);
        let last_old = last_of_windows(old, sure().map(|pair| pair.old));
        let last_new = last_of_windows(new, sure().map(|pair| pair.new));
        let told = |all: &[usize], other: &Screen, screen: &Screen, last: &HashMap<_, usize>| {
            let last = |one: usize| last.get(&window(screen, one));
            let is_sure =
                |one: usize| other.tree.complete || last(one).is_some_and(|&last| one < last);
            let (sure, unsure) = all.iter().partition(|one| is_sure(**one));
            Told { sure, unsure }
        };
        let mut came = told(&pairs.came, old, new, &last_new);
        let mut went = told(&pairs.went, new, old, &last_old);
        came.unsure
            .retain(|&new| !self.restless.blinks(self.new, new));
        went.unsure
            .retain(|&old| !self.restless.blinks(self.old, old));
        (came, went)
    }

    /// Around what only one of two readings has that were cut.
    fn unsure_area(&self, pairs: &Pairs) -> Option<Area> {
        let (came, went) = self.came_and_went(pairs);
        let came = came.unsure.iter().map(|&new| self.new.area(new));
        let went = went.unsure.iter().map(|&old| self.old.area(old));
        came.chain(went)
            .reduce(|a, b| Area(a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
    }

    fn goes_on_differently(&self) -> Line<'a> {
        let text = || "Other controls are there now, but not all of them could be read".into();
        self.line(Kind::Went, None, Area(0.0, 0.0, 1.0, 1.0), text)
    }

    fn line(
        &self,
        kind: Kind,
        old: Option<usize>,
        area: Area,
        text: impl FnOnce() -> String + 'a,
    ) -> Line<'a> {
        let (x, y) = area.center();
        let distance = self.at.map(|at| (at.0 - x).hypot(at.1 - y));
        Line {
            kind,
            of_hit: old.is_some() && old == self.hit,
            distance: distance.unwrap_or_default(),
            is_time: false,
            text: Box::new(text),
            state: None,
        }
    }

    fn enabled(&self, old: usize, new: usize) -> Option<Line<'a>> {
        let screen = self.new;
        let enabled = screen.node(new).enabled;
        let state = if enabled { "enabled" } else { "disabled" };
        let text = move || format!("{} is {state}", words::title(screen, new));
        (self.old.node(old).enabled != enabled).then(|| Line {
            state: Some(state),
            ..self.line(Kind::Other, Some(old), screen.area(new), text)
        })
    }

    fn differences(&self, old: usize, new: usize, lines: &mut Vec<Line<'a>>) {
        for one in differences(self.old, old, self.new, new) {
            let by_itself = self.restless.is(old, one.slot, one.only_numbers);
            let line = Line {
                is_time: one.is_time,
                state: one.state,
                ..self.line(Kind::Other, Some(old), self.new.area(new), || one.line)
            };
            lines.push(if by_itself { line.by_itself() } else { line });
        }
    }

    fn focus(&self, pairs: &Pairs, lines: &mut Vec<Line<'a>>) {
        let focused = |screen: &Screen, control: usize| {
            let node = screen.node(control);
            node.focused && node.role == Role::TextField
        };
        let has = |screen: &Screen| (0..screen.controls.len()).find(|&one| focused(screen, one));
        let (was, is) = (has(self.old), has(self.new));
        let before = is.and_then(|is| pairs.same.iter().find(|pair| pair.new == is));
        // It may be the same field in another place.
        if was.is_some() && before.is_some_and(|pair| !pair.sure) {
            return;
        }
        let before = before.map(|pair| pair.old);
        let (screen, control, old, text) = match (was, is) {
            (was, Some(is)) if was.is_none() || before != was => {
                (self.new, is, before, "is focused")
            }
            (Some(was), None) => (self.old, was, Some(was), "is not focused any more"),
            _ => return,
        };
        let text = move || format!("{} {text}", words::title(screen, control));
        lines.push(self.line(Kind::Other, old, screen.area(control), text));
    }

    fn came(&self, new: usize) -> Line<'a> {
        let screen = self.new;
        let word = match screen.controls[new].role {
            Role::Keyboard => "opened",
            _ => "appeared",
        };
        let text = move || format!("{} {word}", words::name(screen, new));
        let line = self.line(Kind::Came, None, screen.area(new), text);
        match self.restless.blinks(screen, new) {
            true => line.by_itself(),
            false => line,
        }
    }

    fn went(&self, old: usize) -> Line<'a> {
        let screen = self.old;
        let word = match screen.controls[old].role {
            Role::Keyboard => "closed",
            _ => "is gone",
        };
        let text = move || format!("{} {word}", words::name(screen, old));
        let line = self.line(Kind::Went, Some(old), screen.area(old), text);
        match self.restless.blinks(screen, old) {
            true => line.by_itself(),
            false => line,
        }
    }

    fn turned(&self) -> Line<'a> {
        let landscape = self.new.tree.landscape;
        let text = move || turned(landscape);
        self.line(Kind::Other, self.hit, Area(0.0, 0.0, 1.0, 1.0), text)
    }

    /// All of them in one line. A list that was scrolled moves every row by the same.
    fn moved(&self, pairs: &Pairs) -> Option<Line<'a>> {
        let moves = pairs.same.iter().filter_map(|&Pair { old, new, .. }| {
            let (from, to) = (self.old.area(old), self.new.area(new));
            // A text that grew takes more place, and that is not worth a word.
            let texts = self.old.controls[old].label == self.new.controls[new].label;
            let by_itself = self.restless.is(old, Slot::Place, false);
            (texts && !by_itself && !is_still(from, to)).then_some((old, new, from, to))
        });
        let moves: Vec<_> = moves.collect();
        let &(old, new, from, to) = moves.first()?;
        let who = match moves.len() {
            1 => words::name(self.new, new),
            count => format!("{count} controls"),
        };
        let ways = moves.iter().map(|(_, _, from, to)| way(*from, *to));
        let ways: HashSet<&str> = ways.collect();
        let way = match ways.len() {
            1 => way(from, to),
            _ => "moved",
        };
        let old = (moves.len() == 1).then_some(old);
        Some(self.line(Kind::Moved, old, to, move || format!("{who} {way}")))
    }
}

/// The outermost node around a control. On Android each window is a tree of its own.
fn window(screen: &Screen, control: usize) -> usize {
    let node = screen.controls[control].node;
    let around = |&node: &usize| screen.tree.nodes[node].parent.filter(|&outer| outer < node);
    std::iter::successors(Some(node), around)
        .last()
        .unwrap_or(node)
}

fn last_of_windows(screen: &Screen, all: impl Iterator<Item = usize>) -> HashMap<usize, usize> {
    let mut last = HashMap::new();
    for control in all {
        let one = last.entry(window(screen, control)).or_insert(control);
        *one = control.max(*one);
    }
    last
}

fn is_still(from: Area, to: Area) -> bool {
    let gaps = [from.0 - to.0, from.1 - to.1, from.2 - to.2, from.3 - to.3];
    gaps.iter().all(|gap| gap.abs() < STILL)
}

fn way(from: Area, to: Area) -> &'static str {
    let (from, to) = (from.center(), to.center());
    let (right, down) = (to.0 - from.0, to.1 - from.1);
    if right.abs().max(down.abs()) < STILL {
        return "changed in size";
    }
    match (right.abs() > down.abs(), right > 0.0, down > 0.0) {
        (true, true, _) => "moved right",
        (true, false, _) => "moved left",
        (false, _, true) => "moved down",
        (false, _, false) => "moved up",
    }
}

fn summary(mut lines: Vec<Line>) -> Change {
    let order = |a: &Line, b: &Line| {
        let last = |line: &Line| line.kind == Kind::Restless;
        let by_hit = last(a).cmp(&last(b)).then(b.of_hit.cmp(&a.of_hit));
        by_hit.then(a.kind.cmp(&b.kind)).then(
            a.distance
                .partial_cmp(&b.distance)
                .unwrap_or(Ordering::Equal),
        )
    };
    // Lines that are equal in all of this stay in the order of the screen.
    lines.sort_by(order);
    let mut effects = lines.iter().filter(|line| line.kind != Kind::Restless);
    let changed = effects.clone().next().is_some();
    Change {
        changed,
        may_run: changed && effects.all(|line| line.is_time),
        more: lines.len().saturating_sub(LINES),
        state: lines
            .first()
            .filter(|line| line.of_hit)
            .and_then(|line| line.state),
        what: lines
            .into_iter()
            .take(LINES)
            .map(|line| (line.text)())
            .collect(),
        ..Change::default()
    }
}

/// What of a control is not as it was, and whether only its numbers are others. Without what stands in a field.
fn changes(old: &Screen, new: &Screen, pair: &Pair) -> Vec<(Slot, bool)> {
    let all = pair.sure.then(|| differences(old, pair.old, new, pair.new));
    let all = all.into_iter().flatten().filter(|one| !one.in_field);
    let place = (!is_still(old.area(pair.old), new.area(pair.new))).then_some((Slot::Place, false));
    all.map(|one| (one.slot, one.only_numbers))
        .chain(place)
        .collect()
}

/// States and texts of a control that are not what they were.
fn differences(a: &Screen, old: usize, b: &Screen, new: usize) -> Vec<Difference> {
    let mut all = Vec::from_iter(in_state(a, old, b, new));
    let (was, is) = (&a.controls[old].label, &b.controls[new].label);
    if was != is {
        let texts = |screen: &Screen, control| screen.texts(control).map(one_line).collect();
        let texts = in_texts(texts(a, old), texts(b, new));
        if texts.is_empty() {
            all.push(Difference {
                slot: Slot::Texts,
                line: became(was, is),
                only_numbers: false,
                is_time: false,
                in_field: false,
                state: None,
            });
        }
        all.extend(texts);
    }
    let in_field = b.controls[new].role == Role::TextField;
    let (was_hidden, is_hidden) = (a.node(old).password, b.node(new).password);
    if was_hidden != is_hidden {
        let state = if is_hidden { "hidden" } else { "shown" };
        all.push(Difference {
            slot: Slot::Content,
            line: format!("The text of {} is {state} now", words::title(b, new)),
            only_numbers: false,
            is_time: false,
            in_field,
            state: None,
        });
        return all;
    }
    let (was, is) = (content(a.node(old)), content(b.node(new)));
    if was != is {
        let (from, to) = (was.unwrap_or_default(), is.unwrap_or_default());
        let only_numbers = same_words(from, to);
        all.push(Difference {
            slot: Slot::Content,
            line: in_content(b, new, was, is),
            only_numbers,
            is_time: only_numbers && !in_field && has_time(to),
            in_field,
            state: None,
        });
    }
    all
}

/// Phones say of a switch that it is off, but of most others only that they are chosen, and nothing when they are not.
fn in_state(a: &Screen, old: usize, b: &Screen, new: usize) -> Option<Difference> {
    let is_on = |screen: &Screen, control: usize| screen.controls[control].checked == Some(true);
    let on = is_on(b, new);
    let state = words::state(b.controls[new].role, on);
    (is_on(a, old) != on).then(|| Difference {
        slot: Slot::State,
        line: format!("{} is {state}", words::title(b, new)),
        only_numbers: false,
        is_time: false,
        in_field: false,
        state: Some(state),
    })
}

/// Empty when the two cannot be set side by side.
fn in_texts(was: Vec<String>, is: Vec<String>) -> Vec<Difference> {
    let (Some(name), true) = (is.first(), was.len() == is.len()) else {
        return Vec::new();
    };
    let title = match was.first() == Some(name) {
        true => format!("{}: ", words::quoted(name)),
        false => String::new(),
    };
    let pairs = was.iter().zip(&is).enumerate();
    let differ = pairs.filter(|(_, (was, is))| was != is);
    let difference = |(slot, (was, is)): (usize, (&String, &String))| Difference {
        slot: Slot::Text(slot),
        line: format!("{title}{}", became(was, is)),
        only_numbers: same_words(was, is),
        is_time: same_words(was, is) && has_time(is),
        in_field: false,
        state: None,
    };
    differ.map(difference).collect()
}

/// They differ in their numbers at most: "0:59" and "1:00".
fn same_words(a: &str, b: &str) -> bool {
    without_numbers(a) == without_numbers(b)
}

/// The same with another unit: "900 KB" and "1.2 MB", "2 files left" and "1 file left".
fn same_but_amounts(a: &str, b: &str) -> bool {
    let units = [
        "h", "hr", "hour", "day", "byte", "kb", "mb", "gb", "分钟", "小时",
    ];
    let counts = |text: &str| text.contains(|letter: char| letter.is_ascii_digit());
    let words = |text: &str| -> Vec<String> {
        let text = text.to_lowercase();
        let words = text.split(|letter: char| !letter.is_alphabetic());
        let words = words.map(|word| word.trim_end_matches('s'));
        words
            .filter(|word| !word.is_empty() && !is_unit(word) && !units.contains(word))
            .map(Into::into)
            .collect()
    };
    same_words(a, b) || counts(a) && counts(b) && words(a) == words(b)
}

pub fn without_numbers(text: &str) -> String {
    let is_number = |letter: &char| letter.is_ascii_digit() || ".,:".contains(*letter);
    text.chars().filter(|letter| !is_number(letter)).collect()
}

/// "0:42", "1.5 s" or "3min left".
fn has_time(text: &str) -> bool {
    let is_digit = |letter: char| letter.is_ascii_digit();
    let is_clock = |(at, _): (usize, &str)| {
        text[..at].ends_with(is_digit) && text[at + 1..].starts_with(is_digit)
    };
    let words: Vec<&str> = text.split_whitespace().collect();
    // Right behind the number, or the next word.
    let has_unit = |(at, word): (usize, &&str)| {
        let rest = word.trim_start_matches(|letter| is_digit(letter) || letter == '.');
        let next = words.get(at + 1).copied().unwrap_or_default();
        let unit = if rest.is_empty() { next } else { rest };
        word.starts_with(is_digit) && is_unit(unit)
    };
    text.match_indices(':').any(is_clock) || words.iter().enumerate().any(has_unit)
}

fn is_unit(word: &str) -> bool {
    let units = [
        "s", "sec", "secs", "second", "seconds", "min", "mins", "minute", "minutes", "秒", "分",
    ];
    units.contains(&word.trim_end_matches(['.', ',']).to_lowercase().as_str())
}

fn became(was: &str, is: &str) -> String {
    format!("{} became {}", words::quoted(was), words::quoted(is))
}

fn in_content(screen: &Screen, control: usize, was: Option<&str>, is: Option<&str>) -> String {
    let name = words::title(screen, control);
    let quoted = words::quoted_content;
    let is_field = screen.controls[control].role == Role::TextField;
    match (was, is) {
        (_, None) => format!("{name} is empty"),
        (Some(was), Some(is)) if !is_field => {
            format!("{name}: {} became {}", quoted(was), quoted(is))
        }
        (_, Some(is)) => format!("{name} says {}", quoted(is)),
    }
}

#[cfg(test)]
#[path = "change_tests.rs"]
mod tests;
