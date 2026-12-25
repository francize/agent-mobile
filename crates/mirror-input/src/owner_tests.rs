//! The whole session against a phone that only writes down what it was told.

use std::sync::{Arc, Mutex};

use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::sleep;

use super::*;
use crate::session::{ControlSession, InputHandle};
use crate::tunnel::Failure;
use crate::types::TouchPhase::{Cancel, Down, Move, Up};
use crate::types::Unavailable;

const MAX: u16 = u16::MAX;
const PORTRAIT: (u32, u32) = (1284, 2778);
const LANDSCAPE: (u32, u32) = (2778, 1284);

#[derive(Debug, Clone, PartialEq)]
enum Write {
    Touch(bool, PanelPoint),
    Key(u16, bool),
    Button(u16, bool),
    Clipboard(String),
}
use Write::{Button as Hw, Clipboard, Key, Touch};

#[derive(Default)]
struct Script {
    writes: Vec<(Write, Instant)>,
    stamps: Vec<u64>,
    /// Of every finger that was put down: the edge that a swipe home starts from, if it landed there.
    homes: Vec<Option<PanelEdge>>,
    /// How long each write takes.
    latency: Duration,
    /// Writes that fail. They are still recorded, as attempts.
    broken: Option<fn(&Write) -> bool>,
    landscape: Option<(Orientation, Duration)>,
    /// What SpringBoard says when it is asked again, after 100 ms.
    turned: Option<Orientation>,
    /// When it was asked again.
    rechecks: Vec<Instant>,
    unplugged: bool,
    /// Set when the connection is dropped.
    dropped: Option<Instant>,
}

#[derive(Clone, Default)]
struct FakePhone(Arc<Mutex<Script>>);

struct Connection(FakePhone);

impl Drop for Connection {
    fn drop(&mut self) {
        self.0.with(|script| script.dropped = Some(Instant::now()));
    }
}

impl FakePhone {
    fn with<T>(&self, change: impl FnOnce(&mut Script) -> T) -> T {
        change(&mut self.0.lock().unwrap())
    }

    fn writes(&self) -> Vec<Write> {
        self.with(|script| {
            script
                .writes
                .iter()
                .map(|(write, _)| write.clone())
                .collect()
        })
    }

    /// Moments of all writes, in milliseconds after the first one.
    fn timeline(&self) -> Vec<u128> {
        self.with(|script| {
            let first = script.writes[0].1;
            script
                .writes
                .iter()
                .map(|(_, at)| (*at - first).as_millis())
                .collect()
        })
    }

    fn rechecks(&self) -> usize {
        self.with(|script| script.rechecks.len())
    }

    /// Time between the last write and the end of the connection.
    fn kept_open(&self) -> Duration {
        self.with(|script| {
            let last = script.writes.last().expect("nothing was written").1;
            script.dropped.expect("still connected") - last
        })
    }

    async fn write(&self, write: Write) -> Result<(), String> {
        let (latency, broken) = self.with(|script| {
            let broken = script.broken.is_some_and(|broken| broken(&write));
            script.writes.push((write, Instant::now()));
            (script.latency, broken)
        });
        sleep(latency).await;
        if broken {
            Err("USB lost".into())
        } else {
            Ok(())
        }
    }
}

impl Phone for Connection {
    async fn touch(&mut self, contact: bool, at: PanelPoint, stamp: u64) -> Result<(), String> {
        self.0.with(|script| script.stamps.push(stamp));
        self.0.write(Touch(contact, at)).await
    }
    async fn down(&mut self, at: PanelPoint, stamp: u64, aim: Aim) -> Result<bool, String> {
        self.0.with(|script| script.homes.push(aim.home));
        self.touch(true, at, stamp).await.map(|()| true)
    }
    async fn key(&mut self, usage: u16, down: bool) -> Result<(), String> {
        self.0.write(Key(usage, down)).await
    }
    async fn button(&mut self, usage: u16, down: bool) -> Result<(), String> {
        self.0.write(Hw(usage, down)).await
    }
    async fn set_clipboard(&mut self, text: &str) -> Result<(), String> {
        self.0.write(Clipboard(text.into())).await
    }
    fn landscape(&self) -> BoxFuture<'static, Orientation> {
        let (answer, delay) = self.0.with(|script| script.landscape).expect("not asked");
        Box::pin(async move {
            sleep(delay).await;
            answer
        })
    }
    fn orientation(&self) -> BoxFuture<'static, Option<Orientation>> {
        self.0.with(|script| script.rechecks.push(Instant::now()));
        let phone = self.0.clone();
        Box::pin(async move {
            sleep(Duration::from_millis(100)).await;
            phone.with(|script| script.turned)
        })
    }
    fn lost(&self) -> BoxFuture<'static, ()> {
        let phone = self.0.clone();
        Box::pin(async move {
            while !phone.with(|script| script.unplugged) {
                sleep(Duration::from_millis(100)).await;
            }
        })
    }
}

struct Rig {
    phone: FakePhone,
    session: ControlSession,
    input: InputHandle,
    events: UnboundedReceiver<ControlEvent>,
}

impl Rig {
    async fn new() -> Self {
        let phone = FakePhone::default();
        let connection = Connection(phone.clone());
        let mut rig = Self::connecting(phone, async { Ok(connection) });
        settle().await;
        assert_eq!(rig.seen(), [ControlEvent::Connecting, ControlEvent::Ready]);
        rig
    }

    fn connecting(
        phone: FakePhone,
        connect: impl Future<Output = Result<Connection, Failure>> + Send + 'static,
    ) -> Self {
        let (sender, events) = unbounded_channel();
        let session = ControlSession::start(sender, connect);
        let input = session.input();
        Self {
            phone,
            session,
            input,
            events,
        }
    }

    fn seen(&mut self) -> Vec<ControlEvent> {
        std::iter::from_fn(|| self.events.try_recv().ok()).collect()
    }
}

/// Lets the owner task run dry. The clock is paused, so this costs no real time.
async fn settle() {
    sleep(Duration::from_millis(1)).await;
}

/// Lets a session that ended also let go of the phone.
async fn settle_closed() {
    sleep(ARRIVAL * 2).await;
}

fn revoked(agent: &InputHandle) -> ControlEvent {
    ControlEvent::AgentRevoked(agent.grant().unwrap())
}

/// Something the human does.
type Act = fn(&InputHandle);

fn at(x: f64, y: f64) -> PanelPoint {
    Orientation::Up.to_panel(x, y)
}

// Order and coalescing

#[tokio::test(start_paused = true)]
async fn human_input_arrives_in_order() {
    let rig = Rig::new().await;
    rig.input.touch(Down, 0.1, 0.2);
    settle().await;
    rig.input.touch(Move, 0.2, 0.3);
    settle().await;
    rig.input.touch(Up, 0.3, 0.4);
    rig.input.key(0x04, true);
    rig.input.key(0x04, false);
    settle().await;
    let expected = [
        Touch(true, at(0.1, 0.2)),
        Touch(true, at(0.2, 0.3)),
        Touch(false, at(0.3, 0.4)),
        Key(0x04, true),
        Key(0x04, false),
    ];
    assert_eq!(rig.phone.writes(), expected);
}

