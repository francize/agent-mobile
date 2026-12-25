//! From what the agent names to the one control it means, and to the point where a finger
//! works it. Nothing here guesses: with none or several there is an error with candidates.
//!
//! What fits a text, compared without case, width and spacing:
//! 1. controls that say exactly this, as a whole or in one of their texts,
//! 2. only without any of these, controls with a label that joins several things, one of them
//!    this: "Wi-Fi, MyNet",
//! 3. only without any of these, controls that contain it. A number counts as a whole.
//! 4. only without any of these, and only for `scroll`, controls that have it in a longer number.
//!
//! `role` and `same_row_as` choose from all controls first, and the steps follow. A row that
//! only fits because it repeats the text of a button inside it does not count, the button does.
//! What is outside the picture never counts, but the error says where it is.
//!
//! The text that tells the row is found by the same steps. It never fits a longer number, and
//! when it is only a part of what the row says, the answer names the row.

use std::collections::{HashMap, HashSet};

use mirror_input::{Area, Role, Tree};
use serde_json::{Value, json};

use super::observe::{
    Lost, Observations, Screen, Under, content, is_plain, is_same, one_line, reference, round,
    same_line, thousandths, visible,
};
use super::{change, words};
use crate::protocol::CallError;

const CANDIDATES: usize = 10;
pub const NEAR: usize = 5;
/// More controls inside each other than any real screen has.
const NESTED: usize = 16;
/// Two texts are alike from here on. 1 is the same text.
pub const ALIKE: f64 = 0.4;
/// In a folded text, between two things that a label joins. "1,234" is one thing.
const SEPARATOR: char = '\u{1f}';

/// A place that needs no search by text.
#[derive(Debug, Clone, PartialEq)]
pub enum Spot {
    /// Given by the developer of the app.
    Id(String),
    Ref {
        observation_id: String,
        reference: String,
    },
    Point {
        observation_id: String,
        x: f64,
        y: f64,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Spot(Spot),
    Label(Label),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    pub text: String,
    pub role: Option<Role>,
    pub same_row_as: Option<String>,
    /// “Row 17” will do for “Row 1”, if there is nothing better.
    pub or_longer_number: bool,
}

impl Target {
    /// `"Edit"`, `{"label": …}`, `{"id": …}`, or a ref or coordinates of an observation.
    pub fn parse(value: &Value) -> Result<Self, CallError> {
        if value.is_string() {
            return Self::label(value, &Value::Null, &Value::Null);
        }
        let has = |key: &str| !value[key].is_null();
        let forms = [has("label"), has("id"), has("ref"), has("x") || has("y")];
        if forms.iter().filter(|&&given| given).count() != 1 {
            return Err(words::invalid(
                "Name the control in exactly one way: label, id, observation_id with ref, or \
                 observation_id with x and y.",
            ));
        }
        if has("label") {
            return Self::label(&value["label"], &value["role"], &value["same_row_as"]);
        }
        if has("id") {
            return Ok(Self::Spot(Spot::Id(string(&value["id"], "id")?)));
        }
        let observation_id = string(&value["observation_id"], "observation_id")?;
        if has("ref") {
            let reference = string(&value["ref"], "ref")?;
            return Ok(Self::Spot(Spot::Ref {
                observation_id,
                reference,
            }));
        }
        let (Some(x), Some(y)) = (value["x"].as_f64(), value["y"].as_f64()) else {
            return Err(words::invalid("Give both x and y, as numbers."));
        };
        if ![x, y].iter().all(|side| (0.0..=1.0).contains(side)) {
            return Err(words::invalid(
                "x and y go from 0 to 1. Divide pixels by the width and the height of the screen.",
            ));
        }
        Ok(Self::Spot(Spot::Point {
            observation_id,
            x,
            y,
        }))
    }

    /// Whether both are one place whatever the screen shows.
    pub fn is_same_place(&self, other: &Self) -> bool {
        use Spot::Point;
        match (self, other) {
            (Self::Label(one), Self::Label(other)) => one.folded() == other.folded(),
            (Self::Spot(Point { x, y, .. }), Self::Spot(Point { x: x2, y: y2, .. })) => {
                (x, y) == (x2, y2)
            }
            _ => self == other,
        }
    }

    /// The arguments of `tap_text`.
    pub fn parse_text(args: &Value) -> Result<Self, CallError> {
        Self::label(&args["text"], &args["role"], &args["same_row_as"])
    }

    fn label(text: &Value, role: &Value, row: &Value) -> Result<Self, CallError> {
        let given = |value: &Value| !value.is_null();
        Ok(Self::Label(Label {
            text: string(text, "text")?,
            role: given(role).then(|| parse_role(role)).transpose()?,
            same_row_as: given(row).then(|| string(row, "same_row_as")).transpose()?,
            or_longer_number: false,
        }))
    }
}

impl Label {
    fn steps(&self) -> &'static [Step] {
        match self.or_longer_number {
            true => &STEPS,
            false => WHOLE_NUMBERS,
        }
    }

