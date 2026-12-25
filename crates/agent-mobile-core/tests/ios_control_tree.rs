//! Runs the Runner's own tree encoder on a Mac and reads its output the way the host does, and its routes for an
//! outside agent on a pretended phone. A tree written by hand here would not notice when the two sides stop agreeing.
//!
//! This is a test program of its own because it starts others: a child briefly shares the open files of its parent,
//! which would keep the session locks of unrelated tests taken.
#![cfg(target_os = "macos")]

use agent_mobile_core::device::{
    ControlNode, Device, DeviceError, IosAttachment, IosDevice, IosHostStack, IosScreenMetrics,
    IosTransportBackend, RunnerCaller, RunnerClient, RunnerError, RunnerField, RunnerRefusal,
    RunnerTyped,
};
use serde_json::{json, Value};
use std::io::Write;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, OnceLock};
use std::thread::{sleep, JoinHandle};
use std::time::{Duration, Instant};
use tungstenite::Message;

const FRAMEWORKS: &str = "Platforms/MacOSX.platform/Developer/Library/Frameworks";
const LIBRARIES: &str = "Platforms/MacOSX.platform/Developer/usr/lib";
/// The deepest screen XCTest returned on iOS 27.3. One more level and it refuses with kAXErrorIllegalArgument.
const DEPTH: usize = 60;

struct Runner {
    endpoint: String,
    token: Option<String>,
}

impl IosHostStack for Runner {
    fn attach(&self, _serial: &str) -> Result<IosAttachment, DeviceError> {
        Ok(IosAttachment {
            endpoint: self.endpoint.clone(),
            metrics: IosScreenMetrics {
                width_pixels: 400,
                height_pixels: 900,
                scale: 1.0,
            },
            backend: IosTransportBackend::LocalMock,
            auth_token: self.token.clone(),
        })
    }
}

/// Reads `tree` from a pretend Runner over the same connection and code as from a phone.
fn read_from_runner(tree: &Value) -> ControlNode {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("ws://{}", listener.local_addr().unwrap());
    let tree = tree.to_string();
    let runner = std::thread::spawn(move || {
        let mut socket = tungstenite::accept(listener.accept().unwrap().0).unwrap();
        let request: Value =
            serde_json::from_str(socket.read().unwrap().to_text().unwrap()).unwrap();
        let reply = format!(
            r#"{{"jsonrpc":"2.0","id":{},"result":{tree}}}"#,
            request["id"]
        );
        socket.send(Message::Text(reply.into())).unwrap();
    });
    let device = IosDevice::with_host(
        "ios-local-001",
        Arc::new(Runner {
            endpoint,
            token: None,
        }),
    )
    .unwrap();
    let read = device.get_control_tree().unwrap();
    runner.join().unwrap();
    read
}

/// A developer directory with XCTest, which the Command Line Tools do not ship.
fn xcode() -> Option<PathBuf> {
    let selected = Command::new("xcode-select").arg("-p").output().ok()?.stdout;
    [
        std::env::var("DEVELOPER_DIR").unwrap_or_default(),
        String::from_utf8_lossy(&selected).trim().to_string(),
        "/Applications/Xcode.app/Contents/Developer".to_string(),
    ]
    .into_iter()
    .filter(|directory| !directory.is_empty())
    .map(PathBuf::from)
    .find(|directory| directory.join(FRAMEWORKS).join("XCTest.framework").exists())
}

/// `None` on a Mac without Xcode.
fn program() -> Option<&'static Path> {
    static PROGRAM: OnceLock<Option<PathBuf>> = OnceLock::new();
    let program = PROGRAM.get_or_init(|| xcode().as_deref().map(build));
    if program.is_none() {
        eprintln!("skipped: no Xcode with XCTest on this Mac");
    }
    program.as_deref()
}

