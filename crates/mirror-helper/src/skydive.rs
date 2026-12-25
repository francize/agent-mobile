//! At most one Skydive session, and who may move the finger while it runs.

use std::future::pending;
use std::time::Duration;

use mirror_input::{AndroidLink, InputHandle};
use skydive_session::{
    Control, ErrorCode, Event as Update, Peer, PhoneInput, SessionConfig, VideoFrame,
};
use tokio::sync::mpsc::{self, error::TrySendError};
use tokio::task::JoinHandle;
use tokio::time::{Instant, timeout_at};

use crate::phone::{AgentPhone, AndroidAgentPhone, touch_phase};
use crate::protocol::{Event, SessionState};
use crate::video::VideoLane;

/// How long a session may take to say goodbye before it is cut off. Its own limits are shorter.
const STOP_TIMEOUT: Duration = Duration::from_secs(5);
const CONTROL_QUEUE: usize = 32;

type Failure = (ErrorCode, String);

pub struct Skydive {
    out: mpsc::UnboundedSender<Event>,
    run: Option<Run>,
}

struct Run {
    /// An Android phone encodes its picture itself. On an iPhone the app does.
    encoder: Option<AndroidLink>,
    input: InputHandle,
    control: mpsc::Sender<Control>,
    updates: mpsc::UnboundedReceiver<Update>,
    video: VideoLane,
    task: JoinHandle<()>,
    mode: Mode,
    /// Last state sent to the app, so none is sent twice.
    shown: SessionState,
    closing: Option<Closing>,
}

/// Whether the agent may use the phone.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    /// It may, but has nothing to do yet.
    Connecting,
    Active,
    /// Not until the user's next instruction, after a halt, a pause or human input.
    Held,
}

struct Closing {
    deadline: Instant,
    /// Why we ended it. What goes wrong on the way out is a consequence, and not reported.
    failure: Option<Failure>,
}

impl Skydive {
    pub fn new(out: mpsc::UnboundedSender<Event>) -> Self {
        Self { out, run: None }
    }

    pub fn is_running(&self) -> bool {
        self.run.is_some()
    }

    /// Whether the session looks at the phone right now.
    pub fn is_watching(&self) -> bool {
        self.run
            .as_ref()
            .is_some_and(|run| run.closing.is_none() && run.shown != SessionState::Paused)
    }

    /// Only when none is running.
    pub fn start(&mut self, peer: Peer, input: InputHandle, size: (u32, u32)) {
        self.begin(peer, AgentPhone(input.clone()), input, size, None);
    }

    /// The same for an Android phone.
    pub fn start_android(
        &mut self,
        peer: Peer,
        input: InputHandle,
        size: (u32, u32),
        link: AndroidLink,
    ) {
        let phone = AndroidAgentPhone(AgentPhone(input.clone()));
        self.begin(peer, phone, input, size, Some(link));
    }

    fn begin(
        &mut self,
        peer: Peer,
        phone: impl PhoneInput + 'static,
        input: InputHandle,
        size: (u32, u32),
        encoder: Option<AndroidLink>,
    ) {
        let (control, control_rx) = mpsc::channel(CONTROL_QUEUE);
        let (updates_tx, updates) = mpsc::unbounded_channel();
        let (video, video_rx) = VideoLane::new();
        input.grant_agent();
        let config = SessionConfig { peer, size };
        let task = skydive_session::run(config, phone, control_rx, video_rx, updates_tx);
        self.run = Some(Run {
            encoder,
            input,
            control,
            updates,
            video,
            task: tokio::spawn(task),
            mode: Mode::Connecting,
            shown: SessionState::Connecting,
            closing: None,
        });
        self.emit(session(SessionState::Connecting, None));
    }

    /// Lifts the agent finger now and ends the session. The first reason wins.
    pub fn stop(&mut self, failure: Option<Failure>) {
        if let Some(run) = &mut self.run {
            run.stop(failure);
        }
    }

    pub fn halt(&mut self) {
        self.hold(Control::Halt);
    }

    pub fn pause(&mut self) {
        self.hold(Control::Pause);
    }

    /// Lifts the agent finger before anything else happens.
    fn hold(&mut self, control: Control) {
        let Some(run) = &mut self.run else { return };
        run.mode = Mode::Held;
        // First the reason, then the revoke, or the session takes it for a human touch.
        run.send(control);
        run.input.revoke_agent();
    }

    pub fn resume(&mut self) {
        let Some(run) = &mut self.run else { return };
        run.rearm();
        run.send(Control::Resume);
    }

    /// The human took the phone. Before the session is ready there is nothing to interrupt.
    pub fn taken_over(&mut self) {
        let Some(run) = &mut self.run else { return };
        if run.mode == Mode::Active {
            run.mode = Mode::Held;
            run.send(Control::Pause);
        }
    }

