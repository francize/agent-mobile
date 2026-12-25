//! The session against a transport in memory and a paused clock, then once over real WebRTC.
use super::*;
use crate::testing::{FakePhone, FakeWire, Fault, Input, Medium, frame};
use Phase::{Cancel, Down, Move, Up};
use serde_json::json;
use std::sync::{Arc, atomic::Ordering};
use tokio::{sync::mpsc, task::JoinHandle, time::sleep};

const SIZE: (u32, u32) = (488, 1056);
const TICK: Duration = Duration::from_millis(1);

struct Rig {
    control: mpsc::Sender<Control>,
    service: mpsc::Sender<Inbound>,
    lost: mpsc::Sender<&'static str>,
    _refresh: mpsc::Sender<()>,
    video: mpsc::Sender<VideoFrame>,
    events: UnboundedReceiver<Event>,
    phone: FakePhone,
    wire: Arc<FakeWire>,
    session: JoinHandle<()>,
}

impl Rig {
    /// Linked, but the service has not said `session.created`.
    fn linked(phone: FakePhone) -> Self {
        let (control, controls) = mpsc::channel(32);
        let (service, inbound) = mpsc::channel(32);
        let (lost, losses) = mpsc::channel(1);
        let (refresh, requests) = mpsc::channel(1);
        let (video, frames) = mpsc::channel(4);
        let (sender, events) = unbounded_channel();
        let wire = Arc::new(FakeWire::default());
        let link = Link {
            wire: wire.clone(),
            inbound,
            lost: losses,
            refresh: requests,
        };
        let session = drive(
            async { Ok(link) },
            SIZE,
            phone.clone(),
            controls,
            frames,
            loopback::microphone(),
            sender,
        );
        Self {
            control,
            service,
            lost,
            _refresh: refresh,
            video,
            events,
            phone,
            wire,
            session: tokio::spawn(session),
        }
    }

    /// Ready, with the events so far taken.
    async fn ready_with(phone: FakePhone) -> Self {
        let mut rig = Self::linked(phone);
        sleep(TICK).await;
        assert_eq!(rig.events(), [Event::Streaming, Event::KeyframeNeeded]);
        rig.say(json!({"type": "session.created"})).await;
        assert_eq!(rig.events(), [Event::Ready, Event::KeyframeNeeded]);
        rig
    }

    async fn ready() -> Self {
        Self::ready_with(FakePhone::default()).await
    }

    /// The service speaks. Returns once the session has had a moment to react.
    async fn say(&self, message: Value) {
        self.post(message);
        sleep(TICK).await;
    }

    fn post(&self, message: Value) {
        let message = (Instant::now(), message.to_string());
        self.service.try_send(message).unwrap();
    }

    fn post_batch(&self, commands: &[(&str, Value)]) {
        self.post(batch(commands));
    }

    async fn order(&self, control: Control) {
        self.control.send(control).await.unwrap();
        sleep(TICK).await;
    }

    /// Everything the session reported since the last look, without levels.
    fn events(&mut self) -> Vec<Event> {
        std::iter::from_fn(|| self.events.try_recv().ok())
            .filter(|event| !matches!(event, Event::Level(_)))
            .collect()
    }

    /// As `events`, but the agent's finger is left out.
    fn news(&mut self) -> Vec<Event> {
        let mut events = self.events();
        events.retain(|event| !matches!(event, Event::Touch { .. }));
        events
    }

    /// Messages to the service since the last look.
    fn sent(&self) -> Vec<Value> {
        let texts = std::mem::take(&mut *self.wire.texts.lock().unwrap());
        texts
            .iter()
            .map(|text| serde_json::from_str(text).unwrap())
            .collect()
    }

    /// Command results since the last look, as (id, code or "ok").
    fn results(&self) -> Vec<(String, String)> {
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let result = |result: &Value| {
            assert!(result["timestamp"].is_f64());
            let ok = result["status"] == "succeeded";
            assert_eq!(result["code"].is_null(), ok);
            let code = if ok {
                "ok".into()
            } else {
                text(&result["code"])
            };
            (text(&result["command_id"]), code)
        };
        self.sent()
            .iter()
            .filter(|message| message["type"] == "computer.command.results")
            .flat_map(|message| message["results"].as_array().unwrap().iter().map(result))
            .collect()
    }

    /// Runs one batch to its end.
    async fn run(&self, commands: &[(&str, Value)]) -> Vec<(String, String)> {
        self.post_batch(commands);
        loop {
            sleep(TICK).await;
            let results = self.results();
            if !results.is_empty() {
                return results;
            }
        }
    }