#[tokio::test(start_paused = true)]
async fn backlog_keeps_down_up_and_the_latest_move() {
    let rig = Rig::new().await;
    rig.phone
        .with(|script| script.latency = Duration::from_millis(50));
    rig.input.touch(Down, 0.0, 0.0);
    settle().await;
    for step in 1..=100 {
        rig.input.touch(Move, 0.0, f64::from(step) / 100.0);
    }
    rig.input.touch(Up, 0.0, 1.0);
    rig.input.touch(Down, 0.5, 0.5);
    rig.input.touch(Move, 0.5, 0.6);
    rig.input.touch(Move, 0.5, 0.7);
    rig.input.touch(Cancel, 0.5, 0.7);
    sleep(Duration::from_secs(1)).await;
    let expected = [
        Touch(true, (0, 0)),
        Touch(true, (0, MAX)),
        Touch(false, (0, MAX)),
        Touch(true, at(0.5, 0.5)),
        Touch(true, at(0.5, 0.7)),
        Touch(false, at(0.5, 0.7)),
    ];
    assert_eq!(rig.phone.writes(), expected);
}

#[tokio::test(start_paused = true)]
async fn moves_do_not_merge_across_other_input() {
    let rig = Rig::new().await;
    rig.phone
        .with(|script| script.latency = Duration::from_millis(50));
    rig.input.touch(Down, 0.0, 0.0);
    settle().await;
    rig.input.touch(Move, 0.1, 0.1);
    rig.input.key(0x04, true);
    rig.input.touch(Move, 0.2, 0.2);
    sleep(Duration::from_secs(1)).await;
    let expected = [
        Touch(true, (0, 0)),
        Touch(true, at(0.1, 0.1)),
        Key(0x04, true),
        Touch(true, at(0.2, 0.2)),
    ];
    assert_eq!(rig.phone.writes(), expected);
}

#[tokio::test(start_paused = true)]
async fn stamps_always_grow() {
    let rig = Rig::new().await;
    rig.input.grant_agent();
    rig.input.agent_touch(Down, 0.5, 0.5).await.unwrap();
    rig.input.touch(Down, 0.1, 0.1);
    rig.input.touch(Up, 0.1, 0.1);
    sleep(Duration::from_millis(16)).await;
    rig.input.touch(Down, 0.1, 0.1);
    settle().await;
    let stamps = rig.phone.with(|script| script.stamps.clone());
    assert_eq!(stamps.len(), 6);
    assert!(
        stamps.windows(2).all(|pair| pair[0] < pair[1]),
        "{stamps:?}"
    );
    // The pause between two taps survives, or the phone would see the wrong speed.
    assert!(stamps[5] - stamps[4] >= 15_000_000);
}

#[tokio::test(start_paused = true)]
async fn moves_and_lifts_without_a_finger_write_nothing() {
    let rig = Rig::new().await;
    rig.input.touch(Move, 0.5, 0.5);
    rig.input.touch(Up, 0.5, 0.5);
    rig.input.touch(Cancel, 0.5, 0.5);
    rig.input.key(0x04, false);
    settle().await;
    assert_eq!(rig.phone.writes(), []);
}

#[tokio::test(start_paused = true)]
async fn a_second_down_lifts_the_first_finger() {
    let rig = Rig::new().await;
    rig.input.touch(Down, 0.1, 0.1);
    rig.input.touch(Down, 0.9, 0.9);
    settle().await;
    let expected = [
        Touch(true, at(0.1, 0.1)),
        Touch(false, at(0.1, 0.1)),
        Touch(true, at(0.9, 0.9)),
    ];
    assert_eq!(rig.phone.writes(), expected);
}

// Human and agent

#[tokio::test(start_paused = true)]
async fn agent_is_refused_until_granted() {
    let rig = Rig::new().await;
    assert_eq!(
        rig.input.agent_touch(Down, 0.5, 0.5).await,
        Err(InputError::Revoked)
    );
    assert_eq!(rig.input.agent_key(0x28).await, Err(InputError::Revoked));
    assert_eq!(
        rig.input.agent_button(Button::Home).await,
        Err(InputError::Revoked)
    );
    assert_eq!(
        rig.input.agent_text("hi".into()).await,
        Err(InputError::Revoked)
    );
    assert_eq!(rig.phone.writes(), []);
    rig.input.grant_agent();
    assert_eq!(rig.input.agent_touch(Down, 0.5, 0.5).await, Ok(()));
    assert_eq!(rig.phone.writes(), [Touch(true, at(0.5, 0.5))]);
}

#[tokio::test(start_paused = true)]
async fn human_down_lifts_the_agent_first_and_revokes_it_once() {
    let mut rig = Rig::new().await;
    let agent = rig.input.grant_agent();
    rig.input.agent_touch(Down, 0.5, 0.5).await.unwrap();
    rig.input.agent_touch(Move, 0.5, 0.6).await.unwrap();
    rig.input.touch(Down, 0.1, 0.1);
    rig.input.touch(Up, 0.1, 0.1);
    rig.input.touch(Down, 0.2, 0.2);
    settle().await;
    assert_eq!(
        rig.input.agent_touch(Move, 0.5, 0.7).await,
        Err(InputError::Revoked)
    );
    assert_eq!(
        rig.input.agent_touch(Up, 0.5, 0.7).await,
        Err(InputError::Revoked)
    );
    let expected = [
        Touch(true, at(0.5, 0.5)),
        Touch(true, at(0.5, 0.6)),
        Touch(false, at(0.5, 0.6)),
        Touch(true, at(0.1, 0.1)),
        Touch(false, at(0.1, 0.1)),
        Touch(true, at(0.2, 0.2)),
    ];
    assert_eq!(rig.phone.writes(), expected);
    assert_eq!(rig.seen(), [revoked(&agent)]);
}

#[tokio::test(start_paused = true)]
async fn an_idle_agent_is_revoked_too_and_can_be_granted_again() {
    let mut rig = Rig::new().await;
    let agent = rig.input.grant_agent();
    rig.input.touch(Down, 0.1, 0.1);
    rig.input.touch(Up, 0.1, 0.1);
    settle().await;
    assert_eq!(rig.seen(), [revoked(&agent)]);
    let agent = rig.input.grant_agent();
    assert_eq!(rig.input.agent_touch(Down, 0.5, 0.5).await, Ok(()));
    rig.input.touch(Down, 0.1, 0.1);
    settle().await;
    assert_eq!(rig.seen(), [revoked(&agent)]);
}

/// Lifting a finger can take longer than a person needs to let the agent go on.
#[tokio::test(start_paused = true)]
async fn the_news_of_a_takeover_names_the_grant_that_it_ended() {
    let mut rig = Rig::new().await;
    let first = rig.input.grant_agent();
    first.agent_touch(Down, 0.5, 0.5).await.unwrap();
    rig.phone
        .with(|script| script.latency = Duration::from_millis(50));
    rig.input.touch(Down, 0.1, 0.1);
    let second = rig.input.grant_agent();
    sleep(Duration::from_secs(1)).await;
    assert_eq!(rig.seen(), [revoked(&first)]);
    assert_ne!(first.grant(), second.grant());
}

#[tokio::test(start_paused = true)]
async fn human_keys_buttons_and_paste_stop_the_agent_like_a_touch() {
    let cases: [(Act, Write); 3] = [
        (|human| human.button(Button::Home), Hw(0x40, true)),
        (|human| human.key(0x04, true), Key(0x04, true)),
        (|human| human.text("hi".into()), Clipboard("hi".into())),
    ];
    for (act, first) in cases {
        // Between two steps, with no agent finger on the screen.
        let mut rig = Rig::new().await;
        let agent = rig.input.grant_agent();
        act(&rig.input);
        settle().await;
        let next = rig.input.agent_touch(Down, 0.5, 0.5).await;
        assert_eq!(next, Err(InputError::Revoked), "{first:?}");
        assert_eq!(rig.seen(), [revoked(&agent)], "{first:?}");
        assert_eq!(rig.phone.writes()[0], first);

        // In the middle of a drag.
        let mut rig = Rig::new().await;
        let agent = rig.input.grant_agent();
        rig.input.agent_touch(Down, 0.5, 0.5).await.unwrap();
        rig.input.agent_touch(Move, 0.5, 0.3).await.unwrap();
        act(&rig.input);
        settle().await;
        let lifted_first = [Touch(false, at(0.5, 0.3)), first];
        assert_eq!(rig.phone.writes()[2..4], lifted_first);
        assert_eq!(rig.seen(), [revoked(&agent)]);
    }
}

