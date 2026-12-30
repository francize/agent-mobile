//! Everything goes the way an agent goes: fingers and keys through a control session, and
//! what they did is read from the screen.

mod apps;
mod faults;
mod gestures;
mod pages;
#[cfg(unix)]
mod slow_files;
mod typing;

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::sleep;

use super::SimPhone;
use crate::apps::Apps;
use crate::session::{ControlEvent, ControlSession, InputHandle};
use crate::tree::{Eyes, Node, Tree};
use crate::types::Button;
use crate::types::TouchPhase::{Down, Move, Up};

const PORTRAIT: (u32, u32) = (1170, 2532);
const LANDSCAPE: (u32, u32) = (2532, 1170);

struct Rig {
    phone: SimPhone,
    eyes: Arc<dyn Eyes>,
    apps: Arc<dyn Apps>,
    session: ControlSession,
    input: InputHandle,
    events: UnboundedReceiver<ControlEvent>,
}

impl Rig {
    async fn new(words: &str) -> Self {
        Self::connect(SimPhone::new(words.parse().unwrap())).await
    }

    async fn iphone() -> Self {
        Self::new("").await
    }

    async fn android() -> Self {
        Self::new("platform=android").await
    }

    /// On this page of "Demo".
    async fn on(words: &str, page: &str) -> Self {
        let rig = Self::new(words).await;
        rig.tap("Demo").await;
        rig.tap(page).await;
        rig
    }

    async fn connect(phone: SimPhone) -> Self {
        let (sender, mut events) = unbounded_channel();
        let session = phone.control(sender);
        assert_eq!(events.recv().await, Some(ControlEvent::Connecting));
        assert_eq!(events.recv().await, Some(ControlEvent::Ready));
        let input = session.input();
        input.set_frame(PORTRAIT.0, PORTRAIT.1);
        input.grant_agent();
        Self {
            eyes: Arc::new(phone.clone()),
            apps: Arc::new(phone.clone()),
            phone,
            session,
            input,
            events,
        }
    }

    async fn is_taken_over(&mut self) {
        let event = self.events.recv().await;
        assert!(
            matches!(event, Some(ControlEvent::AgentRevoked(_))),
            "{event:?}"
        );
    }

    async fn see(&self) -> Tree {
        self.eyes.read().await.unwrap()
    }

    async fn labels(&self) -> Vec<String> {
        let nodes = self.see().await.nodes.into_iter();
        nodes
            .map(|node| node.label)
            .filter(|l| !l.is_empty())
            .collect()
    }

    /// By its label, its id or what an empty field asks for.
    async fn find(&self, name: &str) -> Option<Node> {
        let is_it = |node: &Node| {
            node.label == name
                || node.id.as_deref() == Some(name)
                || node.hint.as_deref() == Some(name)
        };
        let mut found: Vec<_> = self.see().await.nodes;
        found.retain(is_it);
        assert!(found.len() < 2, "{name} is there more than once");
        found.pop()
    }

    async fn node(&self, name: &str) -> Node {
        let found = self.find(name).await;
        found.unwrap_or_else(|| panic!("{name} is not on the screen"))
    }

    async fn shows(&self, name: &str) -> bool {
        self.find(name).await.is_some()
    }

    async fn place(&self, name: &str) -> (f64, f64) {
        self.node(name).await.area.center()
    }

    async fn value(&self, name: &str) -> Option<String> {
        self.node(name).await.value
    }

    async fn tap(&self, name: &str) {
        self.tap_at(self.place(name).await).await;
    }

    async fn tap_at(&self, at: (f64, f64)) {
        self.hold(&[at], Duration::from_millis(50)).await;
    }

    /// Down on the first point, still for that long, then along the others and up.
    async fn hold(&self, path: &[(f64, f64)], time: Duration) {
        let (first, last) = (path[0], path[path.len() - 1]);
        self.input
            .agent_touch(Down, first.0, first.1)
            .await
            .unwrap();
        sleep(time).await;
        for (x, y) in &path[1..] {
            self.input.agent_touch(Move, *x, *y).await.unwrap();
            sleep(Duration::from_millis(10)).await;
        }
        self.input.agent_touch(Up, last.0, last.1).await.unwrap();
    }

    async fn swipe(&self, path: &[(f64, f64)]) {
        self.hold(path, Duration::ZERO).await;
    }

    async fn press(&self, button: Button) {
        self.input.agent_button(button).await.unwrap();
        // Two presses in a row mean something else to an iPhone.
        sleep(Duration::from_secs(1)).await;
    }

    /// Of the app in front.
    async fn front(&self) -> Option<String> {
        self.see().await.app.map(|app| app.name)
    }
}

fn millis(count: u64) -> Duration {
    Duration::from_millis(count)
}