    async fn works(&self, id: &str) {
        let before = self.phone.inputs().len();
        assert_eq!(self.run(&[(id, click())]).await, pairs(&[(id, "ok")]));
        assert_eq!(self.phone.inputs().len(), before + 2);
    }

    /// Waits for the end. `Closed` must come last and once.
    async fn closed(mut self) -> (Vec<Event>, Option<ErrorCode>) {
        self.session.await.unwrap();
        assert_eq!(*self.wire.closed.lock().unwrap(), 1);
        let mut events = Vec::new();
        while let Some(event) = self.events.recv().await {
            events.push(event);
        }
        let Some(Event::Closed { error }) = events.pop() else {
            panic!("the last event is not Closed");
        };
        let more = events
            .iter()
            .any(|event| matches!(event, Event::Closed { .. }));
        assert!(!more);
        (events, error.map(|(code, _)| code))
    }
}

fn batch(commands: &[(&str, Value)]) -> Value {
    let update = |(id, command): &(&str, Value)| json!({"command_id": id, "op": "ready", "command": command});
    let updates: Vec<_> = commands.iter().map(update).collect();
    json!({"type": "computer.commands", "updates": updates})
}

fn click() -> Value {
    json!({"type": "computer.click"})
}

fn hold(ms: u64) -> Value {
    json!({"type": "computer.long_press", "ms": ms})
}

fn unsupported() -> Value {
    json!({"type": "computer.launch_app", "app": "demo"})
}

fn pairs(results: &[(&str, &str)]) -> Vec<(String, String)> {
    let pair = |(id, code): &(&str, &str)| (id.to_string(), code.to_string());
    results.iter().map(pair).collect()
}

fn act(name: ActionName, status: ActionStatus) -> Event {
    Event::Action { name, status }
}

use ActionStatus::{Done, Skipped, Started};

// Start and end

