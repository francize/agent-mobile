//! What travels over the data channel. One JSON object per message.
//!
//! The service is not documented and changes. So anything unknown is let through as such, and a
//! field of the wrong kind counts as missing wherever the command still makes sense without it.
use serde::Serialize;
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ServerEvent {
    /// The service takes instructions from now on.
    Ready,
    /// It took a typed one.
    Accepted,
    Commands(Vec<CommandUpdate>),
    Safety {
        active: bool,
    },
    /// The code, or nothing when there is none.
    Error(String),
    Closed,
    /// The type.
    Other(String),
}

/// A command that is complete and wants a result.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CommandUpdate {
    pub command_id: String,
    pub command: Command,
}

/// One axis, in pixels of the video that we send.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Coord {
    At(f64),
    /// Away from the cursor.
    By(f64),
}

/// None stays where the cursor is.
pub(crate) type Target = (Option<Coord>, Option<Coord>);

/// Times are milliseconds. What is left out has no default here.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Command {
    Move(Target),
    Click(Target),
    LongPress {
        at: Target,
        ms: Option<f64>,
    },
    /// Puts the finger down. Moves then drag it until the release.
    Drag(Target),
    Release,
    /// Positive distances show what is further right and further down.
    Scroll {
        from: Target,
        by: (f64, f64),
    },
    Fling {
        from: Target,
        by: (f64, f64),
        ms: Option<f64>,
    },
    /// A key or a gesture, by name.
    Press(String),
    Text(String),
    Sleep(Option<f64>),
    Wait,
    /// The service is done for now.
    Stop,
    /// Marks on a desktop such as `computer.label`, and whatever comes next. Nothing to do, but
    /// the service expects success.
    Decoration,
    /// Not on a phone, or not understood. With the reason.
    Impossible(&'static str),
}

/// None for text that is not JSON.
pub(crate) fn parse(raw: &str) -> Option<ServerEvent> {
    let message: Value = serde_json::from_str(raw).ok()?;
    let kind = message["type"].as_str().unwrap_or_default();
    Some(match kind {
        "session.created" => ServerEvent::Ready,
        "input.accepted" => ServerEvent::Accepted,
        "computer.commands" => ServerEvent::Commands(updates(&message["updates"])),
        "computer.safety.started" => ServerEvent::Safety { active: true },
        "computer.safety.finished" => ServerEvent::Safety { active: false },
        "error" => {
            let error = message.get("error").unwrap_or(&message);
            ServerEvent::Error(error["code"].as_str().unwrap_or_default().into())
        }
        "closed" => ServerEvent::Closed,
        _ => ServerEvent::Other(kind.into()),
    })
}

/// Leaves out the previews of commands that are still being written. They want no result.
fn updates(list: &Value) -> Vec<CommandUpdate> {
    let complete = |update: &Value| {
        let op = update["op"].as_str().unwrap_or_default();
        if !matches!(op, "" | "ready") {
            return None;
        }
        Some(CommandUpdate {
            command_id: update["command_id"].as_str().unwrap_or_default().into(),
            command: Command::read(update.get("command")?),
        })
    };
    let list = list.as_array().map(Vec::as_slice).unwrap_or_default();
    list.iter().filter_map(complete).collect()
}

impl Command {
    pub fn read(command: &Value) -> Self {
        Self::understand(command).unwrap_or(Self::Impossible("malformed command"))
    }

    /// None when the type or a coordinate makes no sense.
    fn understand(command: &Value) -> Option<Self> {
        let target = || Some((coord(&command["x"])?, coord(&command["y"])?));
        let distance = || Some((length(&command["dx"])?, length(&command["dy"])?));
        let number = |field: &str| command[field].as_f64();
        let text = |field: &str| command[field].as_str().map(str::to_owned);
        Some(match command["type"].as_str()? {
            "computer.move" => Self::Move(target()?),
            "computer.click" => match command["button"].as_str() {
                None | Some("left" | "primary") => Self::Click(target()?),
                Some(_) => Self::Impossible("unsupported button"),
            },
            "computer.long_press" => Self::LongPress {
                at: target()?,
                ms: number("ms"),
            },
            "computer.drag" | "computer.hold" => Self::Drag(target()?),
            "computer.release" => Self::Release,
            "computer.scroll" => Self::Scroll {
                from: target()?,
                by: distance()?,
            },
            "computer.fling" => Self::Fling {
                from: target()?,
                by: distance()?,
                ms: number("duration_ms"),
            },
            "computer.press" | "computer.key" => {
                Self::Press(text("key").or_else(|| text("name")).unwrap_or_default())
            }
            "computer.gesture" => {
                Self::Press(text("name").or_else(|| text("gesture")).unwrap_or_default())
            }
            "computer.back" => Self::Press("back".into()),
            "computer.home" => Self::Press("home".into()),
            "computer.recents" => Self::Press("recents".into()),
            "computer.text" | "computer.type" => Self::Text(text("text").unwrap_or_default()),
            "computer.sleep" => Self::Sleep(number("ms")),
            "computer.wait" => Self::Wait,
            "computer.stop" => Self::Stop,
            "computer.notifications"
            | "computer.pinch"
            | "computer.launch_app"
            | "computer.open_app"
            | "computer.tap_text"
            | "computer.click_text" => Self::Impossible("unsupported action"),
            _ => Self::Decoration,
        })
    }
}

