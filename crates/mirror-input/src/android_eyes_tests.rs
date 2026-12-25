use std::sync::Arc;

use tokio::io::{AsyncWriteExt, DuplexStream};
use tokio::time::Instant;

use super::*;
use crate::packet::{CONNECT, Packet};

/// Made by the tests of the program on the phone, see android/test/ReadingTest.java.
const EXAMPLE: &str = include_str!("../../../android/test/reading.json");
const KEY: NodeKey = NodeKey {
    reading: 7,
    index: 3,
};

/// The program on the phone, played by the test.
struct Phone(DuplexStream);

impl Phone {
    /// The next message, pings aside.
    async fn heard(&mut self) -> Packet {
        loop {
            let packet = Packet::read(&mut self.0).await.expect("connected");
            if packet.kind != CONNECT {
                assert_eq!(packet.kind, TREE);
                return packet;
            }
        }
    }

    /// The next question.
    async fn asked(&mut self) -> (Packet, Value) {
        let packet = self.heard().await;
        let body = serde_json::from_slice(&packet.body).unwrap();
        (packet, body)
    }

    /// Nobody waits for the answer to this one any more.
    async fn is_taken_back(&mut self, question: &Packet) {
        let packet = timeout(Duration::from_secs(1), self.heard()).await;
        let packet = packet.expect("the phone is told");
        assert_eq!((packet.event, packet.seq), (tree::CANCEL, question.seq));
    }

    async fn say(&mut self, event: u8, seq: u32, body: &str) {
        let packet = Packet::new(TREE, event, seq, body.to_owned());
        self.0.write_all(&packet.encode()).await.unwrap();
    }

    /// Answers one question, and gives what was asked.
    async fn answer(&mut self, body: &str) -> (u8, Value) {
        let (packet, asked) = self.asked().await;
        self.say(packet.event, packet.seq, body).await;
        (packet.event, asked)
    }

    async fn refuse(&mut self, code: &str) {
        let (packet, _) = self.asked().await;
        let body = json!({ "error": code, "detail": "java.lang.Error" });
        self.say(tree::ERROR, packet.seq, &body.to_string()).await;
    }
}

fn rig() -> (Phone, Arc<AndroidEyes>) {
    let (phone, near) = tokio::io::duplex(1 << 16);
    let eyes = AndroidEyes::new(AndroidLink::over(near));
    (Phone(phone), Arc::new(eyes))
}

#[tokio::test(start_paused = true)]
async fn a_screen_of_the_phone_becomes_a_tree() {
    let (mut phone, eyes) = rig();
    let (tree, asked) = tokio::join!(eyes.read(), phone.answer(EXAMPLE));
    assert_eq!(asked, (tree::READ, json!({})));
    let tree = tree.unwrap();
    assert!(tree.complete && !tree.landscape);
    let notes = FrontApp {
        name: "Notes".into(),
        id: "com.example.notes".into(),
    };
    assert_eq!(tree.app, Some(notes));

    let roles: Vec<_> = tree.nodes.iter().map(|node| node.role).collect();
    use Role::*;
    let expected = [
        Other, Text, Switch, Button, TextField, TextField, TextField, Slider, List, Cell, Image,
        Button, WebView, TextField, Keyboard,
    ];
    assert_eq!(roles, expected);
    let parents: Vec<_> = tree.nodes.iter().map(|node| node.parent).collect();
    assert_eq!(parents[..2], [None, Some(0)]);
    assert_eq!(parents[8..12], [Some(0), Some(8), Some(9), Some(8)]);
    assert_eq!(parents[14], None, "the keyboard is on top of the app");

    let node = |index: usize| &tree.nodes[index];
    let title = Node {
        parent: Some(0),
        key: NodeKey {
            reading: 7,
            index: 1,
        },
        role: Text,
        label: "Notes".into(),
        value: None,
        hint: None,
        id: Some("title".into()),
        area: Area(40.0 / 1080.0, 0.05, 1040.0 / 1080.0, 0.1),
        enabled: true,
        checked: None,
        focused: false,
        password: false,
        clickable: false,
        scrollable: false,
        field: None,
    };
    assert_eq!(*node(1), title);
    assert_eq!((node(2).checked, node(2).clickable), (Some(true), true));
    assert!(!node(3).enabled && node(3).label == "Save");
    assert_eq!(node(4).value.as_deref(), Some("say \"hi\"\n你好 👋"));
    assert!(node(4).focused && node(4).hint.as_deref() == Some("Title"));
    assert!(node(6).password && node(6).value.is_none());
    assert_eq!(node(7).value.as_deref(), Some("30%"));
    assert!(node(8).scrollable);
    let fields: Vec<_> = tree.nodes.iter().filter_map(|node| node.field).collect();
    let expected = [Field::Set, Field::SetNumber, Field::Set, Field::Paste];
    assert_eq!(fields, expected);
}

