//! The sentences an agent reads. English, whatever language the phone speaks: what the phone
//! shows is quoted as it is.

use mirror_input::{AppsError, Area, EyesError, Role, Typed};
use serde_json::{Value, json};

use super::change::Change;
use super::find::{Hit, Miss};
use super::observe::{
    List, Screen, Under, content, one_line, reference, thousandths, with_line_breaks,
};
use crate::protocol::CallError;

/// Of a label in a sentence.
const SHORT: usize = 80;
/// Of a label or a content in the list of `observe`.
const LONG: usize = 300;

/// What was done to what, and what happened: "Tapped “Bluetooth” (switch). It is on now."
/// `done`: "Tapped", or a whole phrase when there is no hit, "Pressed home".
pub fn acted(done: &str, hit: Option<&Hit>, change: &Change) -> String {
    tell(vec![with_hit(done, hit)], change)
}

/// What became of a text.
pub struct Text<'a> {
    pub read_back: &'a Typed,
    /// It stands behind what was there before.
    pub added: bool,
    /// What the field says is not repeated. `change::hide` does that for the `Change`.
    pub secret: bool,
    /// What the field should say.
    pub wanted: &'a str,
    /// What else was done, or was not. Whole sentences.
    pub notes: &'a [&'a str],
}

/// `acted` for a text.
pub fn typed(into: Option<&Hit>, text: &Text, change: &Change) -> String {
    if text.wanted.is_empty() {
        return emptied(into, text, change);
    }
    let done = if into.is_some() {
        "Typed into"
    } else {
        "Typed"
    };
    let says = match text.read_back {
        Typed::Same if text.added => "The field has this text now, behind what was there".into(),
        Typed::Same => "The field has exactly this text now".into(),
        Typed::InBoxes => "Each box from there on has one letter of it now".into(),
        Typed::Differs(_) if text.secret => "But the field has another text now".into(),
        Typed::Differs(held) => differs(held, text.wanted),
        Typed::Unknown => "What the field says now could not be read back".into(),
    };
    let sentences = [with_hit(done, into), says].into_iter().chain(notes(text));
    tell(sentences.collect(), change)
}

fn emptied(field: Option<&Hit>, text: &Text, change: &Change) -> String {
    let (done, says) = match text.read_back {
        Typed::Same | Typed::InBoxes => ("Emptied", None),
        Typed::Differs(_) if text.secret => {
            let says = "But there is still a text in it";
            ("Tried to empty", Some(says.into()))
        }
        Typed::Differs(held) => {
            let held = cut(&with_line_breaks(held), LONG);
            let says = format!("But the field still says “{held}”");
            ("Tried to empty", Some(says))
        }
        Typed::Unknown => (
            "Emptied",
            Some("What the field says now could not be read back".into()),
        ),
    };
    let done = [with_hit(done, field)].into_iter().chain(says);
    tell(done.chain(notes(text)).collect(), change)
}

fn notes(text: &Text) -> impl Iterator<Item = String> {
    text.notes.iter().map(|note| note.to_string())
}

/// A text that is cut here looks like one that the app has cut, so a long one comes with numbers.
fn differs(held: &str, wanted: &str) -> String {
    let count = |text: &str| text.chars().count();
    let (is, should) = (count(held), count(wanted));
    let held_too = held.chars().zip(wanted.chars());
    let same = held_too.take_while(|(a, b)| a == b).count();
    if is > 0 && same == is && should > SHORT {
        return format!(
            "But the field has only the first {is} of the {should} characters that it should \
             have, and ends with {}",
            around(held, is)
        );
    }
    let says = cut(&with_line_breaks(held), LONG);
    let says = format!("But the field says “{says}”, which is not what was typed");
    if is == 0 || is.max(should) <= SHORT {
        return says;
    }
    format!(
        "{says}. It has {is} characters instead of {should}, and differs from character {} on: {} \
         instead of {}",
        same + 1,
        around(held, same),
        around(wanted, same)
    )
}

/// What stands around this place of a long text.
fn around(text: &str, at: usize) -> String {
    let from = at.saturating_sub(SHORT / 4);
    let part: String = text.chars().skip(from).collect();
    let before = if from > 0 { "…" } else { "" };
    format!("“{before}{}”", cut(&with_line_breaks(&part), SHORT / 2))
}

