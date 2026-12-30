//! The tools: their names, and what the agent is told about them. All of them are always listed.
//! One that this phone or this consent does not have answers with an error that says why.

use serde_json::{json, Map, Value};

use super::args::{self, may, must, Arg, Kind, ROLES};
use super::error::{ToolError, INVALID_ARGUMENT};

/// These wait for a person, are not about the phone, or need the app and its settings, so they
/// cannot be a step of `batch`. The helper refuses them as well.
const NEVER_A_STEP: &[&str] = &[
    "list_phones",
    "phone_status",
    "virtual_desktop",
    "batch",
    "ask_human",
    "install_app",
    "uninstall_app",
    "record_screen",
    "push_file",
    "pull_file",
    "shell",
];

pub struct Tool {
    pub name: &'static str,
    about: &'static str,
    pub args: &'static [Arg],
    /// It changes something, so a lost answer leaves open whether it did.
    pub acts: bool,
    /// It can take away something that was there.
    destroys: bool,
    /// What happens depends on more than this phone.
    reaches_out: bool,
}

const fn looks(name: &'static str, about: &'static str, args: &'static [Arg]) -> Tool {
    Tool {
        name,
        about,
        args,
        acts: false,
        destroys: false,
        reaches_out: false,
    }
}

const fn acts(name: &'static str, about: &'static str, args: &'static [Arg]) -> Tool {
    Tool {
        acts: true,
        ..looks(name, about, args)
    }
}

const fn destroys(name: &'static str, about: &'static str, args: &'static [Arg]) -> Tool {
    Tool {
        destroys: true,
        ..acts(name, about, args)
    }
}

const fn reaches_out(tool: Tool) -> Tool {
    Tool {
        reaches_out: true,
        ..tool
    }
}

const AT: Arg = must("at", Kind::Spot, "Where.");
const HANDOFF: Arg = may(
    "handoff_id",
    Kind::Text,
    "From an answer that said to go on waiting. Waits for the same request and does not ask the person anew.",
);
const APP: &str = "Name exactly as in list_apps, or its id.";

