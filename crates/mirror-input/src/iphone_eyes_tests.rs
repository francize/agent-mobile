//! From the outside: `Eyes` on this side, a pretended iPhone with a Runner on the other. Only USB is left out.

use agent_mobile_core::device::ios_testing::{FakeIphone, Reply, Value, json};
use tokio::time::{Instant, sleep};

use super::*;
use crate::tree::{Area, Field, FrontApp, Role};

const TREE: &str = "/runner/getUITree";
const ENTER: &str = "/runner/enterText";
const SUBMIT: &str = "/runner/submit";

/// As the Runner encodes it. `more` holds what is not the default.
fn element(kind: &str, label: &str, rect: [f64; 4], more: Value, children: Vec<Value>) -> Value {
    let [left, top, width, height] = rect;
    let mut info = json!({
        "type": kind, "label": label, "value": "", "identifier": "", "placeholder": "",
        "rect": {"left": left, "top": top, "width": width, "height": height},
        "enabled": true, "visible": true, "selected": false, "focused": false,
    });
    for (key, value) in more.as_object().into_iter().flatten() {
        info[key] = value.clone();
    }
    json!({"elem_info": info, "children": children})
}

fn plain(kind: &str, label: &str, rect: [f64; 4]) -> Value {
    element(kind, label, rect, json!({}), vec![])
}

/// 400 by 800 points.
fn app(children: Vec<Value>) -> Value {
    let mut app = element(
        "Application",
        "Notes",
        [0.0, 0.0, 400.0, 800.0],
        json!({}),
        children,
    );
    app["app"] = json!({"id": "org.example.notes", "name": "Notes"});
    app
}

fn shows(phone: &FakeIphone, screen: Value) {
    phone.answer(move |method, _| (method == TREE).then(|| Reply::Result(screen.clone())));
}

/// Another screen for each reading. The last one stays.
fn shows_in_turn(phone: &FakeIphone, screens: Vec<Value>) {
    let mut screens = screens.into_iter().peekable();
    let mut last = Value::Null;
    phone.answer(move |method, _| {
        if method != TREE {
            return None;
        }
        last = screens.next().unwrap_or_else(|| last.take());
        Some(Reply::Result(last.clone()))
    });
}

fn eyes(phone: &std::sync::Arc<FakeIphone>) -> IphoneEyes {
    IphoneEyes::with_host(phone.host(), "a-device-id")
}

async fn opened(phone: &std::sync::Arc<FakeIphone>) -> IphoneEyes {
    let eyes = eyes(phone);
    eyes.open().await.unwrap();
    eyes
}

/// Types into a field of an earlier reading.
async fn types(eyes: &IphoneEyes, text: &str) -> Result<Typed, EyesError> {
    let field = RunnerField {
        label: "Name".into(),
        ..RunnerField::default()
    };
    let reading = (EARLIER.reading, HashMap::from([(EARLIER.index, field)]));
    eyes.fields.lock().unwrap().push_back(reading);
    eyes.type_text(EARLIER, text).await
}

const EARLIER: NodeKey = NodeKey {
    reading: 1_000,
    index: 0,
};

async fn seen(screen: Value) -> Tree {
    let phone = FakeIphone::new();
    shows(&phone, screen);
    opened(&phone).await.read().await.unwrap()
}

/// What the agent did, without the readings.
fn done(phone: &FakeIphone) -> Vec<String> {
    let requests = phone.requests().into_iter().map(|(method, _)| method);
    requests
        .filter(|method| method != TREE && method != "/runner/bringBack")
        .collect()
}

// Reading

#[tokio::test]
async fn controls_have_the_same_roles_as_on_the_other_kind_of_phone() {
    let kinds = [
        ("Button", Role::Button),
        ("Switch", Role::Switch),
        ("CheckBox", Role::Checkbox),
        ("RadioButton", Role::Radio),
        ("Link", Role::Link),
        ("TextField", Role::TextField),
        ("SecureTextField", Role::TextField),
        ("SearchField", Role::TextField),
        ("TextView", Role::TextField),
        ("StaticText", Role::Text),
        ("Image", Role::Image),
        ("Slider", Role::Slider),
        ("ProgressIndicator", Role::Progress),
        ("Table", Role::List),
        ("CollectionView", Role::List),
        ("Cell", Role::Cell),
        ("WebView", Role::WebView),
        ("Keyboard", Role::Keyboard),
        ("NavigationBar", Role::Other),
    ];
    let children = kinds
        .map(|(kind, _)| plain(kind, "x", [0.0, 0.0, 40.0, 40.0]))
        .to_vec();
    let tree = seen(app(children)).await;
    let roles: Vec<_> = tree.nodes.iter().map(|node| node.role).collect();
    assert_eq!(roles, kinds.map(|(_, role)| role));
    assert!(tree.complete);
}

/// As the settings of iOS 27.3 say it. The Runner counts the fields there as well.
#[tokio::test]
async fn what_is_in_a_row_off_the_screen_is_not_on_it() {
    let row = |top: f64, label: &str| {
        let switch = plain("Switch", label, [330.0, 100.0, 60.0, 30.0]);
        let field = plain("TextField", "Name", [0.0, 100.0, 100.0, 30.0]);
        let rect = [0.0, top, 400.0, 50.0];
        element("Cell", "", rect, json!({}), vec![switch, field])
    };
    let rows = vec![row(1600.0, "Stickers"), row(90.0, "Sound")];
    let list = element("Table", "", [0.0, 0.0, 400.0, 800.0], json!({}), rows);
    let phone = FakeIphone::new();
    shows(&phone, app(vec![list]));
    let eyes = opened(&phone).await;
    let tree = eyes.read().await.unwrap();
    let labels: Vec<_> = tree.nodes.iter().map(|node| &*node.label).collect();
    assert_eq!(labels, ["", "", "Sound", "Name"]);
    let _ = eyes.type_text(key(&tree, "Name"), "a").await;
    let (_, asked) = phone.requests().pop().unwrap();
    assert_eq!(
        (&asked["field"]["place"], &asked["field"]["index"]),
        (&json!(1), &json!(1))
    );
}

