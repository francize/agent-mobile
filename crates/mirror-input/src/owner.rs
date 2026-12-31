//! The one task that writes to the phone. Decides who holds the finger and makes sure
//! nothing stays pressed.

use std::collections::VecDeque;
use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::future::BoxFuture;
use tokio::sync::mpsc::UnboundedSender;
use tokio::time::{Instant, sleep_until, timeout};

use crate::orientation::{Orientation, PanelEdge, PanelPoint, in_frame};
use crate::queue::{Action, Item, Queue, Reply};
use crate::session::ControlEvent;
use crate::types::{Button, InputError, LONGEST_PASTE, Owner, TURNING, TouchPhase};

// Includes the phone's bounded idle wait, final checks, focus return and USB round trip.
pub const VIRTUAL_TIMEOUT: Duration = Duration::from_secs(23);
pub fn borrows_focus(turn: u32) -> bool {
    turn & 0xf40000 == 0xd00000
}

const WRITE_TIMEOUT: Duration = Duration::from_secs(1);
/// An agent that goes quiet with a finger down is assumed lost.
const STALE_CONTACT: Duration = Duration::from_secs(5);
/// How often a landscape phone is asked which way it is turned.
const RECHECK: Duration = Duration::from_secs(2);
/// The phone handles a report some time after it arrives, and forgets the ones it has not
/// handled when the connection closes.
const ARRIVAL: Duration = Duration::from_millis(150);
/// How far a finger has to go, as a part of the frame, so that a lift is no tap. For an iPhone
/// it is still one within 10 points, and the shorter side of the smallest one has 320 of them.
const ASIDE: f64 = 0.04;
/// Up from below here is the way to the home screen.
const HOME_EDGE: f64 = 0.95;
/// A finger that lands below here is on the home bar. Within the strip that iOS keeps clear for
/// it: 34 of at most 956 points upright, 21 of at most 440 in landscape.
const HOME_BAR: f64 = 0.97;
const HOLD: Duration = Duration::from_millis(80);
const SIRI_HOLD: Duration = Duration::from_millis(1100);
const BUTTON_GAP: Duration = Duration::from_millis(120);
/// Button edges that may wait. An auto-repeating shortcut must not run on after release.
const MAX_EDGES: usize = 8;

const KEY_V: u16 = 0x19;
const KEY_COMMAND: u16 = 0xE3;
const KEYS: std::ops::RangeInclusive<u16> = 0x04..=0xE7;

/// The device seam. Errors are final: the owner never writes to a failed channel again. The one
/// exception is an iPhone finger from the home bar, which shares the channel of the keys.
pub(crate) trait Phone: Send + 'static {
    /// `contact == false` lifts the finger. `stamp` is in nanoseconds and never repeats.
    fn touch(
        &mut self,
        contact: bool,
        point: PanelPoint,
        stamp: u64,
    ) -> impl Future<Output = Result<(), String>> + Send;
    /// Keyboard page usage.
    fn key(&mut self, usage: u16, down: bool) -> impl Future<Output = Result<(), String>> + Send;
    /// Consumer page usage.
    fn button(&mut self, usage: u16, down: bool)
    -> impl Future<Output = Result<(), String>> + Send;
    fn set_clipboard(&mut self, text: &str) -> impl Future<Output = Result<(), String>> + Send;
    /// Which way the phone is turned, asked when the frame is landscape.
    fn landscape(&self) -> BoxFuture<'static, Orientation>;
    /// What the phone says right now. `None` when it does not answer.
    fn orientation(&self) -> BoxFuture<'static, Option<Orientation>>;
    /// Resolves when the connection is gone.
    fn lost(&self) -> BoxFuture<'static, ()>;

    // Every default below is what an iPhone does.

    /// The displayed generation for keyboard and clipboard operations.
    fn shown(&mut self, _turn: u32) {}
    fn abort_wait(&self) {}
    /// Points are those of the visible frame, whichever way the phone is turned.
    const FRAME_POINTS: bool = false;
    /// Whether `cancel` is more than a lift.
    const TELLS_CANCEL: bool = false;
    /// Usage, hold and number of presses. `None`: this phone has no such button.
    fn press(button: Button) -> Option<(u16, Duration, u8)> {
        iphone_press(button)
    }
    fn has_key(_usage: u16) -> bool {
        true
    }
    /// Puts the finger down. False: the phone refused, and nothing was pressed.
    fn down(
        &mut self,
        point: PanelPoint,
        stamp: u64,
        _aim: Aim,
    ) -> impl Future<Output = Result<bool, String>> + Send {
        async move { self.touch(true, point, stamp).await.map(|()| true) }
    }
    /// Ends the gesture. See `TELLS_CANCEL`.
    fn cancel(
        &mut self,
        point: PanelPoint,
        stamp: u64,
    ) -> impl Future<Output = Result<(), String>> + Send {
        self.touch(false, point, stamp)
    }
    /// False: the phone refused, and nothing was pasted. `None`: this phone wants its
    /// clipboard set and Command V pressed.
    fn paste(&mut self, _text: &str) -> impl Future<Output = Option<Result<bool, String>>> + Send {
        async { None }
    }
}

