//! The order in which the phone and the app hear of things. tests/simulate.rs has the rest.

use std::time::Duration;

use mirror_input::{
    ControlEvent, ControlSession, InputError, Mark, NodeKey, Seen, SimPhone, Tree, Typed,
    Unsupported,
};
use tokio::time::{sleep, timeout};

use super::rig::Heard::{Cancel, Down, Key, Move, Up};
use super::rig::{FRAME, Rig};
use super::sample::Page;
use super::sight::{Lane, Sight};
use super::*;

const MIDDLE: Point = (0.5, 0.5);

struct Stage {
    rig: Rig,
    desk: Desk,
    out: mpsc::UnboundedReceiver<Event>,
}

impl Stage {
    async fn new() -> Self {
        let rig = Rig::new().await;
        let (tx, out) = mpsc::unbounded_channel();
        let mut desk = Desk::new(tx);
        desk.set_frame(FRAME.0, FRAME.1);
        Self { rig, desk, out }
    }

    fn start(&mut self, grant: u64) {
        self.start_with(grant, self.rig.reach());
    }

    fn start_with(&mut self, grant: u64, reach: Reach) {
        let input = self.rig.session.input();
        self.desk.start(grant, Level::Act, input, reach);
    }

    /// With a phone that takes this long between the reading and the tap.
    fn start_slow(&mut self, grant: u64, hesitates: Duration) {
        let eyes = Arc::new(Sight::new(Arc::new(Hesitant(hesitates)), Lane::default()));
        let reach = self.rig.reach();
        self.start_with(grant, Reach { eyes, ..reach });
    }

    /// The picture of the phone on its side has come.
    fn show_landscape(&mut self, turn: u32) {
        let (w, h) = FRAME;
        self.rig.session.input().set_frame(h, w);
        self.desk.set_frame(h, w);
        self.desk.set_turn(turn);
    }

    fn call(&mut self, id: u64, grant: u64, tool: &str, args: Value) {
        let tool = tool.into();
        let call = Call {
            id,
            grant,
            tool,
            args,
        };
        self.desk.call(call, None);
    }

    fn tap(&mut self, id: u64, grant: u64) {
        self.call(
            id,
            grant,
            "tap",
            json!({"at": {"observation_id": "o1", "x": 0.5, "y": 0.5}}),
        );
    }

    fn hold(&mut self, id: u64, grant: u64) {
        let args = json!({"at": {"observation_id": "o1", "x": 0.5, "y": 0.5}, "hold_ms": 4000});
        self.call(id, grant, "long_press", args);
    }

    /// Lets the desk work for a while, as the loop of the app does.
    async fn work(&mut self, ms: u64) {
        let forever = async {
            loop {
                tokio::select! {
                    biased;
                    Some(event) = self.rig.events.recv() => {
                        let ControlEvent::AgentRevoked(grant) = event else {
                            panic!("{event:?}");
                        };
                        self.desk.revoked(grant);
                    }
                    update = self.desk.next() => self.desk.on_update(update),
                }
            }
        };
        let forever: Result<(), _> = timeout(Duration::from_millis(ms), forever).await;
        assert!(forever.is_err());
    }

    /// What the app has heard since the last time, in short.
    fn told(&mut self) -> Vec<String> {
        let events = std::iter::from_fn(|| self.out.try_recv().ok());
        let short = |event| match event {
            Event::OutsideTouch { phase, .. } => format!("{phase:?}"),
            Event::AgentRevoked { grant } => format!("revoked {grant}"),
            Event::AgentResult { id, error, .. } => {
                let code = error.map_or("ok".into(), |error| error.code);
                format!("{id} {code}")
            }
            other => panic!("{other:?}"),
        };
        events.map(short).collect()
    }
}

#[tokio::test(start_paused = true)]
async fn the_finger_of_the_agent_is_up_before_the_person_touches() {
    let mut stage = Stage::new().await;
    stage.start(7);
    stage.hold(1, 7);
    stage.tap(2, 7);
    stage.work(100).await;
    let person = stage.rig.session.input();
    person.touch(TouchPhase::Down, 0.1, 0.2);
    person.touch(TouchPhase::Up, 0.1, 0.2);
    stage.work(5000).await;
    let heard = [Down(MIDDLE, 0), Cancel, Down((0.1, 0.2), 0), Up((0.1, 0.2))];
    assert_eq!(stage.rig.droid.heard(), heard);
    let told = [
        "Down",
        "Cancel",
        "revoked 7",
        "1 HUMAN_TAKEOVER",
        "2 HUMAN_TAKEOVER",
    ];
    assert_eq!(stage.told(), told);
}

