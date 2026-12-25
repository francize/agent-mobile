//! What is on the screen, counted as a person would: a row with its text and its switch is one
//! control, not four nodes. `observe` lists these controls, and finding and comparing use the
//! same ones, so that one line of the list is one match and one change.
//!
//! What makes one control:
//! - Whatever reacts to a tap, a field or a slider is a control.
//! - What does not react belongs to the nearest control around it that does, because that is
//!   where a tap on it ends. Its text becomes part of the label.
//! - Not when that is a whole page or a list: there, every text is a control of its own.
//! - A text that only repeats the label around it belongs there too.
//! - Of two controls inside each other with the same label, the inner one stays.
//! - Containers without a text are no controls, and a keyboard is a single one.

use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::VecDeque;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use mirror_input::{Area, Node, Role, Tree};
use serde_json::{Value, json};

use super::find::{fold, says};
use super::words;

/// More lines than this are of no use to an agent.
const LINES: usize = 400;
/// Observations whose refs still mean something.
const KEPT: usize = 8;
/// Anything taller is a page, not a row or a card.
const PAGE: f64 = 0.5;
/// With more texts than this it is a page as well.
const TEXTS: usize = 8;
/// Of the picture. Smaller gaps are only the space between controls.
const GAP: f64 = 0.08;
pub const GAPS: usize = 5;
/// A switch this wide has its text inside, and only its end is sure to react.
const WIDE: f64 = 0.4;
const KNOB: f64 = 0.13;
/// Between a control and the text above it.
const ABOVE: f64 = 0.04;
/// Two readings of a control that did not move differ by less.
pub const STILL: f64 = 0.004;

pub struct Control {
    /// What reacts to a tap. For a plain text, the text.
    pub node: usize,
    /// Nodes inside it that do not react on their own.
    pub parts: Vec<usize>,
    /// The control around it.
    pub outer: Option<usize>,
    /// Everything it says, in one line.
    pub label: String,
    /// The same, for comparing.
    pub folded: String,
    /// The nodes that say it, first the one that names it.
    pub texts: Vec<usize>,
    pub role: Role,
    pub checked: Option<bool>,
}

pub struct Screen<'a> {
    pub tree: &'a Tree,
    pub controls: Vec<Control>,
    /// The control that a tap on this node ends at.
    owner: Vec<Option<usize>>,
    /// Nodes that react to a tap, in the order of the tree.
    reacting: Vec<bool>,
    /// What each node says, folded.
    folded: Vec<String>,
    bands: OnceCell<Bands>,
    beside: Vec<OnceCell<Option<usize>>>,
}

impl<'a> Screen<'a> {
    pub fn of(tree: &'a Tree) -> Self {
        let nodes = &tree.nodes;
        let folded: Vec<String> = nodes.iter().map(|node| fold(text(node))).collect();
        let reacting = reacting(nodes);
        let mut draft = Draft::new(nodes, &folded, &reacting);
        for index in 0..nodes.len() {
            draft.place(index);
        }
        draft.describe();
        let (controls, owner) = draft.without_repeats();
        Self {
            tree,
            beside: vec![OnceCell::new(); controls.len()],
            controls,
            owner,
            reacting,
            folded,
            bands: OnceCell::new(),
        }
    }

    pub fn owner(&self, node: usize) -> Option<usize> {
        self.owner.get(node).copied().flatten()
    }

    pub fn node(&self, control: usize) -> &Node {
        &self.tree.nodes[self.controls[control].node]
    }

    pub fn folded(&self, node: usize) -> &str {
        &self.folded[node]
    }

    /// The part of the picture that it takes.
    pub fn area(&self, control: usize) -> Area {
        let control = &self.controls[control];
        let areas = std::iter::once(&control.node).chain(&control.parts);
        let mut seen = areas.map(|&node| visible(self.tree.nodes[node].area));
        seen.find(|area| !area.is_empty())
            .unwrap_or(Area(0.0, 0.0, 0.0, 0.0))
    }

    pub fn is_visible(&self, control: usize) -> bool {
        !self.area(control).is_empty()
    }