    pub fn text(&mut self, text: String) {
        let Some(run) = &mut self.run else { return };
        run.rearm();
        run.send(Control::Text(text));
    }

    pub fn mic(&mut self, on: bool) {
        let Some(run) = &mut self.run else { return };
        if on {
            run.rearm();
        }
        run.send(Control::Mic(on));
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        if let Some(run) = &mut self.run {
            run.send(Control::Resize(w, h));
        }
    }

    pub fn video(&mut self, frame: VideoFrame) {
        let Some(run) = &mut self.run else { return };
        if run.closing.is_none() && run.video.push(frame) {
            self.emit(Event::Keyframe);
        }
    }

    /// The next update of the session. Cancel safe; pending while there is none.
    pub async fn next(&mut self) -> Update {
        match &mut self.run {
            Some(run) => run.next().await,
            None => pending().await,
        }
    }

    pub fn on_update(&mut self, update: Update) {
        let Some(run) = &mut self.run else { return };
        let closed = matches!(update, Update::Closed { .. });
        let event = run.translate(update);
        if closed {
            self.run = None;
        }
        if let Some(event) = event {
            self.emit(event);
        }
    }

    pub async fn shutdown(&mut self) {
        self.stop(None);
        let Some(mut run) = self.run.take() else {
            return;
        };
        // `None` once the task is gone, and with it the connection.
        while let Some(update) = run.updates.recv().await {
            if let Some(event) = run.translate(update) {
                self.emit(event);
            }
        }
    }

    fn emit(&self, event: Event) {
        let encoder = self.run.as_ref().and_then(|run| run.encoder.as_ref());
        match (encoder, &event) {
            (Some(phone), Event::Keyframe) => phone.agent_key_frame(),
            _ => drop(self.out.send(event)),
        }
    }
}

impl Run {
    /// A closed channel means the session has just ended, and its last update says why.
    fn send(&mut self, control: Control) {
        if self.closing.is_some() {
            return;
        }
        if let Err(TrySendError::Full(_)) = self.control.try_send(control) {
            self.stop(Some((
                ErrorCode::Service,
                "the session does not respond".into(),
            )));
        }
    }

    fn stop(&mut self, failure: Option<Failure>) {
        if self.closing.is_some() {
            return;
        }
        let patience = match self.control.try_send(Control::Stop) {
            Ok(()) => STOP_TIMEOUT,
            Err(_) => Duration::ZERO,
        };
        self.closing = Some(Closing {
            deadline: Instant::now() + patience,
            failure,
        });
        self.input.revoke_agent();
    }

    fn allow(&mut self) {
        if self.closing.is_none() {
            self.mode = Mode::Active;
            self.input.grant_agent();
        }
    }

    /// Any new instruction ends a hold. While connecting the agent has its grant
    /// already, and staying in that mode keeps human touches from pausing it.
    fn rearm(&mut self) {
        if self.mode != Mode::Connecting {
            self.allow();
        }
    }

    async fn next(&mut self) -> Update {
        let update = match &self.closing {
            Some(closing) => timeout_at(closing.deadline, self.updates.recv())
                .await
                .unwrap_or(None),
            None => self.updates.recv().await,
        };
        if let Some(update) = update {
            return update;
        }
        self.task.abort();
        let died = || {
            (
                ErrorCode::Service,
                "the session ended unexpectedly".to_owned(),
            )
        };
        Update::Closed {
            error: self.closing.is_none().then(died),
        }
    }

    fn translate(&mut self, update: Update) -> Option<Event> {
        let event = match update {
            Update::Ready => {
                if self.mode == Mode::Connecting {
                    self.allow();
                }
                return self.show(SessionState::Ready);
            }
            Update::Streaming => return self.show(SessionState::Streaming),
            Update::Resumed => return self.show(SessionState::Ready),
            Update::Paused => return self.show(SessionState::Paused),
            Update::Closed { error } => {
                self.input.revoke_agent();
                let failure = match self.closing.take() {
                    Some(closing) => closing.failure,
                    None => error,
                };
                session(SessionState::Closed, failure)
            }
            Update::Accepted => Event::Accepted,
            Update::Action { name, status } => Event::Action { name, status },
            Update::Safety { active } => Event::Safety { active },
            Update::Touch { phase, x, y } => Event::AgentTouch {
                phase: touch_phase(phase),
                x,
                y,
            },
            Update::KeyframeNeeded => Event::Keyframe,
            Update::Mic { on, error } => Event::Mic { on, error },
            Update::Level(rms) => Event::Level { rms },
        };
        Some(event)
    }

    fn show(&mut self, state: SessionState) -> Option<Event> {
        let changed = std::mem::replace(&mut self.shown, state) != state;
        changed.then(|| session(state, None))
    }
}