#[tokio::test(start_paused = true)]
async fn areas_are_parts_of_the_picture_as_it_is_turned_now() {
    let (mut phone, eyes) = rig();
    let body = r#"{"reading":1,"width":2400,"height":1080,"complete":false,"nodes":[
        {"box":[-100,540,1200,2000]},{"parent":0,"box":[2500,0,2600,10]}]}"#;
    let (tree, _) = tokio::join!(eyes.read(), phone.answer(body));
    let tree = tree.unwrap();
    assert!(tree.landscape && !tree.complete);
    assert_eq!(tree.app, None, "the home screen");
    assert_eq!(tree.nodes[0].area, Area(0.0, 0.5, 0.5, 1.0));
    assert!(tree.nodes[1].area.is_empty(), "outside of the screen");
}

#[tokio::test(start_paused = true)]
async fn the_screen_after_an_action_is_asked_for_with_the_clock_of_the_phone() {
    let (mut phone, eyes) = rig();
    let (mark, asked) = tokio::join!(eyes.mark(), phone.answer(r#"{"now":123456789012}"#));
    assert_eq!(asked.0, tree::MARK);
    let (tree, asked) = tokio::join!(eyes.settled(mark.unwrap()), phone.answer(EXAMPLE));
    assert_eq!(tree.unwrap().nodes.len(), 15);
    assert_eq!(asked, (tree::SETTLED, json!({ "since": 123456789012u64 })));
}

#[tokio::test(start_paused = true)]
async fn every_refusal_has_its_own_error() {
    let (mut phone, eyes) = rig();
    let (opened, ()) = tokio::join!(eyes.open(), phone.refuse("busy"));
    assert_eq!(opened, Err(EyesError::Busy));
    for (code, error) in [
        ("busy", EyesError::Busy),
        ("stuck", EyesError::NotResponding),
        (
            "failed",
            EyesError::Failed("the phone cannot do that: java.lang.Error".into()),
        ),
    ] {
        let (tree, ()) = tokio::join!(eyes.read(), phone.refuse(code));
        assert_eq!(tree, Err(error));
    }
    let (typed, ()) = tokio::join!(eyes.set_text(KEY, "a"), phone.refuse("gone"));
    assert_eq!(typed, Err(EyesError::Gone));
    for code in ["disabled", "numbers_only", "paste_only", "refused"] {
        let (typed, ()) = tokio::join!(eyes.set_text(KEY, "secret"), phone.refuse(code));
        assert!(matches!(typed, Err(EyesError::FieldRefused(_))), "{code}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_app_that_hangs_costs_two_and_a_half_seconds_and_nothing_else() {
    let (mut phone, eyes) = rig();
    let begin = Instant::now();
    assert_eq!(eyes.read().await, Err(EyesError::NotResponding));
    let took = begin.elapsed();
    assert!(took >= PATIENCE && took < PATIENCE + Duration::from_millis(50));

    // The answer comes after all, right before the one to the next question.
    let (late, _) = phone.asked().await;
    phone.is_taken_back(&late).await;
    let next = async {
        let (packet, _) = phone.asked().await;
        assert_ne!(packet.seq, late.seq);
        phone.say(late.event, late.seq, EXAMPLE).await;
        let empty = r#"{"reading":8,"width":2,"height":1,"complete":true,"nodes":[]}"#;
        phone.say(packet.event, packet.seq, empty).await;
    };
    let (tree, ()) = tokio::join!(eyes.read(), next);
    assert!(tree.unwrap().nodes.is_empty(), "its own answer");
}

/// The phone may still be waiting for an app. Then it must not type, press or turn any more.
#[tokio::test(start_paused = true)]
async fn whoever_stops_waiting_takes_the_question_back() {
    type Ask = fn(Arc<AndroidEyes>) -> BoxFuture<'static, bool>;
    let asks: [Ask; 5] = [
        |eyes| Box::pin(async move { eyes.read().await.is_ok() }),
        |eyes| Box::pin(async move { eyes.set_text(KEY, "late").await.is_ok() }),
        |eyes| Box::pin(async move { eyes.select(KEY, true).await.is_ok() }),
        |eyes| Box::pin(async move { eyes.submit(None).await.is_ok() }),
        |eyes| Box::pin(async move { eyes.turn(true).await.is_ok() }),
    ];
    let (mut phone, eyes) = rig();
    for ask in asks {
        let waiting = tokio::spawn(ask(eyes.clone()));
        let (question, _) = phone.asked().await;
        waiting.abort();
        assert!(waiting.await.unwrap_err().is_cancelled());
        phone.is_taken_back(&question).await;
        phone.say(question.event, question.seq, EXAMPLE).await;
    }
    // One that was answered is over.
    let (tree, _) = tokio::join!(eyes.read(), phone.answer(EXAMPLE));
    assert!(tree.is_ok());
    let more = timeout(Duration::from_secs(1), phone.heard()).await;
    assert!(more.is_err(), "{more:?}");
}

#[tokio::test(start_paused = true)]
async fn an_answer_that_makes_no_sense_is_an_error_and_not_the_end() {
    let (mut phone, eyes) = rig();
    for body in [
        "",
        "{\"reading\":7,\"nodes\":[",
        "[]",
        r#"{"reading":1,"width":0,"height":0,"complete":true,"nodes":[]}"#,
        r#"{"reading":1,"width":1,"height":1,"complete":true,"nodes":[{"parent":0,"label":"Diary"}]}"#,
        r#"{"reading":1,"width":1,"height":1,"complete":true,"nodes":[{"role":"Diary"}]}"#,
    ] {
        let (tree, _) = tokio::join!(eyes.read(), phone.answer(body));
        let Err(EyesError::Failed(why)) = tree else {
            panic!("{body}: {tree:?}");
        };
        assert!(!why.contains("Diary"), "words of the screen in an error");
    }
    let (tree, _) = tokio::join!(eyes.read(), phone.answer(EXAMPLE));
    assert!(tree.is_ok());
}

#[tokio::test(start_paused = true)]
async fn a_phone_that_hangs_up_is_not_waited_for() {
    let (mut phone, eyes) = rig();
    let begin = Instant::now();
    let hang_up = async {
        phone.asked().await;
        drop(phone);
    };
    let (tree, ()) = tokio::join!(eyes.read(), hang_up);
    assert_eq!(tree, Err(EyesError::NotConnected));
    eyes.0.lost().await;
    assert!(begin.elapsed() < PATIENCE);
    assert_eq!(eyes.mark().await, Err(EyesError::NotConnected));
    assert_eq!(eyes.set_text(KEY, "a").await, Err(EyesError::NotConnected));
    eyes.rest().await;
}

#[tokio::test(start_paused = true)]
async fn an_answer_may_have_many_megabytes() {
    let (mut phone, eyes) = rig();
    let node = json!({ "label": "字".repeat(1000), "box": [0, 0, 1, 1] });
    let nodes = vec![node; 5000];
    let body = json!({ "reading": 1, "width": 1, "height": 1, "complete": true, "nodes": nodes });
    let body = body.to_string();
    assert!(body.len() > 15_000_000);
    let (tree, _) = tokio::join!(eyes.read(), phone.answer(&body));
    assert_eq!(tree.unwrap().nodes.len(), 5000);
}

#[tokio::test(start_paused = true)]
async fn typing_says_what_the_field_holds_then() {
    let (mut phone, eyes) = rig();
    let text = "你好 👋\nhttps://example.com/?a=\"b\"";
    for (body, typed) in [
        (json!({ "held": text }), Typed::Same),
        (json!({ "held": "你好" }), Typed::Differs("你好".into())),
        (json!({ "held": "" }), Typed::Differs(String::new())),
        (json!({}), Typed::Unknown),
    ] {
        let body = body.to_string();
        let (done, asked) = tokio::join!(eyes.set_text(KEY, text), phone.answer(&body));
        assert_eq!(done, Ok(typed));
        let with = json!({ "reading": 7, "index": 3, "text": text });
        assert_eq!(asked, (tree::SET_TEXT, with));
    }
}

#[tokio::test(start_paused = true)]
async fn what_the_phone_would_not_take_is_never_sent() {
    let (mut phone, eyes) = rig();
    let long = "a".repeat(LONGEST_REQUEST);
    let typed = eyes.set_text(KEY, &long).await;
    assert_eq!(typed, Err(TOO_LONG));
    let typed = eyes.type_text(KEY, "a").await;
    assert_eq!(typed, Err(EyesError::Unsupported));
    let heard = timeout(Duration::from_secs(1), phone.asked()).await;
    assert!(heard.is_err());
}

#[tokio::test(start_paused = true)]
async fn return_is_pressed_in_one_field_or_where_the_cursor_is() {
    let (mut phone, eyes) = rig();
    let (done, asked) = tokio::join!(eyes.submit(Some(KEY)), phone.answer("{}"));
    assert_eq!(done, Ok(()));
    assert_eq!(asked, (tree::SUBMIT, json!({ "reading": 7, "index": 3 })));
    let (done, asked) = tokio::join!(eyes.submit(None), phone.answer("{}"));
    assert_eq!(done, Ok(()));
    assert_eq!(asked, (tree::SUBMIT, json!({})));
    let (done, ()) = tokio::join!(eyes.submit(None), phone.refuse("no_focus"));
    assert!(matches!(done, Err(EyesError::FieldRefused(_))));
}

#[tokio::test(start_paused = true)]
async fn before_a_paste_the_phone_is_told_where_it_goes() {
    let (mut phone, eyes) = rig();
    for all in [true, false] {
        let (done, asked) = tokio::join!(eyes.select(KEY, all), phone.answer("{}"));
        assert_eq!(done, Ok(true));
        let with = json!({ "reading": 7, "index": 3, "all": all });
        assert_eq!(asked, (tree::SELECT, with));
    }
    let (done, ()) = tokio::join!(eyes.select(KEY, true), phone.refuse("refused"));
    assert_eq!(done, Ok(false), "a paste still goes into this field");
    for code in ["no_focus", "disabled", "no_field"] {
        let (done, ()) = tokio::join!(eyes.select(KEY, false), phone.refuse(code));
        assert!(matches!(done, Err(EyesError::FieldRefused(_))), "{code}");
    }
}

#[tokio::test(start_paused = true)]
async fn turning_gives_what_the_phone_shows() {
    let (mut phone, eyes) = rig();
    for shown in [true, false] {
        let body = json!({ "landscape": shown }).to_string();
        let (turned, asked) = tokio::join!(eyes.turn(true), phone.answer(&body));
        assert_eq!(turned, Ok(shown));
        assert_eq!(asked, (tree::TURN, json!({ "landscape": true })));
    }
}

#[tokio::test(start_paused = true)]
async fn letting_go_tells_the_phone_and_ends_in_any_case() {
    let (mut phone, eyes) = rig();
    let ((), asked) = tokio::join!(eyes.rest(), phone.answer("{}"));
    assert_eq!(asked.0, tree::REST);
    let begin = Instant::now();
    eyes.close().await;
    assert!(begin.elapsed() < PATIENCE + Duration::from_millis(50));
    let (packet, _) = phone.asked().await;
    assert_eq!(packet.event, tree::REST);
}

/// The names in the constants of an enum, in lower case.
fn names(java: &str) -> Vec<String> {
    let body = java.split_once("enum ").unwrap().1.split_once('{').unwrap();
    let body = body.1.split_once(';').unwrap().0;
    let words = body.lines().filter(|line| !line.contains("/**"));
    let words: String = words.collect();
    let names = words.split(',').map(|name| name.trim().to_lowercase());
    names.collect()
}

#[test]
fn both_sides_know_the_same_words() {
    let roles = names(include_str!("../../../android/src/agentmobile/Role.java"));
    assert_eq!(roles.len(), 16);
    for role in roles {
        let known: Result<Role, _> = serde_json::from_value(json!(role));
        assert!(known.is_ok(), "{role}");
    }
    let fields = names(include_str!("../../../android/src/agentmobile/Field.java"));
    assert_eq!(fields.len(), 3);
    for name in fields {
        assert!(field(&name).is_some(), "{name}");
    }

    let errors = include_str!("../../../android/src/agentmobile/TreeError.java");
    let codes = errors.lines().filter(|line| line.contains("String "));
    let codes: Vec<_> = codes.filter_map(|line| line.split('"').nth(1)).collect();
    assert_eq!(codes.len(), 11);
    for code in codes {
        let error = problem(json!({ "error": code }).to_string().as_bytes());
        let unknown = matches!(&error, EyesError::Failed(why) if why.contains("cannot"));
        assert_eq!(unknown, code == "failed", "{code}: {error}");
    }

    let events = include_str!("../../../android/src/agentmobile/TreeMessage.java");
    for (name, number) in [
        ("ERROR", tree::ERROR),
        ("READ", tree::READ),
        ("MARK", tree::MARK),
        ("SETTLED", tree::SETTLED),
        ("SET_TEXT", tree::SET_TEXT),
        ("SUBMIT", tree::SUBMIT),
        ("TURN", tree::TURN),
        ("REST", tree::REST),
        ("SELECT", tree::SELECT),
        ("CANCEL", tree::CANCEL),
    ] {
        let line = format!("static final byte {name} = {number};");
        assert!(events.contains(&line), "{line}");
    }
}