    /// Where a finger works it.
    pub fn tap_point(&self, control: usize) -> Result<(f64, f64), Under> {
        let one = &self.controls[control];
        let area = self.area(control);
        let knob = |&&part: &&usize| self.tree.nodes[part].role == Role::Switch;
        let node = &self.tree.nodes[one.node];
        if node.role != Role::Switch {
            return self.free_point(one.node, area);
        }
        let area = match one.parts.iter().find(knob) {
            Some(&part) => visible(self.tree.nodes[part].area),
            None if area.2 - area.0 > WIDE => Area(area.2 - KNOB, area.1, area.2, area.3),
            None => area,
        };
        self.free_point(one.node, area)
    }

    /// The middle, or a point near it where no other control lies on top. Later in the tree is
    /// on top.
    pub fn free_point(&self, node: usize, area: Area) -> Result<(f64, f64), Under> {
        const SPREAD: [f64; 5] = [0.5, 0.25, 0.75, 0.1, 0.9];
        let area = visible(area);
        // The key that changes the language of an iPhone comes after its keyboard.
        let later = |&&(keyboard, _): &&(usize, Area)| keyboard > node;
        let keyboards = self.bands().keyboards.iter().filter(later);
        let keyboards: Vec<Area> = keyboards.map(|&(_, area)| area).collect();
        let at = |from: f64, to: f64, part: f64| from + (to - from) * part;
        let point = |x: f64, y: f64| (at(area.0, area.2, x), at(area.1, area.3, y));
        let points = SPREAD
            .iter()
            .flat_map(|&y| SPREAD.iter().map(move |&x| point(x, y)));
        let open = points.filter(|&at| !keyboards.iter().any(|keys| contains(*keys, at)));
        let open: Vec<(f64, f64)> = open.collect();
        let first = *open.first().ok_or(Under::Keyboard)?;
        // What fills a row from the inside is the row, so the second look goes past that.
        let inside = self.bands().ends[node];
        let clear = |after: usize| {
            let mut open = open.iter().copied();
            open.find(|&at| self.on_top(after, at).next().is_none())
        };
        if let Some(at) = clear(node).or_else(|| clear(inside)) {
            return Ok(at);
        }
        // Of a whole page the order in the tree does not say for sure that it is on top. What lies on that page does.
        let small = |&top: &usize| size(visible(self.tree.nodes[top].area)) < PAGE;
        match self.on_top(inside, first).rfind(small) {
            Some(top) => Err(Under::Control(top)),
            None => Ok(first),
        }
    }

    /// Other nodes, later than this one, that could get a tap at this point. The last one is on top.
    fn on_top(&self, after: usize, at: (f64, f64)) -> impl DoubleEndedIterator<Item = usize> {
        let band = &self.bands().reacting[Bands::of(at.1)];
        let later = &band[band.partition_point(|&other| other <= after)..];
        let is_there = move |other: &usize| contains(self.tree.nodes[*other].area, at);
        later.iter().copied().filter(is_there)
    }

    /// The control that a tap at this point meets.
    pub fn control_at(&self, at: (f64, f64)) -> Option<usize> {
        let here = |&control: &usize| contains(self.area(control), at);
        let mut all = (0..self.controls.len()).rev().filter(here);
        let first = all.next()?;
        let reacts = |&control: &usize| self.reacting[self.controls[control].node];
        std::iter::once(first)
            .chain(all)
            .find(reacts)
            .or(Some(first))
    }

    /// What makes up the label, one by one.
    pub fn texts(&self, control: usize) -> impl Iterator<Item = &str> {
        let one = &self.controls[control];
        let own = one.node;
        one.texts.iter().map(move |&node| {
            let of = if node == own { text } else { text_of_part };
            of(&self.tree.nodes[node])
        })
    }

    /// It has no text of its own, whatever its content is.
    pub fn is_unnamed(&self, control: usize) -> bool {
        self.controls[control].label.is_empty()
    }

    /// The text that stands next to a control: in the same row, or right above it. A text that
    /// does nothing comes before another control, which may be the same in every row. For a field
    /// that also counts above it: a button in its row clears it or sends it.
    pub fn beside(&self, control: usize) -> Option<String> {
        let node = self.beside_node(control)?;
        Some(one_line(text(&self.tree.nodes[node])))
    }

    pub fn beside_node(&self, control: usize) -> Option<usize> {
        *self.beside[control].get_or_init(|| self.nearest_text(control))
    }