/// In every language they only say how far the page is scrolled, and that changes with each step.
#[tokio::test]
async fn scroll_bars_are_not_controls() {
    let bar = |kind: &str, value: &str, thumb: Value| {
        let rect = [365.0, 100.0, 30.0, 600.0];
        element(
            kind,
            "垂直滚动条, 4页",
            rect,
            json!({"value": value}),
            vec![thumb],
        )
    };
    let thumb = || plain("Other", "", [392.0, 104.0, 3.0, 300.0]);
    let page =
        |kind: &str, children| element(kind, "", [0.0, 0.0, 400.0, 800.0], json!({}), children);
    for kind in ["ScrollView", "Table", "CollectionView", "WebView"] {
        let row = plain("StaticText", "Row", [0.0, 0.0, 400.0, 40.0]);
        let children = vec![
            bar("Other", "0%", thumb()),
            bar("Other", "40 %", thumb()),
            row,
        ];
        let tree = seen(app(vec![page(kind, children)])).await;
        let labels: Vec<_> = tree.nodes.iter().map(|node| &*node.label).collect();
        assert_eq!(labels, ["", "Row"], "{kind}");
    }

    let named = || plain("Other", "Volume", [392.0, 104.0, 3.0, 300.0]);
    let wide = || plain("Other", "", [365.0, 104.0, 30.0, 300.0]);
    for (inside, control) in [
        ("Other", bar("Other", "0%", thumb())),
        ("ScrollView", bar("Slider", "0%", thumb())),
        ("ScrollView", bar("Other", "full", thumb())),
        ("ScrollView", bar("Other", "", thumb())),
        ("ScrollView", bar("Other", "40%", named())),
        ("ScrollView", bar("Other", "40%", wide())),
    ] {
        let tree = seen(app(vec![page(inside, vec![control.clone()])])).await;
        let is_there = tree.nodes.iter().any(|node| node.label.contains("4页"));
        assert!(is_there, "{inside}: {control}");
    }
}

#[tokio::test]
async fn places_are_fractions_of_the_screen_in_the_direction_it_has_now() {
    let upright = seen(app(vec![plain(
        "Button",
        "OK",
        [100.0, 200.0, 200.0, 80.0],
    )]))
    .await;
    assert_eq!(upright.nodes[0].area, Area(0.25, 0.25, 0.75, 0.35));
    assert!(!upright.landscape);

    let button = plain("Button", "OK", [200.0, 100.0, 400.0, 100.0]);
    let on_its_side = element(
        "Application",
        "Notes",
        [0.0, 0.0, 800.0, 400.0],
        json!({}),
        vec![button],
    );
    let turned = seen(on_its_side).await;
    assert_eq!(turned.nodes[0].area, Area(0.25, 0.25, 0.75, 0.5));
    assert!(turned.landscape);
}

#[tokio::test]
async fn the_app_in_front_has_a_name_and_the_home_screen_has_none() {
    let tree = seen(app(vec![])).await;
    let notes = FrontApp {
        name: "Notes".into(),
        id: "org.example.notes".into(),
    };
    assert_eq!(tree.app, Some(notes));

    let mut home = app(vec![plain("Icon", "Maps", [0.0, 0.0, 60.0, 60.0])]);
    home["app"] = json!({"id": "com.apple.springboard", "name": ""});
    let tree = seen(home).await;
    assert_eq!(tree.app, None);
    assert_eq!(
        (tree.nodes[0].role, &*tree.nodes[0].label),
        (Role::Button, "Maps")
    );
}

/// Seen on iOS 27.3. An iPhone sold in China asks this whenever a new app opens for the first time.
#[tokio::test]
async fn a_question_of_ios_is_not_the_home_screen() {
    let allow = plain("Button", "Allow", [70.0, 447.0, 288.0, 48.0]);
    let at = [54.0, 316.0, 320.0, 307.0];
    let alert = element("Alert", "Use mobile data?", at, json!({}), vec![allow]);
    let window = element(
        "Window",
        "",
        [0.0, 0.0, 400.0, 800.0],
        json!({}),
        vec![alert],
    );
    let mut screen = app(vec![window]);
    screen["app"] = json!({"id": "com.apple.springboard", "name": ""});
    let tree = seen(screen).await;
    let question = FrontApp {
        name: "a question of iOS".into(),
        id: "com.apple.springboard".into(),
    };
    assert_eq!(tree.app, Some(question));
    let labels: Vec<_> = tree.nodes.iter().map(|node| &*node.label).collect();
    assert_eq!(labels, ["Use mobile data?", "Allow"]);
}

#[tokio::test]
async fn what_is_on_or_off_says_so() {
    let at = [0.0, 0.0, 40.0, 40.0];
    let bar = element(
        "TabBar",
        "",
        [0.0, 700.0, 400.0, 100.0],
        json!({}),
        vec![
            element(
                "Button",
                "Home",
                [0.0, 700.0, 200.0, 100.0],
                json!({"selected": true}),
                vec![],
            ),
            plain("Button", "Search", [200.0, 700.0, 200.0, 100.0]),
        ],
    );
    let tree = seen(app(vec![
        element(
            "Switch",
            "Wi-Fi",
            at,
            json!({"value": "1", "checked": true}),
            vec![],
        ),
        element(
            "Switch",
            "Sound",
            at,
            json!({"value": "0", "checked": false}),
            vec![],
        ),
        plain("Button", "Save", at),
        element("Button", "Bold", at, json!({"selected": true}), vec![]),
        bar,
    ]))
    .await;
    let states: Vec<_> = tree
        .nodes
        .iter()
        .map(|node| (&*node.label, node.role, node.checked))
        .collect();
    assert_eq!(
        states,
        [
            ("Wi-Fi", Role::Switch, Some(true)),
            ("Sound", Role::Switch, Some(false)),
            ("Save", Role::Button, None),
            ("Bold", Role::Button, Some(true)),
            ("Home", Role::Tab, Some(true)),
            ("Search", Role::Tab, Some(false)),
        ]
    );
    assert_eq!(tree.nodes[0].value, None, "its state is not a text");
}

#[tokio::test]
async fn a_switch_that_fills_a_row_is_tapped_where_its_knob_is() {
    let knob = element(
        "Switch",
        "",
        [320.0, 0.0, 80.0, 80.0],
        json!({"value": "1", "checked": true}),
        vec![],
    );
    let row = json!({"value": "1", "checked": true});
    let tree = seen(app(vec![element(
        "Switch",
        "Wi-Fi",
        [0.0, 0.0, 400.0, 80.0],
        row,
        vec![knob],
    )]))
    .await;
    assert_eq!(tree.nodes.len(), 1);
    assert_eq!(
        (&*tree.nodes[0].label, tree.nodes[0].area),
        ("Wi-Fi", Area(0.8, 0.0, 1.0, 0.1))
    );
}

#[tokio::test]
async fn a_field_tells_its_content_its_hint_and_nothing_of_a_password() {
    let at = [0.0, 0.0, 200.0, 40.0];
    let tree = seen(app(vec![
        element(
            "TextField",
            "Name",
            at,
            json!({"value": "Ada", "placeholder": "Your name", "focused": true}),
            vec![],
        ),
        element(
            "TextField",
            "City",
            at,
            json!({"value": "Your city", "placeholder": "Your city"}),
            vec![],
        ),
        element("TextField", "Name", at, json!({"value": "Name"}), vec![]),
        element(
            "SecureTextField",
            "Password",
            at,
            json!({"value": "•••"}),
            vec![],
        ),
        element("Slider", "Volume", at, json!({"value": "50%"}), vec![]),
    ]))
    .await;
    let [name, city, company, password, volume] = tree.nodes.as_slice() else {
        panic!("{tree:?}")
    };
    assert_eq!(
        (name.value.as_deref(), name.hint.as_deref()),
        (Some("Ada"), Some("Your name"))
    );
    assert_eq!(
        (city.value.as_deref(), city.hint.as_deref()),
        (None, Some("Your city"))
    );
    assert_eq!(company.value.as_deref(), Some("Name"), "it is not empty");
    assert_eq!((password.value.as_deref(), password.password), (None, true));
    assert_eq!((volume.value.as_deref(), volume.field), (Some("50%"), None));
    assert_eq!((name.focused, city.focused), (true, false));
    assert!(
        [name, city, password]
            .iter()
            .all(|field| field.field == Some(Field::Set))
    );
}