#[tokio::test(start_paused = true)]
async fn a_modifier_alone_or_a_released_key_does_not_stop_the_agent() {
    let mut rig = Rig::new().await;
    rig.input.key(0x04, true);
    let agent = rig.input.grant_agent();
    rig.input.key(0x04, false);
    // Option+Space toggles the microphone on the Mac, and only Option reaches the phone.
    for modifier in 0xE0..=0xE7 {
        rig.input.key(modifier, true);
        rig.input.key(modifier, false);
    }
    settle().await;
    assert_eq!(rig.input.agent_touch(Down, 0.5, 0.5).await, Ok(()));
    assert_eq!(rig.seen(), []);

    // Together with another key it is input for the phone.
    rig.input.key(0xE3, true);
    rig.input.key(0x04, true);
    settle().await;
    assert_eq!(rig.seen(), [revoked(&agent)]);
}

/// Before anything of it is written, so that nobody goes on with what the agent still had.
#[tokio::test(start_paused = true)]
async fn that_a_human_took_over_is_known_at_once() {
    let acts: [Act; 4] = [
        |human| human.touch(Down, 0.1, 0.1),
        |human| human.key(0x04, true),
        |human| human.button(Button::Home),
        |human| human.text("hi".into()),
    ];
    for act in acts {
        let rig = Rig::new().await;
        let agent = rig.input.grant_agent();
        rig.input.touch(Down, 1.5, 0.1);
        rig.input.touch(Up, 0.1, 0.1);
        rig.input.key(0xE3, true);
        assert!(!agent.is_taken(), "none of these counts");
        act(&rig.input);
        assert!(agent.is_taken());
        settle().await;
        assert!(agent.is_taken());
        assert!(!rig.input.grant_agent().is_taken());
    }
}

#[tokio::test(start_paused = true)]
async fn agent_calls_queued_behind_a_human_down_never_reach_the_phone() {
    let rig = Rig::new().await;
    rig.input.grant_agent();
    rig.input.agent_touch(Down, 0.5, 0.5).await.unwrap();
    rig.phone
        .with(|script| script.latency = Duration::from_millis(20));
    rig.input.touch(Down, 0.1, 0.1);
    let (moved, pressed) = tokio::join!(
        rig.input.agent_touch(Move, 0.9, 0.9),
        rig.input.agent_key(0x28)
    );
    assert_eq!(
        (moved, pressed),
        (Err(InputError::Revoked), Err(InputError::Revoked))
    );
    let expected = [
        Touch(true, at(0.5, 0.5)),
        Touch(true, at(0.5, 0.46)),
        Touch(false, at(0.5, 0.46)),
        Touch(true, at(0.1, 0.1)),
    ];
    assert_eq!(rig.phone.writes(), expected);
}

/// An iPhone takes a finger for a tap that is lifted close to where it landed.
#[tokio::test(start_paused = true)]
async fn an_agent_finger_moves_aside_before_it_is_taken_away() {
    // Where it lands, where it goes, and where it is lifted.
    let cases = [
        ((0.5, 0.5), &[][..], (0.5, 0.46)),
        ((0.5, 0.5), &[(0.5, 0.49)], (0.5, 0.46)),
        ((0.5, 0.5), &[(0.5, 0.4)], (0.5, 0.4)),
        ((0.5, 0.5), &[(0.6, 0.5)], (0.6, 0.5)),
        // It went back, and is no tap any more.
        ((0.5, 0.5), &[(0.5, 0.4), (0.5, 0.5)], (0.5, 0.5)),
        // Upwards from here is the way home.
        ((0.5, 0.96), &[], (0.5, 1.0)),
        ((0.5, 0.03), &[], (0.5, 0.0)),
        // Not even 10 points are left there.
        ((0.5, 0.01), &[], (0.46, 0.01)),
        // Along the home bar is the way to another app.
        ((0.0, 0.99), &[], (0.0, 0.99)),
    ];
    for (from, way, to) in cases {
        let rig = Rig::new().await;
        rig.input.grant_agent();
        rig.input.agent_touch(Down, from.0, from.1).await.unwrap();
        for (x, y) in way {
            rig.input.agent_touch(Move, *x, *y).await.unwrap();
        }
        rig.input.revoke_agent();
        settle().await;
        let writes = rig.phone.writes();
        let last = way.last().copied().unwrap_or(from);
        let moved = usize::from(last != to);
        assert_eq!(writes.len(), 2 + way.len() + moved, "{writes:?}");
        let end = [Touch(true, at(to.0, to.1)), Touch(false, at(to.0, to.1))];
        assert_eq!(writes[writes.len() - 2..], end);
    }

    // Up is up as the picture shows it. Its height is the short side now, so a part of it is less.
    for (from, to) in [
        ((0.5, 0.5), (0.5, 0.46)),
        ((0.5, 0.95), (0.5, 0.91)),
        ((0.5, 0.03), (0.46, 0.03)),
        ((0.3, 0.02), (0.34, 0.02)),
        ((0.3, 0.965), (0.34, 0.965)),
    ] {
        let rig = landscape_rig(Orientation::Left).await;
        rig.input.agent_touch(Down, 0.5, 0.5).await.unwrap_err();
        rig.input.grant_agent();
        rig.input.agent_touch(Down, from.0, from.1).await.unwrap();
        rig.input.revoke_agent();
        settle().await;
        let in_panel = |(x, y)| Orientation::Left.to_panel(x, y);
        let end = [Touch(true, in_panel(to)), Touch(false, in_panel(to))];
        assert_eq!(rig.phone.writes()[1..], end, "{from:?}");
    }

    // What a human does stays as it is, and so does a lift that the agent asked for.
    let rig = Rig::new().await;
    rig.input.touch(Down, 0.5, 0.5);
    rig.input.touch(Cancel, 0.5, 0.5);
    rig.input.grant_agent();
    rig.input.agent_touch(Down, 0.5, 0.5).await.unwrap();
    rig.input.agent_touch(Up, 0.5, 0.5).await.unwrap();
    let tap = [Touch(true, at(0.5, 0.5)), Touch(false, at(0.5, 0.5))];
    assert_eq!(rig.phone.writes(), [&tap[..], &tap[..]].concat());
}

#[tokio::test(start_paused = true)]
async fn a_finger_that_lands_on_the_home_bar_is_told_apart() {
    let rig = Rig::new().await;
    // Only where it lands counts, not where it goes.
    for (y, home) in [
        (0.0, None),
        (0.5, None),
        (0.969, None),
        (0.97, Some(PanelEdge::Bottom)),
        (1.0, Some(PanelEdge::Bottom)),
    ] {
        rig.input.touch(Down, 0.5, y);
        rig.input.touch(Move, 0.5, 1.0);
        rig.input.touch(Up, 0.5, 0.5);
        settle().await;
        let last = rig.phone.with(|script| script.homes.last().copied());
        assert_eq!(last, Some(home), "{y}");
    }
    rig.input.grant_agent();
    rig.input.agent_touch(Down, 0.5, 1.0).await.unwrap();
    let agent = rig.phone.with(|script| script.homes.last().copied());
    assert_eq!(agent, Some(Some(PanelEdge::Bottom)));
}

