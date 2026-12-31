//! The public face of one control connection.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tokio::sync::{mpsc::UnboundedSender, oneshot};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::android::{AndroidLink, AndroidPhone};
use crate::owner::{self, Phone};
use crate::queue::{Action, Item, Queue};
use crate::sim::{SimOptions, SimPhone};
use crate::tunnel::{self, Failure};
use crate::types::{Button, InputError, TouchPhase, Unavailable};

/// `Connecting` comes first. A session ends with exactly one `Unavailable` or `Closed`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlEvent {
    Connecting,
    /// Touches arrive from now on. Earlier ones were discarded.
    Ready,
    /// It never got ready. The text is for logs and bug reports.
    Unavailable(Unavailable, String),
    /// Closed by the caller, or the connection failed.
    Closed,
    /// A human touch, key, button or paste took over from an agent that was allowed to act. With
    /// the number of its grant: the next one may have been given by the time this is heard.
    AgentRevoked(u64),
    /// The phone did not take the text that the human pasted.
    PasteRefused,
    /// An agent action is waiting for input on display zero to end.
    VirtualWait(u32),
}

/// One control connection to one phone. Dropping it lifts everything too, but only
/// `close` waits for that.
#[derive(Debug)]
pub struct ControlSession {
    queue: Arc<Queue>,
    task: JoinHandle<()>,
}

impl ControlSession {
    /// Returns at once. Must be called within a tokio runtime.
    pub fn open(udid: String, events: UnboundedSender<ControlEvent>) -> Self {
        Self::start(events, async move { tunnel::connect(&udid).await })
    }

    /// An Android phone whose picture is already on its way.
    pub fn android(link: AndroidLink, events: UnboundedSender<ControlEvent>) -> Self {
        link.notices(&events);
        Self::start(events, async { Ok(AndroidPhone(link, 0)) })
    }

    /// The same arbitration with a simulated iPhone of its own. See `SimPhone::control`.
    pub fn simulated(events: UnboundedSender<ControlEvent>) -> Self {
        SimPhone::new(SimOptions::default()).control(events)
    }

    pub(crate) fn start<P: Phone>(
        events: UnboundedSender<ControlEvent>,
        connect: impl Future<Output = Result<P, Failure>> + Send + 'static,
    ) -> Self {
        let queue = Arc::new(Queue::new());
        let task = tokio::spawn(drive(queue.clone(), events, connect));
        Self { queue, task }
    }

    pub fn input(&self) -> InputHandle {
        InputHandle {
            queue: self.queue.clone(),
            grant: None,
        }
    }

    /// Lifts every finger and key, then lets go of the phone.
    pub async fn close(mut self) {
        self.queue.close();
        let _ = (&mut self.task).await;
    }
}

impl Drop for ControlSession {
    fn drop(&mut self) {
        self.queue.close();
    }
}

async fn drive<P: Phone>(
    queue: Arc<Queue>,
    events: UnboundedSender<ControlEvent>,
    connect: impl Future<Output = Result<P, Failure>>,
) {
    let _ = events.send(ControlEvent::Connecting);
    let phone = tokio::select! {
        biased;
        () = queue.closed() => None,
        result = connect => Some(result),
    };
    let last = match phone {
        None => ControlEvent::Closed,
        Some(Err(failure)) => ControlEvent::Unavailable(failure.reason, failure.detail),
        Some(Ok(phone)) => {
            queue.ready();
            let _ = events.send(ControlEvent::Ready);
            owner::run(phone, &queue, &events).await;
            ControlEvent::Closed
        }
    };
    queue.close();
    let _ = events.send(last);
}

/// Where touches come from. Cheap to clone. Outlives the session harmlessly.
#[derive(Debug, Clone)]
pub struct InputHandle {
    queue: Arc<Queue>,
    /// The only grant of the agent under which this one may act for it. `None`: any.
    grant: Option<u64>,
}

impl InputHandle {
    /// Only an Android virtual display borrowing the phone's focus can defer an action.
    pub fn borrows_focus(&self) -> bool {
        owner::borrows_focus(self.queue.turn())
    }

    /// Size of the visible frame. A change lifts the finger.
    pub fn set_frame(&self, w: u32, h: u32) {
        self.queue.push(Item::Frame(w, h));
    }

