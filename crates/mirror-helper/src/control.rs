//! At most one control session. The next one opens only after the last one let go of the phone.

use std::future::pending;
use std::time::Duration;

use mirror_input::{AndroidLink, ControlEvent, ControlSession, InputHandle};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::timeout;

use crate::backend::Backend;

/// Only for a stuck tunnel: the writes that lift fingers and keys have limits of their own.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(5);

pub struct Control {
    backend: Backend,
    state: State,
    /// Device to open as soon as the current session is closed.
    wanted: Option<Target>,
    frame: Option<(u32, u32)>,
    /// Which turn of an Android phone the shown frame has.
    turn: u32,
    ready: bool,
}

pub enum Target {
    /// By UDID.
    Iphone(String),
    Android(AndroidLink),
}

enum State {
    Idle,
    Open {
        session: ControlSession,
        input: InputHandle,
        events: mpsc::UnboundedReceiver<ControlEvent>,
        android: Option<AndroidLink>,
    },
    Closing(JoinHandle<()>),
}

impl Control {
    pub fn new(backend: Backend) -> Self {
        Self {
            backend,
            state: State::Idle,
            wanted: None,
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
            ControlEvent::AgentRevoked | ControlEvent::PasteRefused => {}
            ControlEvent::Ready => self.ready = true,
            ControlEvent::Connecting => self.ready = false,
            ControlEvent::Unavailable(..) | ControlEvent::Closed => {
                self.ready = false;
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

    fn close(&mut self) {
        self.ready = false;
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
        let (session, android) = match target {
            Target::Iphone(udid) => (self.backend.open_control(udid, tx), None),
            Target::Android(link) => (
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