#[tokio::test]
async fn only_what_can_be_seen_is_there_and_parents_come_first() {
    let list = element(
        "Table",
        "",
        [0.0, 0.0, 400.0, 400.0],
        json!({}),
        vec![
            element(
                "Cell",
                "First",
                [0.0, 0.0, 400.0, 80.0],
                json!({"identifier": "row.1"}),
                vec![plain("StaticText", "Title", [10.0, 10.0, 100.0, 20.0])],
            ),
            plain("Cell", "Cut", [0.0, 360.0, 400.0, 80.0]),
            plain(
                "Cell",
                "Below the edge of the list",
                [0.0, 440.0, 400.0, 80.0],
            ),
        ],
    );
    let window = element(
        "Window",
        "",
        [0.0, 0.0, 400.0, 800.0],
        json!({}),
        vec![
            list,
            plain("Button", "Off the screen", [400.0, 0.0, 100.0, 100.0]),
            plain("Button", "No size", [10.0, 10.0, 0.0, 0.0]),
        ],
    );
    let tree = seen(app(vec![window])).await;
    let labels: Vec<_> = tree
        .nodes
        .iter()
        .map(|node| (&*node.label, node.parent))
        .collect();
    assert_eq!(
        labels,
        [
            ("", None),
            ("First", Some(0)),
            ("Title", Some(1)),
            ("Cut", Some(0))
        ]
    );
    assert_eq!(tree.nodes[1].id.as_deref(), Some("row.1"));
    assert_eq!(tree.nodes[3].area, Area(0.0, 0.45, 1.0, 0.5));
    assert!(tree.nodes[0].scrollable && !tree.nodes[1].scrollable);
    assert!(tree.nodes[1].clickable && !tree.nodes[2].clickable);
}

#[tokio::test]
async fn the_keyboard_is_one_thing_and_not_forty() {
    let keys = ["q", "w", "e"]
        .map(|key| plain("Key", key, [0.0, 600.0, 40.0, 40.0]))
        .to_vec();
    let keyboard = element("Keyboard", "", [0.0, 500.0, 400.0, 300.0], json!({}), keys);
    let tree = seen(app(vec![keyboard])).await;
    assert_eq!(tree.nodes.len(), 1);
    assert_eq!(tree.nodes[0].role, Role::Keyboard);
}

/// On an iPhone 14 Plus, a scroll began on the keys, because a row seemed to be below them.
#[tokio::test]
async fn nothing_of_the_page_is_below_the_keyboard() {
    let keyboard = |top| element("Keyboard", "", [0.0, top, 400.0, 240.0], json!({}), vec![]);
    let globe = plain("Button", "Next keyboard", [0.0, 740.0, 80.0, 60.0]);
    let tree = seen(app(vec![keyboard(500.0), globe])).await;
    assert_eq!(tree.nodes[0].area, Area(0.0, 0.625, 1.0, 1.0));
    assert_eq!(tree.nodes[1].area, Area(0.0, 0.925, 0.2, 1.0));

    let on_its_way_out = seen(app(vec![keyboard(800.0)])).await;
    assert!(on_its_way_out.nodes.is_empty());
}

/// A button inside so many others.
fn nested(depth: usize) -> Value {
    let at = [0.0, 0.0, 40.0, 40.0];
    let innermost = plain("Button", "innermost", at);
    let inside = |inner, _| element("Other", "", at, json!({}), vec![inner]);
    app(vec![(0..depth).fold(innermost, inside)])
}

#[tokio::test]
async fn the_deepest_screen_of_xctest_can_be_read() {
    // `DEPTH` in ios_control_tree.rs, without the application.
    assert_eq!(seen(nested(60)).await.nodes[0].label, "innermost");
}

#[tokio::test]
async fn an_answer_that_cannot_be_read_is_not_blamed_on_the_start_of_the_runner() {
    let phone = FakeIphone::new();
    shows(&phone, nested(100));
    let read = opened(&phone).await.read().await;
    assert!(matches!(read, Err(EyesError::Failed(_))), "{read:?}");
    let asked = phone.requests();
    assert_eq!(asked.iter().filter(|(method, _)| method == TREE).count(), 1);
    assert_eq!(phone.starts(), 1);
}

#[tokio::test]
async fn an_app_without_a_size_does_not_answer() {
    let phone = FakeIphone::new();
    shows(&phone, plain("Application", "", [0.0; 4]));
    assert_eq!(
        opened(&phone).await.read().await,
        Err(EyesError::NotResponding)
    );
}

#[tokio::test]
async fn an_app_that_hangs_is_given_up_in_time() {
    let phone = FakeIphone::new();
    phone.answer(|method, _| (method == TREE).then_some(Reply::Silence));
    let eyes = opened(&phone).await;
    let begun = Instant::now();
    assert_eq!(eyes.read().await, Err(EyesError::NotResponding));
    assert!(begun.elapsed() < Duration::from_secs(13));
}

/// A very long page of an app that works.
#[tokio::test]
async fn a_screen_that_takes_long_to_read_is_no_app_that_hangs() {
    let phone = FakeIphone::new();
    phone.answer(|method, _| {
        (method == TREE).then(|| Reply::Late(Duration::from_secs(7), clock("9:41", &["Next"])))
    });
    let tree = opened(&phone).await.read().await;
    assert_eq!(labels(&tree.unwrap()), ["9:41", "Next"]);
}

// Starting and ending

#[tokio::test]
async fn the_three_things_that_can_be_wrong_are_told_apart_without_a_start() {
    let expired = || "its signature ended".to_owned();
    for (why, told) in [
        (RunnerError::NotInstalled, EyesError::RunnerRequired),
        (RunnerError::TooOld { found: 1 }, EyesError::RunnerOutdated),
        (
            RunnerError::DoesNotStart(expired()),
            EyesError::RunnerFailed(expired()),
        ),
    ] {
        let phone = FakeIphone::new();
        phone.is_not_ready(why);
        let eyes = eyes(&phone);
        assert_eq!(eyes.check().await, Err(told.clone()));
        assert_eq!(eyes.open().await, Err(told));
        assert_eq!(phone.starts(), 0);
    }
}

#[tokio::test]
async fn asking_whether_it_could_start_starts_nothing() {
    let phone = FakeIphone::new();
    eyes(&phone).check().await.unwrap();
    assert_eq!(phone.starts(), 0);
}