/// The answer to a touch may overtake the news that a person took over.
#[tokio::test(start_paused = true)]
async fn a_call_that_hears_of_the_person_first_still_answers_last() {
    let mut stage = Stage::new().await;
    stage.start(7);
    stage.hold(1, 7);
    stage.work(100).await;
    stage.rig.session.input().touch(TouchPhase::Down, 0.1, 0.2);
    // Only the call is listened to.
    while stage.desk.running.is_some() {
        let update = stage.desk.next().await;
        stage.desk.on_update(update);
    }
    let told = ["Down", "Cancel", "revoked 7", "1 HUMAN_TAKEOVER"];
    assert_eq!(stage.told(), told);
    stage.work(100).await;
    assert_eq!(stage.told(), [] as [&str; 0], "said once");
}

/// A person touches when the call has its answer and nobody has heard it yet.
#[tokio::test(start_paused = true)]
async fn nothing_that_was_read_gets_out_after_a_person_came() {
    for (tool, args) in [
        ("observe", json!({})),
        ("tap_text", json!({"text": "Demo"})),
        ("tap_text", json!({"text": "Nobody"})),
    ] {
        let mut stage = Stage::new().await;
        let phone = SimPhone::new("platform=android".parse().unwrap());
        let eyes = Arc::new(Sight::new(Arc::new(phone), Lane::default()));
        let reach = Reach {
            eyes,
            ..stage.rig.reach()
        };
        let input = stage.rig.session.input();
        stage.desk.start(7, Level::Act, input.clone(), reach);
        stage.call(1, 7, tool, args);
        let outcome = loop {
            match stage.desk.next().await {
                Update::End(outcome) => break outcome,
                touch => stage.desk.on_update(touch),
            }
        };
        input.touch(TouchPhase::Down, 0.1, 0.2);
        stage.desk.on_update(Update::End(outcome));
        let told = stage.told();
        let end = &told[told.len() - 2..];
        assert_eq!(end, ["revoked 7", "1 HUMAN_TAKEOVER"], "{tool}");
    }
}

/// The screen is read at once, and then it takes this long until a tap may follow.
struct Hesitant(Duration);

impl Eyes for Hesitant {
    fn open(&self) -> Seen<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn read(&self) -> Seen<'_, Tree> {
        let mut page = Page::new();
        page.button("Delete", 0.8);
        Box::pin(async move { Ok(page.0) })
    }
    fn mark(&self) -> Seen<'_, Mark> {
        Box::pin(async {
            sleep(self.0).await;
            Ok(Mark::default())
        })
    }
    fn settled(&self, _: Mark) -> Seen<'_, Tree> {
        self.read()
    }
    fn set_text<'a>(&'a self, field: NodeKey, text: &'a str) -> Seen<'a, Typed> {
        Unsupported.set_text(field, text)
    }
    fn type_text<'a>(&'a self, field: NodeKey, text: &'a str) -> Seen<'a, Typed> {
        Unsupported.type_text(field, text)
    }
    fn submit(&self, field: Option<NodeKey>) -> Seen<'_, ()> {
        Unsupported.submit(field)
    }
    fn turn(&self, landscape: bool) -> Seen<'_, bool> {
        Unsupported.turn(landscape)
    }
    fn rest(&self) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async {})
    }
    fn close(&self) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async {})
    }
}

#[tokio::test(start_paused = true)]
async fn a_call_that_ends_between_the_reading_and_the_tap_never_taps() {
    type End = fn(&mut Stage);
    let ends: [(End, &str); 4] = [
        (
            |stage| {
                let person = stage.rig.session.input();
                person.button(mirror_input::Button::Home);
            },
            "1 HUMAN_TAKEOVER",
        ),
        (
            |stage| stage.call(2, 7, "cancel", json!({"id": 1})),
            "1 CANCELLED",
        ),
        (|stage| stage.desk.stop(), "1 HUMAN_TAKEOVER"),
        (|stage| stage.desk.disconnected(), "1 PHONE_NOT_READY"),
    ];
    for (end, expected) in ends {
        let mut stage = Stage::new().await;
        stage.start_slow(7, Duration::from_secs(1));
        stage.tap(1, 7);
        stage.work(500).await;
        end(&mut stage);
        stage.work(3000).await;
        assert!(stage.told().iter().any(|one| one == expected), "{expected}");
        let heard = stage.rig.droid.heard();
        let touches = heard.iter().filter(|one| !matches!(one, Key(_)));
        assert_eq!(touches.count(), 0, "{expected}: {heard:?}");
    }
}

