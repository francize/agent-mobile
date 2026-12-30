//! Fields that no simulated phone has, and phones that stop answering in the middle.
//! tests/typing.rs has the rest.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mirror_input::{Eyes, Node, Role, Seen, Unsupported};
use tokio::sync::mpsc::unbounded_channel;
use tokio::sync::watch;
use tokio::time::{Instant, sleep};

use super::super::hands::{Hands, View};
use super::super::observe::Observations;
use super::super::rig::Heard::{Down, Key, Paste, Up};
use super::super::rig::{FRAME, Rig};
use super::super::sample::{Page, app, button, field as text_field, node, part, row};
use super::super::{PATIENCE, tools};
use super::secret::{Discreet, Secrets};
use super::*;
use crate::protocol::Level;
use mirror_input::{Area, EyesError, Field, LONGEST_PASTE, NodeKey};

type Answer<T> = Result<T, EyesError>;

/// Shows one screen after the other, and then goes on with the last. Every other answer is
/// given again and again.
struct Script {
    screens: Mutex<VecDeque<Answer<Tree>>>,
    /// Fine once these are used up.
    marks: Mutex<VecDeque<Answer<()>>>,
    asked: Mutex<Vec<String>>,
    /// The number of the last screen. An Android phone knows the controls of no other one.
    last: AtomicU64,
    typed: Answer<Typed>,
    selected: Answer<bool>,
    submitted: Answer<()>,
    turned: Answer<bool>,
}

impl Script {
    fn new(screens: impl IntoIterator<Item = Tree>) -> Self {
        let screens = screens.into_iter().enumerate();
        let screens = screens.map(|(reading, mut tree)| {
            for (index, node) in tree.nodes.iter_mut().enumerate() {
                node.key = NodeKey {
                    reading: reading as u64,
                    index: index as u32,
                };
            }
            Ok(tree)
        });
        Self {
            screens: Mutex::new(screens.collect()),
            marks: Mutex::default(),
            asked: Mutex::default(),
            last: AtomicU64::new(0),
            typed: Ok(Typed::Same),
            selected: Ok(true),
            submitted: Ok(()),
            turned: Ok(true),
        }
    }

    fn then(self, screen: Answer<Tree>) -> Self {
        self.screens.lock().unwrap().push_back(screen);
        self
    }

    fn next(&self) -> Answer<Tree> {
        let mut screens = self.screens.lock().unwrap();
        let next = match screens.len() {
            1 => screens[0].clone(),
            _ => screens.pop_front().unwrap(),
        };
        if let Some(first) = next.iter().flat_map(|tree| &tree.nodes).next() {
            self.last.store(first.key.reading, Ordering::Relaxed);
        }
        next
    }

    fn done<T: Clone + Send + 'static>(&self, what: String, answer: &Answer<T>) -> Seen<'_, T> {
        self.asked.lock().unwrap().push(what);
        Box::pin(std::future::ready(answer.clone()))
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

impl Eyes for Script {
    fn open(&self) -> Seen<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn read(&self) -> Seen<'_, Tree> {
        Box::pin(async { self.next() })
    }
    fn mark(&self) -> Seen<'_, Mark> {
        let mark = self.marks.lock().unwrap().pop_front().unwrap_or(Ok(()));
        Box::pin(async { mark.map(|()| Mark(0)) })
    }
    fn settled(&self, _: Mark) -> Seen<'_, Tree> {
        self.read()
    }
    fn set_text<'a>(&'a self, field: NodeKey, text: &'a str) -> Seen<'a, Typed> {
        self.done(format!("set {} {text}", field.index), &self.typed)
    }
    fn type_text<'a>(&'a self, field: NodeKey, text: &'a str) -> Seen<'a, Typed> {
        self.done(format!("type {} {text}", field.index), &self.typed)
    }
    fn select(&self, field: NodeKey, all: bool) -> Seen<'_, bool> {
        let what = if all { "all of" } else { "the end of" };
        self.done(format!("select {what} {}", field.index), &self.selected)
    }
    fn submit(&self, field: Option<NodeKey>) -> Seen<'_, ()> {
        let NodeKey { reading, index } = field.unwrap();
        let old = match reading == self.last.load(Ordering::Relaxed) {
            true => "",
            false => " of an old reading",
        };
        self.done(format!("submit {index}{old}"), &self.submitted)
    }
    fn turn(&self, landscape: bool) -> Seen<'_, bool> {
        self.done(format!("turn {landscape}"), &self.turned)
    }
    fn rest(&self) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async {})
    }
    fn close(&self) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async {})
    }
}

struct Stage {
    rig: Rig,
    script: Arc<Script>,
    view: watch::Sender<View>,
    kit: Kit,
}

impl Stage {
    async fn new(android: bool, script: Script) -> Self {
        let rig = Rig::new().await;
        rig.session.input().grant_agent();
        let script = Arc::new(script);
        let secrets = Arc::<Secrets>::default();
        let mut phone = rig.phone();
        phone.android = android;
        let view = phone.view.clone();
        let kit = Kit {
            panel: None,
            hands: Hands::new(phone, unbounded_channel().0),
            eyes: Arc::new(Discreet {
                eyes: script.clone(),
                secrets: secrets.clone(),
            }),
            bare: script.clone(),
            secrets,
            apps: Arc::new(Unsupported),
            seen: Arc::new(Mutex::new(Observations::after(0))),
            still: Arc::default(),
            earlier: Arc::default(),
            progress: Arc::default(),
            level: Level::Act,
            until: Instant::now() + PATIENCE,
        };
        Self {
            rig,
            script,
            view,
            kit,
        }
    }

    async fn call(&mut self, tool: &str, args: Value) -> Outcome {
        let outcome = tools::run(tool, args, &mut self.kit).await;
        // The phone hears it a little later than we write it.
        sleep(Duration::from_millis(1)).await;
        outcome
    }

    async fn types(&mut self, args: Value) -> Outcome {
        self.call("type_text", args).await
    }

    fn pasted(&self) -> usize {
        let heard = self.rig.droid.heard();
        heard.iter().filter(|one| matches!(one, Paste(_))).count()
    }
}

/// A field for `kind`, with what it says and whether it has the focus.
fn of(kind: Field, hint: &str, value: &str, focused: bool, top: f64) -> Node {
    Node {
        field: Some(kind),
        focused,
        ..text_field(hint, value, row(top))
    }
}

fn page(nodes: impl IntoIterator<Item = Node>) -> Tree {
    let mut page = Page::new();
    page.text("Title", 0.0);
    for node in nodes {
        page.top(node);
    }
    page.0
}

/// The page of a browser, which has the focus as well as the field in it.
fn web_page(inside: impl IntoIterator<Item = Node>) -> Tree {
    let mut page = Page::new();
    let whole = page.top(Node {
        focused: true,
        id: Some("page".into()),
        ..node(Role::WebView, "", Area(0.0, 0.0, 1.0, 1.0))
    });
    for node in inside {
        page.add(Some(whole), node);
    }
    page.0
}

/// What an app draws itself, with nothing that says that it takes text.
fn own(focused: bool) -> Node {
    Node {
        focused,
        clickable: true,
        id: Some("editor".into()),
        ..node(Role::Other, "Page 1", row(0.3))
    }
}

fn keyboard() -> Node {
    node(Role::Keyboard, "", row(0.8))
}

#[track_caller]
fn done(outcome: Outcome) -> Done {
    outcome.unwrap()
}

#[track_caller]
fn refused(outcome: Outcome, code: &str) -> String {
    let error = outcome.unwrap_err();
    assert_eq!(error.code, code, "{}", error.message);
    error.message
}

// Finding

#[tokio::test(start_paused = true)]
async fn a_page_that_just_opened_gets_a_moment_to_show_its_fields() {
    let name = |value: &str| page([of(Field::Set, "Name", value, false, 0.2)]);
    let screens = [page([]), page([]), page([]), name(""), name("Ada")];
    let mut stage = Stage::new(true, Script::new(screens)).await;
    let typed = stage.types(json!({"text": "Ada", "into": "Name"})).await;
    assert_eq!(done(typed).ok["verified"], true);
    assert_eq!(stage.script.asked(), ["set 1 Ada"]);

    // Also the one that a page gives the focus to.
    let screens = [page([]), page([of(Field::Set, "Name", "", true, 0.2)])];
    let mut stage = Stage::new(true, Script::new(screens)).await;
    done(stage.types(json!({"text": "Ada"})).await);
    assert_eq!(stage.script.asked(), ["set 1 Ada"]);

    let mut stage = Stage::new(true, Script::new([page([])])).await;
    let begun = Instant::now();
    let typed = stage.types(json!({"text": "Ada", "into": "Name"})).await;
    refused(typed, "NOT_FOUND");
    let waited = begun.elapsed().as_millis();
    assert!((1000..1300).contains(&waited), "{waited}");
}