    /// All that a search goes by.
    fn folded(&self) -> (String, Option<Role>, Option<String>) {
        let row = self.same_row_as.as_deref().map(fold);
        (fold(&self.text), self.role, row)
    }
}

fn string(value: &Value, name: &str) -> Result<String, CallError> {
    let text = value.as_str().filter(|text| !fold(text).is_empty());
    let text = text.map(str::to_owned);
    text.ok_or_else(|| words::invalid(&format!("{name} has to be a text that is not empty.")))
}

fn parse_role(value: &Value) -> Result<Role, CallError> {
    let name = value.as_str().unwrap_or_default().trim().to_lowercase();
    let name = Value::from(name.replace([' ', '-'], "_"));
    let role = serde_json::from_value(name).ok();
    role.filter(|role| *role != Role::Other).ok_or_else(|| {
        words::invalid(
            "There is no such role. Use one that observe shows, such as button, switch, \
             text_field, tab, link or cell.",
        )
    })
}

/// Where a finger goes, and what is there.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    /// Of the tree that was searched. `None`: coordinates where no control is.
    pub node: Option<usize>,
    pub label: String,
    pub role: Role,
    pub at: (f64, f64),
    /// How a sentence names it.
    pub called: String,
}

impl Hit {
    pub fn json(&self) -> Value {
        let at = [self.at.0, self.at.1].map(thousandths);
        let mut hit = json!({"label": self.label, "at": at});
        if let Some(role) = words::role(self.role) {
            hit["role"] = role.into();
        }
        hit
    }
}

/// Why there is nothing to tap.
#[derive(Debug, Clone, PartialEq)]
pub enum Miss {
    Invalid(String),
    /// Of the observation with this id.
    Stale(String),
    /// Coordinates of a picture that had the other direction.
    Turned(String),
    NotFound {
        /// The whole sentence.
        why: String,
        near: Vec<Candidate>,
        complete: bool,
    },
    Ambiguous {
        wanted: String,
        found: Vec<Candidate>,
        count: usize,
    },
    /// What it is, and the direction to scroll to.
    Outside(String, Option<&'static str>),
    /// What it is, and what a finger would meet instead.
    Covered(String, String),
    Disabled(String, Role),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub reference: String,
    pub label: String,
    pub role: Role,
    pub beside: Option<String>,
    pub area: Area,
}

impl Candidate {
    fn of(screen: &Screen, control: usize) -> Self {
        let one = &screen.controls[control];
        Self {
            reference: reference(control),
            label: words::short(&one.label),
            role: one.role,
            beside: screen.beside(control).map(|text| words::short(&text)),
            area: round(screen.area(control)),
        }
    }

    pub fn json(&self) -> Value {
        let mut all = json!({"ref": self.reference, "label": self.label, "box": self.area});
        if let Some(role) = words::role(self.role) {
            all["role"] = role.into();
        }
        if let Some(beside) = &self.beside {
            all["beside"] = beside.as_str().into();
        }
        all
    }
}

/// An observation that only the app knows. It checks the direction when it sends the call.
pub fn is_of_picture(observation_id: &str) -> bool {
    observation_id.starts_with('o')
}

/// The picture that a point was chosen in.
pub fn picture_of(target: &Target) -> Option<&str> {
    match target {
        Target::Spot(Spot::Point { observation_id, .. }) => {
            Some(observation_id.as_str()).filter(|id| is_of_picture(id))
        }
        _ => None,
    }
}

/// What is wrong with the observation that a target names, whatever the screen shows now. One that
/// is too old was right once, and `aim` tells it like a screen that has changed.
pub fn check(seen: &Observations, target: &Target) -> Result<(), CallError> {
    let (id, reference) = match target {
        Target::Spot(Spot::Ref {
            observation_id,
            reference,
        }) => (observation_id, Some(reference)),
        Target::Spot(Spot::Point { observation_id, .. }) => (observation_id, None),
        _ => return Ok(()),
    };
    if is_of_picture(id) {
        return Ok(());
    }
    match (seen.get(id), reference) {
        (Err(why @ Lost::NeverWas), _) => Err(lost(id, why).into()),
        (Ok(old), Some(reference)) => Ok(by_ref(&Screen::of(old), id, reference).map(drop)?),
        _ => Ok(()),
    }
}

/// The point where a finger works the target on this screen, which was read right now.
pub fn aim(seen: &mut Observations, now: &Tree, target: &Target) -> Result<Hit, CallError> {
    let screen = Screen::of(now);
    let hit = locate(seen, &screen, target).and_then(|found| reach(&screen, found));
    hit.map_err(|miss| explain(seen, now, miss))
}

/// What to say when one was found by its text or id, and the rest of the screen was not searched.
pub fn others(now: &Tree, target: &Target) -> Option<&'static str> {
    let is_named = matches!(target, Target::Label(_) | Target::Spot(Spot::Id(_)));
    (is_named && !now.complete).then_some(
        "There may be a second control that fits, in the part of the screen that was not read",
    )
}