fn tell(mut sentences: Vec<String>, change: &Change) -> String {
    let mut what = change.what.as_slice();
    if let (Some(state), [_, rest @ ..]) = (change.state, what) {
        sentences.push(format!("It is {state} now"));
        what = rest;
    }
    if !change.changed {
        // The app still compares pictures there, and then says what it found.
        let nothing = match (change.cut, change.uncovered.is_empty()) {
            _ if change.unread => {
                "The controls on the screen could not be read, so they do not tell what it did"
            }
            (true, _) => "No change was found, but the screen could not be read to its end",
            (false, true) => "Nothing changed",
            (false, false) => "No control changed",
        };
        sentences.push(nothing.into());
    }
    sentences.extend_from_slice(what);
    if change.more > 0 {
        sentences.push(format!("And {} more changes", change.more));
    }
    if change.may_run {
        sentences.push(
            "That may be a clock that runs by itself: the page was not watched for long enough before to tell"
                .into(),
        );
    }
    sentences
        .iter()
        .map(|one| format!("{one}. "))
        .collect::<String>()
        .trim_end()
        .into()
}

/// It was sent, and then the phone stopped answering.
pub fn unknown(done: &str, hit: Option<&Hit>) -> CallError {
    let done = with_hit(done, hit);
    error(
        "UNKNOWN_OUTCOME",
        format!(
            "{done}, but the screen could not be read afterwards, so nobody knows what it did. \
             Do not repeat it. Call observe first and look."
        ),
    )
}

/// Nothing was done: the picture and the controls hear of a turn one after the other, and in between everything has
/// two places.
pub fn turning() -> CallError {
    error(
        "PHONE_NOT_READY",
        "The phone was not touched: it was turned, and the picture in AgentMobile does not fit \
         its controls yet, so the touch would land somewhere else. Wait a moment, call observe \
         and try again, or call set_orientation for how it should be."
            .into(),
    )
}

/// Nothing was done: this was chosen for a picture that had the other direction.
pub fn turned() -> CallError {
    error(
        "STALE_REF",
        "The phone was turned after this was sent, so the same coordinates are somewhere else \
         now and nothing was done. Call observe again."
            .into(),
    )
}

/// A finger that went from one control to another.
pub fn moved(is_drag: bool, from: &Hit, to: &Hit) -> String {
    let done = if is_drag { "Dragged" } else { "Swiped" };
    format!("{done} from {} to {}", from.called, to.called)
}

/// What was done before that, as whole sentences.
pub fn with_notes(mut error: CallError, notes: &[&str]) -> CallError {
    for note in notes {
        error.message += &format!(" {note}.");
    }
    error
}

fn with_hit(done: &str, hit: Option<&Hit>) -> String {
    match hit {
        Some(hit) => format!("{done} {}", hit.called),
        None => done.into(),
    }
}

/// The whole of `observe`.
pub fn observation(screen: &Screen, list: &List) -> String {
    let mut lines = vec![head(screen, list)];
    lines.extend(list.shown.iter().map(|&control| line(screen, control)));
    if list.left_out > 0 {
        lines.push(format!(
            "{} more controls were left out. Name one by its text to reach it.",
            list.left_out
        ));
    }
    if list.outside > 0 {
        lines.push(format!(
            "{} more are outside the picture. Scroll to see them.",
            list.outside
        ));
    }
    if !list.uncovered.is_empty() {
        let areas: Vec<String> = list.uncovered.iter().map(corners).collect();
        lines.push(format!(
            "No control tells what is in these areas (left, top, right, bottom): {}. A picture \
             does, if it matters.",
            areas.join(" ")
        ));
    }
    lines.join("\n")
}

fn head(screen: &Screen, list: &List) -> String {
    let app = match &screen.tree.app {
        Some(app) => format!("{} ({})", app.name, app.id),
        None => "the home screen".into(),
    };
    let complete = match screen.tree.complete {
        true => "complete",
        false => "not complete, the phone stopped reading at its limit",
    };
    let (width, height) = list.size;
    let direction = direction(screen.tree.landscape);
    format!(
        "Observation {}: {app}, {direction}, {width} x {height}, {complete}, {} controls",
        list.id,
        list.shown.len() + list.left_out
    )
}

fn corners(area: &Area) -> String {
    format!("({}, {}, {}, {})", area.0, area.1, area.2, area.3)
}