    /// What tells the row of a control from others: the first text in its cell. Without a cell, that on its line.
    pub fn row(&self, control: usize) -> Option<&str> {
        let own = self.controls[control].node;
        let (cell, area) = (self.cell(own), self.area(control));
        let is_in_it = |node: usize| match cell {
            Some(cell) => self.cell(node) == Some(cell),
            None => {
                let other = visible(self.tree.nodes[node].area);
                other.3 - other.1 <= PAGE / 2.0 && same_line(area, other)
            }
        };
        let tells = |&node: &usize| {
            // The picture of a person is often called the same in every row.
            let role = self.tree.nodes[node].role;
            let is_text = is_plain(role) && role != Role::Image && !self.folded[node].is_empty();
            is_text && self.owner(node) != Some(control) && is_in_it(node)
        };
        let first = (0..self.tree.nodes.len()).find(tells);
        first.map(|node| self.folded(node))
    }

    fn nearest_text(&self, control: usize) -> Option<usize> {
        let area = self.area(control);
        let own = &self.controls[control];
        let own_cell = self.cell(own.node);
        let bands = self.bands();
        let around = Area(area.0, (area.1 - ABOVE).max(0.0), area.2, area.3);
        let distance = |text: &Said| {
            let &Said {
                node,
                acts,
                area: other,
            } = text;
            let in_line = same_line(area, other);
            let gap = area.1 - other.3;
            let above = (-STILL..ABOVE).contains(&gap) && other.0 < area.2 && other.2 > area.0;
            let is_near = in_line || above && !acts;
            if !is_near || other.3 - other.1 > PAGE / 2.0 {
                return None;
            }
            let owner = self.owner(node)?;
            let own_too = owner == control || self.controls[owner].outer == Some(control);
            if own_too || self.folded[node] == own.folded {
                return None;
            }
            let another_row = own_cell.is_some() && self.cell(node) != own_cell;
            let rank = match (in_line, acts) {
                (true, false) => 0,
                (true, true) if own.role == Role::TextField => 3,
                (true, true) => 1,
                (false, _) => 2,
            };
            let gap = match in_line {
                true => (other.0 - area.2).max(area.0 - other.2).max(0.0),
                false => gap,
            };
            Some((4 * u8::from(another_row) + rank, gap, node))
        };
        let texts = bands.texts[Bands::span(around)].iter().flatten();
        let nearest = texts
            .filter_map(distance)
            .min_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        nearest.map(|(_, _, node)| node)
    }

    /// The row of a list that holds this node.
    pub fn cell(&self, node: usize) -> Option<usize> {
        self.bands().cells[node]
    }

    fn bands(&self) -> &Bands {
        self.bands.get_or_init(|| Bands::new(self))
    }

    /// Large areas where no control says what is there, largest first.
    pub fn uncovered(&self) -> Vec<Area> {
        let mut grid = Grid::default();
        for control in 0..self.controls.len() {
            if self.tells(control) {
                grid.cover(self.area(control));
            }
        }
        grid.gaps()
    }

    /// Whether the tree says what is to be seen there. A large picture or web page may show
    /// anything, also when it has a name.
    fn tells(&self, control: usize) -> bool {
        let one = &self.controls[control];
        let area = self.area(control);
        let large = size(area) >= GAP && area.3 - area.1 >= 0.15;
        let blank = matches!(one.role, Role::Image | Role::Other | Role::WebView);
        let texts = one.parts.iter().any(|&part| !self.folded[part].is_empty());
        let known = !one.label.is_empty() || one.checked.is_some() || !blank;
        !area.is_empty() && known && (texts || !(large && blank))
    }
}

/// What a node says, apart from its content.
fn text(node: &Node) -> &str {
    let hint = node.hint.as_deref().unwrap_or_default();
    [node.label.as_str(), hint]
        .into_iter()
        .find(|text| !text.trim().is_empty())
        .unwrap_or_default()
}

/// What a node adds to the control around it. There, a content is a text like any other.
fn text_of_part(node: &Node) -> &str {
    match text(node) {
        "" => content(node).unwrap_or_default(),
        text => text,
    }
}

/// The content of a field or the position of a slider. Never of a password, and for a switch
/// there is `checked`.
pub fn content(node: &Node) -> Option<&str> {
    let tells = !node.password && !toggles(node.role);
    let value = node.value.as_deref().filter(|_| tells)?;
    Some(value).filter(|value| !value.is_empty() && *value != node.label)
}

/// Several lines become one, in a form that `fold` reads as the same text.
pub fn one_line(text: &str) -> String {
    let lines = text.lines().map(str::trim);
    let lines: Vec<&str> = lines.filter(|line| !line.is_empty()).collect();
    lines.join(", ")
}