const TOOLS: &[Tool] = &[
    looks(
        "list_phones",
        "List the phones connected to this Mac and which one is mirrored. Only the person can switch phones, in the app.",
        &[],
    ),
    looks(
        "phone_status",
        "Tell whether AgentMobile is running, which phone it mirrors, what you may do with it, and what to do when it is not ready. Start here.",
        &[may(
            "launch",
            Kind::Flag,
            "Start AgentMobile on this Mac if it is not running.",
        )],
    ),
    acts(
        "virtual_desktop",
        "View the visible Android virtual launcher (one image including app icons), page through it, change its wallpaper, or return there from a virtual app. Use observe, open_app, gestures, press (home/back) and type_text on the displayed virtual screen. Not available in batch. See phone_status first.",
        &[must(
            "action",
            Kind::OneOf(&["view", "next", "previous", "wallpaper", "home"]),
            "Only home is available while a virtual app is open.",
        )],
    ),
    looks(
        "observe",
        "Read the screen of the phone. The first line has the observation_id, which every ref and position belongs to, and the app in front. Then comes one line per control with its ref, role, text, state and position. Positions go from 0 to 1, from the top left corner. Says so when the reading is incomplete and which large areas have no controls. A question of the system, such as for a permission, is the app in front as long as it is there. Leave the answer to the person with ask_human, unless they told you what to answer. An iPhone may not show such a question among the controls: ask for the image when an app does not react.",
        &[
            may(
                "source",
                Kind::OneOf(&["tree", "ocr"]),
                "tree reads the controls and is the default. ocr recognizes the text in the picture, for games and other screens without controls. Its first use on a Mac can end with TIMEOUT for up to a minute: call it again.",
            ),
            may(
                "image",
                Kind::Flag,
                "Attach a screenshot. Leave it out unless the text is not enough.",
            ),
        ],
    ),
    looks(
        "wait_for",
        "Wait until a control is on the screen, then read the screen like observe. Use it instead of calling observe again and again.",
        &[
            must(
                "target",
                Kind::Control,
                "The control to wait for. A ref only with gone, unless it is from ocr.",
            ),
            may("gone", Kind::Flag, "Wait until it is gone instead."),
            may(
                "timeout_s",
                Kind::Number(0, 50),
                "Seconds to wait before it fails with TIMEOUT. Default 10.",
            ),
        ],
    ),
    acts(
        "tap_text",
        "Tap the control with this text. An exact match wins, otherwise the text may be a part of a longer one. If several controls match, nothing is tapped and you get the candidates. No observe needed before it. Answers with what was hit and what changed.",
        &[
            must("text", Kind::Text, "Text on the control, or the hint of an empty field."),
            may("role", Kind::OneOf(ROLES), "Only controls of this role."),
            may(
                "same_row_as",
                Kind::Text,
                "Only controls in one row with this text, such as the switch next to a name.",
            ),
        ],
    ),
    acts(
        "tap",
        "Tap a control by id or ref, or a point. Use tap_text when the control has a text.",
        &[AT],
    ),
    acts("double_tap", "Tap twice quickly at one place.", &[AT]),
    acts(
        "long_press",
        "Hold a finger at one place.",
        &[
            AT,
            may("hold_ms", Kind::Whole(1, 10_000), "Milliseconds. Default 800."),
        ],
    ),
    acts(
        "scroll",
        "Scroll by about one screen, or until a control shows up. Says when the end is reached.",
        &[
            must(
                "show",
                Kind::OneOf(&["below", "above", "left", "right"]),
                "Which part of the content to bring into view. below shows what comes further down.",
            ),
            may("until", Kind::Control, "Keep going until this is on the screen."),
        ],
    ),
    acts(
        "swipe",
        "Move one finger in a straight line from one place to another. With hold_ms it is drag and drop.",
        &[
            must("from", Kind::Target, "Where the finger goes down."),
            must("to", Kind::Target, "Where it is lifted."),
            may(
                "hold_ms",
                Kind::Whole(1, 10_000),
                "Milliseconds to rest at the start, to pick the thing up.",
            ),
        ],
    ),
    acts(
        "draw",
        "Draw with one finger along an SVG path: a picture, a signature, a pattern lock. The finger is lifted between subpaths.",
        &[
            must(
                "path",
                Kind::Text,
                "Path data as in the d attribute of SVG, without arcs (A).",
            ),
            must(
                "view_box",
                Kind::ViewBox,
                "Coordinates of the path: [min x, min y, width, height].",
            ),
            must(
                "frame",
                Kind::Area,
                "Where the view box goes on the screen: [left, top, right, bottom], each from 0 to 1.",
            ),
        ],
    ),
    acts(
        "type_text",
        "Type text of any language, and read it back. Goes into the focused field unless into names one. Answers whether the field really has this text.",
        &[
            must("text", Kind::Text, "The text."),
            may("into", Kind::Target, "The field, by its text, hint or place."),
            may("clear", Kind::Flag, "Empty the field first."),
            may("submit", Kind::Flag, "Press Return afterwards."),
            may(
                "secret",
                Kind::Flag,
                "For passwords and codes: keeps the text out of answers and logs.",
            ),
        ],
    ),
    acts(
        "press",
        "Press a button of the phone. An iPhone has no back button, tap the one on the screen.",
        &[must(
            "key",
            Kind::OneOf(&[
                "home",
                "app_switcher",
                "back",
                "lock",
                "volume_up",
                "volume_down",
            ]),
            "Which one.",
        )],
    ),
    acts(
        "set_orientation",
        "Turn the screen. Answers with how it really is afterwards, because an app may refuse.",
        &[must(
            "to",
            Kind::OneOf(&["portrait", "landscape"]),
            "How it should be.",
        )],
    ),
    // Nothing that is declared as destructive or as reaching out can be a step of it.
    acts(
        "batch",
        "Do several steps in one call, in order, within 50 seconds. Stops at the first one that fails and says which. For steps you are sure of, such as filling in a form. The answer ends with the controls on the screen by then. No step gives a picture: call observe after it for one.",
        &[must(
            "steps",
            Kind::Steps,
            "For example [{\"tool\": \"tap_text\", \"args\": {\"text\": \"Next\"}}].",
        )],
    ),
    looks(
        "ask_human",
        "Ask the person to do something on the phone that you cannot or should not do: a passcode, Face ID, a payment. Until they are done no other tool can look or act. When it says that they are not done yet, call it again with the handoff_id. They have 10 minutes.",
        &[
            may(
                "reason",
                Kind::Text,
                "What to do and why, in the language of the person. At most 300 characters are shown. Needed for a new request, not with a handoff_id.",
            ),
            HANDOFF,
        ],
    ),
    looks("list_apps", "List the apps on the phone with their names and ids.", &[]),
    acts(
        "open_app",
        "Open an app and wait until it is in front. If no name is exactly the same, nothing opens and you get the candidates.",
        &[must("name", Kind::Text, APP)],
    ),
    destroys(
        "stop_app",
        "End an app. What was not saved in it is lost.",
        &[must("name", Kind::Text, APP)],
    ),
    reaches_out(acts(
        "open_url",
        "Open a web address or a link into an app. A link can act at once, so only open one that you trust.",
        &[
            must("url", Kind::Text, "With its scheme, such as https."),
            may("app", Kind::Text, "Which app opens it. An iPhone needs this."),
        ],
    )),
    acts(
        "install_app",
        "Install an app from a file on this Mac, over an older one if there is one. The person has to agree every time. When it says that it is not done yet, call it again with the same path and the handoff_id. You can use other tools before that.",
        &[
            must(
                "path",
                Kind::Text,
                "Absolute path of an .apk for Android, or of a signed .ipa or .app for iPhone.",
            ),
            HANDOFF,
        ],
    ),
    destroys(
        "uninstall_app",
        "Remove an app and its data from the phone. The person has to agree every time. When it says that it is not done yet, call it again with the same name and the handoff_id. You can use other tools before that.",
        &[must("name", Kind::Text, APP), HANDOFF],
    ),
    looks(
        "read_logs",
        "Read the recent log of one app.",
        &[
            must("app", Kind::Text, APP),
            may(
                "since_s",
                Kind::Whole(1, 86_400),
                "How many seconds to go back. Default 300.",
            ),
        ],
    ),
    looks(
        "crash_logs",
        "Read the crash reports of one app, newest first, with the reason and the stack.",
        &[must("app", Kind::Text, APP)],
    ),
    acts(
        "record_screen",
        "Start or stop recording the screen of the phone. The answer to stopping has the path, length and size of the file on this Mac. It ends by itself, and is kept, when the person takes over, when you call ask_human, and after 3 minutes without a call.",
        &[must("on", Kind::Flag, "true starts, false stops.")],
    ),
    destroys(
        "push_file",
        "Copy a file from the folder that the person chose on this Mac to an Android phone. Replaces a file that is there already.",
        &[
            must("from", Kind::Text, "Path in the chosen folder."),
            must("to", Kind::Text, "Path on the phone."),
        ],
    ),
    destroys(
        "pull_file",
        "Copy a file from an Android phone to the folder that the person chose on this Mac. Replaces a file that is there already.",
        &[
            must("from", Kind::Text, "Path on the phone."),
            must("to", Kind::Text, "Path in the chosen folder."),
        ],
    ),
    reaches_out(destroys(
        "shell",
        "Run a shell command on an Android phone. Off until the person turns it on in the app.",
        &[must("command", Kind::Text, "The command line.")],
    )),
];