#[tokio::test(start_paused = true)]
async fn a_caption_means_the_field_next_to_it() {
    let screen = |value: &str| {
        let mut screen = page([
            node(Role::Text, "E-mail", row(0.2)),
            of(Field::Set, "", value, false, 0.26),
            node(Role::Text, "City", row(0.4)),
            of(Field::Set, "", "", false, 0.46),
        ]);
        for node in &mut screen.nodes {
            node.hint = None;
        }
        screen
    };
    let screens = [screen(""), screen("a@example.com")];
    let mut stage = Stage::new(true, Script::new(screens)).await;
    done(
        stage
            .types(json!({"text": "a@example.com", "into": "E-mail"}))
            .await,
    );
    assert_eq!(stage.script.asked(), ["set 2 a@example.com"]);
}

/// A search field with something small in it that reacts, and that the agent named.
fn with_an_icon(icon: Node) -> Tree {
    let area = part(0.2, 0.85, 0.95);
    let icon = Node {
        area,
        clickable: true,
        id: Some("clear".into()),
        ..icon
    };
    page([of(Field::Set, "Search", "old", true, 0.2), icon])
}

#[tokio::test(start_paused = true)]
async fn a_button_in_a_field_is_not_the_field() {
    let icon = |role: Role| node(role, "Clear text", row(0.2));
    for role in [Role::Button, Role::Image, Role::Other] {
        for into in [
            json!({"id": "clear"}),
            json!({"observation_id": "o1", "x": 0.9, "y": 0.23}),
        ] {
            for android in [true, false] {
                let script = Script::new([with_an_icon(icon(role))]);
                let mut stage = Stage::new(android, script).await;
                let typed = stage.types(json!({"text": "new", "into": into})).await;
                let why = refused(typed, "FIELD_REFUSED");
                assert!(why.contains("“Clear text”"), "{why}");
                assert!(why.contains("is not a text field"), "{why}");
                assert_eq!(stage.rig.droid.heard(), [], "nothing pressed it");
                assert_eq!(stage.script.asked(), [""; 0]);
            }
        }
    }
}

/// It does nothing by itself, so whoever touches it touches the field.
#[tokio::test(start_paused = true)]
async fn a_caption_in_a_field_is_the_field() {
    let caption = Node {
        id: Some("caption".into()),
        ..node(Role::Text, "Your name", part(0.2, 0.05, 0.4))
    };
    for into in [
        json!({"id": "caption"}),
        json!({"observation_id": "o1", "x": 0.1, "y": 0.23}),
    ] {
        let screen = page([of(Field::Set, "", "", true, 0.2), caption.clone()]);
        let mut stage = Stage::new(true, Script::new([screen])).await;
        done(stage.types(json!({"text": "Ada", "into": into})).await);
        assert_eq!(stage.script.asked(), ["set 1 Ada"]);
    }
}

#[tokio::test(start_paused = true)]
async fn an_editor_on_top_of_a_field_gets_the_text() {
    let screen = |focused: bool| {
        let covered = of(Field::Set, "Search", "", false, 0.3);
        let editor = Node {
            area: Area(0.0, 0.1, 1.0, 0.7),
            ..own(focused)
        };
        page([covered, editor, keyboard()])
    };
    let into = json!({"observation_id": "o1", "x": 0.5, "y": 0.33});
    let mut stage = Stage::new(true, Script::new([screen(false), screen(true)])).await;
    done(stage.types(json!({"text": "hello", "into": into})).await);
    assert_eq!(stage.script.asked(), ["select the end of 2"]);
    assert_eq!(stage.pasted(), 1);
}

/// The page itself reacts and has a name, as in a browser.
#[tokio::test(start_paused = true)]
async fn a_place_on_a_page_is_not_the_only_field_of_the_page() {
    let mut screen = web_page([of(Field::Set, "Search", "", false, 0.1)]);
    screen.nodes[0].label = "My document".into();
    screen.nodes[0].clickable = true;
    let canvas = json!({"observation_id": "o1", "x": 0.5, "y": 0.7});
    let mut stage = Stage::new(true, Script::new([screen.clone()])).await;
    let typed = stage.types(json!({"text": "hello", "into": canvas})).await;
    refused(typed, "FIELD_REFUSED");
    assert_eq!(stage.script.asked(), [""; 0]);
    // Whoever names the page can only mean its field.
    let mut stage = Stage::new(true, Script::new([screen])).await;
    let args = json!({"text": "hello", "into": {"id": "page"}});
    done(stage.types(args).await);
    assert_eq!(stage.script.asked(), ["set 1 hello"]);
}

// Focus

#[tokio::test(start_paused = true)]
async fn an_editor_without_a_name_is_tapped_and_gets_the_paste_once_it_has_the_focus() {
    let screens = [page([own(false)]), page([own(true), keyboard()])];
    for into in [
        json!({"id": "editor"}),
        json!({"observation_id": "o1", "x": 0.5, "y": 0.33}),
    ] {
        let mut stage = Stage::new(true, Script::new(screens.clone())).await;
        let typed = stage.types(json!({"text": "你好", "into": into})).await;
        let Done { ok, text } = done(typed);
        assert_eq!(ok["verified"], "unknown");
        assert!(text.contains("could not be read back"), "{text}");
        assert!(
            text.contains("The clipboard of the phone was changed"),
            "{text}"
        );
        assert_eq!(stage.script.asked(), ["select the end of 1"]);
        let heard = stage.rig.droid.heard();
        assert!(
            matches!(heard[..], [Down(..), Up(_), Paste(6)]),
            "{heard:?}"
        );
    }
    // It has the focus already, and only the keyboard gives it away.
    let mut stage = Stage::new(true, Script::new([page([own(true), keyboard()])])).await;
    done(stage.types(json!({"text": "a"})).await);
    assert_eq!(stage.rig.droid.heard(), [Paste(1)]);
    for (android, nodes) in [
        (true, vec![own(true)]),
        (false, vec![own(true), keyboard()]),
    ] {
        let mut stage = Stage::new(android, Script::new([page(nodes)])).await;
        refused(stage.types(json!({"text": "a"})).await, "FIELD_REFUSED");
        assert_eq!(stage.rig.droid.heard(), []);
    }
}

#[tokio::test(start_paused = true)]
async fn not_one_letter_goes_out_before_the_right_field_has_the_focus() {
    let fields = |first: bool, second: bool| {
        page([
            of(Field::Paste, "Subject", "", first, 0.2),
            of(Field::Paste, "Message", "", second, 0.4),
        ])
    };
    let one_name = |first: bool, second: bool| {
        let mut page = fields(first, second);
        page.nodes[1].hint = Some("Message".into());
        page
    };
    let second = json!({"observation_id": "o1", "x": 0.5, "y": 0.43});
    let cases = [
        // The tap did nothing.
        (fields(false, false), fields(false, false), json!("Message")),
        // The page keeps the focus where it wants it.
        (fields(true, false), fields(true, false), json!("Message")),
        (
            one_name(false, false),
            one_name(true, false),
            second.clone(),
        ),
        // Another page.
        (fields(false, false), page([]), json!("Message")),
        (
            page([own(false)]),
            page([own(false), keyboard()]),
            json!({"id": "editor"}),
        ),
    ];
    for (before, after, into) in cases {
        for android in [true, false] {
            let script = Script::new([before.clone(), after.clone()]);
            let mut stage = Stage::new(android, script).await;
            let typed = stage.types(json!({"text": "a", "into": into})).await;
            refused(typed, "FIELD_REFUSED");
            assert_eq!(stage.pasted(), 0);
            assert_eq!(stage.script.asked(), [""; 0]);
        }
    }
    let screens = [one_name(false, false), one_name(false, true)];
    let mut stage = Stage::new(true, Script::new(screens)).await;
    done(stage.types(json!({"text": "a", "into": second})).await);
    assert_eq!(stage.script.asked(), ["select the end of 2"]);
}