/// What a field holds, to the letter, and still in one line.
pub fn with_line_breaks(content: &str) -> String {
    let same = content.replace("\r\n", "\n").replace('\r', "\n");
    same.replace('\n', r"\n")
}

/// Nothing a person would press by itself.
pub fn is_plain(role: Role) -> bool {
    matches!(role, Role::Text | Role::Cell | Role::Other | Role::Image)
}

fn toggles(role: Role) -> bool {
    matches!(role, Role::Switch | Role::Checkbox | Role::Radio)
}

/// The part inside the picture. Empty when the phone gave no sensible numbers.
pub fn visible(area: Area) -> Area {
    let Area(left, top, right, bottom) = area;
    if ![left, top, right, bottom]
        .iter()
        .all(|side| side.is_finite())
    {
        return Area(0.0, 0.0, 0.0, 0.0);
    }
    let inside = Area(left.max(0.0), top.max(0.0), right.min(1.0), bottom.min(1.0));
    match inside.is_empty() {
        true => Area(0.0, 0.0, 0.0, 0.0),
        false => inside,
    }
}

fn contains(area: Area, at: (f64, f64)) -> bool {
    (area.0..=area.2).contains(&at.0) && (area.1..=area.3).contains(&at.1)
}

fn size(area: Area) -> f64 {
    (area.2 - area.0) * (area.3 - area.1)
}

/// They overlap by at least half of the smaller one.
pub fn same_line(a: Area, b: Area) -> bool {
    let both = a.3.min(b.3) - a.1.max(b.1);
    both > 0.0 && both * 2.0 >= (a.3 - a.1).min(b.3 - b.1)
}

/// The contract puts a node after its parent.
fn parent(nodes: &[Node], index: usize) -> Option<usize> {
    nodes[index].parent.filter(|&parent| parent < index)
}

/// Which nodes do something of their own when they are tapped.
fn reacting(nodes: &[Node]) -> Vec<bool> {
    let mut nearest: Vec<Option<usize>> = Vec::with_capacity(nodes.len());
    let mut all = Vec::with_capacity(nodes.len());
    for (index, node) in nodes.iter().enumerate() {
        let outer = parent(nodes, index).and_then(|parent| nearest[parent]);
        let reacts = reacts(node, outer.map(|outer| &nodes[outer]));
        nearest.push(if reacts { Some(index) } else { outer });
        all.push(reacts);
    }
    all
}

fn reacts(node: &Node, outer: Option<&Node>) -> bool {
    let same = outer.is_some_and(|outer| outer.role == node.role);
    // The knob of a switch, or the text inside a field.
    let inside_its_like = same && (toggles(node.role) || node.role == Role::TextField);
    if inside_its_like || outer.is_some_and(|outer| outer.role == Role::Keyboard) {
        return false;
    }
    // A disabled button on a card must not pass its taps on to the card.
    let kept_apart = !node.enabled
        && outer.is_some_and(|outer| outer.enabled)
        && (toggles(node.role) || matches!(node.role, Role::Button | Role::Link | Role::Tab));
    let always = matches!(node.role, Role::TextField | Role::Slider | Role::Keyboard);
    node.clickable || always || kept_apart
}

/// What a finger would meet instead of the control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Under {
    Keyboard,
    /// The node of it.
    Control(usize),
}

/// Collects controls, node by node.
struct Draft<'a> {
    nodes: &'a [Node],
    folded: &'a [String],
    reacting: &'a [bool],
    /// It is small enough for all of its texts to be about one thing.
    is_one_thing: Vec<bool>,
    has_children: Vec<bool>,
    controls: Vec<Control>,
    owner: Vec<Option<usize>>,
    /// The nearest control around each node, or the one that it is.
    around: Vec<Option<usize>>,
    /// Another control lies inside.
    holds: Vec<bool>,
}