#[tokio::test]
async fn opening_twice_starts_one_runner_and_closing_ends_it() {
    let phone = FakeIphone::new();
    shows(&phone, app(vec![]));
    let eyes = opened(&phone).await;
    eyes.open().await.unwrap();
    assert_eq!((phone.starts(), phone.runners()), (1, 1));

    eyes.rest().await;
    assert_eq!(phone.runners(), 1, "it stays while nobody asks");

    eyes.close().await;
    assert_eq!(phone.runners(), 0);
    assert_eq!(eyes.read().await, Err(EyesError::NotConnected));
    assert_eq!(phone.starts(), 1, "reading does not start it");

    eyes.open().await.unwrap();
    eyes.read().await.unwrap();
}

#[tokio::test]
async fn nothing_can_be_read_before_it_is_opened() {
    let phone = FakeIphone::new();
    assert_eq!(eyes(&phone).read().await, Err(EyesError::NotConnected));
    assert_eq!(phone.starts(), 0);
}

#[tokio::test]
async fn closing_during_the_start_leaves_nothing_on_the_phone() {
    let phone = FakeIphone::new();
    phone.answer(|method, _| (method == "/runner/hello").then_some(Reply::Silence));
    let eyes = eyes(&phone);
    let close = async {
        while phone.runners() == 0 {
            sleep(Duration::from_millis(5)).await;
        }
        eyes.close().await;
    };
    let (opened, ()) = tokio::join!(eyes.open(), close);
    assert_eq!(opened, Err(EyesError::NotConnected));
    assert_eq!(phone.runners(), 0);
}

#[tokio::test]
async fn a_runner_that_goes_away_is_started_again_once() {
    let phone = FakeIphone::new();
    let mut crashes = 1;
    phone.answer(move |method, _| {
        if method != TREE {
            return None;
        }
        if crashes == 0 {
            return Some(Reply::Result(app(vec![plain(
                "Button",
                "OK",
                [0.0, 0.0, 40.0, 40.0],
            )])));
        }
        crashes -= 1;
        Some(Reply::Die)
    });
    let eyes = opened(&phone).await;
    assert_eq!(eyes.read().await.unwrap().nodes[0].label, "OK");
    assert_eq!((phone.starts(), phone.runners()), (2, 1));
}

#[tokio::test]
async fn a_runner_that_goes_away_again_is_an_error() {
    let phone = FakeIphone::new();
    phone.answer(|method, _| (method == TREE).then_some(Reply::Die));
    let eyes = opened(&phone).await;
    assert!(matches!(eyes.read().await, Err(EyesError::RunnerFailed(_))));
    assert_eq!(phone.starts(), 2);
}

#[tokio::test]
async fn a_runner_that_cannot_be_started_again_says_why() {
    let phone = FakeIphone::new();
    let eyes = opened(&phone).await;
    phone.runner_crashes();
    phone.refuses_to_start(Some(RunnerError::DoesNotStart(
        "the iPhone is locked".into(),
    )));
    assert_eq!(
        eyes.read().await,
        Err(EyesError::RunnerFailed("the iPhone is locked".into()))
    );
}

// After an action

fn clock(time: &str, others: &[&str]) -> Value {
    let mut children = vec![plain("StaticText", time, [0.0, 0.0, 100.0, 40.0])];
    children.extend(
        others
            .iter()
            .map(|label| plain("Button", label, [0.0, 100.0, 100.0, 40.0])),
    );
    app(children)
}

fn labels(tree: &Tree) -> Vec<&str> {
    tree.nodes.iter().map(|node| &*node.label).collect()
}

#[tokio::test]
async fn the_screen_is_settled_when_two_readings_are_the_same() {
    let phone = FakeIphone::new();
    let steps = ["Loading", "Almost", "Done"].map(|label| clock("9:41", &[label]));
    shows_in_turn(&phone, steps.to_vec());
    let eyes = opened(&phone).await;
    let tree = eyes.settled(eyes.mark().await.unwrap()).await.unwrap();
    assert_eq!(labels(&tree), ["9:41", "Done"]);
}

/// One reply for each reading. The last screen stays.
fn answers_in_turn(phone: &FakeIphone, replies: Vec<Reply>, last: Value) {
    let mut replies = replies.into_iter();
    phone.answer(move |method, _| {
        let next = || {
            replies
                .next()
                .unwrap_or_else(|| Reply::Result(last.clone()))
        };
        (method == TREE).then(next)
    });
}

#[tokio::test]
async fn an_app_that_comes_or_goes_is_not_settled_and_not_an_error() {
    let done = clock("9:41", &["Done"]);
    let nothing_yet = || Reply::Result(plain("Application", "", [0.0; 4]));
    let not_readable = || Reply::Error("Failed to get matching snapshot");
    let before = || Reply::Result(clock("9:41", &["Before"]));
    for replies in [
        vec![nothing_yet(), nothing_yet()],
        vec![not_readable()],
        vec![before(), nothing_yet(), before(), not_readable()],
    ] {
        let phone = FakeIphone::new();
        answers_in_turn(&phone, replies, done.clone());
        let tree = opened(&phone).await.settled(Mark::default()).await;
        assert_eq!(labels(&tree.unwrap()), ["9:41", "Done"]);
    }
}

/// What is read after an action. The app cannot be read again after that, in one way or the other.
async fn settled_when_it_stops_to_answer(
    screens: &[Value],
    with_mark: bool,
) -> [Result<Tree, EyesError>; 2] {
    let hangs = || Reply::Silence;
    let fails = || Reply::Late(READING, Value::Null);
    let settled = async |last: fn() -> Reply| {
        let phone = FakeIphone::new();
        let screens: Vec<_> = screens.iter().cloned().map(Reply::Result).collect();
        let mut screens = screens.into_iter();
        phone
            .answer(move |method, _| (method == TREE).then(|| screens.next().unwrap_or_else(last)));
        let eyes = opened(&phone).await;
        let mark = match with_mark {
            true => eyes.mark().await.unwrap(),
            false => Mark::default(),
        };
        let begun = Instant::now();
        let settled = eyes.settled(mark).await;
        let took = begun.elapsed();
        // More time only as long as nobody knows what the action did.
        let limit = if settled.is_ok() { 2_500 } else { 5_500 };
        assert!(took < Duration::from_millis(limit), "{took:?}");
        settled
    };
    tokio::join!(settled(hangs), settled(fails)).into()
}

#[tokio::test]
async fn the_last_screen_that_could_be_read_is_better_than_an_error() {
    let screens = [
        clock("9:41", &["Next"]),
        clock("9:41", &["Loading", "Stop"]),
    ];
    for settled in settled_when_it_stops_to_answer(&screens, true).await {
        assert_eq!(labels(&settled.unwrap()), ["9:41", "Loading", "Stop"]);
    }
}