    /// Which turn of an Android phone the visible frame shows. A touch that is aimed at an
    /// older one is refused by the phone.
    pub fn set_turn(&self, turn: u32) {
        self.queue.push(Item::Turn(turn));
    }

    /// The same for the frames that the agent gets.
    pub fn set_agent_turn(&self, turn: u32) {
        self.queue.push(Item::AgentTurn(turn));
    }

    /// Bind an MCP gesture to a virtual frame. Invalid turns cannot become main-screen input.
    pub fn set_virtual_agent_turn(&self, turn: u32) {
        self.set_agent_turn(turn | crate::owner::Aim::MCP | 0x400000);
    }

    /// Human finger, in 0..=1 of the visible frame. Never blocks. Points outside are ignored,
    /// except that `Up` and `Cancel` always lift.
    pub fn touch(&self, phase: TouchPhase, x: f64, y: f64) {
        self.human(Action::Touch { phase, x, y });
    }

    /// Keyboard page usage, modifiers included. The phone repeats held keys by itself.
    pub fn key(&self, usage: u16, down: bool) {
        self.human(Action::Key { usage, down });
    }

    pub fn button(&self, button: Button) {
        self.human(Action::Button(button));
    }

    /// Replaces the phone clipboard and pastes. Ignored when empty or over 8192 bytes.
    pub fn text(&self, text: String) {
        self.human(Action::Text(text));
    }

    /// Agent finger. Returns once the report is written, which is not proof of delivery.
    /// `Err(Revoked)` before `grant_agent` and after human input.
    /// A finger left alone for 5 s is lifted.
    pub async fn agent_touch(&self, phase: TouchPhase, x: f64, y: f64) -> Result<(), InputError> {
        self.agent(Action::Touch { phase, x, y }).await
    }

    /// Press and release.
    pub async fn agent_key(&self, usage: u16) -> Result<(), InputError> {
        self.agent(Action::Stroke { usage }).await
    }

    /// Returns after the release of the button.
    pub async fn agent_button(&self, button: Button) -> Result<(), InputError> {
        self.agent(Action::Button(button)).await
    }

    pub async fn agent_text(&self, text: String) -> Result<(), InputError> {
        self.agent(Action::Text(text)).await
    }

    /// The agent may act until the next human input. Not granted at first.
    /// The handle that comes back ends with this grant: whoever still holds it when the next
    /// one is given can do nothing with it.
    pub fn grant_agent(&self) -> Self {
        static LAST: AtomicU64 = AtomicU64::new(0);
        let grant = LAST.fetch_add(1, Ordering::Relaxed) + 1;
        self.queue.push(Item::Grant(grant));
        Self {
            queue: self.queue.clone(),
            grant: Some(grant),
        }
    }

    /// Its number. `None` for the handle of the session.
    pub fn grant(&self) -> Option<u64> {
        self.grant
    }

    /// Lifts the finger and the button of the agent and forgets the presses that are still to
    /// come. It may go on acting. For whoever dropped one of the futures above half way.
    pub fn agent_lets_go(&self) {
        self.queue.push(Item::LetGo { grant: self.grant });
    }

    /// Whether a human did something since the last grant that ends it. True at once, and `AgentRevoked` follows
    /// when the phone has heard of it.
    pub fn is_taken(&self) -> bool {
        self.queue.is_taken()
    }

    /// Lifts the agent's finger and refuses it. No `AgentRevoked`: the caller knows.
    pub fn revoke_agent(&self) {
        self.queue.push(Item::Revoke);
    }

    fn human(&self, action: Action) {
        self.queue.push(Item::Human {
            action,
            at: Instant::now(),
        });
    }

    async fn agent(&self, action: Action) -> Result<(), InputError> {
        let (reply, result) = oneshot::channel();
        self.queue.push(Item::Agent {
            action,
            at: Instant::now(),
            grant: self.grant,
            reply,
        });
        result.await.unwrap_or(Err(InputError::NotConnected))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The helper spawns all of these. Nothing here is polled, so no device is touched.
    #[test]
    fn public_futures_can_be_spawned() {
        fn check(_: impl Send) {}
        check(crate::pair("nobody"));
        check(crate::probe_report());
        let handle = InputHandle {
            queue: Arc::new(Queue::new()),
            grant: None,
        };
        check(handle.agent_touch(TouchPhase::Down, 0.5, 0.5));
    }
}