/// Whether it is on this screen, for whoever waits or scrolls. Several are fine, and so is one
/// that is disabled.
pub fn shows(seen: &mut Observations, now: &Tree, target: &Target) -> Result<bool, CallError> {
    let screen = Screen::of(now);
    if let Target::Spot(Spot::Ref {
        observation_id,
        reference,
    }) = target
    {
        let place = still_there(seen, &screen, observation_id, reference);
        return Ok(place?.is_some());
    }
    match locate(seen, &screen, target) {
        Ok(Found::Control { control, .. }) => Ok(screen.is_visible(control)),
        Ok(Found::Node(_)) | Err(Miss::Ambiguous { .. }) => Ok(true),
        Ok(Found::Point(..)) => Err(words::invalid(
            "Coordinates are always there. Name a control by its text or id.",
        )),
        Err(Miss::NotFound { .. } | Miss::Outside(..)) => Ok(false),
        Err(miss) => Err(miss.into()),
    }
}

/// Whether it is not on this screen any more, for whoever waits for that. The text of a ref may
/// count on meanwhile, and that of another row does not stand in for it.
pub fn is_gone(seen: &mut Observations, now: &Tree, target: &Target) -> Result<bool, CallError> {
    let Target::Spot(Spot::Ref {
        observation_id,
        reference,
    }) = target
    else {
        return Ok(!shows(seen, now, target)?);
    };
    let old = Screen::of(known(seen, observation_id)?);
    let control = by_ref(&old, observation_id, reference)?;
    Ok(!change::stays(&old, &Screen::of(now), control))
}

/// Where a finger works a control.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub node: usize,
    /// `None`: it has nothing but an id.
    pub control: Option<usize>,
    /// The part of the picture that it takes.
    pub area: Area,
    pub at: (f64, f64),
}

/// For a target that `shows` found: the places of all that fit and that a finger can get to.
pub fn places(seen: &Observations, now: &Tree, target: &Target) -> Vec<Place> {
    let screen = Screen::of(now);
    let controls = match (target, locate(seen, &screen, target)) {
        (
            Target::Spot(Spot::Ref {
                observation_id,
                reference,
            }),
            _,
        ) => {
            let place = still_there(seen, &screen, observation_id, reference);
            place.ok().flatten().into_iter().collect()
        }
        (_, Ok(Found::Control { control, .. })) => vec![control],
        (_, Ok(Found::Node(node))) => {
            let area = visible(now.nodes[node].area);
            let at = screen.free_point(node, area).ok();
            let control = None;
            let place = |at| Place {
                node,
                control,
                area,
                at,
            };
            return at.map(place).into_iter().collect();
        }
        (_, Err(Miss::Ambiguous { found, .. })) => {
            let refs = found.iter().map(|one| by_ref(&screen, "", &one.reference));
            refs.flatten().collect()
        }
        _ => Vec::new(),
    };
    let place = |control: usize| {
        Some(Place {
            node: screen.controls[control].node,
            control: Some(control),
            area: screen.area(control),
            at: screen.tap_point(control).ok()?,
        })
    };
    controls.into_iter().filter_map(place).collect()
}

/// The candidates of an error carry refs, so the agent gets to know the screen they are from.
fn explain(seen: &mut Observations, now: &Tree, miss: Miss) -> CallError {
    let has_refs = match &miss {
        Miss::NotFound { near, .. } => !near.is_empty(),
        Miss::Ambiguous { .. } => true,
        _ => false,
    };
    let mut error = CallError::from(miss);
    if let Some(data) = error.data.as_mut().filter(|_| has_refs) {
        data["observation_id"] = seen.keep(now).into();
    }
    error
}

enum Found {
    Control {
        control: usize,
        /// The text inside it that fits.
        part: Option<usize>,
        /// What tells its row, when that says more than the agent did.
        row: Option<String>,
    },
    /// Without a text or a reaction, but with an id.
    Node(usize),
    Point(f64, f64),
}

fn locate(seen: &Observations, screen: &Screen, target: &Target) -> Result<Found, Miss> {
    match target {
        Target::Label(label) => by_text(screen, label),
        Target::Spot(Spot::Id(id)) => by_id(screen, id),
        Target::Spot(Spot::Ref {
            observation_id,
            reference,
        }) => {
            let old = known(seen, observation_id)?;
            if !is_same(old, screen.tree) {
                return Err(Miss::Stale(observation_id.clone()));
            }
            let control = by_ref(screen, observation_id, reference)?;
            Ok(Found::Control {
                control,
                part: None,
                row: None,
            })
        }
        Target::Spot(Spot::Point {
            observation_id,
            x,
            y,
        }) => {
            let from_picture = is_of_picture(observation_id);
            let landscape = || {
                let landscape = seen.landscape(observation_id);
                landscape.map_err(|why| lost(observation_id, why))
            };
            if !from_picture && landscape()? != screen.tree.landscape {
                return Err(Miss::Turned(observation_id.clone()));
            }
            Ok(Found::Point(*x, *y))
        }
    }
}

