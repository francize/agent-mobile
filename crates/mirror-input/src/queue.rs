//! What the input handles want, in order, for the one owner task to take.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};

use tokio::sync::{Notify, oneshot};
use tokio::time::Instant;

use crate::types::{Button, InputError, TouchPhase};

pub(crate) type Reply = oneshot::Sender<Result<(), InputError>>;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Action {
    Touch {
        phase: TouchPhase,
        x: f64,
        y: f64,
    },
    /// One edge of a key the human holds.
    Key {
        usage: u16,
        down: bool,
    },
    /// Press and release.
    Stroke {
        usage: u16,
    },
    Button(Button),
    Text(String),
}

impl Action {
    fn is_move(&self) -> bool {
        matches!(
            self,
            Self::Touch {
                phase: TouchPhase::Move,
                ..
            }
        )
    }
}

#[derive(Debug)]
pub(crate) enum Item {
    Frame(u32, u32),
    /// Which turn of the phone the visible frame shows.
    Turn(u32),
    /// The same for the frames that the agent gets.
    AgentTurn(u32),
    Grant,
    Revoke,
    Human {
        action: Action,
        at: Instant,
    },
    Agent {
        action: Action,
        at: Instant,
        reply: Reply,
    },
}

impl Item {
    fn is_human_move(&self) -> bool {
        matches!(self, Self::Human { action, .. } if action.is_move())
    }

    /// Settings are kept while the tunnel comes up. Input is not: nobody wants a tap
    /// from ten seconds ago.
    fn is_setting(&self) -> bool {
        matches!(
            self,
            Self::Frame(..) | Self::Turn(_) | Self::AgentTurn(_) | Self::Grant | Self::Revoke
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Link {
    Connecting,
    Ready,
    Closed,
}

#[derive(Debug)]
struct State {
    link: Link,
    items: VecDeque<Item>,
}

/// Many producers, one consumer.
#[derive(Debug)]
pub(crate) struct Queue {
    state: Mutex<State>,
    wake: Notify,
}

impl Queue {
    pub fn new() -> Self {
        let state = State {
            link: Link::Connecting,
            items: VecDeque::new(),
        };
        Self {
            state: Mutex::new(state),
            wake: Notify::new(),
        }
    }

    /// Never blocks. A dropped agent item answers its caller with `NotConnected`.
    pub fn push(&self, item: Item) {
        let mut state = self.lock();
        let accepted = match state.link {
            Link::Ready => true,
            Link::Connecting => item.is_setting(),
            Link::Closed => false,
        };
        if !accepted {
            return;
        }
        match state.items.back_mut() {
            Some(last) if last.is_human_move() && item.is_human_move() => *last = item,
            _ => state.items.push_back(item),
        }
        drop(state);
        self.wake.notify_one();
    }

    pub fn ready(&self) {
        let mut state = self.lock();
        if state.link == Link::Connecting {
            state.link = Link::Ready;
        }
    }

    pub fn close(&self) {
        let mut state = self.lock();
        state.link = Link::Closed;
        state.items.clear();
        drop(state);
        self.wake.notify_one();
    }

    /// `None` once closed. Cancel safe.
    pub async fn next(&self) -> Option<Item> {
        loop {
            {
                let mut state = self.lock();
                if state.link == Link::Closed {
                    return None;
                }
                if let Some(item) = state.items.pop_front() {
                    return Some(item);
                }
            }
            self.wake.notified().await;
        }
    }

    pub async fn closed(&self) {
        while self.lock().link != Link::Closed {
            self.wake.notified().await;
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