/// `e5 switch “Bluetooth” on (0.5, 0.31)`
pub fn line(screen: &Screen, control: usize) -> String {
    let one = &screen.controls[control];
    let node = screen.node(control);
    let mut words = vec![reference(control)];
    words.extend(role(one.role));
    if one.role == Role::Keyboard {
        words.push("(type_text writes, its keys are left out)".into());
        return words.join(" ");
    }
    words.push(match one.label.is_empty() {
        true => stand_in(screen, control),
        false => format!("“{}”", cut(&one.label, LONG)),
    });
    let is_field = one.role == Role::TextField;
    words.push(match content(node) {
        _ if node.password => "password".into(),
        Some(value) => format!("= “{}”", cut(&with_line_breaks(value), LONG)),
        // It may hold what it is called, as the display of a calculator does.
        None if is_field && node.value.as_deref().unwrap_or_default().is_empty() => "empty".into(),
        None => String::new(),
    });
    let selects = matches!(one.role, Role::Tab | Role::Radio);
    let told = one.checked.filter(|&on| on || !selects);
    words.extend(told.map(|on| state(one.role, on).to_owned()));
    words.extend((!node.enabled).then(|| "disabled".into()));
    words.extend((is_field && node.focused).then(|| "focused".into()));
    words.push(match screen.tap_point(control) {
        Ok(at) => point(at),
        Err(Under::Keyboard) => "under the keyboard".into(),
        Err(Under::Control(_)) => "under another control".into(),
    });
    words.retain(|word| !word.is_empty());
    words.join(" ")
}

/// For a control without a text: what stands next to it, or its id.
fn stand_in(screen: &Screen, control: usize) -> String {
    if let Some(beside) = screen.beside(control) {
        return format!("next to {}", quoted(&beside));
    }
    let id = screen.node(control).id.as_deref();
    id.map(|id| format!("id {}", short(id))).unwrap_or_default()
}

/// In the middle of a sentence: `“Bluetooth” (switch)`.
pub fn called(screen: &Screen, control: usize, label: &str) -> String {
    let role = role(screen.controls[control].role);
    if label.is_empty() {
        return with_first_letter(&name(screen, control), char::to_ascii_lowercase);
    }
    match role {
        Some(role) => format!("{} ({role})", quoted(label)),
        None => quoted(label),
    }
}

fn with_first_letter(text: &str, change: fn(&char) -> char) -> String {
    let mut letters = text.chars();
    let first = letters.next().map(|first| change(&first));
    first.into_iter().chain(letters).collect()
}

/// At the start of a sentence: everything it says.
pub fn name(screen: &Screen, control: usize) -> String {
    let one = &screen.controls[control];
    if one.role == Role::Keyboard {
        return "The keyboard".into();
    }
    if !one.label.is_empty() {
        return quoted(&one.label);
    }
    let role = role(one.role).unwrap_or_else(|| "control".into());
    match stand_in(screen, control) {
        words if words.is_empty() => format!("A {role} without a name"),
        words => format!("The {role} {words}"),
    }
}

/// The same for a control that stays. Its first text is enough, and the others may change.
pub fn title(screen: &Screen, control: usize) -> String {
    let title = screen.texts(control).next();
    title.map_or_else(|| name(screen, control), quoted)
}

/// As the agent writes it. `None`: the phone did not say.
pub fn role(role: Role) -> Option<String> {
    let name = serde_json::to_value(role).ok()?;
    let name = name.as_str().filter(|_| role != Role::Other)?;
    Some(name.into())
}

pub fn state(role: Role, on: bool) -> &'static str {
    match (role, on) {
        (Role::Switch | Role::Checkbox, true) => "on",
        (Role::Switch | Role::Checkbox, false) => "off",
        // Also a row or a button: a list marks the one that was tapped.
        (_, true) => "selected",
        (_, false) => "not selected",
    }
}

pub fn direction(landscape: bool) -> &'static str {
    match landscape {
        true => "landscape",
        false => "portrait",
    }
}

pub fn point(at: (f64, f64)) -> String {
    format!("({}, {})", thousandths(at.0), thousandths(at.1))
}

pub fn quoted(text: &str) -> String {
    format!("“{}”", short(text))
}

/// The same for what a field holds, where a new line is no comma.
pub fn quoted_content(text: &str) -> String {
    format!("“{}”", cut(&with_line_breaks(text), SHORT))
}