/// `330`, `{"absolute": 330}` or `{"relative": -12}`. The outer None is anything else.
fn coord(value: &Value) -> Option<Option<Coord>> {
    if value.is_null() {
        return Some(None);
    }
    let absolute = value.as_f64().or_else(|| value["absolute"].as_f64());
    let relative = || value["relative"].as_f64().map(Coord::By);
    absolute.map(Coord::At).or_else(relative).map(Some)
}

/// A distance comes in the same forms, which all mean the same.
fn length(value: &Value) -> Option<f64> {
    Some(match coord(value)? {
        Some(Coord::At(length) | Coord::By(length)) => length,
        None => 0.0,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct CommandResult {
    pub command_id: String,
    status: &'static str,
    /// Unix time in milliseconds when the command began.
    timestamp: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<&'static str>,
}

impl CommandResult {
    pub fn succeeded(command_id: String, timestamp: f64) -> Self {
        Self {
            command_id,
            status: "succeeded",
            timestamp,
            code: None,
        }
    }

    /// The service rejects a failure without a code.
    pub fn failed(command_id: String, timestamp: f64, code: &'static str) -> Self {
        Self {
            command_id,
            status: "failed",
            timestamp,
            code: Some(code),
        }
    }
}

/// For `CommandResult`.
pub(crate) fn unix_millis() -> f64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.unwrap_or_default().as_secs_f64() * 1000.0
}

// The service checks both messages strictly. The ids differ in form, as recorded.

pub(crate) fn command_results(results: &[CommandResult]) -> Value {
    json!({
        "type": "computer.command.results",
        "event_id": Uuid::new_v4(),
        "results": results,
    })
}

pub(crate) fn typed_text(text: &str) -> Value {
    json!({
        "type": "input.text.append",
        "event_id": format!("event_{}", Uuid::new_v4().simple()),
        "submission_id": Uuid::new_v4(),
        "text": text,
        "source": "typed",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use Coord::{At, By};

    fn read(command: Value) -> Command {
        Command::read(&command)
    }

    fn event(message: Value) -> ServerEvent {
        parse(&message.to_string()).unwrap()
    }

    #[test]
    fn events_are_told_apart_and_unknown_ones_survive() {
        let named = |kind: &str| event(json!({"type": kind, "session": {"id": "s"}, "new": 1}));
        assert_eq!(named("session.created"), ServerEvent::Ready);
        assert_eq!(named("input.accepted"), ServerEvent::Accepted);
        let safety = |active| ServerEvent::Safety { active };
        assert_eq!(named("computer.safety.started"), safety(true));
        assert_eq!(named("computer.safety.finished"), safety(false));
        assert_eq!(named("closed"), ServerEvent::Closed);
        let other = |kind: &str| ServerEvent::Other(kind.into());
        assert_eq!(named("telemetry.report"), other("telemetry.report"));
        for odd in [
            json!({}),
            json!({"type": 5}),
            json!([]),
            json!("text"),
            json!(null),
        ] {
            assert_eq!(event(odd), other(""));
        }
        assert_eq!(parse("not json"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn an_error_code_is_nested_or_flat_or_missing() {
        let error = |code: &str| ServerEvent::Error(code.into());
        let nested = json!({"type": "error", "error": {"code": "a", "message": "m"}, "code": "b"});
        assert_eq!(event(nested), error("a"));
        assert_eq!(event(json!({"type": "error", "code": "b"})), error("b"));
        assert_eq!(event(json!({"type": "error"})), error(""));
        assert_eq!(event(json!({"type": "error", "error": "text"})), error(""));
    }

    #[test]
    fn only_complete_commands_count() {
        let update =
            |op: Value| json!({"op": op, "command_id": "c", "command": {"type": "computer.wait"}});
        let count =
            |updates: Value| match event(json!({"type": "computer.commands", "batch_seq": 7,
            "updates": updates}))
            {
                ServerEvent::Commands(updates) => updates.len(),
                other => panic!("{other:?}"),
            };
        for ready in [json!("ready"), json!(""), json!(null)] {
            assert_eq!(count(json!([update(ready)])), 1);
        }
        for preview in ["begin", "delta", "cancelled", "cancel", "something new"] {
            assert_eq!(count(json!([update(json!(preview))])), 0, "{preview}");
        }
        assert_eq!(
            count(json!([{"command_id": "c"}, 5, update(json!("ready"))])),
            1
        );
        assert_eq!(count(json!("none")) + count(json!(null)), 0);
    }

    #[test]
    fn coordinates_come_in_three_forms() {
        let at = |x: Value, y: Value| read(json!({"type": "computer.move", "x": x, "y": y}));
        let absolute = at(json!(330), json!({"absolute": 7.5}));
        assert_eq!(absolute, Command::Move((Some(At(330.0)), Some(At(7.5)))));
        let relative = at(json!({"relative": -12}), json!(null));
        assert_eq!(relative, Command::Move((Some(By(-12.0)), None)));
        let both = at(json!({"relative": 1, "absolute": 2, "new": 3}), json!(-1));
        assert_eq!(both, Command::Move((Some(At(2.0)), Some(At(-1.0)))));
        // Missing is not zero: the cursor stays where it is.
        assert_eq!(
            read(json!({"type": "computer.move"})),
            Command::Move((None, None))
        );
        for odd in [
            json!("5"),
            json!({}),
            json!([1]),
            json!(true),
            json!({"absolute": "5"}),
        ] {
            assert_eq!(at(odd, json!(1)), Command::Impossible("malformed command"));
        }
    }

    #[test]
    fn other_names_mean_the_same() {
        let nowhere = (None, None);
        assert_eq!(
            read(json!({"type": "computer.hold"})),
            Command::Drag(nowhere)
        );
        let press = |name: &str| Command::Press(name.into());
        for (command, name) in [
            (
                json!({"type": "computer.press", "key": "a", "name": "b"}),
                "a",
            ),
            (json!({"type": "computer.key", "name": "b"}), "b"),
            (json!({"type": "computer.press", "key": 5}), ""),
            (json!({"type": "computer.gesture", "name": "back"}), "back"),
            (
                json!({"type": "computer.gesture", "gesture": "home"}),
                "home",
            ),
            (json!({"type": "computer.back"}), "back"),
            (json!({"type": "computer.recents"}), "recents"),
        ] {
            assert_eq!(read(command), press(name));
        }
        let text = json!({"type": "computer.type", "text": "你好 👋"});
        assert_eq!(read(text), Command::Text("你好 👋".into()));
        assert_eq!(
            read(json!({"type": "computer.text"})),
            Command::Text(String::new())
        );
    }

    #[test]
    fn odd_numbers_count_as_missing_and_fractions_do_not() {
        let sleep = |ms: Value| read(json!({"type": "computer.sleep", "ms": ms}));
        assert_eq!(sleep(json!(0.5)), Command::Sleep(Some(0.5)));
        assert_eq!(sleep(json!("5")), Command::Sleep(None));
        let press = read(json!({"type": "computer.long_press", "ms": 600.0}));
        let expected = Command::LongPress {
            at: (None, None),
            ms: Some(600.0),
        };
        assert_eq!(press, expected);
    }

    #[test]
    fn the_unknown_succeeds_and_the_impossible_does_not() {
        for new in ["computer.label", "computer.drawing.stroke", "something"] {
            assert_eq!(read(json!({"type": new, "x": "odd"})), Command::Decoration);
        }
        for command in [
            json!({"type": "computer.click", "button": "right"}),
            json!({"type": "computer.launch_app", "app": "demo"}),
            json!({"type": "computer.scroll", "dy": "far"}),
            json!({"x": 1, "y": 1}),
            json!("computer.click"),
            json!(null),
        ] {
            assert!(matches!(read(command), Command::Impossible(_)));
        }
    }

    #[test]
    fn results_have_exactly_the_known_fields() {
        let results = [
            CommandResult::succeeded("a".into(), 1.5),
            CommandResult::failed("b".into(), 2.0, "cancelled"),
        ];
        let mut message = command_results(&results);
        let id = message.as_object_mut().unwrap().remove("event_id").unwrap();
        assert_eq!(
            Uuid::parse_str(id.as_str().unwrap())
                .unwrap()
                .get_version_num(),
            4
        );
        assert_eq!(id.as_str().unwrap().len(), 36);
        let expected = json!({"type": "computer.command.results", "results": [
            {"command_id": "a", "status": "succeeded", "timestamp": 1.5},
            {"command_id": "b", "status": "failed", "timestamp": 2.0, "code": "cancelled"},
        ]});
        assert_eq!(message, expected);
        // 2020 to 2100, in milliseconds.
        assert!((1.577e12..4.103e12).contains(&unix_millis()));
    }

    #[test]
    fn typed_text_has_exactly_the_known_fields() {
        let mut message = typed_text("你好\n\"x\"");
        let fields = message.as_object_mut().unwrap();
        let event = fields.remove("event_id").unwrap();
        let submission = fields.remove("submission_id").unwrap();
        let event = event.as_str().unwrap().strip_prefix("event_").unwrap();
        assert!(event.len() == 32 && Uuid::parse_str(event).is_ok());
        assert_eq!(submission.as_str().unwrap().len(), 36);
        let expected =
            json!({"type": "input.text.append", "text": "你好\n\"x\"", "source": "typed"});
        assert_eq!(message, expected);
        assert_ne!(typed_text("a")["event_id"], typed_text("a")["event_id"]);
    }
}
