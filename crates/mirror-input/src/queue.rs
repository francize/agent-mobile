//! What the input handles want, in order, for the one owner task to take.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};

use tokio::sync::{Notify, oneshot};
use tokio::time::Instant;

use crate::orientation::in_frame;
use crate::types::{Button, InputError, TouchPhase};

/// Usages of the modifier keys.
const MODIFIERS: std::ops::RangeInclusive<u16> = 0xE0..=0xE7;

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

    /// Whether this ends the grant of the agent when a human does it. A modifier alone does not: it may belong to a
    /// shortcut of the Mac.
    pub fn takes_over(&self) -> bool {
        match self {
            Self::Key { usage, down } => *down && !MODIFIERS.contains(usage),
            Self::Stroke { .. } | Self::Button(_) | Self::Text(_) => true,
            Self::Touch { phase, x, y } => *phase == TouchPhase::Down && in_frame(*x, *y),
        }
    }
}

#[derive(Debug)]
pub(crate) enum Item {
    Frame(u32, u32),
    /// Which turn of the phone the visible frame shows.
    Turn(u32),
    /// The same for the frames that the agent gets.
    AgentTurn(u32),
    /// With its number, which no other grant has.
    Grant(u64),
    Revoke,
    Human {
        action: Action,
        at: Instant,
    },
    Agent {
        action: Action,
        at: Instant,
        /// The grant it counts on. `None`: any.
        grant: Option<u64>,
        reply: Reply,
    },
    /// Whatever the agent holds goes up, and it may go on.
    LetGo {
        grant: Option<u64>,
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
            Self::Frame(..) | Self::Turn(_) | Self::AgentTurn(_) | Self::Grant(_) | Self::Revoke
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
    /// A human did something that ends the last grant.
    taken: bool,
    turn: u32,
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
            taken: false,
            turn: 0,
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
        match &item {
            Item::Turn(t) => state.turn = *t,
            Item::Grant(_) => state.taken = false,
            Item::Human { action, .. } => state.taken |= action.takes_over(),
            _ => {}
        }
        match state.items.back_mut() {
            Some(last) if last.is_human_move() && item.is_human_move() => *last = item,
            _ => state.items.push_back(item),
        }
        drop(state);
        self.wake.notify_one();
    }

    /// Known as soon as the human did it, before the owner of the finger gets to it.
    pub fn is_taken(&self) -> bool {
        self.lock().taken
    }

    pub fn turn(&self) -> u32 {
        self.lock().turn
    }

    // Only the owner waits here. Leave these items in order for its normal loop.
    pub async fn interrupted(&self, turns: (u32, u32), grant: Option<u64>) {
        loop {
            {
                let state = self.lock();
                if state.link == Link::Closed
                    || state.items.iter().any(|item| match item {
                        Item::Revoke | Item::Grant(_) => true,
                        Item::Turn(t) => *t != turns.0,
                        Item::AgentTurn(t) => *t != turns.1,
                        Item::LetGo { grant: g } => g.is_none() || *g == grant,
                        Item::Human { action, .. } => action.takes_over(),
                        _ => false,
                    })
                {
                    return;
                }
            }
            self.wake.notified().await;
        }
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