fn known<'a>(seen: &'a Observations, id: &str) -> Result<&'a Tree, Miss> {
    seen.get(id).map_err(|why| lost(id, why))
}

fn lost(id: &str, why: Lost) -> Miss {
    match why {
        Lost::TooOld => Miss::Stale(id.into()),
        Lost::NeverWas => Miss::Invalid(format!(
            "There is no observation {id}. Use an observation_id that observe gave."
        )),
    }
}

fn by_ref(screen: &Screen, id: &str, name: &str) -> Result<usize, Miss> {
    let number: Option<usize> = name.strip_prefix('e').and_then(|it| it.parse().ok());
    let control = number.and_then(|number| number.checked_sub(1));
    control
        .filter(|&control| control < screen.controls.len())
        .ok_or_else(|| {
            Miss::Invalid(format!(
                "Observation {id} has no ref {name}. Refs look like e5."
            ))
        })
}

/// The same control as in an older observation, wherever it is now. Of several that say the same
/// only its row tells which one it is.
fn still_there(
    seen: &Observations,
    screen: &Screen,
    id: &str,
    reference: &str,
) -> Result<Option<usize>, Miss> {
    let old = Screen::of(known(seen, id)?);
    let control = by_ref(&old, id, reference)?;
    let (one, node) = (&old.controls[control], old.node(control));
    let like_it = |screen: &Screen| -> Vec<usize> {
        let is_like = |&other: &usize| {
            let same_id = screen.node(other).id == node.id;
            let other_one = &screen.controls[other];
            let same_text = other_one.label == one.label && other_one.role == one.role;
            same_text && same_id && screen.is_visible(other)
        };
        (0..screen.controls.len()).filter(is_like).collect()
    };
    let row = old.row(control).filter(|_| like_it(&old).len() > 1);
    let is_it = |&now: &usize| row.is_none() || screen.row(now) == row;
    Ok(like_it(screen).into_iter().find(is_it))
}

fn by_id(screen: &Screen, id: &str) -> Result<Found, Miss> {
    let nodes = screen.tree.nodes.iter().enumerate();
    let named = nodes.filter(|(_, node)| node.id.as_deref() == Some(id));
    let mut named: Vec<usize> = named.map(|(index, _)| index).collect();
    let here = |&at: &usize| !visible(screen.tree.nodes[at].area).is_empty();
    if named.iter().any(here) {
        named.retain(here);
    }
    let mut controls: Vec<usize> = named.iter().filter_map(|&at| screen.owner(at)).collect();
    controls.sort_unstable();
    controls.dedup();
    match (&named[..], &controls[..]) {
        ([], _) => Err(not_found(
            screen,
            format!("No control has the id {id}."),
            &[],
        )),
        (_, &[control]) => Ok(Found::Control {
            control,
            part: None,
            row: None,
        }),
        (&[node], []) => Ok(Found::Node(node)),
        _ => {
            let count = controls.len().max(named.len());
            Err(ambiguous(screen, &format!("the id {id}"), &controls, count))
        }
    }
}

/// A control that fits, and what it says that does.
struct Fit {
    control: usize,
    part: Option<usize>,
    text: String,
}

fn by_text(screen: &Screen, label: &Label) -> Result<Found, Miss> {
    let wanted = fold(&label.text);
    let row = label.same_row_as.as_deref();
    let row = row.map(|text| Row::find(screen, text)).transpose()?;
    let steps = label.steps();
    let fits = match &row {
        None => search(screen, &wanted, label.role, steps, &|fit| {
            is_here(screen, fit)
        }),
        Some(row) => row.search(screen, &wanted, label.role, steps),
    };
    let controls: Vec<usize> = fits.iter().map(|fit| fit.control).collect();
    match &fits[..] {
        [] => Err(nothing(screen, label, &wanted)),
        [fit] => Ok(Found::Control {
            control: fit.control,
            part: fit.part,
            row: row.and_then(|row| row.says_more(screen, fit)),
        }),
        _ => {
            let wanted = words::quoted(&label.text);
            Err(ambiguous(screen, &wanted, &controls, controls.len()))
        }
    }
}

fn is_here(screen: &Screen, fit: &Fit) -> bool {
    screen.is_visible(fit.control)
}

/// Whether two texts are in one row.
type Near = fn(&Screen, &Fit, &Fit) -> bool;

/// The rows that `same_row_as` may mean.
struct Row {
    wanted: String,
    /// What tells them.
    anchors: Vec<Fit>,
}

impl Row {
    fn find(screen: &Screen, text: &str) -> Result<Self, Miss> {
        let wanted = fold(text);
        let anchors = search(screen, &wanted, None, WHOLE_NUMBERS, &|fit| {
            is_here(screen, fit)
        });
        if anchors.is_empty() {
            let why = format!(
                "Nothing on the screen says {}, which same_row_as asks for.",
                words::quoted(text)
            );
            return Err(not_found(screen, why, &alike(screen, &wanted)));
        }
        Ok(Self { wanted, anchors })
    }