/// The picture a finger was aimed at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Aim {
    /// Of the phone, when it made that picture.
    pub turn: u32,
    /// Whether to wait for the phone's answer. A person sees what happens, the agent does not.
    pub wait: bool,
    /// For a finger that lands on the home bar: the edge that a swipe home starts from.
    pub home: Option<PanelEdge>,
}

impl Aim {
    // Android uses a 24-bit turn. This tag stays on the host so MCP and Skydive
    // can address the same frame with different touch restrictions.
    pub(crate) const MCP: u32 = 1 << 24;

    pub(crate) fn virtual_mcp(self) -> bool {
        self.wait && self.turn & (Self::MCP | 0x400000) == Self::MCP | 0x400000
    }
}

pub(crate) fn iphone_press(button: Button) -> Option<(u16, Duration, u8)> {
    Some(match button {
        Button::Home => (0x40, HOLD, 1),
        Button::AppSwitcher => (0x40, HOLD, 2),
        Button::Lock => (0x30, HOLD, 1),
        Button::VolumeUp => (0xE9, HOLD, 1),
        Button::VolumeDown => (0xEA, HOLD, 1),
        Button::Siri => (0xCF, SIRI_HOLD, 1),
        Button::Back => return None,
    })
}

/// Serves the queue until it closes or the phone fails, then lifts whatever is down and
/// gives the lift time to arrive.
pub(crate) async fn run<P: Phone>(phone: P, queue: &Queue, events: &UnboundedSender<ControlEvent>) {
    let mut desk = Desk::new(phone, events);
    let ended = desk.serve(queue).await;
    if let Err(error) = &ended {
        tracing::warn!(%error, "control connection ended");
    }
    desk.release_everything().await;
    if ended != Err(InputError::NotConnected) {
        desk.await_arrival().await;
    }
}

#[derive(Debug, Clone, Copy)]
struct Contact {
    owner: Owner,
    point: PanelPoint,
    updated: Instant,
    /// Of the agent. `None`: it has moved too far for one.
    tap: Option<Tap>,
}

/// What a finger does if it is lifted now.
#[derive(Debug, Clone, Copy)]
struct Tap {
    at: PanelPoint,
    /// Where it goes to do nothing.
    aside: PanelPoint,
}

impl Tap {
    fn is_over(&self, point: PanelPoint) -> bool {
        let far = |a: u16, b: u16| f64::from(a.abs_diff(b)) >= ASIDE * f64::from(u16::MAX);
        far(self.at.0, point.0) || far(self.at.1, point.1)
    }
}

/// Up, or down where up is the way home. Near an edge that may still be a tap, so there it goes along the edge.
fn aside(x: f64, y: f64, is_landscape: bool) -> (f64, f64) {
    let (to, room) = match y > HOME_EDGE {
        true => ((y + ASIDE).min(1.0), 1.0 - y),
        false => ((y - ASIDE).max(0.0), y),
    };
    // Upright, the way up is along the longer side, which has 568 points or more.
    let enough = if is_landscape { ASIDE } else { ASIDE / 2.0 };
    match room >= enough {
        true => (x, to),
        false if x < 0.5 => (x + ASIDE, y),
        false => (x - ASIDE, y),
    }
}

/// One timed edge of a hardware button.
#[derive(Debug)]
struct Edge {
    at: Instant,
    usage: u16,
    down: bool,
    owner: Owner,
    /// On the last edge of an agent press.
    done: Option<Reply>,
}