fn build(xcode: &Path) -> PathBuf {
    let crate_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let sources = crate_root.join("../../ios/AgentMobileRunner/AgentMobileRunnerUITests");
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("ios_control_tree");
    std::fs::create_dir_all(&folder).unwrap();
    // Swift accepts top-level code only in a file called main.swift.
    let main = folder.join("main.swift");
    std::fs::copy(crate_root.join("tests/ios_control_tree.swift"), &main).unwrap();
    let (frameworks, libraries) = (xcode.join(FRAMEWORKS), xcode.join(LIBRARIES));
    let program = folder.join("check");
    let build = Command::new("xcrun")
        .env("DEVELOPER_DIR", xcode)
        .args(["--sdk", "macosx", "swiftc", "-o"])
        .arg(&program)
        .arg("-module-cache-path")
        .arg(folder.join("modules"))
        .arg("-F")
        .arg(&frameworks)
        .arg("-I")
        .arg(&libraries)
        .arg("-L")
        .arg(&libraries)
        .args(["-Xlinker", "-rpath", "-Xlinker"])
        .arg(&frameworks)
        .args(["-Xlinker", "-rpath", "-Xlinker"])
        .arg(&libraries)
        .arg(&main)
        .args(
            ["ControlTree", "FocusedField", "AgentRoutes", "RunnerServer"]
                .map(|name| sources.join(format!("{name}.swift"))),
        )
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    program
}

fn encode_screens(program: &Path) -> String {
    let run = Command::new(program)
        .arg(DEPTH.to_string())
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    String::from_utf8(run.stdout).unwrap()
}

/// `None` on a Mac without Xcode.
fn printed() -> Option<Value> {
    static PRINTED: OnceLock<Option<String>> = OnceLock::new();
    let text = PRINTED.get_or_init(|| program().map(encode_screens));
    text.as_ref()
        .map(|text| serde_json::from_str(text).unwrap())
}

/// The named screen as the host sees it.
fn screen(name: &str) -> Option<(Value, ControlNode)> {
    let raw = printed()?["screens"][name].clone();
    let tree = read_from_runner(&raw);
    Some((raw, tree))
}

fn classes(nodes: &[ControlNode]) -> Vec<&str> {
    nodes
        .iter()
        .map(|node| node.class.as_deref().unwrap())
        .collect()
}

#[test]
fn containers_keep_their_controls_in_screen_order() {
    let Some((_, app)) = screen("page") else {
        return;
    };
    assert_eq!(app.class.as_deref(), Some("Application"));
    assert_eq!(
        classes(&app.children),
        ["Table", "Switch", "Switch", "Slider", "Tab", "Link", "Image"]
    );
    let rows = &app.children[0].children;
    assert_eq!(classes(rows), ["Cell", "Cell"]);
    for (row, title) in rows.iter().zip(["Sound", "Display"]) {
        assert_eq!(classes(&row.children), ["StaticText", "Button"]);
        assert_eq!(row.children[0].text.as_deref(), Some(title));
        assert_eq!(row.children[1].text.as_deref(), Some("Edit"));
    }
}

#[test]
fn only_identifiers_set_by_the_app_are_reported() {
    let Some((raw, app)) = screen("page") else {
        return;
    };
    assert_eq!(app.resource_id.as_deref(), Some("app"));
    let rows = &app.children[0].children;
    assert_eq!(rows[0].resource_id, None);
    assert_eq!(rows[1].resource_id.as_deref(), Some("row.display"));
    assert_eq!(rows[1].children[1].resource_id, None);
    assert!(!raw.to_string().contains("elem_id"));
}

#[test]
fn types_have_names_and_controls_are_clickable() {
    let Some((_, all)) = screen("types") else {
        return;
    };
    let names = classes(&all.children);
    // The numbers are the ones in Apple's XCUIElementTypes.h.
    for (number, name, clickable) in [
        (1, "Other", false),
        (7, "Alert", false),
        (9, "Button", true),
        (40, "Switch", true),
        (42, "Link", true),
        (48, "StaticText", false),
        (49, "TextField", true),
        (50, "SecureTextField", true),
        (75, "Cell", true),
        (82, "StatusItem", false),
    ] {
        assert_eq!(names[number], name);
        assert_eq!(all.children[number].clickable, clickable, "{name}");
    }
    let distinct: std::collections::HashSet<_> = names.iter().collect();
    assert_eq!(distinct.len(), 83, "two types share a name");
    assert!(names
        .iter()
        .all(|name| name.chars().all(|letter| letter.is_ascii_alphabetic())));
}

#[test]
fn a_type_newer_than_the_runner_is_other() {
    let Some((_, app)) = screen("future") else {
        return;
    };
    assert_eq!(classes(&app.children), ["Other"]);
}