    /// A cell is a row, whatever stands on its lines. Beside it there may be the cell of another
    /// one, so what is only on the same line comes last.
    fn search(
        &self,
        screen: &Screen,
        wanted: &str,
        role: Option<Role>,
        steps: &[Step],
    ) -> Vec<Fit> {
        // “Open” in “OpenTable” is what tells the row, not what is looked for in it.
        let tells_it = self.wanted != wanted && self.wanted.contains(wanted);
        let is_other = |fit: &Fit| !tells_it || holds(&fit.text.replace(&self.wanted, ""), wanted);
        let near = |near: Near, step: Step| {
            let is_near = |fit: &Fit| self.anchors.iter().any(|one| near(screen, one, fit));
            let counts = |fit: &Fit| is_here(screen, fit) && is_other(fit) && is_near(fit);
            all_that_fit(screen, wanted, role, step, &counts)
        };
        let in_cell = steps
            .iter()
            .flat_map(|&step| [near(on_its_line, step), near(in_same_cell, step)]);
        let in_line = steps.iter().map(|&step| near(in_same_line, step));
        first_of(in_cell.chain(in_line))
    }

    /// How a sentence names the row of what was found, unless the agent has named it in full.
    fn says_more(&self, screen: &Screen, found: &Fit) -> Option<String> {
        let scopes: [Near; 3] = [on_its_line, in_same_cell, in_same_line];
        let anchor = |near: &Near| self.anchors.iter().find(|one| near(screen, one, found));
        let anchor = scopes.iter().find_map(anchor)?;
        let label = &screen.controls[anchor.control].label;
        let is_whole = has_segment(&anchor.text, &self.wanted);
        (!is_whole).then(|| words::called(screen, anchor.control, label))
    }
}

/// What the agent may have meant, when nothing fits.
fn nothing(screen: &Screen, label: &Label, wanted: &str) -> Miss {
    let steps = label.steps();
    let everywhere = search(screen, wanted, None, steps, &|fit| {
        screen.is_visible(fit.control)
    });
    if !everywhere.is_empty() {
        let role = label.role.and_then(words::role);
        let as_role = role.map(|role| format!(" with the role {role}"));
        let row = label.same_row_as.as_deref().map(words::quoted);
        let in_row = row.map(|row| format!(" in the same row as {row}"));
        let why = format!(
            "{} is on the screen, but not{}{}.",
            words::quoted(&label.text),
            as_role.unwrap_or_default(),
            in_row.unwrap_or_default()
        );
        let near: Vec<usize> = everywhere.iter().map(|fit| fit.control).collect();
        return not_found(screen, why, &near);
    }
    let hidden = search(screen, wanted, label.role, steps, &|_| true);
    if let Some(fit) = hidden.first() {
        let node = screen.controls[fit.control].node;
        return outside(screen, node, words::quoted(&label.text));
    }
    let why = format!("Nothing on the screen says {}.", words::quoted(&label.text));
    not_found(screen, why, &alike(screen, wanted))
}

fn not_found(screen: &Screen, why: String, near: &[usize]) -> Miss {
    let near = near.iter().take(NEAR);
    Miss::NotFound {
        why,
        near: near.map(|&one| Candidate::of(screen, one)).collect(),
        complete: screen.tree.complete,
    }
}

fn ambiguous(screen: &Screen, wanted: &str, controls: &[usize], count: usize) -> Miss {
    let found = controls.iter().take(CANDIDATES);
    Miss::Ambiguous {
        wanted: wanted.into(),
        found: found.map(|&one| Candidate::of(screen, one)).collect(),
        count,
    }
}

fn outside(screen: &Screen, node: usize, called: String) -> Miss {
    let Area(left, top, right, bottom) = screen.tree.nodes[node].area;
    let sides = [
        (top >= 1.0, "below"),
        (bottom <= 0.0, "above"),
        (left >= 1.0, "right"),
        (right <= 0.0, "left"),
    ];
    let side = sides.iter().find(|(is_there, _)| *is_there);
    Miss::Outside(called, side.map(|(_, side)| *side))
}

type Step = fn(&str, &str) -> bool;
const STEPS: [Step; 4] = [is_exactly, has_segment, holds, contains];
/// “7” is not what “27 unread” says.
const WHOLE_NUMBERS: &[Step] = STEPS.split_at(3).0;

/// One step after the other, until one of them has a result.
fn search(
    screen: &Screen,
    wanted: &str,
    role: Option<Role>,
    steps: &[Step],
    counts: &dyn Fn(&Fit) -> bool,
) -> Vec<Fit> {
    first_of(
        steps
            .iter()
            .map(|&step| all_that_fit(screen, wanted, role, step, counts)),
    )
}