struct Desk<'a, P> {
    phone: P,
    events: &'a UnboundedSender<ControlEvent>,
    /// The number of its grant while the agent may act.
    agent: Option<u64>,
    frame: Option<(u32, u32)>,
    /// Of the picture the person sees, and of the one the agent sees.
    turns: (u32, u32),
    /// `None` while the direction of a landscape frame is not known yet.
    orientation: Option<Orientation>,
    lookup: Option<BoxFuture<'static, Option<Orientation>>>,
    /// When the last lookup ended.
    looked_up: Instant,
    contact: Option<Contact>,
    keys: Vec<u16>,
    /// In time order. An up edge in front means that button is pressed now.
    edges: VecDeque<Edge>,
    last_stamp: u64,
    last_write: Option<Instant>,
    touch_failed: bool,
    keys_failed: bool,
}

impl<'a, P: Phone> Desk<'a, P> {
    fn new(phone: P, events: &'a UnboundedSender<ControlEvent>) -> Self {
        Self {
            phone,
            events,
            agent: None,
            frame: None,
            turns: (0, 0),
            orientation: Some(Orientation::Up),
            lookup: None,
            looked_up: Instant::now(),
            contact: None,
            keys: Vec::new(),
            edges: VecDeque::new(),
            last_stamp: 0,
            last_write: None,
            touch_failed: false,
            keys_failed: false,
        }
    }

    async fn serve(&mut self, queue: &Queue) -> Result<(), InputError> {
        let mut lost = self.phone.lost();
        loop {
            self.run_due().await?;
            let deadline = self.deadline();
            tokio::select! {
                biased;
                item = queue.next() => match item {
                    Some(item) => self.handle(item, queue).await?,
                    None => return Ok(()),
                },
                found = answer(&mut self.lookup) => self.set_orientation(found).await?,
                () = alarm(deadline) => {}
                () = &mut lost => return Err(InputError::NotConnected),
            }
        }
    }

    async fn handle(&mut self, item: Item, queue: &Queue) -> Result<(), InputError> {
        match item {
            Item::Frame(w, h) => self.set_frame(w, h).await,
            Item::Turn(turn) => self.set_turn(turn).await,
            Item::AgentTurn(turn) => {
                self.turns.1 = turn;
                Ok(())
            }
            Item::Grant(number) => {
                self.agent = Some(number);
                Ok(())
            }
            Item::Revoke => self.stop_agent().await,
            Item::Human { action, at } => {
                device_failure(self.perform(Owner::Human, action, at).await)
            }
            Item::LetGo { grant } if self.may_act(grant) => self.release_agent().await,
            Item::LetGo { .. } => Ok(()),
            Item::Agent {
                action:
                    action @ (Action::Text(_)
                    | Action::Touch {
                        phase: TouchPhase::Down,
                        ..
                    }),
                mut reply,
                grant,
                at,
            } if borrows_focus(self.turns.0) && self.may_act(grant) => {
                let turns = self.turns;
                let agent = self.agent;
                if turns.0 != turns.1 & !Aim::MCP
                    || (matches!(action, Action::Text(_)) && turns.0 != turns.1)
                {
                    let _ = reply.send(Err(InputError::Refused("virtual display changed")));
                    return Ok(());
                }
                let result = tokio::select! {
                    biased;
                    () = queue.interrupted(turns, agent) => Err(InputError::Revoked),
                    () = reply.closed() => Err(InputError::Revoked),
                    result = self.perform(Owner::Agent, action, at) => result,
                };
                if matches!(result, Err(InputError::Revoked | InputError::Timeout)) {
                    self.phone.abort_wait();
                    self.lift().await?;
                }
                let _ = reply.send(result.clone());
                device_failure(result)
            }
            Item::Agent {
                action:
                    Action::Button(_) | Action::Key { .. } | Action::Stroke { .. } | Action::Text(_),
                reply,
                ..
            } if self.turns.0 & 0x400000 != 0 => {
                let _ = reply.send(Err(InputError::Refused(
                    "only approved touches are available on this display",
                )));
                Ok(())
            }
            Item::Agent { grant, reply, .. } if !self.may_act(grant) => {
                let _ = reply.send(Err(InputError::Revoked));
                Ok(())
            }
            Item::Agent {
                action: Action::Button(button),
                reply,
                ..
            } => {
                self.press(Owner::Agent, button, Some(reply));
                Ok(())
            }
            Item::Agent {
                action, at, reply, ..
            } => {
                let result = self.perform(Owner::Agent, action, at).await;
                let _ = reply.send(result.clone());
                device_failure(result)
            }
        }
    }