#[test]
fn state_and_position_are_reported() {
    let Some((raw, app)) = screen("page") else {
        return;
    };
    let [_, wifi, bluetooth, volume, home, help, image] = app.children.as_slice() else {
        panic!("unexpected screen");
    };
    assert_eq!((wifi.checked, bluetooth.checked), (Some(true), Some(false)));
    assert_eq!(
        (home.checked, home.enabled, home.visible),
        (None, true, true)
    );
    assert_eq!(raw["children"][4]["elem_info"]["selected"], true);
    assert_eq!(raw["children"][3]["elem_info"]["value"], "0.5");
    assert!(!volume.enabled);
    let bounds = home.bounds.unwrap();
    assert_eq!((bounds.x, bounds.y, bounds.w, bounds.h), (1, 2, 30, 40));
    assert!(!help.visible, "an empty frame cannot be seen");
    // CGRect.null has infinite sides, which JSON cannot carry.
    assert!(!image.visible);
    assert_eq!((image.bounds.unwrap().x, image.bounds.unwrap().w), (0, 0));
}

#[test]
fn a_deeply_nested_screen_survives_the_trip() {
    let Some((_, tree)) = screen("deep") else {
        return;
    };
    let mut node = &tree;
    for _ in 0..DEPTH {
        node = &node.children[0];
    }
    assert_eq!(node.text.as_deref(), Some("innermost"));
}

#[test]
fn a_field_tells_its_hint_and_whether_it_has_the_keyboard() {
    let Some(printed) = printed() else {
        return;
    };
    let info = |name: &str| printed["screens"][name]["elem_info"].clone();
    assert_eq!(info("filled")["placeholder"], "Your name");
    assert_eq!(info("filled")["focused"], true);
    assert_eq!(info("elsewhere")["placeholder"], "");
    assert_eq!(info("elsewhere")["focused"], false);
}

/// JSON cannot carry half an emoji, and a screen that is not sent at all looks like an app that hangs.
#[test]
fn a_text_that_an_app_has_cut_in_the_middle_of_an_emoji_does_not_hide_the_screen() {
    let Some((raw, _)) = screen("cut") else {
        return;
    };
    let field = &raw["children"][0]["elem_info"];
    for text in ["label", "identifier", "value"] {
        assert_eq!(field[text], "A\u{fffd}", "{text}");
    }
    assert_eq!(field["placeholder"], "A\u{fffd}?");
    let (answer, ..) = told("typing", "a text that is cut").unwrap();
    let whole = json!({"password": false, "before": "A\u{fffd}", "after": "A\u{fffd}x"});
    assert_eq!(answer, whole);
}

#[test]
fn text_goes_to_the_innermost_field_with_the_keyboard_or_nowhere() {
    let Some(printed) = printed() else {
        return;
    };
    let text = |name: &str| printed["fields"][name]["text"].clone();
    assert_eq!(text("filled"), "Ada");
    assert_eq!(text("on a page"), "deep");
    assert_eq!(text("empty"), "", "a placeholder is no content");
    assert_eq!(text("without a value"), "");
    for nowhere in ["only the page", "elsewhere"] {
        assert_eq!(
            printed["fields"][nowhere],
            serde_json::json!({}),
            "{nowhere}"
        );
    }
}

#[test]
fn a_field_says_what_it_does_not_take_and_when_it_is_a_password() {
    let Some(printed) = printed() else {
        return;
    };
    for (name, password, one_line, two_lines) in [
        ("filled", false, "", "line"),
        ("lines", false, "", ""),
        ("password", true, "", "line"),
        ("disabled", false, "disabled", "disabled"),
    ] {
        let field = &printed["fields"][name];
        assert_eq!(field["password"], password, "{name}");
        assert_eq!(field["refuses one line"], one_line, "{name}");
        assert_eq!(field["refuses two lines"], two_lines, "{name}");
    }
}

/// What the Runner answered, what is in the fields afterwards, and whether the phone is on its side.
fn told(kind: &str, name: &str) -> Option<(Value, Value, Value)> {
    let told = printed()?[kind][name].clone();
    assert!(told.is_object(), "{kind}: {name}");
    let part = |key: &str| told[key].clone();
    Some((part("answer"), part("fields"), part("landscape")))
}