fn first_of(mut results: impl Iterator<Item = Vec<Fit>>) -> Vec<Fit> {
    results.find(|fits| !fits.is_empty()).unwrap_or_default()
}

fn all_that_fit(
    screen: &Screen,
    wanted: &str,
    role: Option<Role>,
    step: Step,
    counts: &dyn Fn(&Fit) -> bool,
) -> Vec<Fit> {
    let fits = |text: &str| step(text, wanted);
    let suits = |&control: &usize| role.is_none_or(|role| has_role(screen, control, role));
    let controls = (0..screen.controls.len()).filter(suits);
    let all = controls.filter_map(|control| fit(screen, control, role, wanted, step));
    innermost(screen, all.filter(counts).collect(), &fits)
}

fn has_role(screen: &Screen, control: usize, role: Role) -> bool {
    let one = &screen.controls[control];
    one.role == role || screen.node(control).role == role
}

/// The first text of a control that fits. With a role, one without a text of its own answers
/// to the text that stands next to it. So does a field that only says what it asks for, because
/// that may be an example: “you@example.com” under “Email”. But then the text has to be a caption
/// and nothing else, because the field may be there for something else than a sentence above it.
fn fit(
    screen: &Screen,
    control: usize,
    role: Option<Role>,
    wanted: &str,
    step: Step,
) -> Option<Fit> {
    let fits = |text: &str| step(text, wanted);
    let one = &screen.controls[control];
    let found = |part: Option<usize>, text: String| Fit {
        control,
        part,
        text,
    };
    for index in std::iter::once(one.node).chain(one.parts.iter().copied()) {
        // The keys of a keyboard are not what the page says.
        if one.role == Role::Keyboard && index != one.node {
            break;
        }
        let part = Some(index).filter(|&index| index != one.node);
        let node = &screen.tree.nodes[index];
        if fits(screen.folded(index)) {
            return Some(found(part, screen.folded(index).into()));
        }
        let more = [node.hint.as_deref(), content(node)];
        let more = more.into_iter().flatten().map(fold);
        if let Some(text) = more.into_iter().find(|text| fits(text)) {
            return Some(found(part, text));
        }
    }
    if !one.parts.is_empty() && fits(&one.folded) {
        return Some(found(None, one.folded.clone()));
    }
    let node = screen.node(control);
    let has_no_name = node.label.trim().is_empty() || Some(&node.label) == node.hint.as_ref();
    let is_field = one.role == Role::TextField && has_no_name;
    let is_unnamed = screen.is_unnamed(control);
    if role.is_none() || !is_unnamed && !is_field {
        return None;
    }
    let beside = screen.beside_node(control)?;
    let text = screen.folded(beside);
    let is_plain = is_plain(screen.tree.nodes[beside].role);
    let is_caption = is_unnamed || is_plain && has_segment(bare(text), bare(wanted));
    (is_caption && fits(text)).then(|| found(None, text.into()))
}

/// The label of a row often repeats the button in it. When the row fits only because of that,
/// only the button counts.
fn innermost(screen: &Screen, fits: Vec<Fit>, is_fit: &dyn Fn(&str) -> bool) -> Vec<Fit> {
    let texts: HashMap<usize, &str> = fits
        .iter()
        .map(|fit| (fit.control, fit.text.as_str()))
        .collect();
    let around = |fit: &Fit| {
        let outer = |&control: &usize| screen.controls[control].outer;
        std::iter::successors(outer(&fit.control), outer).take(NESTED)
    };
    let repeats = |outer: &usize, inner: &Fit| {
        let text = texts.get(outer).copied().unwrap_or_default();
        says(text, &inner.text) && !is_fit(&text.replace(&inner.text, ""))
    };
    let covered = |fit: &Fit| {
        let outer: Vec<usize> = around(fit).filter(|outer| repeats(outer, fit)).collect();
        outer
    };
    let covered: HashSet<usize> = fits.iter().flat_map(covered).collect();
    let kept = |fit: &Fit| !covered.contains(&fit.control);
    fits.into_iter().filter(kept).collect()
}

/// A card is a single cell and still has lines of its own.
fn on_its_line(screen: &Screen, a: &Fit, b: &Fit) -> bool {
    in_same_cell(screen, a, b) && in_same_line(screen, a, b)
}

fn in_same_cell(screen: &Screen, a: &Fit, b: &Fit) -> bool {
    let cell = |fit: &Fit| screen.cell(fit.part.unwrap_or(screen.controls[fit.control].node));
    cell(a).is_some_and(|here| cell(b) == Some(here))
}

fn in_same_line(screen: &Screen, a: &Fit, b: &Fit) -> bool {
    let area = |fit: &Fit| match fit.part {
        Some(part) => screen.tree.nodes[part].area,
        None => screen.area(fit.control),
    };
    same_line(area(a), area(b))
}

