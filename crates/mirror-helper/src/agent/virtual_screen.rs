//! A grant for the visible Android display. No fallback to the phone or its clipboard.
use super::{Done, Kit, Outcome, error, find::Target, invalid, look, typing};
use crate::protocol::CallError;
use mirror_input::{AndroidEyes, AndroidLink, InputHandle};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};
use std::time::Duration;

pub(super) struct Panel {
    pub(super) eyes: Arc<AndroidEyes>,
    link: AndroidLink,
    input: InputHandle,
    turn: Arc<AtomicU32>,
}

impl Panel {
    pub(super) fn new(link: AndroidLink, input: InputHandle, turn: u32) -> Self {
        input.set_virtual_agent_turn(turn);
        let turn = Arc::new(AtomicU32::new(turn));
        let eyes = Arc::new(AndroidEyes::virtual_display(link.clone(), turn.clone()));
        Self {
            link,
            input,
            turn,
            eyes,
        }
    }
    fn bind(&self, turn: u32) {
        self.turn.store(turn, Ordering::Release);
        self.input.set_virtual_agent_turn(turn);
    }
}

pub(super) fn check(tool: &str, args: &Value) -> Result<(), CallError> {
    match tool {
        "observe" | "tap" | "tap_text" | "double_tap" | "long_press" | "swipe" | "scroll"
        | "draw" | "wait_for" | "list_apps" => Ok(()),
        "virtual_desktop"
            if matches!(
                args["action"].as_str(),
                Some("next" | "previous" | "home" | "wallpaper")
            ) =>
        {
            Ok(())
        }
        "press" if matches!(args["key"].as_str(), Some("back" | "home")) => Ok(()),
        "open_app"
            if args["name"].as_str().is_some_and(|v| {
                !v.trim().is_empty() && v.len() <= 256 && !v.contains(char::is_control)
            }) =>
        {
            Ok(())
        }
        "type_text" => {
            typing::check(tool, args)?;
            if ["clear", "submit", "secret"]
                .iter()
                .any(|k| args[*k] == true)
                || !args["text"].as_str().is_some_and(|v| {
                    !v.is_empty()
                        && v.encode_utf16().count() <= 256
                        && !v.contains(char::is_control)
                })
            {
                return Err(invalid(
                    "Virtual display accepts only a short single-line draft in an empty field. No clear, secret or submit.",
                ));
            }
            Ok(())
        }
        "batch" => {
            for step in args["steps"]
                .as_array()
                .ok_or_else(|| invalid("Expected steps."))?
            {
                let name = step["tool"].as_str().unwrap_or("");
                if name == "batch" {
                    return Err(invalid("Nested batch."));
                }
                check(name, &step["args"])?;
            }
            Ok(())
        }
        _ => Err(error(
            "UNSUPPORTED",
            "Unavailable on the virtual display. Only Home and Back are available as keys.",
        )),
    }
}

pub(super) async fn run(tool: &str, args: &Value, kit: &mut Kit) -> Outcome {
    check(tool, args)?;
    let panel = kit.panel.as_ref().unwrap();
    let turn = panel.turn.load(Ordering::Acquire);
    let changed = || error("SCREEN_CHANGED", "The display changed. Observe again.");
    if turn & 0x400000 == 0 || turn != kit.hands.view().turn() {
        return Err(changed());
    }
    let writing = tool == "type_text";
    let borrowing = turn & 0xf40000 == 0xd00000;
    if writing && (turn & 0x240000 != 0 || (!borrowing && turn & 0x800000 != 0)) {
        return Err(error("UNSUPPORTED", "This screen cannot accept a draft."));
    }
    let action = match tool {
        "virtual_desktop" => args["action"].as_str().unwrap().to_owned(),
        "open_app" => format!("open:{}", args["name"].as_str().unwrap()),
        "press" => args["key"].as_str().unwrap().to_owned(),
        _ => {
            if !args["into"].is_null() {
                let target = Target::parse(&args["into"])?;
                let before = look::before(kit, &[&target]).await?;
                let hit = look::aim(kit, &before, &target)?;
                if borrowing
                    && (!(0.16..0.65).contains(&hit.at.0) || !(0.93..0.98).contains(&hit.at.1))
                {
                    return Err(invalid("Choose the empty chat field at the bottom."));
                }
                kit.hands.tap(hit.at).await?;
            }
            format!("write:{}", args["text"].as_str().unwrap())
        }
    };
    kit.hands.acts();
    let uncertain = || {
        error(
            "ACTION_UNCERTAIN",
            "No confirmation from the virtual display. Observe before doing anything else.",
        )
    };
    let accepted = if writing && !borrowing {
        panel
            .eyes
            .fill_empty(args["text"].as_str().unwrap())
            .await
            .is_ok()
    } else {
        tokio::time::timeout(
            if borrowing {
                mirror_input::VIRTUAL_TIMEOUT
            } else {
                Duration::from_secs(10)
            },
            panel.link.virtual_action(turn, &action),
        )
        .await
        .map_err(|_| uncertain())?
        .map_err(|_| uncertain())?
    };
    if !accepted && writing {
        return Err(uncertain());
    }
    if !accepted {
        return Err(error(
            "ACTION_REFUSED",
            "Virtual display did not confirm. Check the app, empty field and phone activity before trying again.",
        ));
    }
    if tool == "open_app" || tool == "virtual_desktop" || (action == "home" && turn & 0x200000 == 0)
    {
        tokio::time::timeout(Duration::from_secs(4), async {
            while kit.hands.view().turn() == turn {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .map_err(|_| uncertain())?;
        let next = kit.hands.view().turn();
        if next & 0x400000 == 0 {
            return Err(changed());
        }
        panel.bind(next);
    }
    let text = if writing {
        "Draft entered on the virtual display. Nothing submitted."
    } else {
        "Navigated on the virtual display. Observe the new screen."
    };
    Ok(Done {
        ok: json!({"display":"virtual","submitted":false}),
        text: text.into(),
    })
}

#[test]
fn refuses_global_actions_before_a_batch_starts() {
    let steps = json!({"steps":[{"tool":"tap"},{"tool":"press","args":{"key":"lock"}}]});
    assert!(check("batch", &steps).is_err());
    assert!(check("type_text", &json!({"text":"draft","submit":true})).is_err());
    assert!(check("type_text", &json!({"text":"draft"})).is_ok());
    assert!(check("install_app", &json!({})).is_err());
}