#[tokio::test(start_paused = true)]
async fn the_home_bar_follows_the_picture_in_landscape() {
    for (side, edge) in [
        (Orientation::Left, PanelEdge::Left),
        (Orientation::Right, PanelEdge::Right),
    ] {
        let rig = landscape_rig(side).await;
        rig.input.touch(Down, 0.5, 1.0);
        rig.input.touch(Up, 0.5, 0.5);
        // The bottom of the panel is a side of the picture now.
        rig.input.touch(Down, 0.0, 0.5);
        rig.input.touch(Down, 1.0, 0.5);
        settle().await;
        let homes = rig.phone.with(|script| script.homes.clone());
        assert_eq!(homes, [Some(edge), None, None], "{side:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_swipe_home_that_is_broken_off_is_lifted_where_it_is() {
    // By the human who takes over, by the caller, and by the end of the session.
    let ends: [Act; 2] = [
        |input| input.touch(Down, 0.1, 0.1),
        |input| input.revoke_agent(),
    ];
    for end in ends {
        let rig = Rig::new().await;
        rig.input.grant_agent();
        rig.input.agent_touch(Down, 0.5, 1.0).await.unwrap();
        rig.input.agent_touch(Move, 0.5, 0.7).await.unwrap();
        end(&rig.input);
        settle().await;
        assert_eq!(rig.phone.writes()[2], Touch(false, at(0.5, 0.7)));
    }
    let rig = Rig::new().await;
    rig.input.touch(Down, 0.5, 1.0);
    rig.input.touch(Move, 0.5, 0.7);
    settle().await;
    let phone = rig.phone.clone();
    rig.session.close().await;
    assert_eq!(phone.writes()[2..], [Touch(false, at(0.5, 0.7))]);
}

#[tokio::test(start_paused = true)]
async fn revoke_by_the_caller_lifts_silently() {
    let mut rig = Rig::new().await;
    rig.input.grant_agent();
    rig.input.agent_touch(Down, 0.5, 0.5).await.unwrap();
    rig.input.revoke_agent();
    assert_eq!(
        rig.input.agent_touch(Move, 0.5, 0.6).await,
        Err(InputError::Revoked)
    );
    let expected = [
        Touch(true, at(0.5, 0.5)),
        Touch(true, at(0.5, 0.46)),
        Touch(false, at(0.5, 0.46)),
    ];
    assert_eq!(rig.phone.writes(), expected);
    assert_eq!(rig.seen(), []);
}

#[tokio::test(start_paused = true)]
async fn revoke_leaves_the_human_finger_alone() {
    let rig = Rig::new().await;
    rig.input.touch(Down, 0.1, 0.1);
    rig.input.grant_agent();
    let busy = rig.input.agent_touch(Down, 0.5, 0.5).await;
    assert!(matches!(busy, Err(InputError::Refused(_))));
    rig.input.revoke_agent();
    rig.input.touch(Move, 0.2, 0.2);
    settle().await;
    assert_eq!(
        rig.phone.writes(),
        [Touch(true, at(0.1, 0.1)), Touch(true, at(0.2, 0.2))]
    );
}

#[tokio::test(start_paused = true)]
async fn a_finger_the_agent_forgot_is_lifted_after_five_seconds() {
    let rig = Rig::new().await;
    rig.input.grant_agent();
    rig.input.agent_touch(Down, 0.5, 0.5).await.unwrap();
    sleep(Duration::from_secs(4)).await;
    rig.input.agent_touch(Move, 0.5, 0.6).await.unwrap();
    sleep(Duration::from_millis(4900)).await;
    assert_eq!(rig.phone.writes().len(), 2);
    sleep(Duration::from_millis(200)).await;
    assert_eq!(rig.phone.writes().last(), Some(&Touch(false, at(0.5, 0.6))));
    let late = rig.input.agent_touch(Move, 0.5, 0.7).await;
    assert!(matches!(late, Err(InputError::Refused(_))));
    assert_eq!(rig.phone.writes().len(), 3);
}

#[tokio::test(start_paused = true)]
async fn a_long_human_press_is_not_cut_short() {
    let rig = Rig::new().await;
    rig.input.touch(Down, 0.5, 0.5);
    sleep(Duration::from_secs(30)).await;
    assert_eq!(rig.phone.writes(), [Touch(true, at(0.5, 0.5))]);
}

// Coordinates and frames

#[tokio::test(start_paused = true)]
async fn unusable_points_are_refused_but_still_lift() {
    let mut rig = Rig::new().await;
    rig.input.grant_agent();
    let bad = [
        (f64::NAN, 0.5),
        (0.5, f64::INFINITY),
        (-0.01, 0.5),
        (0.5, 1.01),
    ];
    for (x, y) in bad {
        rig.input.touch(Down, x, y);
        let refused = rig.input.agent_touch(Down, x, y).await;
        assert!(matches!(refused, Err(InputError::Refused(_))), "{x} {y}");
    }
    assert_eq!(rig.phone.writes(), []);
    assert_eq!(rig.seen(), []);

    rig.input.agent_touch(Down, 0.5, 0.5).await.unwrap();
    let refused = rig.input.agent_touch(Move, f64::NAN, 0.5).await;
    assert!(matches!(refused, Err(InputError::Refused(_))));
    rig.input.agent_touch(Up, f64::NAN, f64::NAN).await.unwrap();
    rig.input.touch(Down, 0.2, 0.2);
    rig.input.touch(Move, 2.0, 0.2);
    rig.input.touch(Up, 2.0, 0.2);
    settle().await;
    let expected = [
        Touch(true, at(0.5, 0.5)),
        Touch(false, at(0.5, 0.5)),
        Touch(true, at(0.2, 0.2)),
        Touch(false, at(0.2, 0.2)),
    ];
    assert_eq!(rig.phone.writes(), expected);
}

#[tokio::test(start_paused = true)]
async fn a_new_frame_size_cancels_the_finger() {
    let rig = Rig::new().await;
    rig.input.set_frame(PORTRAIT.0, PORTRAIT.1);
    rig.input.touch(Down, 0.5, 0.5);
    settle().await;
    rig.input.set_frame(PORTRAIT.0, PORTRAIT.1);
    rig.input.set_frame(0, 10);
    settle().await;
    assert_eq!(
        rig.phone.writes(),
        [Touch(true, at(0.5, 0.5))],
        "same size keeps the finger"
    );
    rig.input.set_frame(1170, 2532);
    rig.input.touch(Move, 0.6, 0.6);
    settle().await;
    let expected = [Touch(true, at(0.5, 0.5)), Touch(false, at(0.5, 0.5))];
    assert_eq!(rig.phone.writes(), expected);
}

#[tokio::test(start_paused = true)]
async fn landscape_waits_for_its_direction() {
    let rig = Rig::new().await;
    let answer = Some((Orientation::Right, Duration::from_millis(300)));
    rig.phone.with(|script| script.landscape = answer);
    rig.input.set_frame(LANDSCAPE.0, LANDSCAPE.1);
    rig.input.grant_agent();
    let early = rig.input.agent_touch(Down, 0.0, 0.0).await;
    assert_eq!(early, Err(InputError::Refused("the screen is turning")));
    sleep(Duration::from_millis(400)).await;
    rig.input.agent_touch(Down, 0.0, 0.0).await.unwrap();
    rig.input.agent_touch(Up, 1.0, 0.0).await.unwrap();
    assert_eq!(
        rig.phone.writes(),
        [Touch(true, (0, MAX)), Touch(false, (0, 0))]
    );

    rig.input.set_frame(PORTRAIT.0, PORTRAIT.1);
    rig.input.agent_touch(Down, 0.0, 0.0).await.unwrap();
    assert_eq!(rig.phone.writes().last(), Some(&Touch(true, (0, 0))));
}

/// A phone in landscape whose direction is known.
async fn landscape_rig(side: Orientation) -> Rig {
    let rig = Rig::new().await;
    rig.phone.with(|script| {
        script.landscape = Some((side, Duration::ZERO));
        script.turned = Some(side);
    });
    rig.input.set_frame(LANDSCAPE.0, LANDSCAPE.1);
    settle().await;
    rig
}

fn turn(rig: &Rig, side: Option<Orientation>) {
    rig.phone.with(|script| script.turned = side);
}

#[tokio::test(start_paused = true)]
async fn turning_to_the_other_landscape_side_moves_the_touches_along() {
    let rig = landscape_rig(Orientation::Left).await;
    for (side, corner) in [
        (Orientation::Left, (MAX, 0)),
        (Orientation::Right, (0, MAX)),
        (Orientation::Left, (MAX, 0)),
    ] {
        // The frame keeps its size, so nobody tells the session.
        turn(&rig, Some(side));
        sleep(Duration::from_millis(2500)).await;
        rig.input.touch(Down, 0.0, 0.0);
        rig.input.touch(Up, 0.0, 0.0);
        settle().await;
        let writes = rig.phone.writes();
        let tap = [Touch(true, corner), Touch(false, corner)];
        assert!(writes.ends_with(&tap), "{side:?}: {writes:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_check_without_a_landscape_answer_keeps_the_known_side() {
    let rig = landscape_rig(Orientation::Right).await;
    // What a lookup from scratch would fall back to.
    let fallback = Some((Orientation::Left, Duration::ZERO));
    rig.phone.with(|script| script.landscape = fallback);
    for answer in [None, Some(Orientation::Up), Some(Orientation::Down)] {
        turn(&rig, answer);
        rig.input.set_frame(LANDSCAPE.0, LANDSCAPE.1);
        let before = rig.phone.rechecks();
        sleep(Duration::from_secs(10)).await;
        assert!(rig.phone.rechecks() > before, "gave up after {answer:?}");
        rig.input.touch(Down, 0.0, 0.0);
        rig.input.touch(Up, 0.0, 0.0);
        settle().await;
        let writes = rig.phone.writes();
        let tap = [Touch(true, (0, MAX)), Touch(false, (0, MAX))];
        assert!(writes.ends_with(&tap), "{answer:?}: {writes:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_direction_is_checked_every_two_seconds_and_only_in_landscape() {
    let rig = landscape_rig(Orientation::Left).await;
    sleep(Duration::from_secs(20)).await;
    let asked = rig.phone.with(|script| script.rechecks.clone());
    assert!((8..=10).contains(&asked.len()), "{}", asked.len());
    let pauses = asked.windows(2).map(|pair| pair[1] - pair[0]);
    assert!(pauses.min().unwrap() >= Duration::from_secs(2));

    rig.input.set_frame(PORTRAIT.0, PORTRAIT.1);
    settle().await;
    let before = rig.phone.rechecks();
    sleep(Duration::from_secs(20)).await;
    assert_eq!(rig.phone.rechecks(), before);
}

#[tokio::test(start_paused = true)]
async fn a_drag_is_not_disturbed_by_checks() {
    let rig = landscape_rig(Orientation::Left).await;
    rig.input.touch(Down, 0.0, 0.0);
    turn(&rig, Some(Orientation::Right));
    sleep(Duration::from_secs(30)).await;
    assert_eq!(rig.phone.rechecks(), 0);
    rig.input.touch(Move, 1.0, 0.0);
    rig.input.touch(Up, 1.0, 0.0);
    sleep(Duration::from_millis(200)).await;
    rig.input.touch(Down, 0.0, 0.0);
    settle().await;
    let expected = [
        Touch(true, (MAX, 0)),
        Touch(true, (MAX, MAX)),
        Touch(false, (MAX, MAX)),
        Touch(true, (0, MAX)),
    ];
    assert_eq!(rig.phone.writes(), expected);
}

#[tokio::test(start_paused = true)]
async fn a_finger_that_lands_during_a_check_is_lifted_when_the_phone_was_turned() {
    let rig = landscape_rig(Orientation::Left).await;
    turn(&rig, Some(Orientation::Right));
    // Asked after two seconds, answered 100 ms later.
    sleep(Duration::from_millis(2050)).await;
    assert_eq!(rig.phone.rechecks(), 1);
    rig.input.touch(Down, 0.0, 0.0);
    sleep(Duration::from_millis(200)).await;
    rig.input.touch(Move, 0.5, 0.5);
    settle().await;
    let expected = [Touch(true, (MAX, 0)), Touch(false, (MAX, 0))];
    assert_eq!(rig.phone.writes(), expected);
}

// Buttons, keys, text

#[tokio::test(start_paused = true)]
async fn buttons_press_with_their_usage_and_hold() {
    let cases = [
        (Button::Home, 0x40, 80),
        (Button::Lock, 0x30, 80),
        (Button::VolumeUp, 0xE9, 80),
        (Button::VolumeDown, 0xEA, 80),
        (Button::Siri, 0xCF, 1100),
    ];
    for (button, usage, hold) in cases {
        let rig = Rig::new().await;
        rig.input.grant_agent();
        rig.input.agent_button(button).await.unwrap();
        assert_eq!(
            rig.phone.writes(),
            [Hw(usage, true), Hw(usage, false)],
            "{button:?}"
        );
        let held = rig.phone.timeline()[1];
        assert!(
            (hold..=hold + 2).contains(&held),
            "{button:?} held for {held} ms"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn app_switcher_is_home_twice() {
    let rig = Rig::new().await;
    rig.input.button(Button::AppSwitcher);
    sleep(Duration::from_secs(1)).await;
    let expected = [
        Hw(0x40, true),
        Hw(0x40, false),
        Hw(0x40, true),
        Hw(0x40, false),
    ];
    assert_eq!(rig.phone.writes(), expected);
    let times = rig.phone.timeline();
    assert!((120..=125).contains(&(times[2] - times[1])), "{times:?}");
}

#[tokio::test(start_paused = true)]
async fn a_held_button_does_not_hold_up_the_finger() {
    let rig = Rig::new().await;
    rig.input.button(Button::Siri);
    settle().await;
    rig.input.touch(Down, 0.5, 0.5);
    settle().await;
    assert_eq!(
        rig.phone.writes(),
        [Hw(0xCF, true), Touch(true, at(0.5, 0.5))]
    );
}

#[tokio::test(start_paused = true)]
async fn repeated_buttons_do_not_pile_up() {
    let rig = Rig::new().await;
    for _ in 0..50 {
        rig.input.button(Button::VolumeUp);
    }
    sleep(Duration::from_secs(20)).await;
    let writes = rig.phone.writes();
    assert!(
        (2..=MAX_EDGES + 2).contains(&writes.len()),
        "{}",
        writes.len()
    );
    assert_eq!(writes.last(), Some(&Hw(0xE9, false)));
}

#[tokio::test(start_paused = true)]
async fn a_human_touch_ends_an_agent_button() {
    let rig = Rig::new().await;
    rig.input.grant_agent();
    let agent = rig.input.clone();
    let press = tokio::spawn(async move { agent.agent_button(Button::AppSwitcher).await });
    sleep(Duration::from_millis(20)).await;
    rig.input.touch(Down, 0.1, 0.1);
    assert_eq!(press.await.unwrap(), Err(InputError::Revoked));
    sleep(Duration::from_secs(1)).await;
    let expected = [Hw(0x40, true), Hw(0x40, false), Touch(true, at(0.1, 0.1))];
    assert_eq!(rig.phone.writes(), expected);
}

#[tokio::test(start_paused = true)]
async fn an_agent_that_lets_go_drops_its_presses_and_may_go_on() {
    let rig = Rig::new().await;
    rig.input.button(Button::VolumeUp);
    let agent = rig.input.grant_agent();
    // Before its first press, and in the middle of it.
    for wait in [50, 170] {
        let press = agent.agent_button(Button::AppSwitcher);
        assert!(timeout(Duration::from_millis(wait), press).await.is_err());
        agent.agent_lets_go();
        settle().await;
    }
    agent.agent_touch(Down, 0.5, 0.5).await.unwrap();
    agent.agent_lets_go();
    agent.agent_button(Button::VolumeDown).await.unwrap();
    sleep(Duration::from_secs(1)).await;
    let expected = [
        Hw(0xE9, true),
        Hw(0xE9, false),
        Hw(0x40, true),
        Hw(0x40, false),
        Touch(true, at(0.5, 0.5)),
        Touch(true, at(0.5, 0.46)),
        Touch(false, at(0.5, 0.46)),
        Hw(0xEA, true),
        Hw(0xEA, false),
    ];
    assert_eq!(rig.phone.writes(), expected);
}

#[tokio::test(start_paused = true)]
async fn a_handle_ends_with_its_grant() {
    let rig = Rig::new().await;
    let old = rig.input.grant_agent();
    old.agent_touch(Down, 0.1, 0.1).await.unwrap();
    old.agent_touch(Up, 0.1, 0.1).await.unwrap();
    let new = rig.input.grant_agent();
    new.agent_touch(Down, 0.5, 0.5).await.unwrap();
    let late = [
        old.agent_touch(Cancel, 0.5, 0.5).await,
        old.agent_button(Button::Home).await,
    ];
    assert_eq!(late, [Err(InputError::Revoked), Err(InputError::Revoked)]);
    old.agent_lets_go();
    settle().await;
    let expected = [
        Touch(true, at(0.1, 0.1)),
        Touch(false, at(0.1, 0.1)),
        Touch(true, at(0.5, 0.5)),
    ];
    assert_eq!(rig.phone.writes(), expected, "the finger stays");
    // The handle of the session counts on no grant in particular.
    rig.input.agent_touch(Up, 0.5, 0.5).await.unwrap();
    rig.input.revoke_agent();
    let after = new.agent_touch(Down, 0.5, 0.5).await;
    assert_eq!(after, Err(InputError::Revoked));
}

#[tokio::test(start_paused = true)]
async fn repeated_key_downs_are_written_once() {
    let rig = Rig::new().await;
    for _ in 0..3 {
        rig.input.key(0x2A, true);
    }
    rig.input.key(0x2A, false);
    settle().await;
    assert_eq!(rig.phone.writes(), [Key(0x2A, true), Key(0x2A, false)]);
}

#[tokio::test(start_paused = true)]
async fn agent_key_is_pressed_and_released() {
    let rig = Rig::new().await;
    rig.input.grant_agent();
    rig.input.agent_key(0x28).await.unwrap();
    assert_eq!(rig.phone.writes(), [Key(0x28, true), Key(0x28, false)]);
    for usage in [0x00, 0x03, 0xE8] {
        let refused = rig.input.agent_key(usage).await;
        assert!(matches!(refused, Err(InputError::Refused(_))), "{usage:#x}");
    }
    assert_eq!(rig.phone.writes().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn text_goes_through_the_clipboard_and_command_v() {
    let rig = Rig::new().await;
    rig.input.text("你好 👋".into());
    settle().await;
    let expected = [
        Clipboard("你好 👋".into()),
        Key(0xE3, true),
        Key(0x19, true),
        Key(0x19, false),
        Key(0xE3, false),
    ];
    assert_eq!(rig.phone.writes(), expected);
}

#[tokio::test(start_paused = true)]
async fn text_releases_held_keys_before_pasting() {
    let rig = Rig::new().await;
    rig.input.key(0xE1, true);
    rig.input.text("a".into());
    rig.input.key(0xE1, false);
    settle().await;
    let keys: Vec<_> = rig
        .phone
        .writes()
        .into_iter()
        .filter(|w| matches!(w, Key(..)))
        .collect();
    let expected = [
        Key(0xE1, true),
        Key(0xE1, false),
        Key(0xE3, true),
        Key(0x19, true),
        Key(0x19, false),
        Key(0xE3, false),
    ];
    assert_eq!(keys, expected);
}

#[tokio::test(start_paused = true)]
async fn text_size_limits() {
    let rig = Rig::new().await;
    rig.input.grant_agent();
    for bad in [String::new(), "a".repeat(8193), "你".repeat(2731)] {
        let length = bad.len();
        let refused = rig.input.agent_text(bad.clone()).await;
        assert!(matches!(refused, Err(InputError::Refused(_))), "{length}");
    }
    assert_eq!(rig.phone.writes(), []);
    rig.input.agent_text("a".repeat(8192)).await.unwrap();
    assert_eq!(rig.phone.writes().len(), 5);
    for bad in [String::new(), "a".repeat(8193)] {
        rig.input.text(bad);
    }
    settle().await;
    assert_eq!(rig.phone.writes().len(), 5);
}

// Endings

#[tokio::test(start_paused = true)]
async fn close_lifts_everything_before_it_returns() {
    let mut rig = Rig::new().await;
    rig.input.touch(Down, 0.5, 0.5);
    rig.input.key(0xE1, true);
    rig.input.key(0x04, true);
    rig.input.button(Button::Siri);
    settle().await;
    rig.session.close().await;
    let writes = rig.phone.writes();
    for released in [
        Touch(false, at(0.5, 0.5)),
        Key(0xE1, false),
        Key(0x04, false),
        Hw(0xCF, false),
    ] {
        assert!(
            writes[4..].contains(&released),
            "{released:?} missing in {writes:?}"
        );
    }
    assert_eq!(writes.len(), 8);
    assert!(rig.phone.kept_open() >= ARRIVAL);
    let mut seen = Vec::new();
    while let Some(event) = rig.events.recv().await {
        seen.push(event);
    }
    assert_eq!(seen, [ControlEvent::Closed]);
    rig.input.touch(Down, 0.5, 0.5);
    assert_eq!(
        rig.input.agent_key(0x28).await,
        Err(InputError::NotConnected)
    );
    assert_eq!(rig.phone.writes().len(), 8);
}

#[tokio::test(start_paused = true)]
async fn dropping_the_session_lifts_too() {
    let rig = Rig::new().await;
    rig.input.touch(Down, 0.5, 0.5);
    rig.input.key(0x04, true);
    settle().await;
    drop(rig.session);
    settle_closed().await;
    let writes = rig.phone.writes();
    assert_eq!(writes[2..], [Touch(false, at(0.5, 0.5)), Key(0x04, false)]);
    assert!(rig.phone.kept_open() >= ARRIVAL);
}

/// The phone may drop a report whose connection closes right behind it.
#[tokio::test(start_paused = true)]
async fn a_lift_just_before_the_close_has_time_to_arrive() {
    let cases: [(Act, Act); 3] = [
        (|h| h.touch(Down, 0.5, 0.5), |h| h.touch(Cancel, 0.5, 0.5)),
        (|h| h.key(0x04, true), |h| h.key(0x04, false)),
        // Comes up by itself after its hold.
        (|h| h.button(Button::Home), |_| {}),
    ];
    for (press, lift) in cases {
        let rig = Rig::new().await;
        press(&rig.input);
        sleep(HOLD + Duration::from_millis(5)).await;
        lift(&rig.input);
        settle().await;
        let writes = rig.phone.writes();
        assert_eq!(writes.len(), 2, "lifted before the close: {writes:?}");
        rig.session.close().await;
        assert_eq!(rig.phone.writes(), writes);
        let kept = rig.phone.kept_open().as_millis();
        assert!((150..200).contains(&kept), "{writes:?}: {kept} ms");
    }
}

#[tokio::test(start_paused = true)]
async fn closing_does_not_wait_without_a_reason() {
    let rig = Rig::new().await;
    rig.input.touch(Down, 0.5, 0.5);
    rig.input.touch(Up, 0.5, 0.5);
    sleep(Duration::from_secs(1)).await;
    let start = Instant::now();
    rig.session.close().await;
    assert!(start.elapsed() < Duration::from_millis(5), "long idle");

    let rig = Rig::new().await;
    // Let the check for the cable run right after the last write.
    sleep(Duration::from_millis(95)).await;
    rig.input.touch(Down, 0.5, 0.5);
    rig.phone.with(|script| script.unplugged = true);
    sleep(Duration::from_millis(20)).await;
    let gone = rig.phone.with(|script| script.dropped.is_some());
    assert!(gone, "nothing can arrive at an unplugged phone");
}

#[tokio::test(start_paused = true)]
async fn a_failed_write_closes_and_writes_nothing_more() {
    let mut rig = Rig::new().await;
    rig.input.grant_agent();
    rig.input.agent_touch(Down, 0.5, 0.5).await.unwrap();
    rig.phone.with(|script| script.broken = Some(|_| true));
    let failed = rig.input.agent_touch(Move, 0.5, 0.6).await;
    assert_eq!(failed, Err(InputError::Device("USB lost".into())));
    settle().await;
    rig.input.touch(Down, 0.1, 0.1);
    assert_eq!(
        rig.input.agent_touch(Up, 0.5, 0.6).await,
        Err(InputError::NotConnected)
    );
    settle_closed().await;
    assert_eq!(
        rig.phone.writes(),
        [Touch(true, at(0.5, 0.5)), Touch(true, at(0.5, 0.6))]
    );
    assert_eq!(rig.seen(), [ControlEvent::Closed]);
}

#[tokio::test(start_paused = true)]
async fn a_failed_keyboard_still_lifts_the_finger() {
    let mut rig = Rig::new().await;
    rig.input.touch(Down, 0.5, 0.5);
    rig.phone
        .with(|script| script.broken = Some(|write| matches!(write, Key(..))));
    rig.input.key(0x04, true);
    rig.input.touch(Move, 0.9, 0.9);
    settle_closed().await;
    let expected = [
        Touch(true, at(0.5, 0.5)),
        Key(0x04, true),
        Touch(false, at(0.5, 0.5)),
    ];
    assert_eq!(rig.phone.writes(), expected);
    assert_eq!(rig.seen(), [ControlEvent::Closed]);
}

#[tokio::test(start_paused = true)]
async fn a_failed_touch_still_releases_the_keys() {
    let rig = Rig::new().await;
    rig.input.key(0xE1, true);
    rig.phone
        .with(|script| script.broken = Some(|write| matches!(write, Touch(..))));
    rig.input.touch(Down, 0.5, 0.5);
    settle().await;
    let expected = [Key(0xE1, true), Touch(true, at(0.5, 0.5)), Key(0xE1, false)];
    assert_eq!(rig.phone.writes(), expected);
}

#[tokio::test(start_paused = true)]
async fn a_stuck_write_times_out_after_one_second() {
    let mut rig = Rig::new().await;
    rig.input.grant_agent();
    rig.phone
        .with(|script| script.latency = Duration::from_secs(3600));
    let start = Instant::now();
    assert_eq!(
        rig.input.agent_touch(Down, 0.5, 0.5).await,
        Err(InputError::Timeout)
    );
    assert!(start.elapsed() < Duration::from_millis(1100));
    sleep(Duration::from_secs(2)).await;
    assert_eq!(rig.seen(), [ControlEvent::Closed]);
}

/// USB may recover, and then the phone gets what waits in the channel, in order.
#[tokio::test(start_paused = true)]
async fn a_write_that_timed_out_is_still_followed_by_the_lift() {
    let mut rig = Rig::new().await;
    rig.input.touch(Down, 0.5, 0.5);
    settle().await;
    rig.phone
        .with(|script| script.latency = Duration::from_secs(3600));
    rig.input.touch(Move, 0.5, 0.6);
    sleep(Duration::from_secs(3)).await;
    let expected = [
        Touch(true, at(0.5, 0.5)),
        Touch(true, at(0.5, 0.6)),
        Touch(false, at(0.5, 0.6)),
    ];
    assert_eq!(rig.phone.writes(), expected);
    assert_eq!(rig.seen(), [ControlEvent::Closed]);
}

#[tokio::test(start_paused = true)]
async fn an_unplugged_idle_phone_closes_the_session() {
    let mut rig = Rig::new().await;
    rig.phone.with(|script| script.unplugged = true);
    sleep(Duration::from_millis(200)).await;
    assert_eq!(rig.seen(), [ControlEvent::Closed]);
    assert_eq!(
        rig.input.agent_key(0x28).await,
        Err(InputError::NotConnected)
    );
}

// Bring-up

#[tokio::test(start_paused = true)]
async fn input_before_ready_is_discarded_but_the_frame_is_kept() {
    let phone = FakePhone::default();
    let answer = Some((Orientation::Left, Duration::ZERO));
    phone.with(|script| script.landscape = answer);
    let connection = Connection(phone.clone());
    let mut rig = Rig::connecting(phone, async {
        sleep(Duration::from_secs(5)).await;
        Ok(connection)
    });
    rig.input.set_frame(LANDSCAPE.0, LANDSCAPE.1);
    rig.input.grant_agent();
    rig.input.touch(Down, 0.5, 0.5);
    rig.input.text("late".into());
    assert_eq!(
        rig.input.agent_key(0x28).await,
        Err(InputError::NotConnected)
    );
    settle().await;
    assert_eq!(rig.seen(), [ControlEvent::Connecting]);
    sleep(Duration::from_secs(6)).await;
    assert_eq!(rig.seen(), [ControlEvent::Ready]);
    assert_eq!(rig.phone.writes(), []);
    rig.input.agent_touch(Down, 0.0, 0.0).await.unwrap();
    assert_eq!(rig.phone.writes(), [Touch(true, (MAX, 0))]);
}

#[tokio::test(start_paused = true)]
async fn a_failed_bring_up_reports_why_and_ends() {
    let failure = Failure {
        reason: Unavailable::Busy,
        detail: "another process".into(),
        transient: false,
    };
    let mut rig = Rig::connecting(FakePhone::default(), async { Err(failure) });
    settle().await;
    let unavailable = ControlEvent::Unavailable(Unavailable::Busy, "another process".into());
    assert_eq!(rig.seen(), [ControlEvent::Connecting, unavailable]);
    assert_eq!(
        rig.input.agent_key(0x28).await,
        Err(InputError::NotConnected)
    );
    rig.session.close().await;
    assert_eq!(rig.events.recv().await, None);
}

#[tokio::test(start_paused = true)]
async fn close_interrupts_a_bring_up() {
    let mut rig = Rig::connecting(FakePhone::default(), std::future::pending());
    settle().await;
    let start = Instant::now();
    rig.session.close().await;
    assert!(start.elapsed() < Duration::from_millis(10));
    assert_eq!(rig.events.recv().await, Some(ControlEvent::Connecting));
    assert_eq!(rig.events.recv().await, Some(ControlEvent::Closed));
    assert_eq!(rig.events.recv().await, None);
}

#[tokio::test(start_paused = true)]
async fn the_simulated_session_arbitrates_like_a_real_one() {
    let (sender, mut events) = unbounded_channel();
    let session = ControlSession::simulated(sender);
    let input = session.input();
    assert_eq!(events.recv().await, Some(ControlEvent::Connecting));
    assert_eq!(events.recv().await, Some(ControlEvent::Ready));
    assert_eq!(
        input.agent_touch(Down, 0.5, 0.5).await,
        Err(InputError::Revoked)
    );
    let agent = input.grant_agent();
    assert_eq!(input.agent_touch(Down, 0.5, 0.5).await, Ok(()));
    input.touch(Down, 0.1, 0.1);
    assert_eq!(events.recv().await, Some(revoked(&agent)));
    assert_eq!(
        input.agent_touch(Up, 0.5, 0.5).await,
        Err(InputError::Revoked)
    );
    session.close().await;
    assert_eq!(events.recv().await, Some(ControlEvent::Closed));
}

/// Everything an iPhone is told, with its moment. The recording is older than the Android
/// support, and must not change because of it. Only a finger of the agent that is taken away
/// moves aside since then.
#[tokio::test(start_paused = true)]
async fn an_iphone_is_told_the_same_as_before_android() {
    let rig = Rig::new().await;
    let start = Instant::now();
    let mut log = Vec::new();
    for (name, act) in iphone_script() {
        log.push(format!("# {name}"));
        let seen = rig.phone.writes().len();
        let answers = act(rig.phone.clone(), rig.input.clone()).await;
        sleep(Duration::from_secs(1)).await;
        rig.phone.with(|script| {
            for (write, at) in &script.writes[seen..] {
                log.push(format!("{} {write:?}", (*at - start).as_millis()));
            }
        });
        log.extend(answers.into_iter().map(|answer| format!("= {answer:?}")));
        rig.input.revoke_agent();
        settle().await;
    }
    log.push("# close".into());
    rig.input.touch(Down, 0.4, 0.4);
    rig.input.key(0xE1, true);
    settle().await;
    let seen = rig.phone.writes().len();
    let phone = rig.phone.clone();
    rig.session.close().await;
    log.extend(
        phone.writes()[seen..]
            .iter()
            .map(|write| format!("{write:?}")),
    );
    log.push(format!("= open for {:?}", phone.kept_open()));
    let log = log.join("\n") + "\n";
    assert!(log == include_str!("iphone_writes.txt"), "{log}");
}

type Answers = Vec<Result<(), InputError>>;
type Scene = fn(FakePhone, InputHandle) -> BoxFuture<'static, Answers>;

fn iphone_script() -> Vec<(&'static str, Scene)> {
    fn fingers(input: &InputHandle) {
        input.touch(Down, 0.25, 0.75);
        input.touch(Move, 0.5, 0.5);
        input.touch(Up, 0.6, 0.4);
        input.touch(Down, 0.1, 0.1);
        input.touch(Down, 0.2, 0.2);
        input.touch(Cancel, 0.9, 0.9);
        input.touch(Down, 1.5, 0.5);
        input.touch(Move, 0.5, 0.5);
        input.touch(Up, 0.5, 0.5);
        input.touch(Down, 0.3, 0.3);
        input.touch(Up, 7.0, 7.0);
    }
    const BUTTONS: [Button; 6] = [
        Button::Home,
        Button::AppSwitcher,
        Button::Lock,
        Button::VolumeUp,
        Button::VolumeDown,
        Button::Siri,
    ];
    vec![
        ("human fingers", |_, input| {
            Box::pin(async move {
                fingers(&input);
                vec![]
            })
        }),
        (
            "landscape, turned over with a finger down",
            |phone, input| {
                Box::pin(async move {
                    let left = Some((Orientation::Left, Duration::from_millis(300)));
                    phone.with(|script| script.landscape = left);
                    input.touch(Down, 0.5, 0.5);
                    input.set_frame(LANDSCAPE.0, LANDSCAPE.1);
                    input.touch(Down, 0.5, 0.5);
                    sleep(Duration::from_millis(400)).await;
                    fingers(&input);
                    phone.with(|script| script.turned = Some(Orientation::Right));
                    sleep(Duration::from_secs(3)).await;
                    fingers(&input);
                    input.touch(Down, 0.25, 0.75);
                    input.set_frame(PORTRAIT.0, PORTRAIT.1);
                    input.touch(Move, 0.5, 0.5);
                    vec![]
                })
            },
        ),
        ("human keys and buttons", |_, input| {
            Box::pin(async move {
                input.key(0xE1, true);
                input.key(0x04, true);
                input.key(0x04, true);
                input.key(0x04, false);
                input.key(0, true);
                input.key(0xE8, true);
                input.text("你好 👋\n".into());
                input.key(0xE1, false);
                input.text(String::new());
                input.text("a".repeat(LONGEST_PASTE + 1));
                for button in BUTTONS {
                    input.button(button);
                    sleep(Duration::from_millis(1500)).await;
                }
                vec![]
            })
        }),
        ("agent", |_, input| {
            Box::pin(async move {
                let mut answers = vec![input.agent_touch(Down, 0.5, 0.5).await];
                input.grant_agent();
                for (phase, x, y) in [
                    (Move, 0.5, 0.5),
                    (Down, 0.5, 0.5),
                    (Down, 0.6, 0.6),
                    (Move, 0.5, 0.25),
                    (Up, 0.5, 0.25),
                    (Down, 0.1, 0.9),
                    (Cancel, 0.2, 0.8),
                    (Down, 1.1, 0.5),
                ] {
                    answers.push(input.agent_touch(phase, x, y).await);
                }
                for usage in [
                    0x28, 0x29, 0x2A, 0x2B, 0x2C, 0x4F, 0x50, 0x51, 0x52, 0, 0x3A,
                ] {
                    answers.push(input.agent_key(usage).await);
                }
                answers.push(input.agent_text("search".into()).await);
                answers.push(input.agent_text(String::new()).await);
                for button in BUTTONS {
                    answers.push(input.agent_button(button).await);
                }
                answers
            })
        }),
        ("a finger the agent forgot", |_, input| {
            Box::pin(async move {
                input.grant_agent();
                let answers = vec![input.agent_touch(Down, 0.5, 0.5).await];
                sleep(Duration::from_secs(6)).await;
                answers
            })
        }),
        ("the human takes over a drag", |_, input| {
            Box::pin(async move {
                input.grant_agent();
                let down = input.agent_touch(Down, 0.5, 0.5).await;
                input.touch(Down, 0.1, 0.1);
                input.touch(Up, 0.1, 0.1);
                vec![down, input.agent_touch(Move, 0.5, 0.6).await]
            })
        }),
        ("the human takes over a button", |_, input| {
            Box::pin(async move {
                input.grant_agent();
                let agent = input.clone();
                let press = tokio::spawn(async move { agent.agent_button(Button::Siri).await });
                sleep(Duration::from_millis(200)).await;
                input.key(0x04, true);
                input.key(0x04, false);
                vec![press.await.unwrap()]
            })
        }),
    ]
}