pub fn short(text: &str) -> String {
    cut(&one_line(text), SHORT)
}

pub fn cut(text: &str, length: usize) -> String {
    match text.char_indices().nth(length) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text.into(),
    }
}

fn error(code: &str, message: String) -> CallError {
    CallError {
        code: code.into(),
        message,
        data: None,
    }
}

pub fn invalid(message: &str) -> CallError {
    error("INVALID_ARGUMENT", message.into())
}

impl From<Miss> for CallError {
    fn from(miss: Miss) -> Self {
        let at_start = |what: &str| with_first_letter(what, char::to_ascii_uppercase);
        let candidates = |all: &[super::find::Candidate]| {
            let all: Vec<Value> = all.iter().map(super::find::Candidate::json).collect();
            (!all.is_empty()).then(|| json!({"candidates": all}))
        };
        match miss {
            Miss::Invalid(why) => invalid(&why),
            Miss::Stale(id) => error(
                "STALE_REF",
                format!(
                    "The screen is not the one of {id} any more, so nothing was done. Call \
                     observe again, or use tap_text, which looks for the text by itself."
                ),
            ),
            Miss::Turned(id) => error(
                "STALE_REF",
                format!(
                    "The phone was turned after {id}, so its coordinates are somewhere else now \
                     and nothing was done. Call observe again."
                ),
            ),
            Miss::NotFound {
                why,
                near,
                complete,
            } => {
                let next = match (near.is_empty(), complete) {
                    (false, true) => "The candidates are what comes close.",
                    (true, true) => "Scroll to look further, or call observe to see what is there.",
                    (true, false) => {
                        "But the screen could not be read to its end. A picture may show it."
                    }
                    (false, false) => {
                        "But the screen could not be read to its end. A picture may show it. The \
                         candidates are what comes close in the part that was read."
                    }
                };
                CallError {
                    data: candidates(&near),
                    ..error("NOT_FOUND", format!("{why} {next}"))
                }
            }
            Miss::Ambiguous {
                wanted,
                found,
                count,
            } => CallError {
                data: candidates(&found),
                ..error(
                    "AMBIGUOUS",
                    format!(
                        "{count} controls fit {wanted}, so nothing was done. Choose one of the \
                         candidates by its ref, or narrow it down with role or same_row_as."
                    ),
                )
            },
            Miss::Outside(what, Some(side)) => error(
                "NOT_FOUND",
                format!(
                    "{} is outside the picture. Scroll first, with show set to {side}.",
                    at_start(&what)
                ),
            ),
            Miss::Outside(what, None) => error(
                "NOT_FOUND",
                format!(
                    "{} has no place on the screen. Call observe to see what is there.",
                    at_start(&what)
                ),
            ),
            Miss::Covered(what, by) => error(
                "NOT_FOUND",
                format!(
                    "{} is under {by}, so nothing was done. Scroll to bring it out, or close \
                     what covers it.",
                    at_start(&what)
                ),
            ),
            Miss::Disabled(what, Role::TextField) => error(
                "FIELD_REFUSED",
                format!(
                    "{} is disabled and takes no text. Look at what it depends on.",
                    at_start(&what)
                ),
            ),
            Miss::Disabled(what, _) => error(
                "INVALID_ARGUMENT",
                format!(
                    "{} is disabled, so nothing was done. Something else on the screen may \
                     have to be filled in or chosen first.",
                    at_start(&what)
                ),
            ),
        }
    }
}

/// The agent and the person have no copy of this repository.
const RUNNER_GUIDE: &str = "https://github.com/francize/agent-mobile/blob/main/docs/runner.md";