pub fn session(state: SessionState, failure: Option<Failure>) -> Event {
    let (code, error) = failure.unzip();
    Event::Session { state, code, error }
}

#[cfg(test)]
mod tests {
    use mirror_input::{ControlEvent, ControlSession, InputError, TouchPhase};
    use skydive_session::Phase;
    use tokio::sync::mpsc::error::TryRecvError;
    use tokio::time::timeout;

    use super::*;

    /// A `Skydive` whose session is played by the test.
    struct Stage {
        skydive: Skydive,
        out: mpsc::UnboundedReceiver<Event>,
        control: mpsc::Receiver<Control>,
        updates: Option<mpsc::UnboundedSender<Update>>,
        phone: ControlSession,
    }

    impl Stage {
        async fn connecting() -> Self {
            let (phone_tx, mut phone_rx) = mpsc::unbounded_channel();
            let phone = ControlSession::simulated(phone_tx);
            while phone_rx.recv().await != Some(ControlEvent::Ready) {}
            let (out_tx, out) = mpsc::unbounded_channel();
            let (control_tx, control) = mpsc::channel(CONTROL_QUEUE);
            let (updates_tx, updates) = mpsc::unbounded_channel();
            let input = phone.input();
            input.grant_agent();
            let mut skydive = Skydive::new(out_tx);
            skydive.run = Some(Run {
                encoder: None,
                input,
                control: control_tx,
                updates,
                video: VideoLane::new().0,
                task: tokio::spawn(pending()),
                mode: Mode::Connecting,
                shown: SessionState::Connecting,
                closing: None,
            });
            Self {
                skydive,
                out,
                control,
                updates: Some(updates_tx),
                phone,
            }
        }

        async fn ready() -> Self {
            let mut stage = Self::connecting().await;
            stage.play(Update::Ready).await;
            assert_eq!(stage.shown(), [session(SessionState::Ready, None)]);
            stage
        }

        async fn play(&mut self, update: Update) {
            self.updates.as_ref().unwrap().send(update).unwrap();
            self.step().await;
        }

        async fn step(&mut self) {
            let update = timeout(Duration::from_secs(5), self.skydive.next())
                .await
                .unwrap();
            self.skydive.on_update(update);
        }

        fn shown(&mut self) -> Vec<Event> {
            std::iter::from_fn(|| self.out.try_recv().ok()).collect()
        }

        fn sent(&mut self) -> Vec<Control> {
            std::iter::from_fn(|| self.control.try_recv().ok()).collect()
        }

        async fn agent_allowed(&self) -> bool {
            let input = self.phone.input();
            let allowed = input.agent_touch(TouchPhase::Down, 0.5, 0.5).await;
            if allowed.is_ok() {
                input.agent_touch(TouchPhase::Up, 0.5, 0.5).await.unwrap();
            }
            assert!(
                matches!(allowed, Ok(()) | Err(InputError::Revoked)),
                "{allowed:?}"
            );
            allowed.is_ok()
        }
    }

    #[tokio::test]
    async fn halt_and_pause_revoke_until_the_next_instruction() {
        let mut stage = Stage::ready().await;
        assert!(stage.agent_allowed().await);
        for again in [
            Control::Text("go".into()),
            Control::Mic(true),
            Control::Resume,
        ] {
            for hold in [Control::Halt, Control::Pause] {
                match hold {
                    Control::Halt => stage.skydive.halt(),
                    _ => stage.skydive.pause(),
                }
                assert!(!stage.agent_allowed().await, "{hold:?}");
                match &again {
                    Control::Text(text) => stage.skydive.text(text.clone()),
                    Control::Mic(on) => stage.skydive.mic(*on),
                    _ => stage.skydive.resume(),
                }
                assert!(stage.agent_allowed().await, "{hold:?} then {again:?}");
                assert_eq!(stage.sent(), [hold, again.clone()]);
            }
        }
    }

    #[tokio::test]
    async fn mic_off_and_resize_do_not_end_a_halt() {
        let mut stage = Stage::ready().await;
        stage.skydive.halt();
        stage.skydive.mic(false);
        stage.skydive.resize(1056, 488);
        assert!(!stage.agent_allowed().await);
        assert_eq!(
            stage.sent(),
            [
                Control::Halt,
                Control::Mic(false),
                Control::Resize(1056, 488)
            ]
        );
    }

    #[tokio::test]
    async fn a_takeover_pauses_only_a_session_that_may_act() {
        let mut stage = Stage::ready().await;
        stage.skydive.taken_over();
        stage.skydive.taken_over();
        assert_eq!(stage.sent(), [Control::Pause]);
        stage.skydive.resume();
        stage.skydive.halt();
        stage.skydive.taken_over();
        assert_eq!(stage.sent(), [Control::Resume, Control::Halt]);
    }

