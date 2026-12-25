//! `type_text` and `set_orientation`.
//!
//! How a text gets into a field depends on the phone and on the field:
//!
//! | | |
//! | --- | --- |
//! | Android, most fields | set as the value, without focus, keyboard or clipboard |
//! | Android, fields that only take a paste, editors that an app draws itself | tap, wait until they have the focus, paste |
//! | iPhone | tap, wait until the field has the focus, type at the cursor, or replace |
//!
//! Whatever goes to the phone goes there once. A second attempt could type the text twice.

mod field;
pub mod secret;
mod turn;
mod write;

use std::time::Duration;

use mirror_input::{Mark, Tree, Typed};
use serde_json::{Value, json};

use super::find::{self, Target};
use super::{Done, Kit, Outcome, change, invalid, look, tools, words};
use crate::protocol::CallError;
use field::Found;
use write::{Written, press_return, write};

/// Of a text on its way to an iPhone. Then the Runner is still waited for when it has to empty the field first.
const LONGEST: Duration = Duration::from_secs(35);

pub async fn run(tool: &str, args: Value, kit: &mut Kit) -> Outcome {
    match tool {
        "type_text" => type_text(&args, kit).await,
        "set_orientation" => turn::set_orientation(&args, kit).await,
        _ => Err(tools::unknown(tool)),
    }
}

/// What is wrong with the arguments, whatever the screen shows.
pub fn check(tool: &str, args: &Value) -> Result<(), CallError> {
    match tool {
        "set_orientation" => turn::direction(args).map(drop),
        _ => Order::parse(args).map(drop),
    }
}

/// How long the text of `type_text` is on its way, when it goes well.
pub fn typing_time(args: &Value, android: bool) -> Duration {
    // An Android phone gets it at once.
    let text = args["text"].as_str().filter(|_| !android);
    text.map_or(Duration::ZERO, mirror_input::typing_time)
        .min(LONGEST)
}

struct Order {
    text: String,
    into: Option<Target>,
    clear: bool,
    submit: bool,
    secret: bool,
}

impl Order {
    /// No error repeats the text.
    fn parse(args: &Value) -> Result<Self, CallError> {
        let flag = |name: &str| match &args[name] {
            Value::Null => Ok(false),
            Value::Bool(on) => Ok(*on),
            _ => Err(invalid(format!("{name} has to be true or false."))),
        };
        let text = args["text"].as_str();
        let text = text.ok_or_else(|| invalid("text has to be a text."))?;
        let into = match &args["into"] {
            Value::Null => None,
            into => Some(field::parse(into)?),
        };
        let order = Self {
            text: text.into(),
            into,
            clear: flag("clear")?,
            submit: flag("submit")?,
            secret: flag("secret")?,
        };
        if order.text.is_empty() && !order.clear && !order.submit {
            return Err(invalid(
                "There is nothing to do: text is empty, and neither clear nor submit is set.",
            ));
        }
        Ok(order)
    }

    /// Without this the call only presses Return.
    fn types(&self) -> bool {
        self.clear || !self.text.is_empty()
    }

    /// As a sentence begins, before the name of the field.
    fn done(&self) -> &'static str {
        match (self.types(), self.text.is_empty()) {
            (false, _) => "Pressed Return in",
            (true, true) => "Emptied",
            (true, false) => "Typed into",
        }
    }

    /// What the field should say then. `None`: nobody knows what it said before.
    fn result(&self, before: Option<&str>) -> Option<String> {
        match self.clear {
            true => Some(self.text.clone()),
            false => before.map(|before| format!("{before}{}", self.text)),
        }
    }
}

async fn type_text(args: &Value, kit: &mut Kit) -> Outcome {
    let order = Order::parse(args)?;
    let outcome = carry_out(&order, kit).await;
    kit.secrets.strike(outcome)
}

async fn carry_out(order: &Order, kit: &mut Kit) -> Outcome {
    let found = field::find(kit, order.into.as_ref()).await;
    // Only now, or a control with the same words would not be found.
    if order.secret {
        kit.secrets.add(&order.text);
    }
    let found = found?;
    let others = |into| find::others(&found.before.tree, into);
    let others = order.into.as_ref().and_then(others);
    let mut mark = found.mark;
    let mut written = match order.types() {
        true => write(order, &found, kit).await?,
        false => Written {
            place: field::ready(kit, &found).await?,
            before: None,
            typed: Typed::Unknown,
            notes: Vec::new(),
        },
    };
    written.keep_secret(order, kit);
    if order.submit && matches!(written.typed, Typed::Differs(_)) {
        written.notes.push(
            "Return was not pressed because of that. To press it anyway, call type_text with an \
             empty text and submit",
        );
    } else if order.submit {
        let pressed = press_return(order, &found, &written.place, kit).await;
        mark = pressed.map_err(|why| words::with_notes(why, &written.notes))?;
        if order.types() {
            written.notes.push("Return was pressed once");
        }
    }
    let done = tell(order, found, written, mark, kit).await?;
    Ok(done.adding(others))
}

/// What the field says, and what else changed.
async fn tell(order: &Order, found: Found, written: Written, mark: Mark, kit: &Kit) -> Outcome {
    let Found {
        before: mut screen,
        place,
        hit,
        ..
    } = found;
    let before = written.before.as_deref();
    let wanted = order.result(before);
    // Also what is no secret of this call: the text may stand behind one of an earlier call.
    let holds_secret = matches!(&written.typed, Typed::Differs(held) if kit.secrets.are_in(held));
    let done = order.done();
    let now = kit.eyes.settled(mark).await;
    let mut now: Tree =
        now.map_err(|_| words::with_notes(words::unknown(done, Some(&hit)), &written.notes))?;
    kit.secrets.hide(&mut screen.tree);
    if let Some(place) = place.filter(|_| order.secret) {
        change::hide(&mut screen.tree, &mut now, place.node);
    }
    let mut change = look::compare(kit, screen, now, Some(&hit));
    // Nothing here tells whether something appeared in a field that nobody may read. The picture
    // does.
    if !change.changed && order.types() && (order.secret || written.place.is_password()) {
        change.uncovered.insert(0, written.place.area());
    }
    let mut ok = change.result(Some(&hit));
    if !order.types() {
        let text = words::acted(done, Some(&hit), &change);
        return Ok(Done { ok, text });
    }
    ok["verified"] = match &written.typed {
        Typed::Same | Typed::InBoxes => json!(true),
        Typed::Differs(_) => json!(false),
        Typed::Unknown => json!("unknown"),
    };
    let text = words::Text {
        read_back: &written.typed,
        added: !order.clear && before.is_some_and(|before| !before.is_empty()),
        secret: order.secret || holds_secret,
        wanted: wanted.as_deref().unwrap_or(&order.text),
        notes: &written.notes,
    };
    let text = words::typed(Some(&hit), &text, &change);
    Ok(Done { ok, text })
}

#[cfg(test)]
#[path = "typing/tests.rs"]
mod tests;