impl<'a> Draft<'a> {
    fn new(nodes: &'a [Node], folded: &'a [String], reacting: &'a [bool]) -> Self {
        let mut has_children = vec![false; nodes.len()];
        let mut texts = vec![0; nodes.len()];
        let mut nearest: Vec<Option<usize>> = Vec::with_capacity(nodes.len());
        for index in 0..nodes.len() {
            let parent = parent(nodes, index);
            if let Some(parent) = parent {
                has_children[parent] = true;
            }
            let outer = parent.and_then(|parent| nearest[parent]);
            nearest.push(if reacting[index] { Some(index) } else { outer });
            if let Some(outer) = outer.filter(|_| !reacting[index] && !folded[index].is_empty()) {
                texts[outer] += 1;
            }
        }
        let is_one_thing = |(node, &texts): (&Node, &usize)| {
            let area = visible(node.area);
            let page = node.scrollable || matches!(node.role, Role::List | Role::WebView);
            !page && area.3 - area.1 <= PAGE && texts <= TEXTS
        };
        Self {
            nodes,
            folded,
            reacting,
            is_one_thing: nodes.iter().zip(&texts).map(is_one_thing).collect(),
            has_children,
            controls: Vec::new(),
            owner: Vec::with_capacity(nodes.len()),
            around: Vec::with_capacity(nodes.len()),
            holds: Vec::new(),
        }
    }

    fn place(&mut self, index: usize) {
        let outer = parent(self.nodes, index).and_then(|parent| self.around[parent]);
        if let Some(outer) = outer.filter(|&outer| self.takes(outer, index)) {
            self.controls[outer].parts.push(index);
            self.owner.push(Some(outer));
            self.around.push(Some(outer));
            return;
        }
        if !self.reacting[index] && !self.is_useful(index) {
            self.owner.push(None);
            self.around.push(outer);
            return;
        }
        if let Some(outer) = outer {
            self.holds[outer] = true;
        }
        let node = &self.nodes[index];
        let new = Some(self.controls.len());
        self.controls.push(Control {
            node: index,
            parts: Vec::new(),
            outer,
            label: String::new(),
            folded: String::new(),
            texts: Vec::new(),
            role: node.role,
            checked: node.checked,
        });
        self.holds.push(false);
        self.owner.push(new);
        self.around.push(new);
    }

    fn takes(&self, control: usize, index: usize) -> bool {
        let node = self.controls[control].node;
        let whole = self.nodes[node].role == Role::Keyboard
            || self.reacting[node] && self.is_one_thing[node];
        !self.reacting[index] && (whole || says(&self.folded[node], &self.folded[index]))
    }

    /// Of what does not react.
    fn is_useful(&self, index: usize) -> bool {
        let node = &self.nodes[index];
        // The name of a window is not something to be seen on it.
        let page = self.has_children[index] && size(visible(node.area)) >= PAGE;
        let tells = !self.folded[index].is_empty()
            || content(node).is_some()
            || node.checked.is_some()
            || node.role == Role::Progress;
        tells && !page
    }

    fn describe(&mut self) {
        let mut controls = std::mem::take(&mut self.controls);
        for control in &mut controls {
            let node = &self.nodes[control.node];
            control.label = one_line(text(node));
            control.folded = self.folded[control.node].clone();
            if !control.folded.is_empty() {
                control.texts.push(control.node);
            }
            if !matches!(node.role, Role::TextField | Role::Keyboard) {
                self.add_texts(control);
                self.add_state(control);
            }
        }
        self.controls = controls;
    }

    /// What the parts say and the control itself does not.
    fn add_texts(&self, control: &mut Control) {
        let own = &self.folded[control.node];
        let mut said: Vec<Cow<str>> = Vec::new();
        for &part in &control.parts {
            let words = text_of_part(&self.nodes[part]);
            let folded = match self.folded[part].as_str() {
                "" => Cow::Owned(fold(words)),
                folded => Cow::Borrowed(folded),
            };
            if folded.is_empty() || says(own, &folded) || said.contains(&folded) {
                continue;
            }
            said.push(folded);
            control.texts.push(part);
            if !control.label.is_empty() {
                control.label.push_str(", ");
            }
            control.label.push_str(&one_line(words));
        }
        if !said.is_empty() {
            control.folded = fold(&control.label);
        }
    }

    /// A row with exactly one switch is that switch.
    fn add_state(&self, control: &mut Control) {
        let node = &self.nodes[control.node];
        let parts = control.parts.iter().map(|&part| &self.nodes[part]);
        let mut states = parts.filter(|part| part.checked.is_some());
        let (Some(state), None, None) = (states.next(), states.next(), node.checked) else {
            return;
        };
        control.checked = state.checked;
        let plain = matches!(node.role, Role::Other | Role::Cell | Role::Text);
        if plain && state.role != Role::Other {
            control.role = state.role;
        }
    }