/// The service may hold back `session.created` until it has seen the screen.
#[tokio::test(start_paused = true)]
async fn the_screen_is_sent_as_soon_as_the_connection_is_up() {
    let mut rig = Rig::linked(FakePhone::default());
    sleep(TICK).await;
    assert_eq!(rig.events(), [Event::Streaming, Event::KeyframeNeeded]);
    rig.video.send(frame(33, true, 1)).await.unwrap();
    sleep(TICK).await;
    assert_eq!(rig.wire.video.lock().unwrap().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn controls_given_while_connecting_are_applied_once_ready() {
    let mut rig = Rig::linked(FakePhone::default());
    rig.order(Control::Text("first".into())).await;
    rig.order(Control::Text("second".into())).await;
    rig.order(Control::Pause).await;
    rig.video.send(frame(33, true, 1)).await.unwrap();
    rig.post_batch(&[("early", click())]);
    sleep(TICK).await;
    assert_eq!(rig.results(), pairs(&[("early", "cancelled")]));
    assert_eq!(rig.events(), [Event::Streaming, Event::KeyframeNeeded]);

    rig.say(json!({"type": "session.created"})).await;
    rig.video.send(frame(66, true, 2)).await.unwrap();
    sleep(TICK).await;
    assert_eq!(rig.events(), [Event::Ready, Event::Paused]);
    let texts: Vec<_> = rig.sent().iter().map(|m| m["text"].clone()).collect();
    assert_eq!(texts, ["first", "second"]);
    assert!(rig.wire.video.lock().unwrap().is_empty());
    assert!(rig.phone.inputs().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_repeated_session_created_changes_nothing() {
    let mut rig = Rig::ready().await;
    rig.order(Control::Pause).await;
    rig.events();
    rig.say(json!({"type": "session.created"})).await;
    assert_eq!(rig.events(), []);
}

#[tokio::test(start_paused = true)]
async fn a_service_that_never_starts_is_given_up() {
    let rig = Rig::linked(FakePhone::default());
    let began = Instant::now();
    let (events, error) = rig.closed().await;
    assert_eq!(events, [Event::Streaming, Event::KeyframeNeeded]);
    assert_eq!(error, Some(ErrorCode::Service));
    assert_eq!(began.elapsed(), READY_TIMEOUT);
}

#[tokio::test(start_paused = true)]
async fn connecting_can_fail_or_be_stopped() {
    let attempt = async |link: Result<(), Failure>, stop: bool| {
        let (control, controls) = mpsc::channel(4);
        let (_video, frames) = mpsc::channel(1);
        let (sender, mut events) = unbounded_channel();
        control.send(Control::Text("hi".into())).await.unwrap();
        if stop {
            control.send(Control::Stop).await.unwrap();
        }
        let link = async {
            sleep(Duration::from_secs(5)).await;
            Err(link.unwrap_err())
        };
        let phone = FakePhone::default();
        let mic = loopback::microphone();
        drive(link, SIZE, phone, controls, frames, mic, sender).await;
        let last = events.recv().await;
        assert_eq!(events.recv().await, None);
        last
    };
    let refused = || Err(Failure::new(ErrorCode::NotAllowed, "HTTP 403"));
    let error = Some((ErrorCode::NotAllowed, "HTTP 403".to_owned()));
    assert_eq!(
        attempt(refused(), false).await,
        Some(Event::Closed { error })
    );
    let stopped = Some(Event::Closed { error: None });
    assert_eq!(attempt(refused(), true).await, stopped);
}

#[tokio::test(start_paused = true)]
async fn stop_and_a_lost_owner_lift_the_finger_and_end_without_error() {
    for by_control in [true, false] {
        let mut rig = Rig::ready().await;
        rig.post_batch(&[("a", hold(3000)), ("b", click())]);
        sleep(Duration::from_millis(100)).await;
        if by_control {
            rig.control.send(Control::Stop).await.unwrap();
        } else {
            rig.control = mpsc::channel(1).0;
        }
        let (phone, wire) = (rig.phone.clone(), rig.wire.clone());
        let (_, error) = rig.closed().await;
        assert_eq!(error, None);
        assert_eq!(phone.phases(), [Down, Cancel]);
        // The results are not lost on the way out.
        let last: Value = serde_json::from_str(wire.texts.lock().unwrap().last().unwrap()).unwrap();
        assert_eq!(last["results"].as_array().unwrap().len(), 2);
    }
}

#[tokio::test(start_paused = true)]
async fn a_lost_transport_lifts_the_finger() {
    let rig = Rig::ready().await;
    rig.post_batch(&[("a", hold(3000))]);
    sleep(Duration::from_millis(100)).await;
    let phone = rig.phone.clone();
    let began = Instant::now();
    rig.lost.send("connection lost").await.unwrap();
    assert_eq!(rig.closed().await.1, Some(ErrorCode::Network));
    assert_eq!(phone.phases(), [Down, Cancel]);
    assert!(began.elapsed() < Duration::from_millis(100));
}

#[tokio::test(start_paused = true)]
async fn a_data_channel_that_blocks_does_not_delay_a_halt() {
    let rig = Rig::ready().await;
    *rig.wire.stalled.lock().unwrap() = Some(Medium::Text);
    rig.control.send(Control::Text("hi".into())).await.unwrap();
    rig.post_batch(&[("a", hold(3000))]);
    sleep(Duration::from_millis(100)).await;
    rig.order(Control::Halt).await;
    assert_eq!(rig.phone.phases(), [Down, Cancel]);
    assert_eq!(rig.closed().await.1, Some(ErrorCode::Network));
}

// Service events

#[tokio::test(start_paused = true)]
async fn service_events_are_passed_on() {
    let mut rig = Rig::ready().await;
    for kind in [
        "input.accepted",
        "computer.safety.started",
        "computer.safety.finished",
    ] {
        rig.say(json!({"type": kind})).await;
    }
    let safety = |active| Event::Safety { active };
    assert_eq!(rig.events(), [Event::Accepted, safety(true), safety(false)]);
}

#[tokio::test(start_paused = true)]
async fn only_some_service_errors_end_the_session() {
    let mut rig = Rig::ready().await;
    for message in [
        json!({"type": "error", "error": {"code": "invalid_event", "message": "bad"}}),
        json!({"type": "error"}),
        json!({"type": "telemetry.report"}),
        json!({"type": "something.new"}),
        json!(["not", "an", "object"]),
        json!({"type": "computer.commands"}),
        json!({"type": "computer.commands", "updates": "none"}),
    ] {
        rig.say(message).await;
    }
    rig.service
        .send((Instant::now(), "not json".into()))
        .await
        .unwrap();
    rig.works("a").await;
    assert_eq!(rig.news().len(), 2);

    for (message, expected) in [
        (
            json!({"type": "error", "error": {"code": "rate_limit_exceeded"}}),
            ErrorCode::RateLimited,
        ),
        (
            json!({"type": "error", "error": {"code": "token_expired"}}),
            ErrorCode::SignedOut,
        ),
        (
            json!({"type": "error", "code": "forbidden"}),
            ErrorCode::NotAllowed,
        ),
        (json!({"type": "closed"}), ErrorCode::Service),
    ] {
        let rig = Rig::ready().await;
        rig.post(message);
        assert_eq!(rig.closed().await.1, Some(expected));
    }
}

// Commands

#[tokio::test(start_paused = true)]
async fn commands_run_in_order_and_are_all_acknowledged() {
    let mut rig = Rig::ready().await;
    let results = rig
        .run(&[
            ("move", json!({"type": "computer.move", "x": 240, "y": 700})),
            ("scroll", json!({"type": "computer.scroll", "dy": 300})),
            ("type", json!({"type": "computer.text", "text": "你好 👋"})),
            ("enter", json!({"type": "computer.press", "key": "enter"})),
            ("home", json!({"type": "computer.home"})),
        ])
        .await;
    let ids = ["move", "scroll", "type", "enter", "home"];
    assert_eq!(results, pairs(&ids.map(|id| (id, "ok"))));
    assert_eq!(
        rig.news(),
        [
            ActionName::ScrollDown,
            ActionName::Type,
            ActionName::Return,
            ActionName::Home
        ]
        .into_iter()
        .flat_map(|name| [act(name, Started), act(name, Done)])
        .collect::<Vec<_>>()
    );
    let inputs = rig.phone.inputs();
    let tail = [
        Input::Text("你好 👋".into()),
        Input::Key(40),
        Input::Button(crate::PhoneButton::Home),
    ];
    assert_eq!(inputs[inputs.len() - 3..], tail);
}

#[tokio::test(start_paused = true)]
async fn a_repeated_command_is_answered_but_not_run_again() {
    let rig = Rig::ready().await;
    let text = || json!({"type": "computer.text", "text": "once"});
    assert_eq!(rig.run(&[("a", text())]).await, pairs(&[("a", "ok")]));
    assert_eq!(rig.run(&[("a", text())]).await, pairs(&[("a", "ok")]));
    assert_eq!(rig.phone.inputs(), [Input::Text("once".into())]);
    // A refusal is final too.
    assert_eq!(
        rig.run(&[("b", unsupported())]).await,
        pairs(&[("b", "action_failed")])
    );
    sleep(TICK).await;
    assert_eq!(
        rig.run(&[("b", click())]).await,
        pairs(&[("b", "action_failed")])
    );
    rig.works("c").await;
}

#[test]
fn remembered_results_are_bounded() {
    let mut results = Results::default();
    for n in 0..REMEMBERED_RESULTS + 10 {
        results.insert(CommandResult::succeeded(n.to_string(), 0.0));
    }
    assert_eq!(results.by_id.len(), REMEMBERED_RESULTS);
    assert_eq!(results.order.len(), REMEMBERED_RESULTS);
    assert!(!results.by_id.contains_key("9") && results.by_id.contains_key("10"));
}

#[tokio::test(start_paused = true)]
async fn previews_and_commands_without_id_do_nothing() {
    let mut rig = Rig::ready().await;
    for op in ["begin", "delta", "cancel", "cancelled"] {
        let update = json!({"command_id": "p", "op": op, "command": click()});
        rig.say(json!({"type": "computer.commands", "updates": [update]}))
            .await;
    }
    rig.post_batch(&[("", click())]);
    sleep(Duration::from_millis(100)).await;
    assert!(rig.sent().is_empty() && rig.phone.inputs().is_empty() && rig.events().is_empty());
}

/// Without an answer the service would wait for it. What was planned after it is off.
#[tokio::test(start_paused = true)]
async fn a_command_that_makes_no_sense_fails_and_stops_its_batch() {
    let rig = Rig::ready().await;
    let odd = json!({"type": "computer.click", "x": "left"});
    rig.post_batch(&[("odd", odd), ("next", click())]);
    sleep(Duration::from_millis(100)).await;
    let result = |id: &str, code: &str| (id.to_owned(), code.to_owned());
    let expected = [result("odd", ACTION_FAILED), result("next", CANCELLED)];
    assert_eq!(rig.results(), expected);
    assert!(rig.phone.inputs().is_empty());
    rig.works("after").await;
}

#[tokio::test(start_paused = true)]
async fn labels_succeed_without_a_sign_and_hold_starts_a_drag() {
    let mut rig = Rig::ready().await;
    let results = rig
        .run(&[
            ("label", json!({"type": "computer.label", "text": "x"})),
            ("hold", json!({"type": "computer.hold", "x": 240, "y": 680})),
            ("clear", json!({"type": "computer.clear"})),
            ("move", json!({"type": "computer.move", "x": 240, "y": 460})),
            ("release", json!({"type": "computer.release"})),
        ])
        .await;
    assert!(results.iter().all(|(_, code)| code == "ok"));
    assert_eq!(rig.phone.phases(), [Down, Move, Up]);
    assert_eq!(
        rig.news(),
        [act(ActionName::Drag, Started), act(ActionName::Drag, Done)]
    );
}

#[tokio::test(start_paused = true)]
async fn a_refused_command_cancels_its_batch_and_what_is_queued() {
    let mut rig = Rig::ready().await;
    rig.post_batch(&[("a", click()), ("b", unsupported()), ("c", click())]);
    rig.post_batch(&[("d", click())]);
    sleep(Duration::from_millis(200)).await;
    let expected = [
        ("a", "ok"),
        ("b", "action_failed"),
        ("c", "cancelled"),
        ("d", "cancelled"),
    ];
    assert_eq!(rig.results(), pairs(&expected));
    assert_eq!(
        rig.news(),
        [
            act(ActionName::Tap, Started),
            act(ActionName::Tap, Done),
            act(ActionName::Unsupported, Skipped),
        ]
    );
    rig.works("e").await;
}

#[tokio::test(start_paused = true)]
async fn a_refusal_during_a_drag_lifts_the_finger() {
    let mut rig = Rig::ready().await;
    let drag = json!({"type": "computer.drag"});
    let results = rig.run(&[("a", drag), ("b", click())]).await;
    assert_eq!(results, pairs(&[("a", "ok"), ("b", "action_failed")]));
    assert_eq!(rig.phone.phases(), [Down, Cancel]);
    assert_eq!(rig.news().last(), Some(&act(ActionName::Tap, Skipped)));
    rig.works("c").await;
}

#[tokio::test(start_paused = true)]
async fn commands_that_waited_two_seconds_are_refused() {
    let rig = Rig::ready().await;
    rig.post_batch(&[("slow", hold(2500))]);
    sleep(Duration::from_millis(100)).await;
    rig.post_batch(&[("stale", click()), ("also", click())]);
    sleep(Duration::from_millis(1500)).await;
    // Queued behind the stale one, it was planned on it.
    rig.post_batch(&[("behind", click())]);
    sleep(Duration::from_millis(2000)).await;
    let refused = [
        ("stale", "cancelled"),
        ("also", "cancelled"),
        ("behind", "cancelled"),
    ];
    assert_eq!(
        rig.results(),
        pairs(&[&[("slow", "ok")][..], &refused].concat())
    );
    rig.works("fresh").await;
}

#[tokio::test(start_paused = true)]
async fn a_batch_may_take_longer_than_the_staleness_limit() {
    let rig = Rig::ready().await;
    let sleep = || json!({"type": "computer.sleep", "ms": 1500});
    let results = rig
        .run(&[("a", sleep()), ("b", sleep()), ("c", click())])
        .await;
    assert_eq!(results, pairs(&[("a", "ok"), ("b", "ok"), ("c", "ok")]));
}

#[tokio::test(start_paused = true)]
async fn stop_ends_the_task_and_not_the_session() {
    let mut rig = Rig::ready().await;
    let stop = json!({"type": "computer.stop"});
    let drag = json!({"type": "computer.drag"});
    let results = rig.run(&[("a", drag), ("b", stop), ("c", click())]).await;
    assert_eq!(
        results,
        pairs(&[("a", "ok"), ("b", "ok"), ("c", "cancelled")])
    );
    assert_eq!(rig.phone.phases(), [Down, Up]);
    assert_eq!(rig.news().last(), Some(&act(ActionName::Stop, Done)));
    rig.order(Control::Text("next".into())).await;
    assert_eq!(rig.sent()[0]["text"], "next");
    rig.works("d").await;
}

#[tokio::test(start_paused = true)]
async fn a_drag_without_a_next_step_is_lifted_after_four_seconds() {
    let mut rig = Rig::ready().await;
    rig.run(&[("a", json!({"type": "computer.drag"}))]).await;
    sleep(Duration::from_millis(3000)).await;
    rig.run(&[("b", json!({"type": "computer.move", "x": 9, "y": 9}))])
        .await;
    sleep(Duration::from_millis(3900)).await;
    assert_eq!(rig.phone.phases(), [Down, Move]);
    sleep(Duration::from_millis(200)).await;
    assert_eq!(rig.phone.phases(), [Down, Move, Cancel]);
    assert_eq!(
        rig.news(),
        [
            act(ActionName::Drag, Started),
            act(ActionName::Drag, Skipped)
        ]
    );
    rig.works("c").await;
}

// The phone

#[tokio::test(start_paused = true)]
async fn a_device_failure_ends_the_session_after_the_result() {
    let fault = || Fault::Error(PhoneError::Fatal("tunnel closed".into()));
    let text = || json!({"type": "computer.text", "text": "x"});
    for (phone, command, seconds) in [
        (FakePhone::failing(0, fault()), text(), 0),
        // The action timeout.
        (FakePhone::failing(0, Fault::Hang), text(), 4),
        // The touch timeout.
        (FakePhone::failing(0, Fault::Hang), click(), 1),
    ] {
        let rig = Rig::ready_with(phone).await;
        let began = Instant::now();
        rig.post_batch(&[("a", command), ("b", click())]);
        let wire = rig.wire.clone();
        let (events, error) = rig.closed().await;
        assert_eq!(error, Some(ErrorCode::Device));
        assert_eq!(began.elapsed().as_secs(), seconds);
        let failed = |event: &&Event| {
            matches!(
                event,
                Event::Action {
                    status: ActionStatus::Failed,
                    ..
                }
            )
        };
        assert_eq!(events.iter().filter(failed).count(), 1);
        let sent = wire.texts.lock().unwrap().join("");
        assert_eq!(sent.matches(r#""code":"action_failed""#).count(), 1);
        assert_eq!(sent.matches(r#""code":"cancelled""#).count(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn a_finger_that_cannot_be_lifted_is_reported() {
    let rig = Rig::ready_with(FakePhone::failing(1, Fault::Hang)).await;
    rig.post_batch(&[("a", hold(3000))]);
    sleep(Duration::from_millis(100)).await;
    rig.control.send(Control::Halt).await.unwrap();
    let phone = rig.phone.clone();
    assert_eq!(rig.closed().await.1, Some(ErrorCode::Device));
    assert_eq!(phone.phases(), [Down, Cancel, Cancel]);
}

#[tokio::test(start_paused = true)]
async fn a_takeover_pauses() {
    let phone = FakePhone::failing(3, Fault::Error(PhoneError::TakenOver));
    let mut rig = Rig::ready_with(phone).await;
    let scroll = json!({"type": "computer.scroll", "dy": 300});
    let results = rig.run(&[("a", scroll), ("b", click())]).await;
    assert_eq!(results, pairs(&[("a", "cancelled"), ("b", "cancelled")]));
    assert_eq!(rig.phone.phases(), [Down, Move, Move, Move, Cancel]);
    let news = rig.news();
    let skipped = act(ActionName::ScrollDown, Skipped);
    assert_eq!(
        news,
        [act(ActionName::ScrollDown, Started), Event::Paused, skipped]
    );
    // The owner of the phone may report the same touch.
    rig.order(Control::Pause).await;
    rig.video.send(frame(33, true, 1)).await.unwrap();
    sleep(TICK).await;
    assert!(rig.wire.video.lock().unwrap().is_empty());
    assert_eq!(rig.events(), []);
    rig.order(Control::Resume).await;
    assert_eq!(rig.events(), [Event::Resumed, Event::KeyframeNeeded]);
    rig.works("c").await;
}

// The user

#[tokio::test(start_paused = true)]
async fn halt_and_pause_cut_a_running_action_short() {
    for control in [Control::Halt, Control::Pause] {
        let mut rig = Rig::ready().await;
        rig.post_batch(&[("a", hold(3000)), ("b", click())]);
        rig.post_batch(&[("c", click())]);
        sleep(Duration::from_millis(500)).await;
        rig.order(control.clone()).await;
        let timed = rig.phone.timed();
        assert_eq!(rig.phone.phases(), [Down, Cancel]);
        assert!(timed[1].0 - timed[0].0 <= Duration::from_millis(501));
        let expected = [("a", "cancelled"), ("b", "cancelled"), ("c", "cancelled")];
        assert_eq!(rig.results(), pairs(&expected));
        let mut news = vec![act(ActionName::LongPress, Started)];
        if control == Control::Pause {
            news.push(Event::Paused);
        }
        news.push(act(ActionName::LongPress, Skipped));
        assert_eq!(rig.news(), news);

        // Later ones are refused as well, for as long as it takes.
        sleep(Duration::from_secs(60)).await;
        assert_eq!(
            rig.run(&[("d", click())]).await,
            pairs(&[("d", "cancelled")])
        );
        assert_eq!(rig.phone.inputs().len(), 2);
        assert_eq!(rig.events(), []);
    }
}

#[tokio::test(start_paused = true)]
async fn halt_lifts_a_drag_between_commands() {
    let mut rig = Rig::ready().await;
    rig.run(&[("a", json!({"type": "computer.drag"}))]).await;
    rig.order(Control::Halt).await;
    assert_eq!(rig.phone.phases(), [Down, Cancel]);
    assert_eq!(
        rig.news(),
        [
            act(ActionName::Drag, Started),
            act(ActionName::Drag, Skipped)
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_new_instruction_ends_a_halt_or_pause() {
    for hold in [Control::Halt, Control::Pause] {
        for again in [
            Control::Resume,
            Control::Text("go on".into()),
            Control::Mic(true),
        ] {
            let mut rig = Rig::ready().await;
            rig.order(hold.clone()).await;
            rig.events();
            // Not an instruction.
            rig.order(Control::Mic(false)).await;
            assert_eq!(
                rig.run(&[("a", click())]).await,
                pairs(&[("a", "cancelled")])
            );
            // Sent before the instruction, so still refused.
            rig.control.send(again.clone()).await.unwrap();
            rig.post_batch(&[("b", click())]);
            sleep(TICK).await;
            assert_eq!(rig.results(), pairs(&[("b", "cancelled")]));
            assert!(rig.phone.inputs().is_empty());
            let resumed = rig.events().contains(&Event::Resumed);
            assert_eq!(resumed, hold == Control::Pause);
            rig.works("c").await;
        }
    }
}

#[tokio::test(start_paused = true)]
async fn text_while_paused_resumes_first() {
    let mut rig = Rig::ready().await;
    rig.order(Control::Pause).await;
    rig.events();
    rig.order(Control::Text("go on".into())).await;
    assert_eq!(rig.events()[0], Event::Resumed);
    let sent = rig.sent();
    assert_eq!(
        (&sent[0]["type"], &sent[0]["text"]),
        (&json!("input.text.append"), &json!("go on"))
    );
}

#[tokio::test(start_paused = true)]
async fn text_and_microphone_do_not_disturb_a_running_action() {
    let mut rig = Rig::ready().await;
    rig.post_batch(&[("a", hold(1000))]);
    sleep(Duration::from_millis(100)).await;
    rig.order(Control::Text("also this".into())).await;
    assert_eq!(rig.sent()[0]["text"], "also this");
    rig.order(Control::Mic(true)).await;
    sleep(Duration::from_millis(300)).await;
    let on = Event::Mic {
        on: true,
        error: None,
    };
    assert!(rig.events().contains(&on));
    sleep(Duration::from_millis(1000)).await;
    assert_eq!(rig.phone.phases(), [Down, Up]);
    assert_eq!(rig.results(), pairs(&[("a", "ok")]));
}

#[tokio::test(start_paused = true)]
async fn halt_keeps_streaming_and_pause_leaves_only_silence() {
    let mut rig = Rig::ready().await;
    let video = |rig: &Rig| rig.wire.video.lock().unwrap().len();
    rig.order(Control::Mic(true)).await;
    rig.video.send(frame(33, true, 1)).await.unwrap();
    sleep(Duration::from_millis(500)).await;
    assert_eq!(video(&rig), 1);

    rig.order(Control::Halt).await;
    rig.video.send(frame(66, false, 2)).await.unwrap();
    sleep(Duration::from_millis(100)).await;
    assert_eq!(video(&rig), 2);
    assert!(!rig.events().contains(&Event::Paused));

    // A halt does not lessen a pause.
    for control in [Control::Pause, Control::Halt] {
        rig.order(control).await;
        sleep(Duration::from_millis(200)).await;
        rig.video.send(frame(99, true, 3)).await.unwrap();
        let audio = rig.wire.audio.lock().unwrap().len();
        while rig.events.try_recv().is_ok() {}
        sleep(Duration::from_millis(500)).await;
        assert_eq!(video(&rig), 2);
        let silence = rig.wire.audio.lock().unwrap()[audio..].to_vec();
        assert!(silence.len() >= 24 && silence.iter().all(|(_, packet)| packet.len() < 60));
        assert!(rig.events.try_recv().is_err(), "a level while paused");
    }

    rig.order(Control::Resume).await;
    assert_eq!(rig.events()[..2], [Event::Resumed, Event::KeyframeNeeded]);
    rig.video.send(frame(133, false, 4)).await.unwrap();
    rig.video.send(frame(166, true, 5)).await.unwrap();
    sleep(Duration::from_millis(500)).await;
    assert_eq!(video(&rig), 3);
    let on = Event::Mic {
        on: true,
        error: None,
    };
    assert!(
        rig.events().contains(&on),
        "the microphone was on before the pause"
    );
}

#[tokio::test(start_paused = true)]
async fn resize_refuses_what_was_aimed_at_the_old_picture() {
    let mut rig = Rig::ready().await;
    rig.post_batch(&[("a", hold(3000))]);
    rig.post_batch(&[("b", click())]);
    sleep(Duration::from_millis(100)).await;
    rig.order(Control::Resize(1056, 488)).await;
    assert_eq!(
        rig.results(),
        pairs(&[("a", "cancelled"), ("b", "cancelled")])
    );
    assert_eq!(rig.phone.phases(), [Down, Cancel]);
    // Outside the old picture, inside the new one. Streaming never stopped.
    let far = json!({"type": "computer.click", "x": 1055, "y": 487});
    assert_eq!(rig.run(&[("c", far)]).await, pairs(&[("c", "ok")]));
    assert_eq!(rig.phone.inputs()[2], Input::Touch(Down, 1.0, 1.0));
    assert!(!rig.events().contains(&Event::Paused));
}

// Everything together

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_whole_session_with_the_local_peer() {
    let received = Arc::new(loopback::Received::default());
    let (control, controls) = mpsc::channel(8);
    let (video, frames) = mpsc::channel(4);
    let (sender, mut events) = unbounded_channel();
    let phone = FakePhone::default();
    let session = tokio::spawn(drive(
        loopback::connect(received.clone()),
        SIZE,
        phone.clone(),
        controls,
        frames,
        loopback::microphone(),
        sender,
    ));
    let camera = tokio::spawn(async move {
        for n in 1..=u64::MAX {
            // As the helper does: never wait for a full queue.
            let _ = video.try_send(frame(n * 33, n % 10 == 1, n as u8));
            sleep(Duration::from_millis(33)).await;
        }
    });
    let mut until = async |wanted: Event| {
        let mut seen = Vec::new();
        while seen.last() != Some(&wanted) {
            let next = timeout(Duration::from_secs(10), events.recv()).await;
            seen.push(
                next.unwrap_or_else(|_| panic!("no {wanted:?} after {seen:?}"))
                    .unwrap(),
            );
        }
        seen
    };
    let video_frames = || received.video_frames.load(Ordering::Relaxed);
    let audio_packets = || received.audio_packets.load(Ordering::Relaxed);

    until(Event::Streaming).await;
    until(Event::Ready).await;
    assert!(audio_packets() > 0);
    control
        .send(Control::Text("scroll and tap".into()))
        .await
        .unwrap();
    until(Event::Accepted).await;
    let seen = until(act(ActionName::Stop, Done)).await;
    let names: Vec<_> = seen
        .iter()
        .filter_map(|event| match event {
            Event::Action { name, status: Done } => Some(*name),
            _ => None,
        })
        .collect();
    use ActionName::{ScrollDown, Stop, Tap, Wait};
    assert_eq!(names, [ScrollDown, Wait, Tap, Stop]);
    let phases = phone.phases();
    assert_eq!(phases[phases.len() - 4..], [Move, Up, Down, Up]);
    assert!(video_frames() > 20);

    control.send(Control::Pause).await.unwrap();
    until(Event::Paused).await;
    sleep(Duration::from_millis(150)).await;
    let (frozen, silence) = (video_frames(), audio_packets());
    sleep(Duration::from_millis(400)).await;
    assert_eq!(video_frames(), frozen);
    assert!(audio_packets() - silence >= 15);

    // Halting in the middle of the next script ends it, and the peer accepts the failed result.
    control.send(Control::Text("again".into())).await.unwrap();
    until(Event::Resumed).await;
    until(act(ActionName::Wait, Started)).await;
    assert!(video_frames() > frozen);
    control.send(Control::Halt).await.unwrap();
    until(act(ActionName::Wait, Skipped)).await;
    control
        .send(Control::Text("once more".into()))
        .await
        .unwrap();
    until(act(ActionName::Stop, Done)).await;

    control.send(Control::Stop).await.unwrap();
    until(Event::Closed { error: None }).await;
    session.await.unwrap();
    camera.abort();
    assert_eq!(events.recv().await, None);
}

#[tokio::test]
async fn the_public_entry_point_runs_either_peer() {
    let directory = tempfile::tempdir().unwrap();
    let auth_file = directory.path().join("missing.json");
    for (peer, expected) in [
        (Peer::Cloud { auth_file }, Some(ErrorCode::SignedOut)),
        (Peer::Loopback, None),
    ] {
        let (control, controls) = mpsc::channel(1);
        let (_video, frames) = mpsc::channel(1);
        let (sender, mut events) = unbounded_channel();
        let config = SessionConfig { peer, size: SIZE };
        let session = run(config, FakePhone::default(), controls, frames, sender);
        let session = tokio::spawn(session);
        let mut last = events.recv().await;
        while matches!(
            last,
            Some(Event::Streaming | Event::Ready | Event::KeyframeNeeded)
        ) {
            let _ = control.try_send(Control::Stop);
            last = events.recv().await;
        }
        let Some(Event::Closed { error }) = last else {
            panic!("unexpected {last:?}");
        };
        assert_eq!(error.map(|(code, _)| code), expected);
        session.await.unwrap();
    }
}