/// The agent would do it again.
#[tokio::test]
async fn a_screen_that_was_read_too_early_never_says_that_nothing_happened() {
    let before = clock("9:41", &["Pay"]);
    let a_minute_later = clock("9:42", &["Pay"]);
    let sending = |dots| clock(dots, &["Pay"]);
    let cases = [
        (vec![before.clone(), before.clone()], true),
        (vec![before.clone(), a_minute_later], true),
        (vec![sending("Sending."), sending("Sending..")], true),
        (vec![before], false),
    ]
    .map(async |(screens, with_mark)| {
        for settled in settled_when_it_stops_to_answer(&screens, with_mark).await {
            assert_eq!(settled, Err(EyesError::NotResponding), "{screens:?}");
        }
    });
    let [a, b, c, d] = cases;
    tokio::join!(a, b, c, d);
}

/// On an iPhone 14 Plus, iOS held up the reading during which the app crashed for 3 s.
#[tokio::test]
async fn an_app_that_crashes_is_seen_to_be_gone() {
    let mut home = app(vec![plain("Icon", "Maps", [0.0, 0.0, 60.0, 60.0])]);
    home["app"] = json!({"id": "com.apple.springboard", "name": ""});
    for before in [1, 2] {
        let (phone, home) = (FakeIphone::new(), home.clone());
        let mut readings = 0;
        phone.answer(move |method, _| {
            (method == TREE).then(|| {
                readings += 1;
                match readings {
                    _ if readings <= before => Reply::Late(READING, clock("9:41", &["Pay"])),
                    _ if readings == before + 1 => Reply::Late(Duration::from_secs(3), Value::Null),
                    _ => Reply::Late(READING, home.clone()),
                }
            })
        });
        let eyes = opened(&phone).await;
        let mark = eyes.mark().await.unwrap();
        let tree = eyes.settled(mark).await.unwrap();
        assert_eq!((tree.app, &*tree.nodes[0].label), (None, "Maps"));
    }
}

#[tokio::test]
async fn a_clock_that_went_on_is_not_the_effect() {
    let phone = FakeIphone::new();
    shows(&phone, clock("9:41", &["Pay"]));
    let eyes = opened(&phone).await;
    eyes.read().await.unwrap();
    let mark = eyes.mark().await.unwrap();
    let act = reacts_late(
        &phone,
        clock("9:42", &["Pay"]),
        clock("9:42", &["Thank you"]),
    );
    act(Duration::from_millis(600));
    let tree = eyes.settled(mark).await.unwrap();
    assert_eq!(labels(&tree), ["9:42", "Thank you"]);
}

/// The agent may know that they come by themselves, and would take the screen for unchanged.
#[tokio::test]
async fn dots_that_come_by_themselves_are_not_the_effect() {
    // The last ones come only once in that time.
    for (each, late) in [(200, 550), (200, 700), (450, 700), (2_000, 700)] {
        let phone = FakeIphone::new();
        let acted = std::sync::Arc::new(Mutex::new(None::<Instant>));
        let acts = acted.clone();
        phone.answer(move |method, _| {
            let acted = *acted.lock().unwrap();
            let time = acted.map_or(0, |acted| 1 + acted.elapsed().as_millis() as usize);
            let button = if time > late { "Thank you" } else { "Pay" };
            let sending = format!("Sending{}", ".".repeat(time.div_ceil(each)));
            (method == TREE).then(|| Reply::Late(READING, clock(&sending, &[button])))
        });
        let eyes = opened(&phone).await;
        eyes.read().await.unwrap();
        let mark = eyes.mark().await.unwrap();
        *acts.lock().unwrap() = Some(Instant::now());
        let tree = eyes.settled(mark).await.unwrap();
        let button = &labels(&tree)[1..];
        assert_eq!(
            button,
            ["Thank you"],
            "after {late} ms, a dot each {each} ms"
        );
    }
}

#[tokio::test]
async fn a_screen_that_can_never_be_read_is_an_error_in_the_end() {
    let phone = FakeIphone::new();
    shows(&phone, plain("Application", "", [0.0; 4]));
    let eyes = opened(&phone).await;
    let begun = Instant::now();
    assert_eq!(
        eyes.settled(Mark::default()).await,
        Err(EyesError::NotResponding)
    );
    let took = begun.elapsed();
    assert!(
        took >= Duration::from_secs(5) && took < Duration::from_millis(5_500),
        "{took:?}"
    );
}

#[tokio::test]
async fn a_runner_that_is_lost_ends_the_waiting_at_once() {
    let phone = FakeIphone::new();
    let eyes = opened(&phone).await;
    phone.runner_crashes();
    phone.refuses_to_start(Some(RunnerError::DoesNotStart("locked".into())));
    let begun = Instant::now();
    assert_eq!(
        eyes.settled(Mark::default()).await,
        Err(EyesError::RunnerFailed("locked".into()))
    );
    assert!(begun.elapsed() < Duration::from_millis(1_500));
}

#[tokio::test]
async fn a_stopwatch_does_not_keep_the_screen_from_settling() {
    let phone = FakeIphone::new();
    let steps = (0..500).map(|time| match time {
        0..=1 => clock(&time.to_string(), &["Start"]),
        _ => clock(&time.to_string(), &["Stop", "Lap"]),
    });
    shows_in_turn(&phone, steps.collect());
    let eyes = opened(&phone).await;
    let begun = Instant::now();
    let tree = eyes.settled(Mark::default()).await.unwrap();
    assert_eq!(
        labels(&tree)[1..],
        ["Stop", "Lap"],
        "it waited for the real change"
    );
    assert!(
        begun.elapsed() < Duration::from_millis(1_500),
        "{:?}",
        begun.elapsed()
    );
}

/// As long as on a real phone.
const READING: Duration = Duration::from_millis(200);

/// The effect comes this long after `acts` was called.
fn reacts_late(phone: &FakeIphone, before: Value, after: Value) -> impl Fn(Duration) + use<> {
    reacts_late_and_is_read_in(READING, phone, before, after)
}

fn reacts_late_and_is_read_in(
    reading: Duration,
    phone: &FakeIphone,
    before: Value,
    after: Value,
) -> impl Fn(Duration) + use<> {
    let due = std::sync::Arc::new(Mutex::new(None::<Instant>));
    let acts = due.clone();
    phone.answer(move |method, _| {
        if method == ENTER || method == SUBMIT {
            return Some(Reply::Result(json!({"password": true})));
        }
        // What the snapshot shows is what is there at its start.
        let is_there = due.lock().unwrap().is_some_and(|due| due <= Instant::now());
        let screen = if is_there { &after } else { &before };
        (method == TREE).then(|| Reply::Late(reading, screen.clone()))
    });
    move |delay| *acts.lock().unwrap() = Some(Instant::now() + delay)
}