/// The controls were read before the phone turned, and the picture is of afterwards. An Android
/// phone would take that finger: it goes by the picture that it shows now.
#[tokio::test(start_paused = true)]
async fn a_finger_never_goes_to_where_a_control_was_before_the_phone_turned() {
    let calls = [
        ("tap_text", json!({"text": "Delete"})),
        ("tap", json!({"at": "Delete"})),
        ("long_press", json!({"at": "Delete"})),
        (
            "swipe",
            json!({"from": "Delete", "to": {"observation_id": "o1", "x": 0.5, "y": 0.1}}),
        ),
    ];
    for (tool, args) in calls {
        let mut stage = Stage::new().await;
        stage.start_slow(7, Duration::from_secs(1));
        stage.call(1, 7, tool, args);
        stage.work(500).await;
        stage.show_landscape(4);
        stage.work(4000).await;
        assert_eq!(stage.told(), ["1 PHONE_NOT_READY"], "{tool}");
        assert_eq!(stage.rig.droid.heard(), [], "{tool}");
    }
}

/// The app gives a call up after 58 s, and half a drawing cannot be taken back.
#[tokio::test(start_paused = true)]
async fn a_drawing_that_would_not_be_finished_in_time_is_not_begun() {
    // 42 s of it.
    let lines = "H1 H0 ".repeat(31);
    let args = json!({
        "path": format!("M0 0 {lines}"), "view_box": [0, 0, 1, 1], "frame": [0.0, 0.2, 1.0, 0.7],
    });
    for (reading, expected) in [(7, "1 ok"), (30, "1 TIMEOUT")] {
        let mut stage = Stage::new().await;
        stage.start_slow(7, Duration::from_secs(reading));
        stage.call(1, 7, "draw", args.clone());
        stage.work(60_000).await;
        assert_eq!(stage.told().last().unwrap(), expected, "{reading}");
        let is_drawn = !stage.rig.droid.heard().is_empty();
        assert_eq!(is_drawn, expected == "1 ok", "{reading}");
    }
}

/// Lifting the finger over a slow link can take longer than a person needs to press Continue.
#[tokio::test(start_paused = true)]
async fn late_news_of_a_takeover_does_not_end_the_next_grant() {
    let mut stage = Stage::new().await;
    stage.start(7);
    stage.hold(1, 7);
    stage.work(100).await;
    let person = stage.rig.session.input();
    person.touch(TouchPhase::Down, 0.1, 0.2);
    person.touch(TouchPhase::Up, 0.1, 0.2);
    // Nobody has written anything of that to the phone yet.
    stage.start(8);
    stage.tap(2, 8);
    stage.work(1500).await;
    let told = ["Down", "Cancel", "1 HUMAN_TAKEOVER", "Down", "Up", "2 ok"];
    assert_eq!(stage.told(), told);
}

#[tokio::test(start_paused = true)]
async fn what_is_left_of_an_old_call_does_not_end_the_new_grant() {
    let mut stage = Stage::new().await;
    stage.start(7);
    stage.hold(1, 7);
    stage.work(100).await;
    stage.rig.session.input().touch(TouchPhase::Down, 0.1, 0.2);
    stage.rig.session.input().touch(TouchPhase::Up, 0.1, 0.2);
    // The call has ended by itself, and nobody has listened yet.
    sleep(Duration::from_secs(5)).await;
    let event = stage.rig.events.recv().await;
    assert!(matches!(event, Some(ControlEvent::AgentRevoked(_))));
    stage.start(8);
    stage.tap(2, 8);
    stage.work(1500).await;
    let told = ["Down", "Cancel", "1 HUMAN_TAKEOVER", "Down", "Up", "2 ok"];
    assert_eq!(stage.told(), told);
}

/// A call hears of its end a moment after the next grant has begun.
#[tokio::test(start_paused = true)]
async fn a_call_of_the_last_grant_reaches_the_phone_no_more() {
    let mut stage = Stage::new().await;
    stage.start(7);
    let of_the_call = stage.desk.grant.as_ref().unwrap().input.clone();
    stage.start(8);
    let late = of_the_call.agent_touch(TouchPhase::Down, 0.5, 0.5).await;
    assert_eq!(late, Err(InputError::Revoked));
    stage.tap(1, 8);
    stage.work(200).await;
    assert_eq!(stage.rig.droid.heard(), [Down(MIDDLE, 0), Up(MIDDLE)]);
}

