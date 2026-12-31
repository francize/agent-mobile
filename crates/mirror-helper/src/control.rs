//! At most one control session. The next one opens only after the last one let go of the phone.

use std::collections::HashMap;
use std::future::pending;
use std::sync::Arc;
use std::time::Duration;

use mirror_input::{AndroidLink, Apps, ControlEvent, ControlSession, InputHandle};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::timeout;

use crate::agent::sight::{Lane, Sight};
use crate::backend::Backend;

/// Only for a stuck tunnel: the writes that lift fingers and keys have limits of their own.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(5);

pub struct Control {
    backend: Backend,
    state: State,
    /// Device to open as soon as the current session is closed.
    wanted: Option<Target>,
    /// Where the eyes of a phone start and end, by its id.
    lanes: HashMap<String, Lane>,
    frame: Option<(u32, u32)>,
    /// Which turn of an Android phone the shown frame has.
    turn: u32,
    ready: bool,
}

pub enum Target {
    /// By UDID.
    Iphone(String),
    Android {
        serial: String,
        link: AndroidLink,
    },
}

impl Target {
    fn id(&self) -> &str {
        match self {
            Self::Iphone(udid) => udid,
            Self::Android { serial, .. } => serial,
        }
    }
}

/// What an outside agent uses of the connected phone, next to its input side.
#[derive(Clone)]
pub struct Reach {
    pub eyes: Arc<Sight>,
    pub apps: Arc<dyn Apps>,
    pub android: bool,
}

enum State {
    Idle,
    Open {
        session: ControlSession,
        input: InputHandle,
        events: mpsc::UnboundedReceiver<ControlEvent>,
        android: Option<AndroidLink>,
        reach: Reach,
    },
    Closing(JoinHandle<()>),
}

impl Control {
    pub fn new(backend: Backend) -> Self {
        Self {
            backend,
            state: State::Idle,
            wanted: None,
            lanes: HashMap::new(),
            frame: None,
            turn: 0,
            ready: false,
        }
    }

    pub fn connect(&mut self, target: Target) {
        self.wanted = Some(target);
        self.close();
        self.open_wanted();
    }

    pub fn disconnect(&mut self) {
        self.wanted = None;
        self.close();
    }

    pub fn is_idle(&self) -> bool {
        matches!(self.state, State::Idle)
    }

    pub fn input(&self) -> Option<&InputHandle> {
        match &self.state {
            State::Open { input, .. } => Some(input),
            _ => None,
        }
    }

    /// The input side, once the phone accepts touches.
    pub fn ready_input(&self) -> Option<InputHandle> {
        self.input().filter(|_| self.ready).cloned()
    }

    /// The phone of the open session, when it is an Android phone.
    pub fn android(&self) -> Option<&AndroidLink> {
        match &self.state {
            State::Open { android, .. } => android.as_ref(),
            _ => None,
        }
    }

    pub fn reach(&self) -> Option<Reach> {
        match &self.state {
            State::Open { reach, .. } => Some(reach.clone()),
            _ => None,
        }
    }

    /// Remembered like the frame. An iPhone never hears of it.
    pub fn set_turn(&mut self, turn: u32) {
        self.turn = turn;
        if self.android().is_none() {
            return;
        }
        if let Some(input) = self.input() {
            input.set_turn(turn);
        }
    }

    /// Remembered for sessions that open later.
    pub fn set_frame(&mut self, w: u32, h: u32) {
        self.frame = Some((w, h));
        if let Some(input) = self.input() {
            input.set_frame(w, h);
        }
    }

    /// The next change of the session. Cancel safe; pending while there is none.
    /// Every session that was opened ends with exactly one `Closed` or `Unavailable`.
    pub async fn next(&mut self) -> ControlEvent {
        let event = match &mut self.state {
            State::Idle => pending().await,
            State::Open { events, .. } => events.recv().await.unwrap_or(ControlEvent::Closed),
            State::Closing(task) => {
                let _ = task.await;
                self.state = State::Idle;
                self.open_wanted();
                return ControlEvent::Closed;
            }
        };
        match event {
            ControlEvent::AgentRevoked(_)
            | ControlEvent::PasteRefused
            | ControlEvent::VirtualWait(_) => {}
            ControlEvent::Ready => self.ready = true,
            ControlEvent::Connecting => self.ready = false,
            ControlEvent::Unavailable(..) | ControlEvent::Closed => {
                self.ready = false;
                self.end_eyes();
                self.state = State::Idle;
            }
        }
        event
    }

    /// True when there was a session to close.
    pub async fn shutdown(&mut self) -> bool {
        self.disconnect();
        if self.is_idle() {
            return false;
        }
        self.next().await;
        true
    }

    /// Nobody has the phone any more. Returns at once, see `eyes_ended`.
    pub fn end_eyes(&self) {
        if let State::Open { reach, .. } = &self.state {
            reach.eyes.end();
        }
    }

    /// Until nothing of them is left on any phone. Counts what was asked for until now.
    pub fn eyes_ended(&self) -> impl Future<Output = ()> + use<> {
        let lanes: Vec<Lane> = self.lanes.values().cloned().collect();
        async move {
            for lane in lanes {
                lane.idle().await;
            }
        }
    }

    fn close(&mut self) {
        self.ready = false;
        self.end_eyes();
        self.state = match std::mem::replace(&mut self.state, State::Idle) {
            State::Open { session, .. } => State::Closing(tokio::spawn(async move {
                let _ = timeout(CLOSE_TIMEOUT, session.close()).await;
            })),
            other => other,
        };
    }

    fn open_wanted(&mut self) {
        if !self.is_idle() {
            return;
        }
        let Some(target) = self.wanted.take() else {
            return;
        };
        let (tx, events) = mpsc::unbounded_channel();
        let lane = self.lanes.entry(target.id().into()).or_default().clone();
        let reach = Reach {
            eyes: Arc::new(Sight::new(self.backend.eyes(&target), lane)),
            apps: self.backend.apps(&target),
            android: self.backend.is_android(&target),
        };
        let (session, android) = match target {
            Target::Iphone(udid) => (self.backend.open_control(udid, tx), None),
            Target::Android { link, .. } => (
                self.backend.open_android_control(link.clone(), tx),
                Some(link),
            ),
        };
        let input = session.input();
        if android.is_some() {
            input.set_turn(self.turn);
        }
        if let Some((w, h)) = self.frame {
            input.set_frame(w, h);
        }
        self.state = State::Open {
            session,
            input,
            events,
            android,
            reach,
        };
    }
}

#[cfg(test)]
mod tests {
    use mirror_input::TouchPhase::{Down, Move};

    use super::*;

    #[tokio::test]
    async fn an_iphone_never_hears_of_turns() {
        let mut control = Control::new(Backend::simulated());
        control.connect(Target::Iphone("IPHONE".into()));
        while control.next().await != ControlEvent::Ready {}
        let input = control.ready_input().unwrap();
        input.grant_agent();
        input.agent_touch(Down, 0.5, 0.5).await.unwrap();
        control.set_turn(7);
        assert_eq!(input.agent_touch(Move, 0.6, 0.5).await, Ok(()));
    }
}