#[test]
fn text_goes_only_into_the_field_that_was_meant() {
    for (name, answer, fields) in [
        (
            "the field that is meant",
            json!({"password": false, "before": "", "after": "hi"}),
            ["", "hi"],
        ),
        (
            "whichever has the keyboard",
            json!({"password": false, "before": "draft", "after": "draft!"}),
            ["", "draft!"],
        ),
        (
            "the keyboard moved on",
            json!({"refused": "focus"}),
            ["", "draft"],
        ),
        ("no keyboard", json!({"refused": "focus"}), ["", "draft"]),
        (
            "the field is gone",
            json!({"refused": "gone"}),
            ["", "draft"],
        ),
        (
            "a password field of that name",
            json!({"refused": "gone"}),
            ["", "draft"],
        ),
        (
            "a password",
            json!({"password": true}),
            ["hunter2", "draft"],
        ),
        (
            "the first of two",
            json!({"refused": "focus"}),
            ["one", "two"],
        ),
        (
            "the second of two",
            json!({"password": false, "before": "", "after": "x"}),
            ["one", "x"],
        ),
        (
            "the third of two",
            json!({"refused": "gone"}),
            ["one", "two"],
        ),
        ("half a name", Value::Null, ["", "draft"]),
    ] {
        let Some(told) = told("typing", name) else {
            return;
        };
        assert_eq!((told.0, told.1), (answer, json!(fields)), "{name}");
    }
}

#[test]
fn a_field_is_emptied_first_or_nothing_is_typed() {
    let Some((answer, fields, _)) = told("typing", "no shortcut") else {
        return;
    };
    assert_eq!(
        answer,
        json!({"password": false, "before": "", "after": "x"})
    );
    assert_eq!(fields, json!(["one", "x"]));
    let (answer, fields, _) = told("typing", "cannot be emptied").unwrap();
    assert_eq!(answer, json!({"refused": "full"}));
    assert_eq!(fields, json!(["one", "two"]));
}

/// XCTest gives the placeholder of an empty field as its value.
#[test]
fn a_text_that_is_the_same_as_the_placeholder_is_a_text() {
    for (name, before, after) in [
        ("a content like the placeholder", "", "5"),
        ("a content like the placeholder goes away", "", ""),
        ("a text like the placeholder", "", "0"),
        ("a text that becomes the placeholder", "1", "10"),
        ("a text that the app does not take", "", ""),
    ] {
        let Some((answer, fields, _)) = told("typing", name) else {
            return;
        };
        let told = json!({"password": false, "before": before, "after": after});
        assert_eq!((answer, fields), (told, json!([after])), "{name}");
    }
}

/// Delete in an empty box for one digit of a code goes back to the box before it.
#[test]
fn nothing_is_deleted_in_a_field_that_may_be_empty() {
    let Some(printed) = printed() else {
        return;
    };
    assert_eq!(printed["typing"]["a field that is empty"]["done"], 1);
    let (answer, fields, _) = told("typing", "an empty box of a code").unwrap();
    let whole = json!({"password": false, "before": "", "after": "7"});
    assert_eq!((answer, fields), (whole, json!(["1", "7"])));
}

#[test]
fn each_letter_of_a_code_goes_into_its_own_box() {
    let code =
        |after: &str| json!({"password": false, "boxes": true, "before": "", "after": after});
    let whole = |after: &str| json!({"password": false, "before": "", "after": after});
    for (name, told_then, fields_then) in [
        (
            "a code",
            code("246810"),
            json!(["2", "4", "6", "8", "1", "0"]),
        ),
        (
            "a code over an old one",
            code("2468"),
            json!(["2", "4", "6", "8"]),
        ),
        (
            "a code of dots",
            json!({"password": true, "boxes": true}),
            json!(["2", "4", "6", "8"]),
        ),
        // The keyboard stays where it is, so these take more than one letter.
        ("a month and a year", whole("12"), json!(["12", ""])),
        ("an old month and a year", whole("12"), json!(["12", "27"])),
    ] {
        let Some((answer, fields, _)) = told("typing", name) else {
            return;
        };
        assert_eq!((answer, fields), (told_then, fields_then), "{name}");
    }
    let (answer, ..) = told("typing", "a code behind which another page comes").unwrap();
    assert_eq!(answer, json!({"password": false, "boxes": true}));
    for name in [
        "a code while another page comes",
        "a code that nobody waits for",
    ] {
        let all = &printed().unwrap()["typing"][name];
        assert!(all["error"].is_string(), "{name}: {all}");
        let typed = format!("{}{}", all["fields"], all["left"]);
        assert!(!typed.contains('6'), "{name}: {typed}");
    }
}