#[tokio::test(start_paused = true)]
async fn the_next_call_starts_after_the_cancelled_one_let_go() {
    let mut stage = Stage::new().await;
    stage.start(7);
    stage.hold(1, 7);
    stage.tap(2, 7);
    stage.work(100).await;
    stage.call(3, 7, "cancel", json!({"id": 1}));
    stage.work(1500).await;
    let heard = [Down(MIDDLE, 0), Cancel, Down(MIDDLE, 0), Up(MIDDLE)];
    assert_eq!(stage.rig.droid.heard(), heard);
    let told = [
        "Down",
        "Cancel",
        "1 CANCELLED",
        "3 ok",
        "Down",
        "Up",
        "2 ok",
    ];
    assert_eq!(stage.told(), told);
}

/// An iPhone has no key for the app switcher. It is Home twice, which takes a while.
#[tokio::test(start_paused = true)]
async fn a_cancelled_press_does_not_go_on() {
    let mut stage = Stage::new().await;
    let (tx, events) = mpsc::unbounded_channel();
    stage.rig.session = ControlSession::simulated(tx);
    stage.rig.events = events;
    while stage.rig.events.recv().await != Some(ControlEvent::Ready) {}
    stage.start(7);
    stage.call(1, 7, "press", json!({"key": "app_switcher"}));
    stage.call(2, 7, "press", json!({"key": "volume_up"}));
    stage.work(20).await;
    stage.call(3, 7, "cancel", json!({"id": 1}));
    // No longer than the volume button takes by itself, and the look at what it did.
    stage.work(900).await;
    assert_eq!(stage.told(), ["1 CANCELLED", "3 ok", "2 ok"]);
}

#[tokio::test(start_paused = true)]
async fn a_dropped_desk_lifts_the_finger() {
    let mut stage = Stage::new().await;
    stage.start(7);
    stage.hold(1, 7);
    stage.work(100).await;
    stage.desk = Desk::new(mpsc::unbounded_channel().0);
    sleep(Duration::from_millis(100)).await;
    assert_eq!(stage.rig.droid.heard(), [Down(MIDDLE, 0), Cancel]);
}

#[tokio::test(start_paused = true)]
async fn touches_are_aimed_at_the_picture_that_is_shown() {
    let mut stage = Stage::new().await;
    stage.desk.set_turn(3);
    stage.start(7);
    stage.tap(1, 7);
    stage.work(1200).await;
    stage.desk.set_turn(4);
    stage.tap(2, 7);
    stage.work(1200).await;
    let up = Up(MIDDLE);
    assert_eq!(
        stage.rig.droid.heard(),
        [Down(MIDDLE, 3), up, Down(MIDDLE, 4), up]
    );
}

#[tokio::test(start_paused = true)]
async fn an_android_phone_goes_back() {
    let mut stage = Stage::new().await;
    stage.start(7);
    stage.call(1, 7, "press", json!({"key": "back"}));
    stage.work(1200).await;
    assert_eq!(stage.told(), ["1 ok"]);
    assert_eq!(stage.rig.droid.heard(), [Key(4)]);
}

#[tokio::test(start_paused = true)]
async fn a_picture_that_changes_its_size_cuts_the_gesture_short() {
    let mut stage = Stage::new().await;
    stage.start(7);
    let at = |y: f64| json!({"observation_id": "o1", "x": 0.5, "y": y});
    let args = json!({"from": at(0.9), "to": at(0.1)});
    stage.call(1, 7, "swipe", args);
    stage.work(100).await;
    stage.rig.session.input().set_frame(FRAME.1, FRAME.0);
    stage.work(500).await;
    assert_eq!(stage.told().last().unwrap(), "1 UNKNOWN_OUTCOME");
    let heard = stage.rig.droid.heard();
    assert!(matches!(heard[..], [.., Move(_), Cancel]), "{heard:?}");
}

#[tokio::test(start_paused = true)]
async fn a_stretched_drawing_says_which_view_box_would_fit() {
    let mut stage = Stage::new().await;
    stage.start(7);
    let mut text = async |frame: [f64; 4]| {
        let args = json!({"path": "M0 0 L9 9", "view_box": [0, 0, 100, 100], "frame": frame});
        stage.call(1, 7, "draw", args);
        stage.work(3000).await;
        while let Ok(event) = stage.out.try_recv() {
            if let Event::AgentResult { text, .. } = event {
                return text.unwrap();
            }
        }
        panic!("no result")
    };
    // This phone is twice as high as wide.
    let exact = text([0.0, 0.0, 1.0, 0.5]).await;
    assert!(exact.starts_with("Drew 1 stroke. "), "{exact}");
    assert!(!exact.contains("stretched"), "{exact}");
    let stretched = text([0.0, 0.0, 1.0, 1.0]).await;
    assert!(stretched.contains("2.00 times"), "{stretched}");
    assert!(stretched.contains("[0, 0, 100, 200]"), "{stretched}");
}