    async fn perform(
        &mut self,
        owner: Owner,
        action: Action,
        at: Instant,
    ) -> Result<(), InputError> {
        if owner == Owner::Human && action.takes_over() {
            self.take_over().await?;
        }
        match action {
            Action::Touch { phase, x, y } => self.touch(owner, phase, (x, y), at).await,
            Action::Key { usage, down } => self.key(usage, down).await,
            Action::Stroke { usage } => self.chord(&[usage]).await,
            Action::Text(text) => self.paste(owner, &text).await,
            Action::Button(button) => {
                self.press(owner, button, None);
                Ok(())
            }
        }
    }

    // Touch

    async fn touch(
        &mut self,
        owner: Owner,
        phase: TouchPhase,
        (x, y): (f64, f64),
        at: Instant,
    ) -> Result<(), InputError> {
        let held = self.contact.filter(|contact| contact.owner == owner);
        let last = held
            .map(|contact| contact.point)
            .ok_or(InputError::Refused("no finger is down"));
        match phase {
            TouchPhase::Down => self.begin(owner, (x, y), at).await,
            TouchPhase::Move => {
                last?;
                let point = self.locate(x, y)?;
                self.put(owner, point, at).await
            }
            // A lift always happens, even when its position is unusable.
            TouchPhase::Up => {
                let last = last?;
                let point = self.locate(x, y).unwrap_or(last);
                self.lift_at(point, at).await
            }
            TouchPhase::Cancel => {
                last?;
                self.cancel(at).await
            }
        }
    }

    async fn begin(
        &mut self,
        owner: Owner,
        (x, y): (f64, f64),
        at: Instant,
    ) -> Result<(), InputError> {
        if !in_frame(x, y) {
            return Err(InputError::Refused("the point is outside the screen"));
        }
        match owner {
            Owner::Human => self.lift().await?,
            Owner::Agent if self.contact.is_some() => {
                return Err(InputError::Refused("a finger is already down"));
            }
            Owner::Agent => {}
        }
        let point = self.locate(x, y)?;
        let (turn, wait) = match owner {
            Owner::Human => (self.turns.0, false),
            Owner::Agent => (self.turns.1, true),
        };
        let on_bar = self.orientation.filter(|_| y >= HOME_BAR);
        let home = on_bar.map(Orientation::bottom);
        let aim = Aim { turn, wait, home };
        let is_landscape = self.orientation.is_some_and(Orientation::is_landscape);
        let (away_x, away_y) = aside(x, y, is_landscape);
        let aside = self.locate(away_x, away_y)?;
        self.contact = Some(Contact {
            owner,
            point,
            updated: Instant::now(),
            // From the home bar the way aside would lead to another app.
            tap: (owner == Owner::Agent && home.is_none()).then_some(Tap { at: point, aside }),
        });
        let stamp = self.stamp(at);
        let limit = if wait && borrows_focus(turn) {
            VIRTUAL_TIMEOUT
        } else {
            WRITE_TIMEOUT
        };
        let landed = bounded_by(limit, self.phone.down(point, stamp, aim)).await;
        if self.touched(landed)? {
            // The finger starts its life on the phone, not while waiting for the IME.
            if wait
                && borrows_focus(turn)
                && let Some(contact) = self.contact.as_mut()
            {
                contact.updated = Instant::now();
            }
            return Ok(());
        }
        self.contact = None;
        if aim.virtual_mcp() {
            return Err(InputError::Refused(
                "the virtual screen changed or the phone is busy. Wait for phone input to finish",
            ));
        }
        Err(InputError::Refused("the screen has turned"))
    }

    fn locate(&self, x: f64, y: f64) -> Result<PanelPoint, InputError> {
        if !in_frame(x, y) {
            return Err(InputError::Refused("the point is outside the screen"));
        }
        let orientation = self.orientation.ok_or(InputError::Refused(TURNING))?;
        Ok(orientation.to_panel(x, y))
    }

    async fn put(
        &mut self,
        owner: Owner,
        point: PanelPoint,
        at: Instant,
    ) -> Result<(), InputError> {
        self.hold(owner, point);
        self.write_touch(true, point, at).await
    }

    fn hold(&mut self, owner: Owner, point: PanelPoint) {
        let tap = self.contact.and_then(|contact| contact.tap);
        self.contact = Some(Contact {
            owner,
            point,
            updated: Instant::now(),
            tap: tap.filter(|tap| !tap.is_over(point)),
        });
    }