/// The tap that gives a field the keyboard puts the cursor where the finger was.
#[test]
fn a_text_goes_behind_the_old_one_wherever_the_cursor_was() {
    for (name, text) in [
        ("behind a text", "one two three again"),
        ("a text goes away from both sides of the cursor", "new"),
    ] {
        let Some((answer, fields, _)) = told("typing", name) else {
            return;
        };
        assert_eq!(answer["after"], text, "{name}");
        assert_eq!(fields, json!([text]), "{name}");
    }
}

/// XCTest cuts it, and whoever believes that calls the rest of the text lost.
#[test]
fn a_long_text_is_read_as_a_whole() {
    let Some((raw, _)) = screen("long") else {
        return;
    };
    assert_eq!(raw["children"][0]["elem_info"]["value"], "x".repeat(2000));
    let (answer, ..) = told("typing", "behind a text of many letters").unwrap();
    assert_eq!(answer["after"], "x".repeat(2000) + "the end");
}

#[test]
fn a_field_that_was_only_emptied_is_not_watched_for_a_text() {
    for name in ["a text goes away", "a text makes way for the placeholder"] {
        let Some((answer, fields, _)) = told("typing", name) else {
            return;
        };
        let whole = json!({"password": false, "before": "", "after": ""});
        assert_eq!((answer, fields), (whole, json!([""])), "{name}");
        let took = printed().unwrap()["typing"][name]["took"].as_f64().unwrap();
        assert!(took < 0.5, "{name}: {took} s");
    }
}

#[test]
fn a_field_may_take_a_moment_to_say_what_is_in_it() {
    for (name, before, after) in [
        ("a long text goes away late", "", "new"),
        ("a text goes away later", "", "new"),
        ("a hint comes late", "", &"x".repeat(60)),
        ("a text comes late", "", "hello world"),
        ("a hint goes away late", "", &"x".repeat(60)),
        ("a text that the app rewrites", "", "HELLO"),
    ] {
        let Some((answer, fields, _)) = told("typing", name) else {
            return;
        };
        let told = json!({"password": false, "before": before, "after": after});
        assert_eq!((answer, fields), (told, json!([after])), "{name}");
    }
}

#[test]
fn a_tab_never_takes_the_rest_of_the_text_to_the_next_field() {
    let Some((answer, fields, _)) = told("typing", "a tab in one line") else {
        return;
    };
    assert_eq!(answer, json!({"refused": "line"}));
    assert_eq!(fields, json!(["", ""]));

    let told_error = printed().unwrap()["typing"]["a tab that moves on"].clone();
    assert_eq!(told_error["fields"], json!(["Ada", ""]));
    let error = told_error["error"].as_str().unwrap_or_default();
    assert!(error.contains("the keyboard left the field"), "{error}");

    let (_, fields, _) = told("typing", "a tab that stays").unwrap();
    assert_eq!(fields, json!(["a\tb", ""]));
}

/// They overtook the letters on a real iPhone: "One\nTwo" became "O\nneTwo".
#[test]
fn return_and_tab_wait_for_the_letters_before_them() {
    for (name, text) in [
        ("lines and late letters", "One\nTwo\n\nThree\n"),
        ("a tab and late letters", "a\tb"),
        // It does not wait for ever.
        ("lines that the app rewrites", "Ones!\nTwo"),
    ] {
        let Some((_, fields, _)) = told("typing", name) else {
            return;
        };
        assert_eq!(fields, json!([text, ""]), "{name}");
    }
}

/// Return may come next, and would send a part of it.
#[test]
fn a_password_is_there_before_it_is_called_typed() {
    let Some((answer, _, _)) = told("typing", "a password and late letters") else {
        return;
    };
    assert_eq!(answer, json!({"password": true}));
    let readings = printed().unwrap()["typing"]["a password and late letters"]["readings"].clone();
    assert_eq!(readings, json!(4), "it is looked at until it is there");
}

#[test]
fn old_text_that_may_be_gone_is_never_called_untouched() {
    for (name, left) in [
        ("the keyboard goes away with the old text", ""),
        ("and without the shortcut", ""),
        ("not readable once it is emptied", ""),
    ] {
        let Some(told) = told("typing", name) else {
            return;
        };
        let full = json!({"refused": "full"});
        assert_eq!((told.0, told.1), (full, json!(["one", left])), "{name}");
    }
}