    /// Leaves out what another control inside it says as well, and what only holds others.
    fn without_repeats(self) -> (Vec<Control>, Vec<Option<usize>>) {
        let count = self.controls.len();
        // Who stands in for each control: itself, one inside it, or nobody.
        let mut stand_in: Vec<Option<usize>> = (0..count).map(Some).collect();
        for (stand_in, (one, holds)) in stand_in
            .iter_mut()
            .zip(self.controls.iter().zip(&self.holds))
        {
            let speaks = one.checked.is_some()
                || content(&self.nodes[one.node]).is_some()
                || matches!(one.role, Role::TextField | Role::Slider | Role::Keyboard);
            if *holds && one.folded.is_empty() && !speaks {
                *stand_in = None;
            }
        }
        for index in (0..count).rev() {
            let one = &self.controls[index];
            let same = |outer: &usize| self.controls[*outer].folded == one.folded;
            if let Some(outer) = one.outer.filter(|_| !one.folded.is_empty()).filter(same) {
                stand_in[outer] = stand_in[index];
            }
        }
        let mut place = vec![None; count];
        let mut outer: Vec<Option<usize>> = vec![None; count];
        let mut kept: Vec<Control> = Vec::new();
        for (index, mut control) in self.controls.into_iter().enumerate() {
            let around = control.outer.and_then(|around| outer[around]);
            if stand_in[index] != Some(index) {
                outer[index] = around;
                continue;
            }
            place[index] = Some(kept.len());
            outer[index] = place[index];
            control.outer = around;
            kept.push(control);
        }
        let now = |old: Option<usize>| old.and_then(|old| stand_in[old]).and_then(|at| place[at]);
        let owner = self.owner.into_iter().map(now).collect();
        (kept, owner)
    }
}

/// A node with a text.
#[derive(Clone, Copy)]
struct Said {
    node: usize,
    /// It is more than a text.
    acts: bool,
    /// The part of it that can be seen.
    area: Area,
}

/// Nodes by their height on the screen, because most questions are about one row.
pub struct Bands {
    texts: Vec<Vec<Said>>,
    reacting: Vec<Vec<usize>>,
    keyboards: Vec<(usize, Area)>,
    cells: Vec<Option<usize>>,
    /// The last node inside each one.
    ends: Vec<usize>,
}

impl Bands {
    pub const COUNT: usize = 50;

    fn new(screen: &Screen) -> Self {
        let mut bands = Self {
            texts: vec![Vec::new(); Self::COUNT],
            reacting: vec![Vec::new(); Self::COUNT],
            keyboards: Vec::new(),
            cells: Vec::with_capacity(screen.tree.nodes.len()),
            ends: (0..screen.tree.nodes.len()).collect(),
        };
        let nodes = &screen.tree.nodes;
        for index in (0..nodes.len()).rev() {
            if let Some(parent) = parent(nodes, index) {
                bands.ends[parent] = bands.ends[parent].max(bands.ends[index]);
            }
        }
        for (index, node) in nodes.iter().enumerate() {
            let outer = parent(nodes, index).and_then(|parent| bands.cells[parent]);
            let is_cell = node.role == Role::Cell;
            bands.cells.push(if is_cell { Some(index) } else { outer });
            let area = visible(node.area);
            if area.is_empty() {
                continue;
            }
            if node.role == Role::Keyboard {
                bands.keyboards.push((index, area));
            }
            let span = Self::span(area);
            if !screen.folded[index].is_empty() {
                let said = Said {
                    node: index,
                    acts: !is_plain(node.role),
                    area,
                };
                bands.texts[span.clone()]
                    .iter_mut()
                    .for_each(|band| band.push(said));
            }
            if screen.reacting[index] {
                bands.reacting[span]
                    .iter_mut()
                    .for_each(|band| band.push(index));
            }
        }
        bands
    }

    fn of(height: f64) -> usize {
        ((height * Self::COUNT as f64) as usize).min(Self::COUNT - 1)
    }

    pub fn span(area: Area) -> std::ops::RangeInclusive<usize> {
        Self::of(area.1)..=Self::of(area.3)
    }
}

/// The picture in small squares. Only the corners of each control are written down, and the
/// sum of them up to a square says how many controls are there.
struct Grid(Vec<[i32; Grid::COLUMNS + 1]>);

impl Default for Grid {
    fn default() -> Self {
        Self(vec![[0; Self::COLUMNS + 1]; Self::ROWS + 1])
    }
}

impl Grid {
    const COLUMNS: usize = 40;
    const ROWS: usize = 80;

