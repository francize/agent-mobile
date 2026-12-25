//! Tools that take several looks or steps: `scroll`, `wait_for` and `batch`. They end by
//! `Kit::until`. When a person, the app or a lost phone ends them earlier, the desk drops their
//! future and lifts the finger, so nothing here has to watch for that.

pub mod batch;
mod scroll;
#[cfg(test)]
mod stage;
mod track;
mod wait;
mod went;

use std::time::Duration;

use mirror_input::{EyesError, Seen, Tree};
use serde_json::Value;
use tokio::time::timeout_at;

use super::find::{Spot, Target};
use super::observe::Screen;
use super::{Kit, Outcome, invalid, tools, words};
use crate::protocol::CallError;

/// After `Kit::until`, for what began in time. Ten seconds after it nobody listens any more.
pub const GRACE: Duration = Duration::from_secs(3);

pub async fn run(tool: &str, args: Value, kit: &mut Kit) -> Outcome {
    match tool {
        "scroll" => scroll::run(args, kit).await,
        "wait_for" => wait::run(args, kit).await,
        "batch" => batch::run(args, kit).await,
        _ => Err(tools::unknown(tool)),
    }
}

/// What is wrong with the arguments, whatever the screen shows.
pub fn check(tool: &str, args: &Value) -> Result<(), CallError> {
    match tool {
        "scroll" => scroll::check(args),
        _ => wait::check(args),
    }
}

/// A phone that hangs must not hold the answer back.
async fn in_time<T>(kit: &Kit, asked: Seen<'_, T>) -> Result<T, EyesError> {
    let answer = timeout_at(kit.until + GRACE, asked).await;
    answer.unwrap_or(Err(EyesError::NotResponding))
}

/// What to look for.
fn wanted(value: &Value) -> Result<Target, CallError> {
    match Target::parse(value)? {
        Target::Spot(Spot::Point { .. }) => Err(invalid(
            "Coordinates do not say what should be there. Give the text or the id of a control.",
        )),
        target => Ok(target),
    }
}

/// In a sentence.
fn named(target: &Target) -> String {
    match target {
        Target::Label(label) => words::quoted(&label.text),
        Target::Spot(Spot::Id(id)) => format!("the control with the id {}", words::short(id)),
        Target::Spot(Spot::Ref { reference, .. }) => reference.clone(),
        Target::Spot(Spot::Point { x, y, .. }) => words::point((*x, *y)),
    }
}

/// The screen in one line. Never what somebody typed into a field.
fn shown(tree: &Tree) -> String {
    const LETTERS: usize = 300;
    let app = tree.app.as_ref().map(|app| app.name.as_str());
    let place = app.unwrap_or("The home screen");
    let screen = Screen::of(tree);
    let controls = (0..screen.controls.len()).filter(|&control| screen.is_visible(control));
    let labels = controls.map(|control| screen.controls[control].label.as_str());
    let labels: Vec<&str> = labels.filter(|label| !label.is_empty()).collect();
    let mut told = Vec::new();
    let mut letters = 0;
    for label in &labels {
        let label = words::quoted(label);
        letters += label.chars().count();
        if letters > LETTERS {
            break;
        }
        told.push(label);
    }
    match (told.len(), labels.len() - told.len()) {
        (0, _) => format!("{place} shows no control with a text now."),
        (_, 0) => format!("{place} shows {} now.", told.join(", ")),
        (_, more) => format!("{place} shows {} and {more} more now.", told.join(", ")),
    }
}
