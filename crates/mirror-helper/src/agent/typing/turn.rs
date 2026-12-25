//! `set_orientation`. Only this call turns the phone. Nothing turns it back afterwards, also not
//! when a person takes over.

use mirror_input::EyesError;
use serde_json::{Value, json};

use super::super::change::{self, Change};
use super::super::look::{self, Before};
use super::super::{Done, Kit, Outcome, error, invalid, words};
use crate::protocol::CallError;

/// Whether it is to be landscape.
pub fn direction(args: &Value) -> Result<bool, CallError> {
    match args["to"].as_str() {
        Some("portrait") => Ok(false),
        Some("landscape") => Ok(true),
        _ => Err(invalid("to has to be portrait or landscape.")),
    }
}

pub async fn set_orientation(args: &Value, kit: &mut Kit) -> Outcome {
    let wanted = direction(args)?;
    let before = look::before(kit, &[]).await?;
    // An app that stays as it is hides how the phone is turned, and the next one would show it.
    let is_shown = before.mark.is_some() && before.tree.landscape == wanted;
    let app = before.tree.app.as_ref().map(|app| words::quoted(&app.name));
    let old = kit.hands.view();
    // First, because this call may be stopped half way.
    kit.hands.expect_turn(Some(wanted));
    kit.hands.acts();
    let turned = match kit.eyes.turn(wanted).await {
        // The phone may have done it all the same. Then the screen shows it, unless it did before.
        Err(why) if is_unsure(&why) && !is_shown => {
            kit.eyes.read().await.map(|tree| tree.landscape)
        }
        turned => turned,
    };
    let is_landscape = match turned {
        Ok(is_landscape) => is_landscape,
        Err(why) if is_unsure(&why) => return Err(unknown(wanted)),
        Err(why) => {
            kit.hands.expect_turn(is_shown.then_some(wanted));
            look::undone(kit, before);
            return Err(words::phone(&why));
        }
    };
    kit.hands.expect_turn(Some(is_landscape));
    if is_landscape != wanted {
        look::undone(kit, before);
        return Ok(refused(is_landscape, app));
    }
    if is_shown {
        look::undone(kit, before);
        return Ok(already(wanted));
    }
    let done = format!("The phone is in {} now", words::direction(is_landscape));
    let picture = kit.hands.picture_turned(is_landscape, old);
    let (is_ready, mut change) = tokio::join!(picture, what_changed(kit, before));
    let ok = change.result(None);
    // `done` has said that.
    let turned = change::turned(is_landscape);
    change.what.retain(|line| *line != turned);
    let mut result = Done {
        ok,
        text: words::acted(&done, None, &change),
    };
    result.text += " It stays like this until somebody turns it back.";
    if !is_ready {
        result.text +=
            " The picture here has not turned yet, and touches are refused until it has.";
    }
    Ok(with_direction(result, is_landscape))
}

/// The phone has turned, also when the screen cannot be read.
async fn what_changed(kit: &Kit, before: Before) -> Change {
    let change = match before.mark {
        Some(_) => look::change(kit, before, None).await,
        None => None,
    };
    change.unwrap_or_else(|| Change {
        changed: true,
        ..Change::default()
    })
}

fn is_unsure(why: &EyesError) -> bool {
    use EyesError::*;
    matches!(why, Unknown | NotResponding | NotConnected | Failed(_))
}

/// The phone does not say whether it had to do anything.
fn already(landscape: bool) -> Done {
    let (is, other) = (words::direction(landscape), words::direction(!landscape));
    let text = format!(
        "The screen was in {is} already, and nothing on it changed. The phone itself is not held \
         in {other} any more, in case the app in front hid that."
    );
    let ok = json!({ "sent": true, "changed": false });
    with_direction(Done { ok, text }, landscape)
}

fn refused(landscape: bool, app: Option<String>) -> Done {
    let (is, other) = (words::direction(landscape), words::direction(!landscape));
    let who = match app {
        Some(app) => format!("{app}, the app in front,"),
        None => "the home screen".into(),
    };
    let text = format!(
        "The phone did not turn and is still in {is}: {who} does not show itself in {other}. Go \
         on in {is}, or open an app that turns."
    );
    let ok = json!({ "sent": true, "changed": false });
    with_direction(Done { ok, text }, landscape)
}

fn with_direction(mut done: Done, landscape: bool) -> Done {
    done.ok["orientation"] = words::direction(landscape).into();
    done
}

fn unknown(landscape: bool) -> crate::protocol::CallError {
    error(
        "UNKNOWN_OUTCOME",
        format!(
            "The phone was told to turn to {}, and then it did not answer, so nobody knows how it \
             is turned now. Call set_orientation again before you touch it.",
            words::direction(landscape)
        ),
    )
}