#[test]
fn nothing_more_is_done_for_somebody_who_hung_up() {
    let letters = |count| "x".repeat(count);
    for (name, field) in [
        ("nobody waits at the start", "two".to_owned()),
        ("nobody waits once it is emptied", String::new()),
        ("nobody waits after the first letters", letters(20)),
        ("nobody waits while a long text is deleted", letters(30)),
    ] {
        let Some(told) = told("typing", name) else {
            return;
        };
        assert_eq!(told.1, json!(["one", field]), "{name}");
    }
    let (_, fields, _) = told("typing", "return for nobody").unwrap();
    assert_eq!(fields, json!(["", "draft"]));
}

#[test]
fn a_text_never_goes_on_into_another_field() {
    let letters = |count| "x".repeat(count);
    let (focus, lost) = ("the keyboard left the field", "the text went away");
    for (name, left, now, why) in [
        ("another page", letters(20), "", focus),
        (
            "another page after a field without a name",
            letters(20),
            "",
            focus,
        ),
        ("another page that looks the same", letters(40), "", lost),
        (
            "another page that looks the same but for its text",
            letters(40),
            "draft",
            lost,
        ),
        ("the same field in another app", letters(20), "", focus),
    ] {
        let Some(told) = printed().map(|printed| printed["typing"][name].clone()) else {
            return;
        };
        assert_eq!(told["left"], json!([left]), "{name}");
        assert_eq!(told["fields"], json!([now]), "{name}");
        let error = told["error"].as_str().unwrap_or_default();
        assert!(error.contains(why), "{name}: {error}");
    }
}

#[test]
fn another_field_is_not_emptied_in_place_of_the_first() {
    for (name, now) in [
        ("another page once it is emptied", ""),
        ("another page while a long text is deleted", "draft"),
    ] {
        let Some((answer, fields, _)) = told("typing", name) else {
            return;
        };
        assert_eq!(answer, json!({"refused": "full"}), "{name}");
        assert_eq!(fields, json!([now]), "{name}");
    }
}

/// Flutter does that, and it is the same field all the time.
#[test]
fn a_field_may_show_its_hint_in_its_label_while_it_is_empty() {
    for (name, letters) in [
        ("a hint in the label", 60),
        ("a hint for a label", 60),
        ("a hint and no shortcut", 60),
        ("a hint and a corrected letter", 59),
    ] {
        let Some((answer, ..)) = told("typing", name) else {
            return;
        };
        let after = "x".repeat(letters);
        let whole = json!({"password": false, "before": "", "after": after});
        assert_eq!(answer, whole, "{name}");
    }
    let (_, fields, _) = told("typing", "a hint for a long password").unwrap();
    assert_eq!(fields, json!(["x".repeat(60)]));
}

#[test]
fn a_reading_that_fails_once_does_not_end_the_typing_and_is_not_blamed_on_the_keyboard() {
    let Some((_, fields, _)) = told("typing", "one reading fails") else {
        return;
    };
    assert_eq!(fields, json!(["x".repeat(60)]));
    let told = printed().unwrap()["typing"]["two readings in a row fail"].clone();
    assert_eq!(told["fields"], json!(["x".repeat(20)]));
    let error = told["error"].as_str().unwrap();
    assert!(error.contains("could not be read"), "{error}");
}

/// Nothing was typed by then, so nobody has to wonder.
#[test]
fn a_reading_that_fails_before_anything_is_typed_is_repeated_or_a_refusal() {
    let Some((_, fields, _)) = told("typing", "the first reading fails") else {
        return;
    };
    assert_eq!(fields, json!(["x"]));
    for name in [
        "the first two readings fail",
        "return when the first two readings fail",
    ] {
        let (answer, fields, _) = told("typing", name).unwrap();
        assert_eq!(answer, json!({"refused": "unreadable"}), "{name}");
        assert_eq!(fields, json!([""]), "{name}");
    }
}

#[test]
fn what_cannot_be_read_back_is_neither_an_error_nor_the_text_of_another_field() {
    for (name, fields) in [
        ("a code in boxes", ["1", ""]),
        ("not readable afterwards", ["one", "x"]),
    ] {
        let Some(told) = told("typing", name) else {
            return;
        };
        assert_eq!(
            (told.0, told.1),
            (json!({"password": false}), json!(fields)),
            "{name}"
        );
    }
}

#[test]
fn return_is_pressed_only_in_the_field_that_was_meant() {
    for (name, answer, chat) in [
        ("return", json!({"ok": true}), "draft\n"),
        ("return for whichever", json!({"ok": true}), "draft\n"),
        (
            "return after the keyboard moved on",
            json!({"refused": "focus"}),
            "draft",
        ),
    ] {
        let Some(told) = told("typing", name) else {
            return;
        };
        assert_eq!((told.0, told.1), (answer, json!(["", chat])), "{name}");
    }
}