    fn cover(&mut self, area: Area) {
        // An edge on a line of the grid does not reach the next square.
        let first = |side: f64, count: usize| (side * count as f64 + 1e-6) as usize;
        let end = |side: f64, count: usize| (side * count as f64 - 1e-6).ceil() as usize;
        let (left, right) = (first(area.0, Self::COLUMNS), end(area.2, Self::COLUMNS));
        let (top, bottom) = (first(area.1, Self::ROWS), end(area.3, Self::ROWS));
        self.0[top][left] += 1;
        self.0[top][right] -= 1;
        self.0[bottom][left] -= 1;
        self.0[bottom][right] += 1;
    }

    fn gaps(&mut self) -> Vec<Area> {
        let mut gaps = Vec::new();
        while gaps.len() < GAPS {
            let gap = self.largest_gap();
            if size(gap) < GAP {
                break;
            }
            self.cover(gap);
            gaps.push(gap);
        }
        gaps
    }

    fn largest_gap(&self) -> Area {
        let mut best = (0, [0; 4]);
        // How many free squares end in this row, for each column.
        let mut free = [0; Self::COLUMNS];
        let mut above = [0; Self::COLUMNS];
        for (row, corners) in self.0[..Self::ROWS].iter().enumerate() {
            let mut sum = 0;
            for (column, free) in free.iter_mut().enumerate() {
                sum += corners[column];
                above[column] += sum;
                *free = if above[column] > 0 { 0 } else { *free + 1 };
            }
            for left in 0..Self::COLUMNS {
                let (size, right, height) = widest(&free[left..]);
                if size > best.0 {
                    best = (size, [left, row + 1 - height, left + right, row + 1]);
                }
            }
        }
        let [left, top, right, bottom] = best.1.map(|side| side as f64);
        let (columns, rows) = (Self::COLUMNS as f64, Self::ROWS as f64);
        Area(left / columns, top / rows, right / columns, bottom / rows)
    }
}

/// The largest rectangle that starts at the first column: its size, width and height.
fn widest(free: &[usize]) -> (usize, usize, usize) {
    let mut height = usize::MAX;
    let sizes = free.iter().enumerate().map(|(column, &free)| {
        height = height.min(free);
        (height * (column + 1), column + 1, height)
    });
    sizes.max_by_key(|one| one.0).unwrap_or_default()
}

/// What an agent gets for `observe`.
pub struct Shown {
    pub ok: Value,
    pub text: String,
}

/// The last few screens that the agent knows by an id. An id is never used twice, or an old
/// ref could fit a new screen.
pub struct Observations {
    kept: VecDeque<(u64, Tree)>,
    last: u64,
    /// Which way the phone was held, for every id up to the last one. Coordinates need nothing
    /// else, so they are good for longer than refs.
    landscape: Vec<bool>,
}

impl Default for Observations {
    /// Starts with a number that no helper before this one got to. The agent does not know that
    /// there was another one, and may still use its ids.
    fn default() -> Self {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        Self::after(first_id(now.unwrap_or_default()))
    }
}

/// In tenths of a second, because a new screen takes longer than that. The ids start again after
/// some days.
fn first_id(since_1970: Duration) -> u64 {
    const WRAP: u128 = 10_000_000;
    (since_1970.as_millis() / 100 % WRAP) as u64
}

/// Why an id is of no use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lost {
    TooOld,
    NeverWas,
}

impl Observations {
    pub fn after(last: u64) -> Self {
        Self {
            kept: VecDeque::new(),
            last,
            landscape: Vec::new(),
        }
    }

    /// Gives it an id. An unchanged screen keeps the one it has.
    pub fn keep(&mut self, tree: &Tree) -> String {
        let same = |(_, old): &(u64, Tree)| is_same(old, tree);
        if !self.kept.back().is_some_and(same) {
            self.last += 1;
            self.landscape.push(tree.landscape);
            self.kept.push_back((self.last, tree.clone()));
            self.kept.drain(..self.kept.len().saturating_sub(KEPT));
        }
        format!("t{}", self.last)
    }

    pub fn get(&self, id: &str) -> Result<&Tree, Lost> {
        let number = self.number(id)?;
        let kept = self.kept.iter().find(|(id, _)| *id == number);
        kept.map(|(_, tree)| tree).ok_or(Lost::TooOld)
    }