#[tokio::test]
async fn an_effect_that_comes_late_is_part_of_the_result() {
    // A snapshot shows how the screen was when it began, and a full page takes longer.
    for (late, reading) in [
        (100, 200),
        (300, 200),
        (600, 200),
        (750, 180),
        (750, 240),
        (750, 400),
        // Not done after two seconds.
        (500, 1_100),
        (100, 2_100),
    ] {
        let phone = FakeIphone::new();
        let act = reacts_late_and_is_read_in(
            Duration::from_millis(reading),
            &phone,
            clock("9:41", &["Next"]),
            clock("9:41", &["Page 2"]),
        );
        let eyes = opened(&phone).await;
        eyes.read().await.unwrap();
        let mark = eyes.mark().await.unwrap();
        act(Duration::from_millis(late));
        let tree = eyes.settled(mark).await.unwrap();
        assert_eq!(
            labels(&tree),
            ["9:41", "Page 2"],
            "after {late} ms, {reading} ms for a reading"
        );
    }
}

#[tokio::test]
async fn an_effect_that_comes_late_next_to_a_stopwatch_is_seen_too() {
    let phone = FakeIphone::new();
    let begun = Instant::now();
    phone.answer(move |method, _| {
        let time = begun.elapsed().as_millis();
        let button = if time < 1_600 { "Start" } else { "Stop" };
        (method == TREE).then(|| Reply::Result(clock(&time.to_string(), &[button])))
    });
    let eyes = opened(&phone).await;
    eyes.read().await.unwrap();
    sleep((begun + Duration::from_millis(1_000)).saturating_duration_since(Instant::now())).await;
    eyes.read().await.unwrap();
    let mark = eyes.mark().await.unwrap();
    let tree = eyes.settled(mark).await.unwrap();
    assert_eq!(labels(&tree)[1..], ["Stop"]);
}

#[tokio::test]
async fn an_action_without_an_effect_does_not_take_the_whole_two_seconds() {
    let phone = FakeIphone::new();
    let page = clock("9:41", &["Next"]);
    let _never = reacts_late(&phone, page.clone(), page);
    let eyes = opened(&phone).await;
    eyes.read().await.unwrap();
    let mark = eyes.mark().await.unwrap();
    let begun = Instant::now();
    eyes.settled(mark).await.unwrap();
    assert!(
        begun.elapsed() < Duration::from_millis(1_650),
        "{:?}",
        begun.elapsed()
    );
}

/// The last reading is from before the text.
#[tokio::test]
async fn what_typing_did_is_not_taken_for_the_effect_of_return() {
    let phone = FakeIphone::new();
    shows(&phone, clock("9:41", &["basil"]));
    let eyes = opened(&phone).await;
    eyes.read().await.unwrap();
    let act = reacts_late(
        &phone,
        clock("9:41", &["basil and thyme"]),
        clock("9:41", &["12 results"]),
    );
    types(&eyes, " and thyme").await.unwrap();
    let mark = eyes.mark().await.unwrap();
    eyes.submit(None).await.unwrap();
    act(Duration::from_millis(600));
    let tree = eyes.settled(mark).await.unwrap();
    assert_eq!(labels(&tree), ["9:41", "12 results"]);
}

#[tokio::test]
async fn a_screen_that_never_stands_still_is_returned_after_two_seconds() {
    let phone = FakeIphone::new();
    let mut top = 0.0;
    phone.answer(move |method, _| {
        top = (top + 7.0) % 500.0;
        (method == TREE).then(|| {
            Reply::Result(app(vec![plain(
                "Button",
                "Catch me",
                [0.0, top, 40.0, 40.0],
            )]))
        })
    });
    let eyes = opened(&phone).await;
    let begun = Instant::now();
    assert_eq!(
        labels(&eyes.settled(Mark::default()).await.unwrap()),
        ["Catch me"]
    );
    let took = begun.elapsed();
    assert!(
        took >= Duration::from_secs(2) && took < Duration::from_millis(2_500),
        "{took:?}"
    );
}

// Typing

/// Two fields. The Runner types into the one that has the keyboard and keeps what `keeps` makes of it.
fn form(
    phone: &FakeIphone,
    focused: Option<usize>,
    before: &'static str,
    keeps: fn(String) -> String,
) {
    let names = ["Name", "City"];
    let mut content = before.to_owned();
    // The real one is in FocusedField.swift, and ios_control_tree.rs tests it.
    let refusal = move |meant: &Value| match meant["label"].as_str() {
        Some(label) if !names.contains(&label) => Some("gone"),
        Some(label) if focused.map(|at| names[at]) != Some(label) => Some("focus"),
        _ if focused.is_none() => Some("focus"),
        _ => None,
    };
    phone.answer(move |method, params| {
        if method == TREE {
            let fields = [0, 1].map(|at| {
                let has_keyboard = focused == Some(at);
                let value = if has_keyboard { &*content } else { "" };
                field(names[at], 100.0 * (at + 1) as f64, has_keyboard, value)
            });
            return Some(Reply::Result(app(fields.to_vec())));
        }
        if method != ENTER && method != SUBMIT {
            return None;
        }
        if let Some(why) = refusal(&params["field"]) {
            return Some(Reply::Result(json!({ "refused": why })));
        }
        if method == SUBMIT {
            return Some(Reply::Result(json!({"ok": true})));
        }
        if params["clear"] == true {
            content.clear();
        }
        let before = content.clone();
        content = keeps(content.clone() + params["content"].as_str().unwrap());
        Some(Reply::Result(
            json!({"password": false, "before": before, "after": content}),
        ))
    });
}

fn field(label: &str, top: f64, focused: bool, value: &str) -> Value {
    element(
        "TextField",
        label,
        [0.0, top, 400.0, 40.0],
        json!({"focused": focused, "value": value}),
        vec![],
    )
}

/// The params of every request of this kind.
fn asked(phone: &FakeIphone, method: &str) -> Vec<Value> {
    let requests = phone.requests().into_iter();
    requests
        .filter(|(asked, _)| asked == method)
        .map(|(_, params)| params)
        .collect()
}

fn key(tree: &Tree, label: &str) -> NodeKey {
    tree.nodes
        .iter()
        .find(|node| node.label == label)
        .unwrap()
        .key
}

#[tokio::test]
async fn text_replaces_what_is_in_the_field_with_the_keyboard() {
    let phone = FakeIphone::new();
    form(&phone, Some(1), "Paris", |text| text);
    let eyes = opened(&phone).await;
    let tree = eyes.read().await.unwrap();
    assert_eq!(
        eyes.set_text(key(&tree, "City"), "东京 🗼").await,
        Ok(Typed::Same)
    );
    let asked = asked(&phone, ENTER).pop().unwrap();
    assert_eq!(
        (&asked["content"], &asked["clear"]),
        (&json!("东京 🗼"), &json!(true))
    );
    assert_eq!(
        eyes.read().await.unwrap().nodes[1].value.as_deref(),
        Some("东京 🗼")
    );
}