    #[tokio::test]
    async fn a_touch_while_connecting_costs_nothing() {
        let mut stage = Stage::connecting().await;
        let human = stage.phone.input();
        human.touch(TouchPhase::Down, 0.5, 0.5);
        human.touch(TouchPhase::Up, 0.5, 0.5);
        stage.skydive.taken_over();
        assert!(!stage.agent_allowed().await);
        stage.play(Update::Ready).await;
        assert!(stage.agent_allowed().await);
        assert_eq!(stage.sent(), []);
    }

    #[tokio::test]
    async fn a_pause_while_connecting_outlives_ready() {
        let mut stage = Stage::connecting().await;
        stage.skydive.pause();
        stage.play(Update::Ready).await;
        assert!(!stage.agent_allowed().await);
    }

    #[tokio::test]
    async fn states_are_shown_once_and_resumed_is_ready() {
        let mut stage = Stage::ready().await;
        for update in [
            Update::Paused,
            Update::Paused,
            Update::Resumed,
            Update::Ready,
        ] {
            stage.play(update).await;
        }
        let states = [SessionState::Paused, SessionState::Ready].map(|s| session(s, None));
        assert_eq!(stage.shown(), states);
    }

    #[tokio::test]
    async fn updates_become_events() {
        let mut stage = Stage::ready().await;
        stage
            .play(Update::Touch {
                phase: Phase::Cancel,
                x: 0.25,
                y: 0.5,
            })
            .await;
        stage.play(Update::KeyframeNeeded).await;
        stage
            .play(Update::Mic {
                on: false,
                error: Some("no input device".into()),
            })
            .await;
        let touch = Event::AgentTouch {
            phase: TouchPhase::Cancel,
            x: 0.25,
            y: 0.5,
        };
        let mic = Event::Mic {
            on: false,
            error: Some("no input device".into()),
        };
        assert_eq!(stage.shown(), [touch, Event::Keyframe, mic]);
    }

    #[tokio::test]
    async fn stop_revokes_and_reports_our_reason() {
        let ours = (ErrorCode::Device, "gone".to_owned());
        let theirs = (ErrorCode::Network, "lost".to_owned());
        for reason in [None, Some(ours)] {
            for error in [None, Some(theirs.clone())] {
                let mut stage = Stage::ready().await;
                stage.skydive.stop(reason.clone());
                assert!(!stage.agent_allowed().await);
                stage.skydive.text("too late".into());
                assert_eq!(stage.sent(), [Control::Stop]);
                stage.play(Update::Closed { error }).await;
                assert_eq!(
                    stage.shown(),
                    [session(SessionState::Closed, reason.clone())]
                );
                assert!(!stage.skydive.is_running());
            }
        }
    }

    #[tokio::test]
    async fn a_failure_of_the_session_survives_a_late_instruction() {
        let mut stage = Stage::ready().await;
        let error = Some((ErrorCode::NotAllowed, "HTTP 403".to_owned()));
        stage.control.close();
        stage.skydive.text("too late".into());
        stage
            .play(Update::Closed {
                error: error.clone(),
            })
            .await;
        assert_eq!(stage.shown(), [session(SessionState::Closed, error)]);
        assert!(!stage.agent_allowed().await);
    }

    #[tokio::test]
    async fn a_session_that_ignores_stop_is_cut_off() {
        let mut stage = Stage::ready().await;
        let started = Instant::now();
        stage.skydive.stop(None);
        stage.step().await;
        assert!(started.elapsed() >= STOP_TIMEOUT);
        assert_eq!(stage.shown(), [session(SessionState::Closed, None)]);
    }

    #[tokio::test]
    async fn a_session_that_takes_no_controls_is_cut_off_at_once() {
        let mut stage = Stage::ready().await;
        for _ in 0..=CONTROL_QUEUE {
            stage.skydive.mic(false);
        }
        stage.step().await;
        let failure = (
            ErrorCode::Service,
            "the session does not respond".to_owned(),
        );
        assert_eq!(
            stage.shown(),
            [session(SessionState::Closed, Some(failure))]
        );
        assert!(!stage.agent_allowed().await);
    }

    #[tokio::test]
    async fn a_session_that_vanishes_is_an_error() {
        let mut stage = Stage::ready().await;
        stage.updates = None;
        stage.step().await;
        let failure = (
            ErrorCode::Service,
            "the session ended unexpectedly".to_owned(),
        );
        assert_eq!(
            stage.shown(),
            [session(SessionState::Closed, Some(failure))]
        );
        assert_eq!(stage.control.try_recv(), Err(TryRecvError::Disconnected));
        assert!(!stage.agent_allowed().await);
    }
}