fn reach(screen: &Screen, found: Found) -> Result<Hit, Miss> {
    let (control, part, row) = match found {
        Found::Point(x, y) => return Ok(at_point(screen, (x, y))),
        Found::Node(node) => return reach_node(screen, node),
        Found::Control { control, part, row } => (control, part, row),
    };
    let one = &screen.controls[control];
    let node = screen.node(control);
    let label = match part {
        Some(part) => one_line(&screen.tree.nodes[part].label),
        None => String::new(),
    };
    let label = Some(label).filter(|label| !label.is_empty());
    let label = words::short(&label.unwrap_or_else(|| one.label.clone()));
    let mut called = words::called(screen, control, &label);
    if let Some(row) = row {
        called += &format!(" in the row of {row}");
    }
    if !screen.is_visible(control) {
        return Err(outside(screen, one.node, called));
    }
    if !node.enabled {
        return Err(Miss::Disabled(called, one.role));
    }
    // A finger on the text of a row is sure to be on the row. The middle of the row may not be.
    // Only a switch does not always listen there.
    let text = part.filter(|_| node.role != Role::Switch);
    let text = text.map(|part| screen.tree.nodes[part].area);
    let text = text.filter(|&area| !visible(area).is_empty());
    let at = match text {
        Some(area) => screen.free_point(one.node, area),
        None => screen.tap_point(control),
    };
    let at = at.map_err(|under| covered(screen, &called, under))?;
    Ok(Hit {
        node: Some(one.node),
        label,
        role: one.role,
        at,
        called,
    })
}

fn covered(screen: &Screen, called: &str, under: Under) -> Miss {
    let by = match under {
        Under::Keyboard => "the keyboard".into(),
        Under::Control(node) => match screen.owner(node) {
            Some(control) => words::called(screen, control, &screen.controls[control].label),
            None => "another control".into(),
        },
    };
    Miss::Covered(called.into(), by)
}

fn reach_node(screen: &Screen, node: usize) -> Result<Hit, Miss> {
    let one = &screen.tree.nodes[node];
    let id = one.id.clone().unwrap_or_default();
    let called = format!("the control with the id {}", words::short(&id));
    if visible(one.area).is_empty() {
        return Err(outside(screen, node, called));
    }
    if !one.enabled {
        return Err(Miss::Disabled(called, one.role));
    }
    let at = screen.free_point(node, one.area);
    let at = at.map_err(|under| covered(screen, &called, under))?;
    Ok(Hit {
        node: Some(node),
        label: words::short(&one.label),
        role: one.role,
        at,
        called,
    })
}

/// The agent chose the point itself, so whatever is there gets the tap.
fn at_point(screen: &Screen, at: (f64, f64)) -> Hit {
    let point = words::point(at);
    let Some(control) = screen.control_at(at) else {
        return Hit {
            node: None,
            label: String::new(),
            role: Role::Other,
            at,
            called: point,
        };
    };
    let one = &screen.controls[control];
    let label = words::short(&one.label);
    Hit {
        node: Some(one.node),
        role: one.role,
        at,
        called: format!("{point} on {}", words::called(screen, control, &label)),
        label,
    }
}

/// The same text for a person who does not look at case, width, spacing and kinds of quotes.
/// Line breaks count as commas, because that is how a label with several lines is shown.
pub fn fold(text: &str) -> String {
    let mut folded = String::with_capacity(text.len());
    let mut gap = false;
    let mut letters = text.trim().chars().filter(|&letter| !is_unseen(letter));
    let mut next = letters.next();
    while let Some(letter) = next {
        next = letters.next();
        let in_number = !gap && ends_with_digit(&folded) && next.is_some_and(is_digit);
        let separates = matches!(letter, '\n' | '\r' | '，') || letter == ',' && !in_number;
        if letter.is_whitespace() && !separates {
            gap = true;
            continue;
        }
        let starts = folded.is_empty() || folded.ends_with(SEPARATOR);
        if separates && !starts {
            folded.push(SEPARATOR);
        }
        if !separates {
            folded.extend((gap && !starts).then_some(' '));
            fold_letter(letter, &mut folded);
        }
        gap = false;
    }
    // The key for the decimals of a calculator.
    if folded.is_empty() && text.contains([',', '，']) {
        folded.push(',');
    }
    folded
}

fn fold_letter(letter: char, folded: &mut String) {
    match narrow(letter) {
        '…' => folded.push_str("..."),
        '‘' | '’' => folded.push('\''),
        '“' | '”' => folded.push('"'),
        '\u{2010}' | '\u{2011}' => folded.push('-'),
        letter if letter.is_ascii() => folded.push(letter.to_ascii_lowercase()),
        letter => folded.extend(letter.to_lowercase()),
    }
}

/// Only tells how the letters around it are to be drawn.
pub fn is_unseen(letter: char) -> bool {
    matches!(
        letter,
        '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}'
            | '\u{feff}'
            | '\u{fe0e}'
            | '\u{fe0f}'
    )
}