#[tokio::test]
async fn nothing_is_typed_when_another_field_or_none_has_the_keyboard() {
    for focused in [Some(1), None] {
        let phone = FakeIphone::new();
        form(&phone, focused, "", |text| text);
        let eyes = opened(&phone).await;
        let tree = eyes.read().await.unwrap();
        let name = key(&tree, "Name");
        let typed = eyes.set_text(name, "Ada").await;
        assert!(matches!(typed, Err(EyesError::FieldRefused(_))));
        let submitted = eyes.submit(Some(name)).await;
        assert!(matches!(submitted, Err(EyesError::FieldRefused(_))));
    }
}

#[tokio::test]
async fn the_runner_is_told_which_field_is_meant_and_checks_it_itself() {
    let phone = FakeIphone::new();
    let password = json!({"focused": true, "identifier": "pass", "placeholder": "Password"});
    let off_screen = field("", -500.0, false, "");
    shows(
        &phone,
        app(vec![
            off_screen,
            field("", 100.0, false, "one"),
            field("", 200.0, false, "two"),
            element(
                "SecureTextField",
                "Secret",
                [0.0, 300.0, 400.0, 40.0],
                password,
                vec![],
            ),
        ]),
    );
    let eyes = opened(&phone).await;
    let tree = eyes.read().await.unwrap();
    let readings = asked(&phone, TREE).len();
    // This Runner knows neither route.
    for node in &tree.nodes {
        eyes.set_text(node.key, "x").await.unwrap_err();
        eyes.submit(Some(node.key)).await.unwrap_err();
    }
    let unnamed = |place| {
        json!({
            "identifier": "", "label": "", "placeholder": "", "password": false,
            "place": place, "index": place
        })
    };
    let secret = json!({
        "identifier": "pass", "label": "Secret", "placeholder": "Password", "password": true,
        "place": 0, "index": 3
    });
    let meant = [unnamed(1), unnamed(2), secret];
    for method in [ENTER, SUBMIT] {
        let fields = asked(&phone, method)
            .into_iter()
            .map(|mut asked| asked["field"].take());
        assert_eq!(fields.collect::<Vec<_>>(), meant, "{method}");
    }
    assert_eq!(
        asked(&phone, TREE).len(),
        readings,
        "one request looks and types"
    );
}

#[tokio::test]
async fn a_field_that_is_gone_or_was_never_read_is_not_typed_into() {
    let phone = FakeIphone::new();
    let button = plain("Button", "Send", [0.0, 0.0, 40.0, 40.0]);
    shows(&phone, app(vec![field("Old", 100.0, true, ""), button]));
    let eyes = opened(&phone).await;
    let tree = eyes.read().await.unwrap();
    form(&phone, Some(0), "", |text| text);
    let [old, no_field] = ["Old", "Send"].map(|label| key(&tree, label));
    let never_read = NodeKey {
        reading: 9_999,
        index: 0,
    };
    for field in [old, no_field, never_read] {
        assert_eq!(eyes.set_text(field, "Ada").await, Err(EyesError::Gone));
        assert_eq!(eyes.submit(Some(field)).await, Err(EyesError::Gone));
    }
    assert_eq!(
        done(&phone).len(),
        2,
        "only the old one is worth a question"
    );
}

#[tokio::test]
async fn what_the_app_made_of_the_text_is_told() {
    let phone = FakeIphone::new();
    form(&phone, Some(0), "", |text| text.chars().take(4).collect());
    let eyes = opened(&phone).await;
    let tree = eyes.read().await.unwrap();
    assert_eq!(
        eyes.set_text(key(&tree, "Name"), "123456").await,
        Ok(Typed::Differs("1234".into()))
    );
    assert_eq!(types(&eyes, "9").await, Ok(Typed::Differs("1234".into())));
}

#[tokio::test]
async fn text_at_the_cursor_is_the_same_wherever_the_cursor_was() {
    for (before, after, typed) in [
        ("", "ab", Typed::Same),
        ("xy", "xyab", Typed::Same),
        ("xy", "xaby", Typed::Same),
        ("日本", "日ab本", Typed::Same),
        ("xy", "xyAB", Typed::Differs("xyAB".into())),
        ("xy", "ab", Typed::Differs("ab".into())),
    ] {
        let phone = FakeIphone::new();
        let answer = json!({"password": false, "before": before, "after": after});
        phone.answer(move |method, _| (method == ENTER).then(|| Reply::Result(answer.clone())));
        assert_eq!(
            types(&opened(&phone).await, "ab").await,
            Ok(typed),
            "{before} to {after}"
        );
        let (_, asked) = phone.requests().pop().unwrap();
        assert_eq!(
            asked,
            json!({"content": "ab", "clear": false, "field": {
                "identifier": "", "label": "Name", "placeholder": "", "password": false,
                "place": 0, "index": 0
            }})
        );
    }
}

#[tokio::test]
async fn a_code_in_boxes_is_told_apart_from_a_text_in_one_field() {
    for (after, typed) in [
        ("2468", Typed::InBoxes),
        ("246", Typed::Differs("246".into())),
    ] {
        let phone = FakeIphone::new();
        let answer = json!({"password": false, "boxes": true, "before": "", "after": after});
        phone.answer(move |method, _| (method == ENTER).then(|| Reply::Result(answer.clone())));
        let eyes = opened(&phone).await;
        assert_eq!(types(&eyes, "2468").await, Ok(typed));
    }
    let phone = FakeIphone::new();
    form(&phone, Some(0), "", |text| text);
    let eyes = opened(&phone).await;
    let tree = eyes.read().await.unwrap();
    phone.answer(|method, _| {
        let answer = json!({"password": false, "boxes": true, "before": "", "after": "2468"});
        (method == ENTER).then_some(Reply::Result(answer))
    });
    let set = eyes.set_text(key(&tree, "Name"), "2468").await;
    assert_eq!(set, Ok(Typed::InBoxes));
}

#[tokio::test]
async fn what_became_of_a_password_is_unknown() {
    let phone = FakeIphone::new();
    phone.answer(|method, _| (method == ENTER).then(|| Reply::Result(json!({"password": true}))));
    assert_eq!(
        types(&opened(&phone).await, "hunter2").await,
        Ok(Typed::Unknown)
    );
}

#[tokio::test]
async fn a_field_that_cannot_be_emptied_is_not_called_untouched() {
    let phone = FakeIphone::new();
    phone.answer(|method, _| (method == ENTER).then(|| Reply::Result(json!({"refused": "full"}))));
    let typed = types(&opened(&phone).await, "a").await;
    assert_eq!(typed, Err(EyesError::NotEmptied));
}

#[tokio::test]
async fn every_refusal_of_the_runner_has_words_and_types_nothing() {
    for why in ["focus", "disabled", "line", "unreadable"] {
        let phone = FakeIphone::new();
        phone.answer(move |method, _| {
            (method == ENTER).then(|| Reply::Result(json!({"refused": why})))
        });
        let refused = types(&opened(&phone).await, "a\nb").await;
        assert!(matches!(refused, Err(EyesError::FieldRefused(_))), "{why}");
    }
}