#[tokio::test(start_paused = true)]
async fn a_page_with_the_focus_does_not_stand_for_another_field_on_it() {
    let search = || of(Field::Paste, "Search", "", true, 0.1);
    let message = |focused: bool| of(Field::Paste, "Message", "", focused, 0.4);
    let canvas = json!({"observation_id": "o1", "x": 0.5, "y": 0.7});
    let not_typed = [
        (web_page([search()]), web_page([search()]), canvas.clone()),
        // The agent named the page, and the shortcut must not take that for the field.
        (
            web_page([search(), message(false)]),
            web_page([search(), message(false)]),
            json!({"id": "page"}),
        ),
        // The tap opened another page.
        (
            page([message(false)]),
            web_page([search()]),
            json!("Message"),
        ),
        // And there the other field is where the finger was.
        (
            page([message(false)]),
            web_page([of(Field::Paste, "Search", "", true, 0.38)]),
            json!("Message"),
        ),
        // Nothing takes text there: the page has the focus after every tap.
        (web_page([]), web_page([]), canvas.clone()),
    ];
    for (before, after, into) in not_typed {
        let mut stage = Stage::new(true, Script::new([before, after])).await;
        let typed = stage.types(json!({"text": "hello", "into": into})).await;
        let why = refused(typed, "FIELD_REFUSED");
        assert!(why.contains("did not get the focus"), "{why}");
        assert_eq!(stage.pasted(), 0);
        assert_eq!(stage.script.asked(), [""; 0]);
    }
    let typed = [
        // The field that was meant.
        (
            web_page([search(), message(false)]),
            web_page([of(Field::Paste, "Search", "", false, 0.1), message(true)]),
            json!("Message"),
            "select the end of 2",
        ),
        // It opens as a page of its own.
        (
            page([message(false)]),
            page([Node {
                area: Area(0.0, 0.1, 1.0, 0.7),
                id: Some("large".into()),
                ..message(true)
            }]),
            json!("Message"),
            "select the end of 1",
        ),
        // An editor on the page that only brings up the keyboard.
        (
            web_page([node(Role::Text, "Page 1", row(0.2))]),
            web_page([node(Role::Text, "Page 1", row(0.2)), keyboard()]),
            canvas,
            "select the end of 0",
        ),
    ];
    for (before, after, into, asked) in typed {
        let mut stage = Stage::new(true, Script::new([before, after])).await;
        done(stage.types(json!({"text": "hello", "into": into})).await);
        assert_eq!(stage.script.asked(), [asked]);
        assert_eq!(stage.pasted(), 1);
    }
}

/// The address bar of a browser and many a search field do that.
#[tokio::test(start_paused = true)]
async fn a_field_that_the_tap_opened_is_named_and_can_be_typed_into_next() {
    let address = page([of(Field::Paste, "Address", "", false, 0.9)]);
    let editor = page([
        of(Field::Paste, "Search or enter a website", "", true, 0.5),
        keyboard(),
    ]);
    for android in [true, false] {
        let screens = [address.clone(), editor.clone()];
        let mut stage = Stage::new(android, Script::new(screens)).await;
        let typed = stage.types(json!({"text": "a", "into": "Address"})).await;
        let why = refused(typed, "FIELD_REFUSED");
        for said in [
            "“Address” (text_field) was tapped, but it did not get the focus",
            "Now “Search or enter a website” (text_field) has it",
            "call type_text again without into",
        ] {
            assert!(why.contains(said), "{why}");
        }
        assert_eq!(stage.script.asked(), [""; 0]);
        done(stage.types(json!({"text": "a"})).await);
    }
}

#[tokio::test(start_paused = true)]
async fn the_focus_may_come_a_moment_after_the_tap() {
    let bio = |focused: bool| page([of(Field::Paste, "Bio", "", focused, 0.2)]);
    for (android, asked) in [(true, "select the end of 1"), (false, "type 1 Hi")] {
        let screens = [bio(false), bio(false), bio(false), bio(true)];
        let mut stage = Stage::new(android, Script::new(screens)).await;
        done(stage.types(json!({"text": "Hi", "into": "Bio"})).await);
        assert_eq!(stage.script.asked(), [asked]);
        let heard = stage.rig.droid.heard();
        assert!(matches!(heard[..2], [Down(..), Up(_)]), "{heard:?}");
        let taps = heard.iter().filter(|one| matches!(one, Down(..)));
        assert_eq!(taps.count(), 1, "one tap");

        let mut stage = Stage::new(android, Script::new([bio(false)])).await;
        let begun = Instant::now();
        let typed = stage.types(json!({"text": "Hi", "into": "Bio"})).await;
        refused(typed, "FIELD_REFUSED");
        let waited = begun.elapsed().as_millis();
        assert!((1000..1300).contains(&waited), "{waited}");
    }
}

/// The codes that these errors have before that say that nothing was done.
#[tokio::test(start_paused = true)]
async fn what_fails_after_the_tap_says_that_there_was_one() {
    use EyesError::*;
    let bio = |focused: bool| page([of(Field::Paste, "Bio", "", focused, 0.2)]);
    let type_it = json!({"text": "Hi", "into": "Bio"});
    let press_it = json!({"text": "", "into": "Bio", "submit": true});
    for (why, code, says) in [
        (
            NotConnected,
            "UNKNOWN_OUTCOME",
            "Nothing was typed. Tapped “Bio”",
        ),
        (
            NotResponding,
            "UNKNOWN_OUTCOME",
            "Nothing was typed. Tapped “Bio”",
        ),
        (
            Failed("it broke".into()),
            "UNKNOWN_OUTCOME",
            "Nothing was typed. Tapped “Bio”",
        ),
        (Busy, "TREE_BUSY", "“Bio” (text_field) was tapped"),
    ] {
        // The next reading, the selection, and the moment before the paste or Return.
        let unread = || Script::new([bio(false)]).then(Err(why.clone()));
        let unselected = || Script {
            selected: Err(why.clone()),
            ..Script::new([bio(false), bio(true)])
        };
        let unmarked = || Script {
            marks: Mutex::new([Ok(()), Err(why.clone())].into()),
            ..Script::new([bio(false), bio(true)])
        };
        for (android, args, script) in [
            (true, &type_it, unread()),
            (false, &type_it, unread()),
            (true, &type_it, unselected()),
            (true, &type_it, unmarked()),
            (false, &press_it, unread()),
            (false, &press_it, unmarked()),
        ] {
            let mut stage = Stage::new(android, script).await;
            let told = refused(stage.types(args.clone()).await, code);
            assert!(told.contains(says), "{told}");
            assert_eq!(stage.pasted(), 0);
            assert!(
                !stage
                    .script
                    .asked()
                    .iter()
                    .any(|one| one.starts_with("submit"))
            );
        }
        // Without a tap it is as before.
        let script = Script {
            selected: Err(why.clone()),
            ..Script::new([bio(true)])
        };
        let mut stage = Stage::new(true, script).await;
        let told = stage.types(type_it.clone()).await.unwrap_err();
        assert_eq!(told, words::phone(&why));
        // An Android phone moves the focus itself before Return.
        let script = Script {
            marks: Mutex::new([Ok(()), Err(why.clone())].into()),
            ..Script::new([bio(false)])
        };
        let mut stage = Stage::new(true, script).await;
        let told = stage.types(press_it.clone()).await.unwrap_err();
        assert_eq!(told, words::phone(&why));
        assert_eq!(stage.rig.droid.heard(), []);
    }
}