pub fn find(name: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|tool| tool.name == name)
}

pub fn list() -> Vec<Value> {
    TOOLS.iter().map(Tool::definition).collect()
}

pub fn step_names() -> Vec<&'static str> {
    let names = TOOLS.iter().map(|tool| tool.name);
    names.filter(|name| !NEVER_A_STEP.contains(name)).collect()
}

impl Tool {
    /// Without an output schema: the client would then hand all of the JSON to the model.
    fn definition(&self) -> Value {
        json!({
            "name": self.name,
            "description": self.about,
            "inputSchema": args::schema(self.args),
            "annotations": {
                "readOnlyHint": !self.acts,
                "destructiveHint": self.destroys,
                "openWorldHint": self.reaches_out,
            },
        })
    }

    /// What goes to the app, or why nothing does.
    pub fn check(&self, given: &Value) -> Result<Value, ToolError> {
        let none = Map::new();
        let checked = match given {
            Value::Null => args::check(self.args, &none),
            Value::Object(given) => args::check(self.args, given),
            _ => Err("the arguments have to be an object".into()),
        };
        checked.map(Value::Object).map_err(|problem| {
            let message = format!("{}: {problem}. Nothing was sent to the phone.", self.name);
            ToolError::new(INVALID_ARGUMENT, message)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Of the spec, with what they need.
    const ALL: [(&str, &[&str]); 29] = [
        ("list_phones", &[]),
        ("phone_status", &[]),
        ("virtual_desktop", &["action"]),
        ("observe", &[]),
        ("wait_for", &["target"]),
        ("tap_text", &["text"]),
        ("tap", &["at"]),
        ("double_tap", &["at"]),
        ("long_press", &["at"]),
        ("scroll", &["show"]),
        ("swipe", &["from", "to"]),
        ("draw", &["path", "view_box", "frame"]),
        ("type_text", &["text"]),
        ("press", &["key"]),
        ("set_orientation", &["to"]),
        ("batch", &["steps"]),
        ("ask_human", &[]),
        ("list_apps", &[]),
        ("open_app", &["name"]),
        ("stop_app", &["name"]),
        ("open_url", &["url"]),
        ("install_app", &["path"]),
        ("uninstall_app", &["name"]),
        ("read_logs", &["app"]),
        ("crash_logs", &["app"]),
        ("record_screen", &["on"]),
        ("push_file", &["from", "to"]),
        ("pull_file", &["from", "to"]),
        ("shell", &["command"]),
    ];
    /// What the consent "view only" covers, from docs/mcp.md.
    const VIEW: [&str; 8] = [
        "list_phones",
        "phone_status",
        "observe",
        "wait_for",
        "list_apps",
        "read_logs",
        "crash_logs",
        "ask_human",
    ];

    fn tool(name: &str) -> &'static Tool {
        find(name).unwrap()
    }

    fn sent(name: &str, args: Value) -> Value {
        tool(name).check(&args).unwrap()
    }

    fn refused(name: &str, args: Value) -> String {
        let error = tool(name).check(&args).unwrap_err();
        assert_eq!(error.code, INVALID_ARGUMENT);
        error.message
    }

    /// Every object in a schema that lists its properties has to be closed.
    fn assert_closed(schema: &Value) {
        if schema.get("properties").is_some() {
            assert_eq!(schema["additionalProperties"], false, "{schema}");
        }
        match schema {
            Value::Object(fields) => fields.values().for_each(assert_closed),
            Value::Array(items) => items.iter().for_each(assert_closed),
            _ => {}
        }
    }

    #[test]
    fn virtual_desktop_is_a_standalone_restricted_call() {
        let name = "virtual_desktop";
        assert!(!step_names().contains(&name));
        for action in ["home", "previous", "next", "wallpaper", "view"] {
            assert_eq!(sent(name, json!({"action":action}))["action"], action);
        }
        for action in ["main", "write:test", "move", "back", "open_app"] {
            refused(name, json!({"action":action}));
        }
        refused(name, json!({"action":"view", "display":0}));
    }

    #[test]
    fn they_are_those_of_the_spec() {
        for (tool, (name, needs)) in TOOLS.iter().zip(ALL) {
            let definition = tool.definition();
            assert_eq!(definition["name"], name);
            assert_eq!(definition["inputSchema"]["required"], json!(needs));
            assert_closed(&definition["inputSchema"]);
        }
        assert_eq!(TOOLS.len(), ALL.len());
    }

    #[test]
    fn they_say_whether_they_only_look() {
        for tool in TOOLS {
            let hints = &tool.definition()["annotations"];
            assert_eq!(
                hints["readOnlyHint"],
                VIEW.contains(&tool.name),
                "{}",
                tool.name
            );
            let destroys = hints["destructiveHint"] == true;
            assert!(tool.acts || !destroys, "{}", tool.name);
        }
        assert_eq!(
            tool("uninstall_app").definition()["annotations"]["destructiveHint"],
            true
        );
        assert_eq!(
            tool("open_url").definition()["annotations"]["openWorldHint"],
            true
        );
        // Codex refuses anything else without a person to ask.
        let batch = &tool("batch").definition()["annotations"];
        assert_eq!(batch["destructiveHint"], false);
        assert_eq!(batch["openWorldHint"], false);
    }

    #[test]
    fn a_place_is_an_id_a_ref_or_a_point() {
        let places = [
            json!({"id": "login"}),
            json!({"observation_id": "t1", "ref": "e4"}),
            json!({"observation_id": "t1", "x": 0, "y": 0.25}),
        ];
        for place in places {
            let args = json!({"at": place});
            assert_eq!(sent("tap", args.clone()), args);
        }
        // Some clients fill in every field of every shape.
        let filled = json!({"id": null, "observation_id": "t1", "ref": "e4", "x": null, "y": null});
        assert_eq!(
            sent("tap", json!({"at": filled})),
            json!({"at": {"observation_id": "t1", "ref": "e4"}})
        );
        for (place, problem) in [
            (json!("Login"), "has to be an object with id, or with"),
            (
                json!({"label": "Login"}),
                "has to be an object with id, or with",
            ),
            (json!({"x": 0.5, "y": 0.5}), "observation_id and x and y"),
            (json!({"index": 3}), "has to be an object"),
            (
                json!({"observation_id": "t1", "x": 540, "y": 0.5}),
                "`x` has to be a number from 0 to 1",
            ),
            (
                json!({"observation_id": "t1", "ref": 4}),
                "`ref` has to be a string",
            ),
            (json!({"id": "login", "x": 0.5}), "no argument `x`"),
            (json!({"id": null}), "has to be an object with id, or with"),
        ] {
            let message = refused("tap", json!({"at": place}));
            assert!(message.starts_with("tap: `at` "), "{message}");
            assert!(message.contains(problem), "{message}");
        }
    }

    #[test]
    fn a_target_may_be_just_its_text() {
        assert_eq!(
            sent("swipe", json!({"from": "Milk", "to": {"id": "done"}})),
            json!({"from": {"label": "Milk"}, "to": {"id": "done"}})
        );
        let labelled = json!({"until": {"label": "Edit", "role": "button", "same_row_as": "Mail"}, "show": "below"});
        assert_eq!(sent("scroll", labelled.clone()), labelled);
        let filled = json!({"label": null, "role": null, "same_row_as": null, "id": "x"});
        assert_eq!(
            sent("wait_for", json!({"target": filled})),
            json!({"target": {"id": "x"}})
        );
        let message = refused(
            "wait_for",
            json!({"target": {"label": "Edit", "role": "Button"}}),
        );
        assert!(
            message.contains("`role` has to be one of button, "),
            "{message}"
        );
    }

    #[test]
    fn required_types_and_choices_are_checked() {
        for (name, args, problem) in [
            ("tap_text", json!({}), "`text` is missing"),
            ("tap_text", json!({"text": null}), "`text` is missing"),
            ("tap_text", json!({"text": 5}), "`text` has to be a string"),
            (
                "tap_text",
                json!({"text": "a", "role": "knob"}),
                "`role` has to be one of",
            ),
            (
                "scroll",
                json!({"show": "down"}),
                "one of below, above, left, right",
            ),
            ("press", json!({"key": "power"}), "home, app_switcher, back"),
            (
                "wait_for",
                json!({"target": "a", "timeout_s": 51}),
                "from 0 to 50",
            ),
            (
                "wait_for",
                json!({"target": "a", "timeout_s": "9"}),
                "from 0 to 50",
            ),
            (
                "record_screen",
                json!({"on": 1}),
                "`on` has to be true or false",
            ),
            (
                "draw",
                json!({"path": "M0 0", "view_box": [0, 0, 9], "frame": [0, 0, 1, 1]}),
                "`view_box` has to be",
            ),
            (
                "draw",
                json!({"path": "M0 0", "view_box": [0, 0, 9, 9], "frame": [0, 0, 1, 2]}),
                "`frame` has to be",
            ),
        ] {
            let message = refused(name, args);
            assert!(message.contains(problem), "{message}");
            assert!(
                message.ends_with("Nothing was sent to the phone."),
                "{message}"
            );
        }
    }

    /// The helper reads them as whole ones. A step of `batch` that it refuses comes too late: the
    /// steps before it are done.
    #[test]
    fn a_whole_number_has_no_fraction() {
        let place = json!({"id": "a"});
        for (name, arg, args) in [
            ("long_press", "hold_ms", json!({"at": place})),
            ("swipe", "hold_ms", json!({"from": place, "to": place})),
            ("read_logs", "since_s", json!({"app": "Demo"})),
        ] {
            let with = |number: f64| {
                let mut args = args.clone();
                args[arg] = json!(number);
                args
            };
            let schema = &tool(name).definition()["inputSchema"]["properties"][arg];
            assert_eq!(schema["type"], "integer", "{name}");
            let wrong = format!("`{arg}` has to be a whole number from 1 to ");
            for number in [800.5, 0.0, 1e9] {
                let message = refused(name, with(number));
                assert!(message.contains(&wrong), "{message}");
            }
            // Some clients write every number with a point.
            assert_eq!(sent(name, with(800.0))[arg].as_u64(), Some(800), "{name}");

            let press = json!({"tool": "press", "args": {"key": "home"}});
            if step_names().contains(&name) {
                let steps = json!([press, {"tool": name, "args": with(60.5)}]);
                let message = refused("batch", json!({"steps": steps}));
                assert!(message.contains(&format!("step 2: {wrong}")), "{message}");
            }
        }
        let half = json!({"target": "a", "timeout_s": 1.5});
        assert_eq!(sent("wait_for", half)["timeout_s"], 1.5);
    }

    /// A point does not say what should be there, so the phone always refuses it.
    #[test]
    fn what_should_show_up_is_not_a_point() {
        let point = json!({"observation_id": "t1", "x": 0.5, "y": 0.5});
        let control = json!({"observation_id": "t1", "ref": "e4"});
        for (name, arg, args) in [
            ("wait_for", "target", json!({"gone": true})),
            ("scroll", "until", json!({"show": "below"})),
        ] {
            let with = |target: &Value| {
                let mut args = args.clone();
                args[arg] = target.clone();
                args
            };
            let schema = &tool(name).definition()["inputSchema"]["properties"][arg];
            assert!(!schema.to_string().contains("\"x\""), "{schema}");
            let message = refused(name, with(&point));
            assert!(message.contains("label, or with id"), "{message}");
            assert_eq!(sent(name, with(&control)), with(&control));
            assert_eq!(sent(name, with(&json!("Row 9")))[arg]["label"], "Row 9");
        }
    }

    /// The agent knows nothing else about a tool, and would learn these only from a failure, or
    /// never.
    #[test]
    fn they_say_what_nobody_would_expect() {
        for (name, arg, needed) in [
            ("observe", "", "question of the system"),
            ("wait_for", "target", "A ref only with gone"),
            ("draw", "path", "without arcs"),
            ("ask_human", "reason", "At most 300 characters are shown"),
            ("read_logs", "since_s", "Default 300"),
            ("record_screen", "", "ask_human"),
            ("push_file", "", "Replaces a file"),
            ("pull_file", "", "Replaces a file"),
        ] {
            let definition = tool(name).definition();
            let about = match arg {
                "" => &definition["description"],
                _ => &definition["inputSchema"]["properties"][arg]["description"],
            };
            let about = about.as_str().unwrap();
            assert!(about.contains(needed), "{name} {arg}: {about}");
        }
    }

    /// The calls of one connection are done in their order, so nothing overtakes one that waits.
    #[test]
    fn no_tool_promises_to_work_while_another_call_waits() {
        for tool in TOOLS {
            assert!(!tool.about.contains("meanwhile"), "{}", tool.name);
        }
    }

    #[test]
    fn what_was_left_out_is_not_sent() {
        let sent = sent(
            "type_text",
            json!({"text": "", "into": null, "clear": true}),
        );
        assert_eq!(sent, json!({"text": "", "clear": true}));
        assert_eq!(tool("list_phones").check(&Value::Null), Ok(json!({})));
    }

    #[test]
    fn steps_are_checked_like_calls_of_their_own() {
        let steps = json!({"steps": [
            {"tool": "tap_text", "args": {"text": "Next"}},
            {"tool": "wait_for", "args": {"target": "Welcome"}},
        ]});
        assert_eq!(
            sent("batch", steps),
            json!({"steps": [
                {"tool": "tap_text", "args": {"text": "Next"}},
                {"tool": "wait_for", "args": {"target": {"label": "Welcome"}}},
            ]})
        );
        for (steps, problem) in [
            (json!([]), "at least one step"),
            (json!({"tool": "press"}), "at least one step"),
            (
                json!([{"tool": "press", "args": {"key": "home"}}, {"tool": "press"}]),
                "step 2: `key` is missing",
            ),
            (json!([{"args": {}}]), "step 1: `tool` is missing"),
            (
                json!([{"tool": "press", "key": "home"}]),
                "step 1: there is no argument `key`",
            ),
            (json!(["home"]), "step 1: it has to be an object"),
        ] {
            let message = refused("batch", json!({"steps": steps}));
            assert!(message.contains(problem), "{message}");
        }
    }

    #[test]
    fn a_step_waits_for_nobody() {
        for name in [
            "batch",
            "ask_human",
            "install_app",
            "uninstall_app",
            "record_screen",
            "push_file",
            "pull_file",
            "shell",
            "nonsense",
        ] {
            let message = refused("batch", json!({"steps": [{"tool": name}]}));
            assert!(message.contains("`tool` has to be one of"), "{message}");
        }
    }

    /// The answer that says so names the tool and the number, and nothing else.
    #[test]
    fn whoever_waits_for_a_person_goes_on_with_the_number() {
        let number = json!({"handoff_id": "h1"});
        assert_eq!(sent("ask_human", number.clone()), number);
        for (name, what) in [("install_app", "path"), ("uninstall_app", "name")] {
            let args = json!({what: "Basil", "handoff_id": "h1"});
            assert_eq!(sent(name, args.clone()), args);
        }
    }

    #[test]
    fn a_message_never_repeats_what_was_given() {
        let secret = "correct horse";
        for args in [
            json!({"text": [secret], "secret": true}),
            json!({"text": secret, "into": {"observation_id": secret}}),
            json!({"text": secret, "submit": secret}),
        ] {
            let message = refused("type_text", args);
            assert!(!message.contains(secret), "{message}");
        }
    }

    #[test]
    fn the_roles_are_those_of_the_phones() {
        let source = include_str!("../../../mirror-input/src/tree.rs");
        let body = source.split("pub enum Role {").nth(1).unwrap();
        let body = body.split('}').next().unwrap();
        let names = body
            .lines()
            .map(str::trim)
            .filter(|line| !line.starts_with("///"));
        let names: Vec<_> = names
            .filter_map(|line| line.strip_suffix(','))
            .filter(|name| *name != "Other")
            .map(|name| name.to_lowercase())
            .collect();
        let ours: Vec<_> = ROLES.iter().map(|role| role.replace('_', "")).collect();
        assert_eq!(ours, names);
    }
}