    async fn lift(&mut self) -> Result<(), InputError> {
        self.cancel(Instant::now()).await
    }

    /// Takes the finger away. What the agent did not finish must not become a tap.
    async fn cancel(&mut self, at: Instant) -> Result<(), InputError> {
        let Some(Contact { mut point, tap, .. }) = self.contact.take() else {
            return Ok(());
        };
        if let Some(tap) = tap.filter(|_| !P::TELLS_CANCEL) {
            point = tap.aside;
            let moved = self.write_touch(true, point, at).await;
            if self.touch_failed {
                return moved;
            }
        }
        let stamp = self.stamp(at);
        let result = bounded(self.phone.cancel(point, stamp)).await;
        self.touched(result)
    }

    async fn lift_at(&mut self, point: PanelPoint, at: Instant) -> Result<(), InputError> {
        self.contact = None;
        self.write_touch(false, point, at).await
    }

    async fn write_touch(
        &mut self,
        contact: bool,
        point: PanelPoint,
        at: Instant,
    ) -> Result<(), InputError> {
        let stamp = self.stamp(at);
        let result = bounded(self.phone.touch(contact, point, stamp)).await;
        self.touched(result)
    }

    /// Never behind the previous report, whatever order the events were stamped in.
    fn stamp(&mut self, at: Instant) -> u64 {
        self.last_stamp = nanoseconds(at).max(self.last_stamp + 1);
        self.last_stamp
    }

    fn touched<T>(&mut self, result: Result<T, InputError>) -> Result<T, InputError> {
        self.last_write = Some(Instant::now());
        // After a timeout the report still waits in the channel, and a lift can follow it.
        self.touch_failed |= matches!(result, Err(InputError::Device(_)));
        if let (Err(InputError::Timeout), Some(contact)) = (&result, &mut self.contact) {
            // One more report would only make the end take longer.
            contact.tap = None;
        }
        result
    }

    // Arbitration

    /// For a handle that counts on this grant.
    fn may_act(&self, grant: Option<u64>) -> bool {
        self.agent.is_some() && (grant.is_none() || grant == self.agent)
    }

    async fn take_over(&mut self) -> Result<(), InputError> {
        let Some(grant) = self.agent else {
            return Ok(());
        };
        let stopped = self.stop_agent().await;
        let _ = self.events.send(ControlEvent::AgentRevoked(grant));
        stopped
    }

    async fn stop_agent(&mut self) -> Result<(), InputError> {
        self.agent = None;
        self.release_agent().await
    }

    /// Lifts what the agent holds and drops the presses it still wants.
    async fn release_agent(&mut self) -> Result<(), InputError> {
        if self
            .contact
            .is_some_and(|contact| contact.owner == Owner::Agent)
        {
            self.lift().await?;
        }
        let (agent, human): (VecDeque<_>, VecDeque<_>) = std::mem::take(&mut self.edges)
            .into_iter()
            .partition(|e| e.owner == Owner::Agent);
        self.edges = human;
        let pressed = agent
            .front()
            .filter(|edge| !edge.down)
            .map(|edge| edge.usage);
        for reply in agent.into_iter().filter_map(|edge| edge.done) {
            let _ = reply.send(Err(InputError::Revoked));
        }
        match pressed {
            Some(usage) => self.write_button(usage, false).await,
            None => Ok(()),
        }
    }

    // Frame

    async fn set_frame(&mut self, w: u32, h: u32) -> Result<(), InputError> {
        if w == 0 || h == 0 {
            return Ok(());
        }
        if self.frame.replace((w, h)) == Some((w, h)) {
            return Ok(());
        }
        self.lift().await?;
        if w <= h || P::FRAME_POINTS {
            self.lookup = None;
            self.orientation = Some(Orientation::Up);
            return Ok(());
        }
        self.orientation = None;
        let settled = self.phone.landscape();
        self.lookup = Some(Box::pin(async move { Some(settled.await) }));
        Ok(())
    }

    /// A picture of the same size may still show the phone turned over.
    async fn set_turn(&mut self, turn: u32) -> Result<(), InputError> {
        self.phone.shown(turn);
        if std::mem::replace(&mut self.turns.0, turn) == turn {
            return Ok(());
        }
        self.lift().await
    }