#[tokio::test]
async fn text_is_not_typed_again_when_the_runner_went_away_with_it() {
    let phone = FakeIphone::new();
    phone.answer(|method, _| (method == ENTER).then_some(Reply::Die));
    let eyes = opened(&phone).await;
    assert_eq!(types(&eyes, "secret words").await, Err(EyesError::Unknown));
    assert_eq!(done(&phone), [ENTER]);
    assert_eq!(phone.starts(), 1);
}

#[tokio::test]
async fn nobody_calls_it_undone_when_the_answer_does_not_come() {
    let phones = [FakeIphone::new(), FakeIphone::new(), FakeIphone::new()];
    for (phone, reply) in phones.iter().zip([
        || Reply::Silence,
        || Reply::Silence,
        || Reply::Result(Value::Null),
    ]) {
        phone.answer(move |method, _| (method == ENTER || method == SUBMIT).then(reply));
    }
    let [one, two, three] = [
        opened(&phones[0]).await,
        opened(&phones[1]).await,
        opened(&phones[2]).await,
    ];
    let (typed, submitted, garbled) =
        tokio::join!(types(&one, "abc"), two.submit(None), types(&three, "abc"));
    assert_eq!(typed, Err(EyesError::Unknown));
    assert_eq!(submitted, Err(EyesError::Unknown));
    assert_eq!(garbled, Err(EyesError::Unknown));
    for phone in &phones {
        assert_eq!((done(phone).len(), phone.starts()), (1, 1));
    }
}

/// The future is dropped before it is done.
async fn give_up<T>(asked: impl Future<Output = T>) {
    let done = timeout(Duration::from_millis(50), asked).await;
    assert!(done.is_err(), "it was too fast for this test");
}

const LONG_ENOUGH: Duration = Duration::from_millis(1_500);

#[tokio::test]
async fn nothing_is_typed_for_somebody_who_left_while_the_runner_was_busy() {
    let phone = FakeIphone::new();
    let slow = Duration::from_millis(300);
    phone.answer(move |method, _| (method == TREE).then(|| Reply::Late(slow, app(vec![]))));
    let eyes = std::sync::Arc::new(opened(&phone).await);
    let reading = tokio::spawn({
        let eyes = eyes.clone();
        async move { eyes.read().await }
    });
    while phone.requests().iter().all(|(method, _)| method != TREE) {
        sleep(Duration::from_millis(5)).await;
    }
    give_up(types(&eyes, "my secret")).await;
    give_up(eyes.submit(None)).await;
    give_up(eyes.turn(true)).await;
    reading.await.unwrap().unwrap();
    sleep(LONG_ENOUGH).await;
    assert_eq!(done(&phone), [] as [&str; 0]);
}

#[tokio::test]
async fn nothing_is_typed_for_somebody_who_left_while_the_runner_was_started_again() {
    let phone = FakeIphone::new();
    let eyes = opened(&phone).await;
    phone.runner_crashes();
    phone.starts_slowly(Duration::from_millis(300));
    give_up(types(&eyes, "my secret")).await;
    sleep(LONG_ENOUGH).await;
    assert_eq!(done(&phone), [] as [&str; 0]);
}

#[tokio::test]
async fn when_the_time_is_over_it_is_either_sent_and_unknown_or_never_sent() {
    let phone = FakeIphone::new();
    phone.answer(|method, _| (method == ENTER).then_some(Reply::Silence));
    let eyes = opened(&phone).await;
    let short = Duration::from_millis(100);
    let enter =
        |runner: &RunnerClient, caller: &RunnerCaller| runner.enter(caller, "a", false, None);
    let sent = eyes.ask(short, enter).await;
    assert_eq!(sent.map(drop), Err(EyesError::Unknown));

    phone.runner_crashes();
    phone.starts_slowly(Duration::from_millis(300));
    let never_sent = eyes.ask(short, enter).await;
    assert_eq!(never_sent.map(drop), Err(EyesError::NotResponding));
    sleep(LONG_ENOUGH).await;
    assert_eq!(done(&phone), [ENTER], "only the first one");
}

#[tokio::test]
async fn a_runner_that_went_away_is_not_started_for_somebody_who_left() {
    let phone = FakeIphone::new();
    phone.answer(|method, _| (method == TREE).then_some(Reply::Silence));
    let eyes = opened(&phone).await;
    give_up(eyes.read()).await;
    phone.runner_crashes();
    sleep(LONG_ENOUGH).await;
    assert_eq!(phone.starts(), 1);
}

#[tokio::test]
async fn a_question_nobody_waits_for_does_not_hold_up_the_next_one() {
    let phone = FakeIphone::new();
    let mut hangs = 1;
    phone.answer(move |method, _| {
        if method != TREE {
            return None;
        }
        hangs -= 1;
        Some(match hangs {
            0 => Reply::Silence,
            _ => Reply::Result(app(vec![])),
        })
    });
    let eyes = opened(&phone).await;
    give_up(eyes.read()).await;
    let begun = Instant::now();
    eyes.read().await.unwrap();
    assert!(
        begun.elapsed() < Duration::from_secs(1),
        "{:?}",
        begun.elapsed()
    );
}

#[tokio::test]
async fn text_is_typed_after_a_restart_when_the_runner_never_got_it() {
    let phone = FakeIphone::new();
    form(&phone, Some(0), "", |text| text);
    let eyes = opened(&phone).await;
    phone.runner_crashes();
    assert_eq!(types(&eyes, "Ada").await, Ok(Typed::Same));
    assert_eq!((done(&phone), phone.starts()), (vec![ENTER.to_owned()], 2));
}

#[tokio::test]
async fn return_goes_to_the_field_that_was_meant() {
    let phone = FakeIphone::new();
    form(&phone, Some(0), "", |text| text);
    let eyes = opened(&phone).await;
    let tree = eyes.read().await.unwrap();
    eyes.submit(None).await.unwrap();
    eyes.submit(Some(key(&tree, "Name"))).await.unwrap();
    assert!(matches!(
        eyes.submit(Some(key(&tree, "City"))).await,
        Err(EyesError::FieldRefused(_))
    ));
}

// Turning

#[tokio::test]
async fn turning_gives_the_direction_the_app_really_has() {
    let phone = FakeIphone::new();
    phone.answer(|method, _| {
        (method == "/runner/setOrientation").then(|| Reply::Result(json!({"landscape": false})))
    });
    let eyes = opened(&phone).await;
    assert_eq!(eyes.turn(true).await, Ok(false));
    let (_, asked) = phone.requests().pop().unwrap();
    assert_eq!(asked, json!({"landscape": true}));
}

#[test]
fn no_error_tells_which_phone_it_is() {
    let udid = "00000000-0123456789abcdef";
    let error = RunnerError::from(agent_mobile_core::DeviceError::NotFound(udid.into()));
    assert!(!EyesError::from(error).to_string().contains(udid));
}
