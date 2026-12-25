//! The public face of one control connection.

use std::sync::Arc;

use tokio::sync::{mpsc::UnboundedSender, oneshot};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::android::{AndroidLink, AndroidPhone};
use crate::owner::{self, Phone};
use crate::queue::{Action, Item, Queue};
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
    /// A human touch, key, button or paste took over from an agent that was allowed to act.
    AgentRevoked,
    /// The phone did not take the text that the human pasted.
    PasteRefused,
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
        Self::start(events, async { Ok(AndroidPhone(link)) })
    }

    /// The same arbitration with no phone behind it.
    pub fn simulated(events: UnboundedSender<ControlEvent>) -> Self {
        Self::start(events, async { Ok(demo::DemoPhone) })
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
}

impl InputHandle {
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
    pub fn grant_agent(&self) {
        self.queue.push(Item::Grant);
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
            reply,
        });
        result.await.unwrap_or(Err(InputError::NotConnected))
    }
}

mod demo {
    use futures_util::future::BoxFuture;

    use crate::orientation::{Orientation, PanelPoint};
    use crate::owner::Phone;

    pub struct DemoPhone;

    impl Phone for DemoPhone {
        async fn touch(&mut self, _: bool, _: PanelPoint, _: u64) -> Result<(), String> {
            Ok(())
        }
        async fn key(&mut self, _: u16, _: bool) -> Result<(), String> {
            Ok(())
        }
        async fn button(&mut self, _: u16, _: bool) -> Result<(), String> {
            Ok(())
        }
        async fn set_clipboard(&mut self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn landscape(&self) -> BoxFuture<'static, Orientation> {
            Box::pin(std::future::ready(Orientation::Left))
        }
        fn orientation(&self) -> BoxFuture<'static, Option<Orientation>> {
            Box::pin(std::future::ready(Some(Orientation::Left)))
        }
        fn lost(&self) -> BoxFuture<'static, ()> {
            Box::pin(std::future::pending())
        }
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
        };
        check(handle.agent_touch(TouchPhase::Down, 0.5, 0.5));
    }
}