    /// Any other answer than a landscape one leaves the known direction alone.
    async fn set_orientation(&mut self, found: Option<Orientation>) -> Result<(), InputError> {
        self.lookup = None;
        self.looked_up = Instant::now();
        let Some(found) = found.filter(|found| found.is_landscape()) else {
            return Ok(());
        };
        if self.orientation.replace(found) == Some(found) {
            return Ok(());
        }
        self.lift().await
    }

    // Keyboard and clipboard

    async fn key(&mut self, usage: u16, down: bool) -> Result<(), InputError> {
        self.check_key(usage)?;
        let held = self.keys.contains(&usage);
        if held == down {
            return Ok(());
        }
        if down {
            self.keys.push(usage);
        } else {
            self.keys.retain(|key| *key != usage);
        }
        self.write_key(usage, down).await
    }

    /// Presses in order, releases in reverse. Held keys go up first, or a modifier the
    /// human still holds would change the meaning.
    async fn chord(&mut self, usages: &[u16]) -> Result<(), InputError> {
        for usage in usages {
            self.check_key(*usage)?;
        }
        self.release_keys().await?;
        for usage in usages {
            self.keys.push(*usage);
            self.write_key(*usage, true).await?;
        }
        self.release_keys().await
    }

    async fn release_keys(&mut self) -> Result<(), InputError> {
        while let Some(usage) = self.keys.pop() {
            self.write_key(usage, false).await?;
        }
        Ok(())
    }

    async fn paste(&mut self, owner: Owner, text: &str) -> Result<(), InputError> {
        if text.is_empty() {
            return Err(InputError::Refused("the text is empty"));
        }
        if text.len() > LONGEST_PASTE {
            return Err(InputError::Refused("the text is too long"));
        }
        let own = async { self.phone.paste(text).await.transpose() };
        let draft = borrows_focus(self.turns.0);
        if draft
            && (owner != Owner::Agent
                || text.encode_utf16().count() > 256
                || text.chars().any(char::is_control))
        {
            return Err(InputError::Refused(
                "only a single virtual draft is allowed",
            ));
        }
        let result = if draft {
            timeout(VIRTUAL_TIMEOUT, own)
                .await
                .map_err(|_| InputError::Timeout)?
                .map_err(InputError::Device)?
        } else {
            bounded(own).await?
        };
        if let Some(pasted) = result {
            self.last_write = Some(Instant::now());
            if pasted {
                return Ok(());
            }
            // The agent gets the answer. A person has to be told.
            if owner == Owner::Human {
                let _ = self.events.send(ControlEvent::PasteRefused);
            }
            return Err(InputError::Refused("the phone refused the text"));
        }
        if draft {
            return Err(InputError::Refused("no virtual input method"));
        }
        bounded(self.phone.set_clipboard(text)).await?;
        self.chord(&[KEY_COMMAND, KEY_V]).await
    }

    fn check_key(&self, usage: u16) -> Result<(), InputError> {
        if !KEYS.contains(&usage) {
            return Err(InputError::Refused("not a keyboard key"));
        }
        match P::has_key(usage) {
            true => Ok(()),
            false => Err(InputError::Refused("the phone has no such key")),
        }
    }

    async fn write_key(&mut self, usage: u16, down: bool) -> Result<(), InputError> {
        let result = bounded(self.phone.key(usage, down)).await;
        self.last_write = Some(Instant::now());
        self.keys_failed |= matches!(result, Err(InputError::Device(_)));
        result
    }

    // Hardware buttons. Their holds run on timers, so a finger keeps moving meanwhile.

    fn press(&mut self, owner: Owner, button: Button, reply: Option<Reply>) {
        let press = P::press(button).ok_or("the phone has no such button");
        let room = match self.edges.len() < MAX_EDGES {
            true => Ok(()),
            false => Err("too many buttons at once"),
        };
        let (usage, hold, presses) = match press.and_then(|press| room.map(|()| press)) {
            Ok(press) => press,
            Err(why) => {
                if let Some(reply) = reply {
                    let _ = reply.send(Err(InputError::Refused(why)));
                }
                return;
            }
        };
        let now = Instant::now();
        let mut at = self
            .edges
            .back()
            .map_or(now, |last| now.max(last.at + BUTTON_GAP));
        for _ in 0..presses {
            self.edges.push_back(Edge {
                at,
                usage,
                down: true,
                owner,
                done: None,
            });
            self.edges.push_back(Edge {
                at: at + hold,
                usage,
                down: false,
                owner,
                done: None,
            });
            at += hold + BUTTON_GAP;
        }
        if let Some(last) = self.edges.back_mut() {
            last.done = reply;
        }
    }