/// Why the screen could not be read, or a text not be typed.
pub fn phone(failed: &EyesError) -> CallError {
    let (code, message) = match failed {
        EyesError::Busy => (
            "TREE_BUSY",
            "Another automation tool is reading the screen of the phone. Ask the person to stop \
             it, then try again."
                .into(),
        ),
        EyesError::NotResponding => (
            "APP_NOT_RESPONDING",
            "The app on the phone did not answer in time. It may be busy, or its page is very \
             long. Wait a moment and try again. Only if that goes on, stop the app and open it \
             again."
                .into(),
        ),
        EyesError::RunnerRequired => (
            "RUNNER_REQUIRED",
            format!(
                "The Runner is not installed on this iPhone, and nothing can be read without it. \
                 Ask the person to install it: {RUNNER_GUIDE}"
            ),
        ),
        EyesError::RunnerOutdated => (
            "RUNNER_OUTDATED",
            format!(
                "The Runner on this iPhone is too old for this app. Ask the person to update the \
                 repository, then build and install the Runner again: {RUNNER_GUIDE}"
            ),
        ),
        EyesError::RunnerFailed(why) => {
            let days = match why.contains("signature") {
                true => " A signature of a free Apple account ends after 7 days.",
                false => "",
            };
            let message = format!(
                "The Runner on this iPhone does not start: {why}. Ask the person to look at \
                 it.{days} What helps: {RUNNER_GUIDE}"
            );
            ("RUNNER_FAILED", message)
        }
        EyesError::FieldRefused(why) => (
            "FIELD_REFUSED",
            format!("Nothing was typed: {why}. Choose another field or another text."),
        ),
        EyesError::Gone => (
            "STALE_REF",
            "The control is not on the screen any more. Call observe again.".into(),
        ),
        EyesError::NotEmptied => (
            "FIELD_REFUSED",
            "Nothing was typed: the field could not be emptied, and a part of what was in it may \
             be gone. Call observe and look at it before you try again."
                .into(),
        ),
        EyesError::Unknown => (
            "UNKNOWN_OUTCOME",
            "The phone did not say whether it was done. Look at the screen with observe before you \
             send it again."
                .into(),
        ),
        EyesError::Unsupported => return unsupported(),
        EyesError::NotConnected => return not_connected(),
        EyesError::Failed(why) => return failed_with(why),
    };
    error(code, message)
}

/// Why something about the apps or files of the phone did not work.
pub fn apps(failed: &AppsError) -> CallError {
    match failed {
        AppsError::Unsupported => unsupported(),
        AppsError::NoSuchApp => error(
            "NOT_FOUND",
            "There is no such app on the phone. Call list_apps for the names.".into(),
        ),
        AppsError::Refused(why) if is_whole(why) => error("INVALID_ARGUMENT", sentence(why)),
        AppsError::Refused(why) => error(
            "INVALID_ARGUMENT",
            format!(
                "The phone refused: {why}. The same again will not work, so change what you ask for."
            ),
        ),
        AppsError::Timeout => error(
            "TIMEOUT",
            "The phone took too long to answer. It may still have done it, so look before you \
             ask again."
                .into(),
        ),
        AppsError::DidNotOpen(why) => error(
            "TIMEOUT",
            format!(
                "It did not open. {} If it crashed, crash_logs says why.",
                sentence(why)
            ),
        ),
        AppsError::NotConnected => not_connected(),
        AppsError::Failed(why) if is_whole(why) => error("PHONE_NOT_READY", sentence(why)),
        AppsError::Failed(why) => failed_with(why),
    }
}

/// The same for what only asked the phone for something.
pub fn asked(failed: &AppsError) -> CallError {
    match failed {
        AppsError::Timeout => error(
            "TIMEOUT",
            "The phone took too long to answer. Nothing was changed on it. Try again once.".into(),
        ),
        other => apps(other),
    }
}

/// Such a reason already says what to do next.
pub fn is_whole(why: &str) -> bool {
    why.ends_with('.')
}

/// A reason as a sentence of its own.
pub fn sentence(why: &str) -> String {
    let why = with_first_letter(why, char::to_ascii_uppercase);
    match is_whole(&why) {
        true => why,
        false => format!("{why}."),
    }
}

fn unsupported() -> CallError {
    error(
        "UNSUPPORTED",
        "This phone cannot do that. Look for another way on its screen.".into(),
    )
}

fn not_connected() -> CallError {
    error(
        "PHONE_NOT_READY",
        "There is no connection to the phone. Ask phone_status until it is ready.".into(),
    )
}

/// Whether it says that the phone is gone. Other reasons why it is not ready pass by themselves.
pub fn is_gone(failed: &CallError) -> bool {
    let gone = [not_connected(), super::not_connected()];
    gone.iter()
        .any(|gone| failed.code == gone.code && failed.message.starts_with(&gone.message))
}

fn failed_with(why: &str) -> CallError {
    error(
        "PHONE_NOT_READY",
        format!("The phone gave no answer that can be used: {why}. Try again once."),
    )
}

#[cfg(test)]
#[path = "words_tests.rs"]
mod tests;