    /// Whether the phone lay on its side then.
    pub fn landscape(&self, id: &str) -> Result<bool, Lost> {
        let ago = usize::try_from(self.last - self.number(id)?);
        let known = ago.ok().and_then(|ago| self.landscape.iter().nth_back(ago));
        known.copied().ok_or(Lost::TooOld)
    }

    fn number(&self, id: &str) -> Result<u64, Lost> {
        let number: Option<u64> = id.strip_prefix('t').and_then(|id| id.parse().ok());
        let given = number.filter(|&number| number <= self.last);
        given.ok_or(Lost::NeverWas)
    }

    /// After somebody else had the phone.
    pub fn forget(&mut self) {
        self.kept.clear();
        self.landscape.clear();
    }

    /// `size`: of the picture, in its direction.
    pub fn observe(&mut self, tree: &Tree, size: (u32, u32)) -> Shown {
        let id = self.keep(tree);
        let screen = Screen::of(tree);
        let (inside, outside): (Vec<usize>, Vec<usize>) =
            (0..screen.controls.len()).partition(|&control| screen.is_visible(control));
        let list = List {
            id: &id,
            size,
            shown: &inside[..inside.len().min(LINES)],
            left_out: inside.len().saturating_sub(LINES),
            outside: outside.len(),
            uncovered: screen.uncovered().into_iter().map(round).collect(),
        };
        Shown {
            ok: result(&screen, &list),
            text: words::observation(&screen, &list),
        }
    }
}

/// What of a screen is told.
pub struct List<'a> {
    pub id: &'a str,
    pub size: (u32, u32),
    pub shown: &'a [usize],
    pub left_out: usize,
    pub outside: usize,
    pub uncovered: Vec<Area>,
}

pub fn reference(control: usize) -> String {
    format!("e{}", control + 1)
}

fn result(screen: &Screen, list: &List) -> Value {
    let elements = list.shown.iter().map(|&control| element(screen, control));
    let direction = words::direction(screen.tree.landscape);
    let mut result = json!({
        "observation_id": list.id,
        "source": "tree",
        "complete": screen.tree.complete && list.left_out == 0,
        "screen": {"width": list.size.0, "height": list.size.1, "orientation": direction},
        "elements": elements.collect::<Vec<_>>(),
        "uncovered": list.uncovered,
    });
    if let Some(app) = &screen.tree.app {
        result["app"] = json!(app);
    }
    result
}

/// What the phone does not say is left out.
fn element(screen: &Screen, control: usize) -> Value {
    let one = &screen.controls[control];
    let node = screen.node(control);
    let mut element = json!({
        "ref": reference(control),
        "label": one.label,
        "box": round(screen.area(control)),
        "enabled": node.enabled,
    });
    let point = screen.tap_point(control);
    let more = [
        ("role", words::role(one.role).map(Value::from)),
        ("id", node.id.as_deref().map(Value::from)),
        ("value", content(node).map(Value::from)),
        ("checked", one.checked.map(Value::from)),
        (
            "tap_point",
            point
                .ok()
                .map(|at| json!([thousandths(at.0), thousandths(at.1)])),
        ),
    ];
    for (key, value) in more {
        if let Some(value) = value {
            element[key] = value;
        }
    }
    element
}

/// Finer than a finger, and short to read.
pub fn thousandths(side: f64) -> f64 {
    (side * 1000.0).round() / 1000.0
}

pub fn round(area: Area) -> Area {
    let Area(left, top, right, bottom) = area;
    Area(
        thousandths(left),
        thousandths(top),
        thousandths(right),
        thousandths(bottom),
    )
}

/// Nothing at all differs, apart from the names that the phone gives its nodes.
pub fn is_same(a: &Tree, b: &Tree) -> bool {
    let same_node = |(a, b): (&Node, &Node)| {
        let Area(left, top, right, bottom) = a.area;
        let other = b.area;
        let sides = [
            left - other.0,
            top - other.1,
            right - other.2,
            bottom - other.3,
        ];
        let still = a.area == other || sides.iter().all(|gap| gap.abs() < 1e-4);
        let like_b = Node {
            key: b.key,
            area: b.area,
            ..a.clone()
        };
        still && like_b == *b
    };
    a.app == b.app
        && a.landscape == b.landscape
        && a.nodes.len() == b.nodes.len()
        && a.nodes.iter().zip(&b.nodes).all(same_node)
}

#[cfg(test)]
#[path = "observe_tests.rs"]
mod tests;