/// The host knows the field as it was before the text.
#[test]
fn return_finds_a_field_whose_hint_went_away_and_no_other_one() {
    for (name, answer, fields) in [
        (
            "return after the hint went away",
            json!({"ok": true}),
            ["", "hi\n"],
        ),
        (
            "return after the hint came back",
            json!({"refused": "gone"}),
            ["", ""],
        ),
        (
            "return on another page",
            json!({"refused": "gone"}),
            ["", ""],
        ),
        ("return above", json!({"refused": "gone"}), ["one", "hi"]),
    ] {
        let Some(told) = told("typing", name) else {
            return;
        };
        assert_eq!((told.0, told.1), (answer, json!(fields)), "{name}");
    }
    // Which opened by itself after the last digit of a code.
    let next = told("typing", "return in another field that has a name").unwrap();
    assert_eq!((next.0, next.1), (json!({"refused": "gone"}), json!([""])));
}

#[test]
fn the_phone_ends_up_in_the_direction_the_app_shows() {
    for (name, is_landscape) in [
        ("to the side", true),
        ("back", false),
        ("an app that stays upright", false),
        ("upright in a phone that is turned", false),
        ("a phone that lies flat", false),
        ("one reading fails before it turns", true),
        ("not readable while it turns", false),
    ] {
        let Some((answer, _, phone)) = told("turning", name) else {
            return;
        };
        assert_eq!(answer, json!({ "landscape": is_landscape }), "{name}");
        assert_eq!(phone, json!(is_landscape), "{name}");
    }
}

// While it types

const TOKEN: &str = "a-token";
/// XCTest types no faster, and neither does the pretended phone.
const LETTERS_PER_SECOND: usize = 60;

/// The server of the Runner on a pretended phone with two fields. The keyboard is in the first one.
struct TypingPhone {
    process: Child,
    endpoint: String,
    runner: Arc<RunnerClient>,
}

impl Drop for TypingPhone {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl TypingPhone {
    fn start() -> Option<Self> {
        let program = program()?;
        // Somebody else may get the port first.
        let phone = (0..3).find_map(|_| Self::start_on_some_port(program));
        Some(phone.expect("a server"))
    }