    async fn write_button(&mut self, usage: u16, down: bool) -> Result<(), InputError> {
        let result = bounded(self.phone.button(usage, down)).await;
        self.last_write = Some(Instant::now());
        self.keys_failed |= result.is_err();
        result
    }

    // Timers

    fn deadline(&self) -> Option<Instant> {
        let edge = self.edges.front().map(|edge| edge.at);
        let timers = [edge, self.stale_at(), self.recheck_at()];
        timers.into_iter().flatten().min()
    }

    fn stale_at(&self) -> Option<Instant> {
        let agent = self
            .contact
            .filter(|contact| contact.owner == Owner::Agent)?;
        Some(agent.updated + STALE_CONTACT)
    }

    /// Both landscape sides have the same frame size, so nothing else tells when the phone
    /// is turned from one to the other.
    fn recheck_at(&self) -> Option<Instant> {
        let landscape = self.orientation.is_some_and(Orientation::is_landscape);
        let idle = self.lookup.is_none() && self.contact.is_none();
        (landscape && idle).then(|| self.looked_up + RECHECK)
    }

    async fn run_due(&mut self) -> Result<(), InputError> {
        let now = Instant::now();
        if self.stale_at().is_some_and(|at| at <= now) {
            tracing::warn!("lifting a finger the agent forgot");
            self.lift().await?;
        }
        if self.recheck_at().is_some_and(|at| at <= now) {
            self.lookup = Some(self.phone.orientation());
        }
        while let Some(edge) = self.edges.pop_front_if(|edge| edge.at <= now) {
            let result = self.write_button(edge.usage, edge.down).await;
            if let Some(done) = edge.done {
                let _ = done.send(result.clone());
            }
            result?;
        }
        Ok(())
    }

    /// Best effort. A channel that failed is left alone, the others are cleaned up.
    async fn release_everything(&mut self) {
        if !self.touch_failed {
            let _ = self.lift().await;
        }
        let pressed = self
            .edges
            .front()
            .filter(|edge| !edge.down)
            .map(|edge| edge.usage);
        self.edges.clear();
        if self.keys_failed {
            return;
        }
        if let Some(usage) = pressed {
            let _ = self.write_button(usage, false).await;
        }
        if !self.keys_failed {
            let _ = self.release_keys().await;
        }
    }

    /// Counts from the last write, because the caller may have lifted everything itself just
    /// before it closed.
    async fn await_arrival(&mut self) {
        if self.touch_failed && self.keys_failed {
            return;
        }
        if let Some(at) = self.last_write {
            sleep_until(at + ARRIVAL).await;
        }
    }
}

/// Only device failures end the session.
fn device_failure(result: Result<(), InputError>) -> Result<(), InputError> {
    match result {
        Err(InputError::Device(_) | InputError::Timeout) => result,
        _ => Ok(()),
    }
}

async fn bounded<T>(write: impl Future<Output = Result<T, String>>) -> Result<T, InputError> {
    bounded_by(WRITE_TIMEOUT, write).await
}

async fn bounded_by<T>(
    limit: Duration,
    write: impl Future<Output = Result<T, String>>,
) -> Result<T, InputError> {
    match timeout(limit, write).await {
        Ok(result) => result.map_err(InputError::Device),
        Err(_) => Err(InputError::Timeout),
    }
}

async fn answer(
    lookup: &mut Option<BoxFuture<'static, Option<Orientation>>>,
) -> Option<Orientation> {
    match lookup {
        Some(lookup) => lookup.await,
        None => std::future::pending().await,
    }
}

async fn alarm(deadline: Option<Instant>) {
    match deadline {
        Some(at) => sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// Monotonic within the process and, unlike a plain uptime, also ahead of what an earlier
/// process sent.
fn nanoseconds(at: Instant) -> u64 {
    static START: LazyLock<(u64, Instant)> = LazyLock::new(|| {
        let wall = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        (wall.as_nanos() as u64, Instant::now())
    });
    let (wall, start) = *START;
    wall + at.saturating_duration_since(start).as_nanos() as u64
}

#[cfg(test)]
#[path = "owner_tests.rs"]
mod tests;