/// Whatever step it was that the phone refused.
#[tokio::test(start_paused = true)]
async fn what_the_phone_refuses_after_the_tap_says_that_there_was_one() {
    use EyesError::*;
    let bio = |focused: bool| page([of(Field::Paste, "Bio", "old", focused, 0.3)]);
    let name = |focused: bool| page([of(Field::Set, "Name", "", focused, 0.3)]);
    let drawn = || page([own(false)]);
    let typed = |screens: Vec<Tree>, why: &EyesError| Script {
        typed: Err(why.clone()),
        ..Script::new(screens)
    };
    let submitted = |screens: Vec<Tree>, why: &EyesError| Script {
        submitted: Err(why.clone()),
        ..Script::new(screens)
    };
    let unselected = |screens: Vec<Tree>| Script {
        selected: Ok(false),
        ..Script::new(screens)
    };
    let type_it = |into: Value, clear: bool| json!({"text": "Hi", "into": into, "clear": clear});
    let press_it = |into: Value| json!({"text": "", "into": into, "submit": true});
    let editor = || json!({"id": "editor"});
    for why in [Busy, Gone, FieldRefused("the field takes one line")] {
        let cases = [
            (
                false,
                type_it("Name".into(), false),
                typed(vec![name(false), name(true)], &why),
            ),
            (
                false,
                type_it("Name".into(), true),
                typed(vec![name(false), name(true)], &why),
            ),
            (
                false,
                press_it("Name".into()),
                submitted(vec![name(false), name(true)], &why),
            ),
            // It turns into a field when it is tapped.
            (
                true,
                type_it(editor(), false),
                typed(vec![drawn(), name(true)], &why),
            ),
            (
                true,
                press_it(editor()),
                submitted(vec![drawn(), name(true)], &why),
            ),
        ];
        for (android, args, script) in cases {
            let mut stage = Stage::new(android, script).await;
            let told = refused(stage.types(args).await, &words::phone(&why).code);
            assert!(told.starts_with(&words::phone(&why).message), "{told}");
            assert!(told.contains("Before that, “"), "{told}");
            assert!(told.ends_with("was tapped."), "{told}");
        }
        // Without a tap it is as before.
        for (android, args, script) in [
            (
                false,
                type_it("Name".into(), false),
                typed(vec![name(true)], &why),
            ),
            (
                true,
                type_it("Name".into(), false),
                typed(vec![name(false)], &why),
            ),
            (
                false,
                press_it("Name".into()),
                submitted(vec![name(true)], &why),
            ),
            (
                true,
                press_it("Name".into()),
                submitted(vec![name(false)], &why),
            ),
        ] {
            let mut stage = Stage::new(android, script).await;
            let told = stage.types(args).await.unwrap_err();
            assert_eq!(told, words::phone(&why));
            assert_eq!(stage.rig.droid.heard(), []);
        }
    }
    for (first, is_tapped) in [(bio(false), true), (bio(true), false)] {
        let mut stage = Stage::new(true, unselected(vec![first, bio(true)])).await;
        let args = type_it("Bio".into(), true);
        let told = refused(stage.types(args).await, "FIELD_REFUSED");
        assert!(told.contains("cannot be replaced"), "{told}");
        assert_eq!(
            told.contains("Before that, “Bio” (text_field) was tapped."),
            is_tapped
        );
        assert_eq!(stage.pasted(), 0);
    }
}

/// The hands tell of that one, not the eyes.
#[tokio::test(start_paused = true)]
async fn a_paste_that_is_refused_after_the_tap_says_that_there_was_one() {
    let bio = |focused: bool| page([of(Field::Paste, "Bio", "", focused, 0.2)]);
    let screens = [bio(false), bio(false), bio(true)];
    let Stage { rig, mut kit, .. } = Stage::new(true, Script::new(screens)).await;
    let args = json!({"text": "Hi", "into": "Bio"});
    let refuse = async {
        // The tap is through by then, and the focus is not there yet.
        sleep(Duration::from_millis(50)).await;
        rig.droid.refuse_touches();
    };
    let (typed, ()) = tokio::join!(tools::run("type_text", args, &mut kit), refuse);
    let told = refused(typed, "FIELD_REFUSED");
    assert!(told.contains("the phone refused the text"), "{told}");
    let tapped = "Before that, “Bio” (text_field) was tapped.";
    assert!(told.ends_with(tapped), "{told}");
}

#[tokio::test(start_paused = true)]
async fn the_field_is_followed_when_the_keyboard_moves_it() {
    let screens = [
        page([of(Field::Paste, "Message", "", false, 0.7)]),
        page([
            of(Field::Paste, "Message", "", true, 0.4),
            node(Role::Text, "Draft", row(0.6)),
            keyboard(),
        ]),
        page([
            of(Field::Paste, "Message", "Hi", true, 0.4),
            node(Role::Text, "Draft", row(0.6)),
            keyboard(),
        ]),
    ];
    let mut stage = Stage::new(true, Script::new(screens)).await;
    let typed = stage.types(json!({"text": "Hi", "into": "Message"})).await;
    assert_eq!(done(typed).ok["verified"], true);
    assert_eq!(stage.pasted(), 1);
}

// Pasting

#[tokio::test(start_paused = true)]
async fn what_cannot_be_selected_is_not_replaced() {
    let message = |value: &str| page([of(Field::Paste, "Message", value, true, 0.4)]);
    let script = |screens: Vec<Tree>| Script {
        selected: Ok(false),
        ..Script::new(screens)
    };
    let mut stage = Stage::new(true, script(vec![message("old")])).await;
    let typed = stage.types(json!({"text": "new", "clear": true})).await;
    let why = refused(typed, "FIELD_REFUSED");
    assert!(why.contains("cannot be replaced"), "{why}");
    assert_eq!(stage.pasted(), 0);

    // The cursor was not at the end, and reading back shows it.
    let screens = vec![message("old"), message("onewld")];
    let mut stage = Stage::new(true, script(screens)).await;
    let Done { ok, text } = done(stage.types(json!({"text": "new"})).await);
    assert_eq!(ok["verified"], false);
    assert!(text.contains("“onewld”"), "{text}");
    assert_eq!(stage.pasted(), 1);

    let mut stage = Stage::new(true, script(vec![message(""), message("new")])).await;
    let typed = stage.types(json!({"text": "new", "clear": true})).await;
    assert_eq!(done(typed).ok["verified"], true);
}