    /// `None` if it ended at once.
    fn start_on_some_port(program: &Path) -> Option<Self> {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr();
        let port = port.unwrap().port();
        let process = Command::new(program)
            .args(["serve", &port.to_string(), TOKEN])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let endpoint = format!("ws://127.0.0.1:{port}");
        let host = Runner {
            endpoint: endpoint.clone(),
            token: Some(TOKEN.into()),
        };
        let runner = Arc::new(RunnerClient::new(Arc::new(host), "ios-local-001"));
        let mut phone = Self {
            process,
            endpoint,
            runner,
        };
        phone.runner.open(&RunnerCaller::default()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while phone.runner.screen(&RunnerCaller::default()).is_err() {
            if phone.process.try_wait().unwrap().is_some() {
                return None;
            }
            assert!(Instant::now() < deadline, "the server does not come up");
            sleep(Duration::from_millis(50));
        }
        Some(phone)
    }

    /// In the background, for somebody who may hang up.
    fn type_into_the_first(&self, text: String) -> Typing {
        let caller = Arc::new(RunnerCaller::default());
        let (runner, waits) = (self.runner.clone(), caller.clone());
        let field = RunnerField {
            label: "Comment".into(),
            ..RunnerField::default()
        };
        let typing = std::thread::spawn(move || runner.enter(&waits, &text, true, Some(&field)));
        Typing { caller, typing }
    }

    /// A person puts the keyboard into another field.
    fn tap(&mut self, field: usize) {
        writeln!(self.process.stdin.as_ref().unwrap(), "tap {field}").unwrap();
    }

    /// The first field has so many letters, which have to be deleted in pieces.
    fn is_full_of(&mut self, letters: usize) {
        writeln!(self.process.stdin.as_ref().unwrap(), "full {letters}").unwrap();
        while self.fields()[0].len() != letters {
            sleep(Duration::from_millis(50));
        }
    }

    /// As the server sends it.
    fn answer_to(&self, method: &str) -> Value {
        let (mut socket, _) = tungstenite::connect(&self.endpoint).unwrap();
        if let tungstenite::stream::MaybeTlsStream::Plain(stream) = socket.get_ref() {
            let limit = Some(Duration::from_secs(5));
            stream.set_read_timeout(limit).unwrap();
        }
        let request = json!({"jsonrpc": "2.0", "id": 7, "method": method});
        for text in [format!("auth:{TOKEN}"), request.to_string()] {
            socket.send(Message::Text(text.into())).unwrap();
        }
        assert_eq!(socket.read().unwrap().to_text().unwrap(), "auth_ok");
        let answer = socket.read().expect("an answer");
        serde_json::from_str(answer.to_text().unwrap()).unwrap()
    }

    fn fields(&self) -> [String; 2] {
        let screen = self.runner.screen(&RunnerCaller::default()).unwrap();
        let fields = screen.root.children;
        [0, 1].map(|at| fields[at].info.value.clone())
    }
}

struct Typing {
    caller: Arc<RunnerCaller>,
    typing: JoinHandle<Result<Result<RunnerTyped, RunnerRefusal>, RunnerError>>,
}

const LONG: usize = 300;

fn long_text() -> String {
    "0123456789".chars().cycle().take(LONG).collect()
}

#[test]
fn typing_stops_when_nobody_waits_and_never_goes_on_in_another_field() {
    let Some(mut phone) = TypingPhone::start() else {
        return;
    };
    let Typing { caller, typing } = phone.type_into_the_first(long_text());
    sleep(Duration::from_millis(700));
    assert!(caller.hang_up());
    let hung_up = Instant::now();
    typing.join().unwrap().unwrap_err();
    // The person looks where to tap.
    sleep(Duration::from_millis(500));
    phone.tap(1);
    let [comment, chat] = phone.fields();
    assert!(hung_up.elapsed() < Duration::from_secs(1), "it still types");
    assert_eq!(chat, "");
    assert!(!comment.is_empty(), "this test began too late");
    assert!(comment.len() <= LETTERS_PER_SECOND * 12 / 10, "{comment}");
    sleep(Duration::from_secs(1));
    assert_eq!(phone.fields(), [comment, chat], "it went on later");
}

#[test]
fn typing_stops_when_another_field_gets_the_keyboard_and_nobody_calls_it_done() {
    let Some(mut phone) = TypingPhone::start() else {
        return;
    };
    let Typing { typing, .. } = phone.type_into_the_first(long_text());
    sleep(Duration::from_millis(700));
    phone.tap(1);
    let typed = typing.join().unwrap();
    assert!(matches!(typed, Err(RunnerError::Failed(_))), "{typed:?}");
    let [comment, chat] = phone.fields();
    assert!(!comment.is_empty() && comment.len() < LONG);
    assert!(chat.len() < LETTERS_PER_SECOND / 2, "{chat}");
}

#[test]
fn a_long_text_arrives_whole() {
    let Some(phone) = TypingPhone::start() else {
        return;
    };
    // Letters of several parts must not come apart.
    let text = "né 👩‍👩‍👧 日本🇯🇵 e\u{301}".repeat(10);
    let Typing { typing, .. } = phone.type_into_the_first(text.clone());
    let typed = typing.join().unwrap().unwrap().unwrap();
    assert_eq!(typed.after.as_deref(), Some(&*text));
    assert_eq!(phone.fields(), [text, String::new()]);
}

#[test]
fn an_answer_that_cannot_be_written_is_an_error_and_not_silence() {
    let Some(phone) = TypingPhone::start() else {
        return;
    };
    let answer = phone.answer_to("/runner/halfAnEmoji");
    assert_eq!(answer["id"], 7);
    assert!(answer["error"]["message"].is_string(), "{answer}");
}

/// A very long page takes a while each time.
#[test]
fn an_answer_is_written_once() {
    let Some(phone) = TypingPhone::start() else {
        return;
    };
    let answer = &phone.answer_to("/runner/counted")["result"];
    assert!(answer["sent"][0].is_u64(), "{answer}");
    assert_eq!(answer["sent"], answer["written once"]);
}

/// The host does not know how much there is to delete.
#[test]
fn a_short_text_may_replace_a_long_one() {
    let Some(mut phone) = TypingPhone::start() else {
        return;
    };
    phone.is_full_of(400);
    let Typing { typing, .. } = phone.type_into_the_first("new".into());
    let typed = typing.join().unwrap().unwrap().unwrap();
    assert_eq!(typed.after.as_deref(), Some("new"));
}