pub fn narrow(letter: char) -> char {
    match letter {
        '！'..='～' => char::from_u32(letter as u32 - 0xfee0).unwrap_or(letter),
        other => other,
    }
}

fn is_digit(letter: char) -> bool {
    narrow(letter).is_ascii_digit()
}

fn ends_with_digit(folded: &str) -> bool {
    folded.ends_with(|letter: char| letter.is_ascii_digit())
}

fn is_exactly(text: &str, wanted: &str) -> bool {
    text == wanted
}

/// One of several things that a label joins, some of them in a row, or all.
pub fn has_segment(text: &str, wanted: &str) -> bool {
    text.match_indices(wanted).any(|(at, _)| {
        let (before, after) = (&text[..at], &text[at + wanted.len()..]);
        let begins = before.is_empty() || before.ends_with(SEPARATOR);
        begins && (after.is_empty() || after.starts_with(SEPARATOR))
    })
}

/// Without the sign after a caption: “Password *”, “Password:”.
fn bare(caption: &str) -> &str {
    caption.trim_end_matches(|letter: char| !letter.is_alphanumeric())
}

/// A label that was cut on its way to the agent ends with an ellipsis, and the cut may go through a number.
fn holds(text: &str, wanted: &str) -> bool {
    let cut = wanted.trim_end_matches("...");
    let is_cut = !cut.is_empty() && cut != wanted;
    text.contains(wanted) && !is_in_number(text, wanted) || is_cut && text.contains(cut)
}

fn contains(text: &str, wanted: &str) -> bool {
    text.contains(wanted)
}

/// Wherever it stands in this text, a number goes on before or after it: “Row 1” in “Row 17”. That
/// is always another one. Both are folded.
pub fn is_in_number(text: &str, wanted: &str) -> bool {
    let is_digit = |letter: Option<char>| letter.is_some_and(|letter| letter.is_ascii_digit());
    // “1,234” and “2.10” are one number each.
    let joins = |letter: Option<char>| matches!(letter, Some(',' | '.'));
    let goes_on = |letters: &mut dyn Iterator<Item = char>| {
        let next = letters.next();
        is_digit(next) || joins(next) && is_digit(letters.next())
    };
    let first = is_digit(wanted.chars().next());
    let last = is_digit(wanted.chars().next_back());
    let mut places = text.match_indices(wanted).peekable();
    places.peek().is_some()
        && places.all(|(at, _)| {
            let (before, after) = (&text[..at], &text[at + wanted.len()..]);
            first && goes_on(&mut before.chars().rev()) || last && goes_on(&mut after.chars())
        })
}

/// Whether a label already tells this text, as a word of its own. Both are folded.
pub fn says(label: &str, text: &str) -> bool {
    if text.is_empty() || label.len() < text.len() {
        return false;
    }
    label.match_indices(text).any(|(at, _)| {
        let before = label[..at].chars().next_back();
        let after = label[at + text.len()..].chars().next();
        let ends = |next: Option<char>| !next.is_some_and(char::is_alphanumeric);
        ends(before) && ends(after)
    })
}

/// Controls with a text that comes close, closest first.
fn alike(screen: &Screen, wanted: &str) -> Vec<usize> {
    let mut all: Vec<(f64, usize)> = Vec::new();
    for control in 0..screen.controls.len() {
        let one = &screen.controls[control];
        if !screen.is_visible(control) || one.role == Role::Keyboard {
            continue;
        }
        let nodes = std::iter::once(&one.node).chain(&one.parts);
        let scores = nodes.map(|&node| likeness(wanted, screen.folded(node)));
        let best = scores.fold(0.0, f64::max);
        if best >= ALIKE {
            all.push((best, control));
        }
    }
    all.sort_by(|a, b| b.0.total_cmp(&a.0));
    all.into_iter().map(|(_, control)| control).collect()
}

/// How many letters and pairs of letters two texts share. In Chinese one wrong letter of two
/// breaks every pair, so there only letters count.
pub fn likeness(a: &str, b: &str) -> f64 {
    const ENOUGH: usize = 60;
    let letters = |text: &str| text.chars().take(ENOUGH).collect::<Vec<char>>();
    let (a, b) = (letters(a), letters(b));
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let single = shared(&a, &b);
    if a.iter().any(|&letter| letter >= '\u{2e80}') {
        return single;
    }
    let pairs = |text: &[char]| -> Vec<(char, char)> {
        text.windows(2).map(|pair| (pair[0], pair[1])).collect()
    };
    (single + shared(&pairs(&a), &pairs(&b))) / 2.0
}

fn shared<T: PartialEq + Copy>(a: &[T], b: &[T]) -> f64 {
    let mut left = b.to_vec();
    let mut count = 0;
    for one in a {
        if let Some(at) = left.iter().position(|other| other == one) {
            left.swap_remove(at);
            count += 1;
        }
    }
    2.0 * f64::from(count) / (a.len() + b.len()).max(1) as f64
}

#[cfg(test)]
#[path = "find_tests.rs"]
mod tests;