/// The phone looks once more right before the paste.
#[tokio::test(start_paused = true)]
async fn a_field_that_lost_the_focus_gets_no_paste() {
    for why in [
        "the field does not have the focus",
        "the field is disabled",
        "this is not a text field",
    ] {
        for (held, clear) in [("", false), ("", true), ("old", false)] {
            let message = page([of(Field::Paste, "Message", held, true, 0.4)]);
            let script = Script {
                selected: Err(EyesError::FieldRefused(why)),
                ..Script::new([message])
            };
            let mut stage = Stage::new(true, script).await;
            let args = json!({"text": "hello", "into": "Message", "clear": clear});
            let told = refused(stage.types(args).await, "FIELD_REFUSED");
            assert!(told.contains(why), "{told}");
            assert_eq!(stage.rig.droid.heard(), []);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_text_that_is_too_long_for_a_paste_is_refused_before_the_tap() {
    let fits = "a".repeat(LONGEST_PASTE);
    let message = |value: &str| page([of(Field::Paste, "Message", value, false, 0.4)]);
    let mut stage = Stage::new(true, Script::new([message("")])).await;
    let args = json!({"text": format!("{fits}b"), "into": "Message"});
    let why = refused(stage.types(args).await, "FIELD_REFUSED");
    assert!(why.contains("at most 8192 bytes"), "{why}");
    assert!(why.contains("without clear"), "{why}");
    assert_eq!(stage.rig.droid.heard(), []);

    let focused = |value: &str| page([of(Field::Paste, "Message", value, true, 0.4)]);
    let mut stage = Stage::new(true, Script::new([focused(""), focused(&fits)])).await;
    let typed = stage.types(json!({"text": fits, "into": "Message"})).await;
    assert_eq!(done(typed).ok["verified"], true);
}

/// Half of it would be there when the time is up, and nobody would know which half.
#[tokio::test(start_paused = true)]
async fn a_text_that_an_iphone_cannot_take_in_time_is_refused_before_the_tap() {
    let message = |value: &str| page([of(Field::Paste, "Message", value, false, 0.4)]);
    for text in ["a".repeat(600), "One\nTwo\n".repeat(20)] {
        let mut stage = Stage::new(false, Script::new([message("")])).await;
        let args = json!({"text": text, "into": "Message"});
        let why = refused(stage.types(args).await, "FIELD_REFUSED");
        assert!(why.contains("Nothing was typed into “Message”"), "{why}");
        assert!(why.contains("one call has 35"), "{why}");
        assert!(why.contains("without clear"), "{why}");
        assert_eq!(stage.script.asked(), [""; 0], "nothing went to the Runner");
    }

    let fits = "a".repeat(400);
    let focused = |value: &str| page([of(Field::Paste, "Message", value, true, 0.4)]);
    let mut stage = Stage::new(false, Script::new([focused(""), focused(&fits)])).await;
    let typed = stage.types(json!({"text": fits, "into": "Message"})).await;
    assert_eq!(done(typed).ok["verified"], true);
}

#[tokio::test(start_paused = true)]
async fn a_field_for_pastes_is_emptied_with_the_delete_key() {
    let message = |value: &str| page([of(Field::Paste, "Message", value, true, 0.4)]);
    let mut stage = Stage::new(true, Script::new([message("old"), message("")])).await;
    let Done { ok, text } = done(stage.types(json!({"text": "", "clear": true})).await);
    assert_eq!(ok["verified"], true);
    assert!(!text.contains("clipboard"), "{text}");
    assert_eq!(stage.script.asked(), ["select all of 1"]);
    assert_eq!(stage.rig.droid.heard(), [Key(67)]);
}

/// There the key takes away what stands before the field: a block of a page, or a name in a list of them.
#[tokio::test(start_paused = true)]
async fn an_empty_field_is_not_emptied_with_the_delete_key() {
    for selected in [true, false] {
        let block = page([of(Field::Paste, "Block", "", true, 0.4)]);
        let script = Script {
            selected: Ok(selected),
            ..Script::new([block])
        };
        let mut stage = Stage::new(true, script).await;
        let Done { ok, text } = done(stage.types(json!({"text": "", "clear": true})).await);
        assert_eq!(ok["verified"], true);
        assert!(text.starts_with("Emptied “Block”"), "{text}");
        assert_eq!(stage.rig.droid.heard(), []);
    }
}

#[tokio::test(start_paused = true)]
async fn an_editor_of_a_page_may_end_with_an_empty_line() {
    let message = |value: &str| page([of(Field::Paste, "Message", value, true, 0.4)]);
    let screens = [message("one\n"), message("one\ntwo\u{a0}three\n")];
    let mut stage = Stage::new(true, Script::new(screens)).await;
    let typed = stage.types(json!({"text": "two three"})).await;
    assert_eq!(done(typed).ok["verified"], true);
}

// Return

/// The text makes other controls appear, and then nothing tells for sure which one the field was.
#[tokio::test(start_paused = true)]
async fn return_goes_to_the_field_that_has_the_focus_after_the_paste() {
    let editor = |focused: bool| Node {
        id: None,
        label: String::new(),
        ..own(focused)
    };
    let message = |value: &str, bottom: f64| Node {
        area: Area(0.0, 0.4, 1.0, bottom),
        ..of(Field::Paste, "", value, true, 0.4)
    };
    let send = || button("Send", Area(0.8, 0.7, 1.0, 0.75));
    let line = || node(Role::Text, "ls", row(0.31));
    let at = |y: f64| json!({"observation_id": "o1", "x": 0.5, "y": y});
    let cases = [
        (
            editor(true),
            vec![editor(true), send()],
            at(0.33),
            "unknown",
        ),
        (
            editor(true),
            vec![line(), editor(true), send()],
            at(0.33),
            "unknown",
        ),
        (
            message("", 0.46),
            vec![message("ls", 0.6), send()],
            at(0.43),
            "true",
        ),
        (
            message("", 0.46),
            vec![line(), message("ls", 0.6)],
            at(0.43),
            "true",
        ),
    ];
    for (before, after, into, verified) in cases {
        let after = page(after.into_iter().chain([keyboard()]));
        let focused = after.nodes.iter().position(|node| node.focused).unwrap();
        let script = Script::new([page([before, keyboard()]), after]);
        let mut stage = Stage::new(true, script).await;
        let args = json!({"text": "ls", "into": into, "submit": true});
        let Done { ok, text } = done(stage.types(args).await);
        assert_eq!(ok["verified"].to_string().trim_matches('"'), verified);
        assert!(text.contains("Return was pressed once"), "{text}");
        let submitted = format!("submit {focused}");
        assert_eq!(stage.script.asked().last(), Some(&submitted), "{text}");
    }
}

#[tokio::test(start_paused = true)]
async fn return_goes_to_no_other_field_after_the_paste() {
    let code = |hint: &str, value: &str, top: f64| of(Field::Paste, hint, value, true, top);
    let next_box = page([
        Node {
            focused: false,
            ..code("Code", "1", 0.2)
        },
        code("", "", 0.4),
        keyboard(),
    ]);
    let next_page = page([
        node(Role::Text, "Almost there", row(0.1)),
        code("New password", "", 0.2),
        keyboard(),
    ]);
    let mut another_app = page([code("Code", "", 0.2), keyboard()]);
    another_app.app = Some(app("Other"));
    let next_password = {
        let mut page = next_page.clone();
        page.nodes[2].password = true;
        page
    };
    // The phone refuses the old one.
    let old = "submit 1 of an old reading";
    for (after, submitted) in [
        (next_box, vec!["submit 1"]),
        (next_page, vec![]),
        (next_password, vec![old]),
        (another_app, vec![old]),
    ] {
        let script = Script::new([page([code("Code", "", 0.2), keyboard()]), after]);
        let mut stage = Stage::new(true, script).await;
        let args = json!({"text": "1", "into": "Code", "submit": true});
        done(stage.types(args).await);
        assert_eq!(stage.script.asked()[1..], submitted);
    }
}

/// An editor that the app draws itself has no name to go by.
#[tokio::test(start_paused = true)]
async fn return_after_a_paste_goes_from_an_editor_to_no_field_and_back() {
    let editor = || Node {
        id: None,
        label: String::new(),
        ..own(true)
    };
    let field = |kind: Field, hint: &str, value: &str| of(kind, hint, value, true, 0.3);
    let password = Node {
        password: true,
        ..field(Field::Set, "Password", "")
    };
    for (before, after) in [
        (own(true), password.clone()),
        (own(true), field(Field::Set, "Search", "")),
        (own(true), field(Field::Set, "Search", "old words")),
        (own(true), field(Field::Paste, "", "")),
        (editor(), password),
        (field(Field::Paste, "Code", ""), editor()),
    ] {
        for clear in [false, true] {
            let screens = [before.clone(), after.clone()].map(|node| page([node, keyboard()]));
            let mut stage = Stage::new(true, Script::new(screens)).await;
            let args = json!({"text": "ls", "clear": clear, "submit": true});
            done(stage.types(args).await);
            assert_eq!(stage.pasted(), 1);
            // The phone refuses the old one.
            let asked = stage.script.asked();
            assert_eq!(asked[1..], ["submit 1 of an old reading"], "{after:?}");
        }
    }
}

/// Its hint goes away from its name with the first letter, and the phone looks for it by its name.
#[tokio::test(start_paused = true)]
async fn return_names_the_field_as_it_reads_after_typing() {
    let message = |label: &str, value: &str, password: bool| {
        let field = Node {
            label: label.into(),
            hint: None,
            password,
            ..of(Field::Set, "", value, true, 0.4)
        };
        page([field, button("Attach", row(0.5)), keyboard()])
    };
    let cases = [
        ("", false, Typed::Same, json!(true)),
        ("old", false, Typed::Same, json!(true)),
        ("", true, Typed::Unknown, json!("unknown")),
    ];
    for (held, password, typed, verified) in cases {
        let after = if password { "" } else { "hello" };
        let screens = [
            message("Message", held, password),
            message("", after, password),
        ];
        let script = || Script {
            typed: Ok(typed.clone()),
            ..Script::new(screens.clone())
        };
        let args = json!({"text": "hello", "clear": true, "submit": true});
        let mut stage = Stage::new(false, script()).await;
        assert_eq!(done(stage.types(args).await).ok["verified"], verified);
        assert_eq!(stage.script.asked(), ["set 1 hello", "submit 1"]);
    }
    // The Runner still knows the old one, and presses nothing when it is not there any more.
    let next = |password: bool| {
        let mut page = message("New password", "", password);
        page.nodes[1].hint = Some("At least 8 letters".into());
        page
    };
    for (password, after) in [(false, page([])), (false, next(false)), (true, next(true))] {
        let screens = [message("Code", "", password), after];
        let mut stage = Stage::new(false, Script::new(screens)).await;
        done(stage.types(json!({"text": "1234", "submit": true})).await);
        let asked = ["type 1 1234", "submit 1 of an old reading"];
        assert_eq!(stage.script.asked(), asked);
    }
    let script = Script::new([message("Message", "", false)]).then(Err(EyesError::Unknown));
    let mut stage = Stage::new(false, script.then(Ok(page([])))).await;
    done(stage.types(json!({"text": "hello", "submit": true})).await);
    assert_eq!(stage.script.asked(), ["type 1 hello", "submit 1"]);
}

/// A page drops the line break at the end, and keeps spaces with another letter.
#[tokio::test(start_paused = true)]
async fn a_field_that_was_set_is_compared_like_one_that_was_pasted_into() {
    for (android, held, args, says) in [
        (true, "", json!({"text": "to day\n"}), "to\u{a0}day"),
        (true, "It is ", json!({"text": "sunny\n"}), "It is sunny"),
        (
            false,
            "",
            json!({"text": "to day\n", "clear": true}),
            "to\u{a0}day",
        ),
        (false, "It is ", json!({"text": "sunny\n"}), "It is sunny"),
    ] {
        let search = |value: &str| page([of(Field::Set, "Search", value, true, 0.2)]);
        let script = Script {
            typed: Ok(Typed::Differs(says.into())),
            ..Script::new([search(held), search(says)])
        };
        let mut stage = Stage::new(android, script).await;
        let mut args = args;
        args["submit"] = true.into();
        let Done { ok, text } = done(stage.types(args).await);
        assert_eq!(ok["verified"], true, "{text}");
        assert!(text.contains("Return was pressed once"), "{text}");
    }
}

/// Such a text is for a new line or for Return, so nothing happened when the field drops it.
#[tokio::test(start_paused = true)]
async fn a_line_break_alone_has_to_be_there() {
    for (kind, held, args, says, verified) in [
        (
            Field::Set,
            "weather",
            json!({"text": "\n"}),
            "weather",
            false,
        ),
        (
            Field::Set,
            "weather",
            json!({"text": "\r\n\n"}),
            "weather",
            false,
        ),
        (
            Field::Set,
            "weather",
            json!({"text": "\n\n"}),
            "weather\n",
            false,
        ),
        (Field::Set, "", json!({"text": "\n"}), "", false),
        (
            Field::Set,
            "old",
            json!({"text": "\n", "clear": true}),
            "",
            false,
        ),
        (
            Field::Paste,
            "weather",
            json!({"text": "\n"}),
            "weather",
            false,
        ),
        (Field::Paste, "", json!({"text": "\n"}), "", false),
        // An editor of a page adds an empty line of its own.
        (Field::Paste, "one", json!({"text": "\n"}), "one\n\n", true),
        (
            Field::Set,
            "one\n",
            json!({"text": "", "clear": true}),
            "\n",
            true,
        ),
    ] {
        let search = |value: &str| page([of(kind, "Search", value, true, 0.2)]);
        let script = Script {
            typed: Ok(Typed::Differs(says.into())),
            ..Script::new([search(held), search(says)])
        };
        let mut stage = Stage::new(true, script).await;
        let mut args = args;
        args["submit"] = true.into();
        let Done { ok, text } = done(stage.types(args).await);
        assert_eq!(ok["verified"], verified, "{text}");
        assert_eq!(text.contains("Return was pressed once"), verified, "{text}");
        assert_eq!(text.contains("But the field says"), !verified, "{text}");
    }
}

// On an iPhone

#[tokio::test(start_paused = true)]
async fn a_cursor_in_the_middle_of_a_text_is_noticed() {
    let message = |value: &str| page([of(Field::Set, "Message", value, true, 0.4)]);
    let screens = [message("old"), message("onewld")];
    let mut stage = Stage::new(false, Script::new(screens)).await;
    let Done { ok, text } = done(stage.types(json!({"text": "new", "submit": true})).await);
    assert_eq!(ok["verified"], false);
    assert!(text.contains("“onewld”"), "{text}");
    assert_eq!(
        stage.script.asked(),
        ["type 1 new"],
        "and nothing is sent off"
    );
    assert_eq!(stage.rig.droid.heard(), []);
}

// A phone that stops answering

#[tokio::test(start_paused = true)]
async fn what_may_have_arrived_is_unknown_and_never_sent_twice() {
    use EyesError::*;
    let cases = [
        (NotResponding, "UNKNOWN_OUTCOME"),
        (Unknown, "UNKNOWN_OUTCOME"),
        (NotConnected, "UNKNOWN_OUTCOME"),
        (Failed("“hunter2” was too much".into()), "UNKNOWN_OUTCOME"),
        (FieldRefused("the field is full"), "FIELD_REFUSED"),
        (Gone, "STALE_REF"),
    ];
    for (why, code) in cases {
        for android in [true, false] {
            for secret in [true, false] {
                let name = page([of(Field::Set, "Name", "", true, 0.2)]);
                let script = Script {
                    typed: Err(why.clone()),
                    ..Script::new([name])
                };
                let mut stage = Stage::new(android, script).await;
                let args = json!({"text": "hunter2", "submit": true, "secret": secret});
                let why = refused(stage.types(args).await, code);
                assert!(!why.contains("hunter2"), "{why}");
                assert_eq!(stage.script.asked().len(), 1, "no Return either");
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn return_that_was_not_pressed_is_told_from_one_that_may_have_been() {
    use EyesError::*;
    let cases = [
        (
            FieldRefused("the app did not take it"),
            "FIELD_REFUSED",
            "The text is in “Name”",
        ),
        (Gone, "FIELD_REFUSED", "The text is in “Name”"),
        (
            NotResponding,
            "UNKNOWN_OUTCOME",
            "The text was typed and Return was sent",
        ),
        (
            NotConnected,
            "UNKNOWN_OUTCOME",
            "The text was typed and Return was sent",
        ),
    ];
    for (why, code, says) in cases {
        let screens = [
            page([of(Field::Set, "Name", "", true, 0.2)]),
            page([of(Field::Set, "Name", "Ada", true, 0.2)]),
        ];
        let script = Script {
            submitted: Err(why),
            ..Script::new(screens)
        };
        let mut stage = Stage::new(true, script).await;
        let typed = stage.types(json!({"text": "Ada", "submit": true})).await;
        let why = refused(typed, code);
        assert!(why.starts_with(says), "{why}");
        assert_eq!(stage.script.asked(), ["set 1 Ada", "submit 1"]);
    }
    // It stopped answering before that.
    let script = Script {
        marks: Mutex::new([Ok(()), Err(NotResponding)].into()),
        ..Script::new([page([of(Field::Set, "Name", "", true, 0.2)])])
    };
    let mut stage = Stage::new(true, script).await;
    let typed = stage.types(json!({"text": "Ada", "submit": true})).await;
    let why = refused(typed, "FIELD_REFUSED");
    assert!(why.contains("Return was not pressed"), "{why}");
    assert_eq!(stage.script.asked(), ["set 1 Ada"]);
}

#[tokio::test(start_paused = true)]
async fn a_screen_that_cannot_be_read_afterwards_is_an_unknown_outcome() {
    let name = page([of(Field::Set, "Name", "", true, 0.2)]);
    let script = Script::new([name]).then(Err(EyesError::NotResponding));
    let mut stage = Stage::new(true, script).await;
    let typed = stage.types(json!({"text": "Ada"})).await;
    let why = refused(typed, "UNKNOWN_OUTCOME");
    assert!(why.contains("Do not repeat it"), "{why}");
}

/// The agent decides from the error what to do next, so it has to know what was done already.
#[tokio::test(start_paused = true)]
async fn an_unknown_outcome_says_what_was_done_before() {
    const CLIPBOARD: &str = "The clipboard of the phone was changed";
    let message = |value: &str| page([of(Field::Paste, "Message", value, true, 0.4)]);
    let gone = || Err(EyesError::NotResponding);
    let args = json!({"text": "Hi", "submit": true});

    let script = Script::new([message(""), message("Hi")]).then(gone());
    let mut stage = Stage::new(true, script).await;
    let why = refused(stage.types(args.clone()).await, "UNKNOWN_OUTCOME");
    assert!(why.contains("Return was pressed once"), "{why}");
    assert!(why.contains(CLIPBOARD), "{why}");

    let script = Script::new([message("")]).then(gone());
    let mut stage = Stage::new(true, script).await;
    let why = refused(stage.types(args.clone()).await, "UNKNOWN_OUTCOME");
    assert!(why.contains(CLIPBOARD), "{why}");
    assert!(!why.contains("Return was pressed"), "{why}");

    for (answer, code) in [
        (EyesError::NotResponding, "UNKNOWN_OUTCOME"),
        (
            EyesError::FieldRefused("the app did not take it"),
            "FIELD_REFUSED",
        ),
    ] {
        let script = Script {
            submitted: Err(answer),
            ..Script::new([message(""), message("Hi")])
        };
        let mut stage = Stage::new(true, script).await;
        let why = refused(stage.types(args.clone()).await, code);
        assert!(why.contains(CLIPBOARD), "{why}");
    }

    // The phone may have refused before or after it changed the clipboard.
    let mut stage = Stage::new(true, Script::new([message("")])).await;
    stage.rig.droid.refuse_touches();
    let why = refused(stage.types(args).await, "FIELD_REFUSED");
    assert!(why.contains("clipboard of the phone may have"), "{why}");
}

#[tokio::test(start_paused = true)]
async fn a_phone_that_answered_is_not_told_as_one_that_did_not() {
    use EyesError::*;
    for (why, code, says) in [
        (NotEmptied, "FIELD_REFUSED", "may be gone"),
        (
            Failed("it broke".into()),
            "UNKNOWN_OUTCOME",
            "reported an error",
        ),
        (NotResponding, "UNKNOWN_OUTCOME", "did not answer"),
    ] {
        let script = Script {
            typed: Err(why),
            ..Script::new([page([of(Field::Set, "Bio", "old", true, 0.2)])])
        };
        let mut stage = Stage::new(false, script).await;
        let args = json!({"text": "new", "into": "Bio", "clear": true});
        let told = refused(stage.types(args).await, code);
        assert!(told.contains(says), "{told}");
        assert_eq!(told.contains("did not answer"), says == "did not answer");
    }
}

#[tokio::test(start_paused = true)]
async fn a_person_who_takes_over_before_the_paste_stops_it() {
    let screens = [page([own(true), keyboard()])];
    let mut stage = Stage::new(true, Script::new(screens)).await;
    stage.rig.session.input().revoke_agent();
    refused(stage.types(json!({"text": "a"})).await, "HUMAN_TAKEOVER");
    assert_eq!(stage.rig.droid.heard(), []);
}

#[tokio::test(start_paused = true)]
async fn a_secret_that_the_app_writes_in_its_own_way_is_one_too() {
    let screen = |value: &str, says: &str| {
        page([
            of(Field::Set, "Code", value, false, 0.2),
            node(Role::Text, says, row(0.4)),
        ])
    };
    let cases = [
        ("(555) 123-4567", "Sent to •••"),
        // It kept what it had, which was never a secret.
        ("none yet", "Sent to none yet"),
    ];
    for (held, says) in cases {
        let after = screen(held, &format!("Sent to {held}"));
        let script = Script {
            typed: Ok(Typed::Differs(held.into())),
            ..Script::new([screen("none yet", "Hello"), after])
        };
        let mut stage = Stage::new(true, script).await;
        let args = json!({"text": "5551234567", "into": "Code", "clear": true, "secret": true});
        let Done { ok, text } = done(stage.types(args).await);
        assert_eq!(ok["verified"], false);
        assert!(text.contains(says), "{text}");
        assert!(!format!("{ok}{text}").contains("123-4567"), "{text}");
        let seen = stage.kit.eyes.read().await.unwrap();
        assert_eq!(seen.nodes[2].label, says);
    }
}

/// The app shortened it after the call that typed it, so nobody has seen this form of it yet.
#[tokio::test(start_paused = true)]
async fn what_is_left_of_a_secret_is_not_told_by_a_later_call() {
    let held = "hunter2-Ze";
    let script = Script {
        typed: Ok(Typed::Differs(held.into())),
        ..Script::new([page([of(Field::Set, "Code", held, false, 0.2)])])
    };
    let mut stage = Stage::new(true, script).await;
    stage.kit.secrets.add("hunter2-Zebra");
    let Done { ok, text } = done(stage.types(json!({"text": "x", "into": "Code"})).await);
    assert_eq!(ok["verified"], false);
    assert!(!format!("{ok}{text}").contains("hunter2"), "{text}");
}

/// To say what changed, a secret hides more fields than the one it is in when nothing tells them apart.
#[tokio::test(start_paused = true)]
async fn a_batch_that_ends_with_a_secret_shows_the_other_fields() {
    let screen = |values: [&str; 3]| {
        let tops = [0.2, 0.3, 0.4];
        let fields = values.into_iter().zip(tops);
        page(fields.map(|(value, top)| of(Field::Set, "Code", value, false, top)))
    };
    let before = screen(["", "one", "two"]);
    let mut after = page([button("Next", row(0.1))]);
    after
        .nodes
        .extend(screen(["hunter2", "one", "two"]).nodes.split_off(1));
    let script = Script::new([before.clone(), before, after]);
    let mut stage = Stage::new(true, script).await;
    let into = json!({"observation_id": "o1", "x": 0.5, "y": 0.23});
    let args = json!({"text": "hunter2", "into": into, "secret": true});
    let steps = json!({"steps": [{"tool": "type_text", "args": args}]});
    let Done { text, .. } = done(stage.call("batch", steps).await);
    assert!(!text.contains("hunter2"), "{text}");
    for says in ["“Code” password", "“Code” = “one”", "“Code” = “two”"] {
        assert_eq!(text.matches(says).count(), 1, "{text}");
    }
}

/// A picture tells what happened in a field that nobody may read.
#[tokio::test(start_paused = true)]
async fn a_hidden_field_is_left_to_the_picture() {
    let code = Node {
        password: true,
        ..of(Field::Set, "Code", "", true, 0.2)
    };
    let script = Script {
        typed: Ok(Typed::Unknown),
        ..Script::new([page([code, button("Next", row(0.4))])])
    };
    let mut stage = Stage::new(true, script).await;
    let ok = done(stage.types(json!({"text": "1", "clear": true})).await).ok;
    assert_eq!(ok["changed"], false);
    assert_eq!(ok["uncovered"][0], json!([0.0, 0.2, 1.0, 0.26]));
}

// Turning

fn turned(landscape: bool) -> Tree {
    Tree {
        landscape,
        ..page([button("Next", row(0.4))])
    }
}

const TO_LANDSCAPE: &str = r#"{"to": "landscape"}"#;

#[tokio::test(start_paused = true)]
async fn an_answer_that_did_not_come_is_replaced_by_a_look_at_the_screen() {
    let to: Value = serde_json::from_str(TO_LANDSCAPE).unwrap();
    for (is, code) in [(true, "landscape"), (false, "portrait")] {
        let script = Script {
            turned: Err(EyesError::Unknown),
            ..Script::new([turned(false), turned(is)])
        };
        let mut stage = Stage::new(false, script).await;
        let outcome = stage.call("set_orientation", to.clone()).await;
        assert_eq!(done(outcome).ok["orientation"], code);
        assert_eq!(stage.script.asked(), ["turn true"], "only once");
    }
    let gone = || Err(EyesError::NotConnected);
    let script = Script {
        turned: Err(EyesError::NotConnected),
        ..Script::new([turned(false)]).then(gone())
    };
    let mut stage = Stage::new(false, script).await;
    let outcome = stage.call("set_orientation", to.clone()).await;
    refused(outcome, "UNKNOWN_OUTCOME");
    // It may have turned, so nothing is aimed at the old picture.
    let tapped = stage.kit.hands.tap((0.5, 0.5)).await.unwrap_err();
    assert_eq!(tapped.code, "PHONE_NOT_READY");

    let script = Script {
        turned: Err(EyesError::RunnerRequired),
        ..Script::new([turned(false)])
    };
    let mut stage = Stage::new(false, script).await;
    let outcome = stage.call("set_orientation", to).await;
    refused(outcome, "RUNNER_REQUIRED");
    stage.kit.hands.tap((0.5, 0.5)).await.unwrap();
}

/// The phone did not turn after all, and the picture never will either.
#[tokio::test(start_paused = true)]
async fn whoever_asks_how_the_phone_is_turned_may_touch_it_again() {
    let portrait = json!({"to": "portrait"});
    let script = || {
        let script = Script {
            turned: Err(EyesError::NotConnected),
            ..Script::new([turned(false)]).then(Err(EyesError::NotConnected))
        };
        script.then(Ok(turned(false)))
    };
    let to: Value = serde_json::from_str(TO_LANDSCAPE).unwrap();
    let next = json!({"text": "Next"});

    let mut stage = Stage::new(false, script()).await;
    let outcome = stage.call("set_orientation", to.clone()).await;
    refused(outcome, "UNKNOWN_OUTCOME");
    let asked = stage.call("set_orientation", portrait).await;
    refused(asked, "UNKNOWN_OUTCOME");
    let begun = Instant::now();
    done(stage.call("tap_text", next.clone()).await);
    assert!(begun.elapsed() < Duration::from_secs(1), "nothing to wait");

    // A look at the screen is enough, once the turn cannot be on its way any more.
    let mut stage = Stage::new(false, script()).await;
    let outcome = stage.call("set_orientation", to).await;
    refused(outcome, "UNKNOWN_OUTCOME");
    refused(
        stage.call("tap_text", next.clone()).await,
        "PHONE_NOT_READY",
    );
    done(stage.call("tap_text", next).await);
}

/// Its size comes first and the number of the turn after it. A finger before that is refused.
#[tokio::test(start_paused = true)]
async fn an_android_phone_is_ready_when_the_picture_and_its_turn_are_there() {
    let to: Value = serde_json::from_str(TO_LANDSCAPE).unwrap();
    let script = Script::new([turned(false), turned(true)]);
    let mut stage = Stage::new(true, script).await;
    let view = stage.view.clone();
    let begun = Instant::now();
    let (outcome, ()) = tokio::join!(run("set_orientation", to, &mut stage.kit), async {
        sleep(Duration::from_millis(300)).await;
        view.send_modify(|view: &mut View| view.set_frame((FRAME.1, FRAME.0)));
        sleep(Duration::from_millis(200)).await;
        view.send_modify(|view| view.set_turn(1));
    });
    assert_eq!(begun.elapsed().as_millis(), 500);
    let Done { ok, text } = done(outcome);
    assert_eq!(ok["orientation"], "landscape");
    assert!(!text.contains("not turned yet"), "{text}");
}

/// Without a screen to read, it is still turned.
#[tokio::test(start_paused = true)]
async fn an_app_whose_screen_cannot_be_read_can_be_turned() {
    let to: Value = serde_json::from_str(TO_LANDSCAPE).unwrap();
    let script = Script::new([]).then(Err(EyesError::NotResponding));
    let mut stage = Stage::new(false, script).await;
    let Done { ok, text } = done(stage.call("set_orientation", to).await);
    assert_eq!(ok["orientation"], "landscape");
    assert!(
        text.starts_with("The phone is in landscape now. "),
        "{text}"
    );
}

// What changes by itself

/// A code to type, and a countdown that has nothing to do with it.
fn code_page(left: u32) -> Tree {
    let mut page = page([of(Field::Set, "Code", "", true, 0.2)]);
    let text = format!("Resend code in {left} s");
    page.nodes.push(node(Role::Text, &text, row(0.4)));
    page.nodes.push(button("Continue", row(0.6)));
    page
}

/// It ticks with every reading.
async fn with_countdown(android: bool) -> Stage {
    let script = Script {
        turned: Ok(false),
        ..Script::new((30..60).rev().map(code_page))
    };
    let mut stage = Stage::new(android, script).await;
    for _ in 0..3 {
        done(stage.call("observe", json!({})).await);
    }
    stage
}

#[tokio::test(start_paused = true)]
async fn a_countdown_is_no_effect_of_typing_nor_of_the_tap_after_it() {
    for android in [true, false] {
        for args in [
            json!({"text": "", "submit": true}),
            json!({"text": "482913", "secret": true}),
            json!({"text": "482913", "into": "Code", "secret": true, "submit": true}),
        ] {
            let mut stage = with_countdown(android).await;
            let Done { ok, text } = done(stage.types(args.clone()).await);
            assert_eq!(ok["changed"], false, "{args}: {text}");
            assert!(text.contains("also changes by itself"), "{text}");
            // Only the picture shows whether something arrived.
            let is_field = ok["uncovered"][0] == json!([0.0, 0.2, 1.0, 0.26]);
            assert_eq!(is_field, args["text"] != "", "{ok}");
            let next = stage.call("tap_text", json!({"text": "Continue"})).await;
            let Done { ok, text } = done(next);
            assert_eq!(ok["changed"], false, "{args}: {text}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_countdown_stays_known_when_nothing_was_typed_or_turned() {
    let nowhere = json!({"text": "a", "into": "Nowhere"});
    let calls = [
        ("type_text", nowhere, vec![]),
        (
            "set_orientation",
            json!({"to": "portrait"}),
            vec!["turn false"],
        ),
    ];
    for (tool, args, asked) in calls {
        let mut stage = with_countdown(true).await;
        let _ = stage.call(tool, args).await;
        assert_eq!(stage.script.asked(), asked, "{tool}");
        let next = stage.call("tap_text", json!({"text": "Continue"})).await;
        let Done { ok, text } = done(next);
        assert_eq!(ok["changed"], false, "{tool}: {text}");
    }
}

/// A form that loads what it knows, an app that writes a number in its own way, and one that has saved a draft.
#[tokio::test(start_paused = true)]
async fn what_the_app_wrote_into_a_field_does_not_explain_what_was_typed() {
    let cases = [
        (
            ["", "Berlin", "Munich"],
            json!({"text": "Munich", "clear": true}),
        ),
        (["1234", "12.34", "12.345"], json!({"text": "5"})),
        (["", "Hello", ""], json!({"text": "", "submit": true})),
    ];
    for ((says, args), android) in cases.iter().flat_map(|case| [(case, true), (case, false)]) {
        for pause in [0, 5] {
            let screens = says.map(|says| page([of(Field::Set, "City", says, true, 0.2)]));
            let mut stage = Stage::new(android, Script::new(screens)).await;
            done(stage.call("observe", json!({})).await);
            sleep(Duration::from_secs(pause)).await;
            let Done { ok, text } = done(stage.types(args.clone()).await);
            assert_eq!(ok["changed"], true, "{args}: {text}");
            assert!(!text.contains("by itself"), "{text}");
        }
    }
}

/// Nobody can read back what it says, so what changed is all that tells whether the text arrived.
#[tokio::test(start_paused = true)]
async fn an_editor_that_was_slow_to_load_shows_what_was_typed() {
    let says = |text: &str| {
        let editor = Node {
            label: text.into(),
            ..own(true)
        };
        page([editor, keyboard()])
    };
    let screens = [
        "Loading",
        "Dear Ada",
        "Dear Ada, hello",
        "Dear Ada, hello you",
    ];
    let mut stage = Stage::new(true, Script::new([])).await;
    // `paste` and the comparison read the screen, and each of them sees the same.
    let [loading, before, first, second] = screens.map(says);
    for tree in [&loading, &before, &first, &first, &first, &second] {
        stage
            .script
            .screens
            .lock()
            .unwrap()
            .push_back(Ok(tree.clone()));
    }
    done(stage.call("observe", json!({})).await);
    for text in [", hello", " you"] {
        let args = json!({"text": text, "into": {"id": "editor"}});
        let Done { ok, text } = done(stage.types(args).await);
        assert_eq!(ok["verified"], "unknown");
        assert_eq!(ok["changed"], true, "{text}");
        assert!(!text.contains("by itself"), "{text}");
    }
}

/// The last call ended while the page was still on its way.
#[tokio::test(start_paused = true)]
async fn a_clock_on_a_page_that_was_slow_to_come_is_told_as_one_that_may_run() {
    let clock = |says: &str| {
        page([
            node(Role::Text, says, row(0.2)),
            button("Nothing", row(0.4)),
        ])
    };
    let loading = page([node(Role::Text, "Loading", row(0.5))]);
    for android in [true, false] {
        let screens = [loading.clone(), clock("3.0 s"), clock("3.3 s")];
        let mut stage = Stage::new(android, Script::new(screens)).await;
        done(stage.call("observe", json!({})).await);
        sleep(Duration::from_secs(3)).await;
        let tapped = stage.call("tap_text", json!({"text": "Nothing"})).await;
        let Done { ok, text } = done(tapped);
        assert_eq!(ok["changed"], true);
        assert!(text.contains("may be a clock"), "{text}");
    }
}
