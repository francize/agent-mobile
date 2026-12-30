//! An outside agent, one that came through `agent-mobile mcp`: whether it may use the phone,
//! and its calls, one after the other. docs/protocol.md describes the messages.
//!
//! Each call runs in a task of its own, so nothing here ever waits. Who holds the finger is
//! decided in `mirror-input`, as for Skydive.

mod apps;
mod beside;
mod change;
mod find;
mod flow;
mod hands;
mod look;
mod observe;
mod path;
#[cfg(test)]
mod sample;
pub mod sight;
mod tools;
mod typing;
mod virtual_screen;
mod words;

use std::collections::VecDeque;
use std::future::pending;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mirror_input::{Apps, Eyes, InputHandle, TouchPhase};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;

use crate::control::Reach;
use crate::protocol::{CallError, Event, Level};
use beside::Beside;
use change::Known;
use flow::batch::Progress;
use hands::{Hands, Phone, View};
use observe::Observations;
use path::Point;
use typing::secret::{Discreet, Secrets};

const HUMAN_TAKEOVER: &str = "HUMAN_TAKEOVER";
/// A size to start from. The real one comes with the first picture, before any grant.
const FRAME: (u32, u32) = (9, 19);
/// For the tools that take several steps. An agent gives a call up after a minute.
const PATIENCE: Duration = Duration::from_secs(50);

pub struct Call {
    pub id: u64,
    pub grant: u64,
    pub tool: String,
    pub args: Value,
}

/// What a tool achieved. `text` is all that the agent reads of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Done {
    pub ok: Value,
    pub text: String,
}

impl Done {
    /// Another sentence for the agent.
    fn adding(mut self, note: Option<&str>) -> Self {
        self.text.extend(note.map(|note| format!(" {note}.")));
        self
    }
}

pub type Outcome = Result<Done, CallError>;

/// What a call works with. All waits of `eyes` and `apps` have a limit, and all futures here may
/// be dropped at any time.
pub struct Kit {
    panel: Option<virtual_screen::Panel>,
    pub hands: Hands,
    /// They do not see a secret that the agent has typed. For everything that it gets to read.
    pub eyes: Arc<dyn Eyes>,
    /// The same without that, to compare what a field says. Only for `typing`.
    pub bare: Arc<dyn Eyes>,
    pub secrets: Arc<Secrets>,
    pub apps: Arc<dyn Apps>,
    /// The screens that the agent has seen. Never locked across an await.
    pub seen: Arc<Mutex<Observations>>,
    /// The last reading, if nothing was done to the phone since. `look` keeps it.
    pub still: Still,
    /// The same from before this tool, for one of which nobody can say when it begins to do something.
    pub earlier: Still,
    /// The desk has the same one.
    pub progress: Arc<Mutex<Progress>>,
    pub level: Level,
    /// When this call should have its answer.
    pub until: Instant,
}

type Still = Arc<Mutex<Option<Known>>>;

impl Kit {
    /// From here on the last reading is an earlier one, whether or not the tool looks at the screen.
    fn begin(&self) {
        *self.earlier.lock().unwrap() = self.still.lock().unwrap().take();
    }

    /// When it was refused before it looked, nothing was done.
    fn end(&self, outcome: &Outcome) {
        let earlier = self.earlier.lock().unwrap().take();
        let refusals = ["INVALID_ARGUMENT", "UNSUPPORTED"];
        let is_refused = |why: &CallError| refusals.contains(&why.code.as_str());
        if earlier.is_some() && outcome.as_ref().is_err_and(is_refused) {
            *self.still.lock().unwrap() = earlier;
        }
    }
}

/// From the task of a call.
#[derive(Debug)]
pub enum Update {
    Touch {
        phase: TouchPhase,
        x: f64,
        y: f64,
    },
    /// The last one. The finger is up.
    End(Outcome),
    /// Of a call beside the queue.
    Beside(beside::Open, Outcome),
}

/// At most one agent, and at most one call at a time, but for those that run `beside`.
pub struct Desk {
    out: mpsc::UnboundedSender<Event>,
    grant: Option<Grant>,
    /// With whether the picture lay on its side when the call came.
    waiting: VecDeque<(Call, bool)>,
    running: Option<Running>,
    beside: Beside,
    /// The finger as the app draws it, and for which grant.
    finger: Option<(u64, Point)>,
    view: watch::Sender<View>,
    seen: Arc<Mutex<Observations>>,
    secrets: Arc<Secrets>,
}

struct Grant {
    panel: Option<mirror_input::AndroidLink>,
    number: u64,
    level: Level,
    input: InputHandle,
    reach: Reach,
    /// No other grant knows it, so what is left of an earlier call cannot write to it.
    still: Still,
}

struct Running {
    id: u64,
    grant: u64,
    /// What it does cannot be undone, and this says whether any of it was done.
    acts: Option<Arc<AtomicBool>>,
    progress: Arc<Mutex<Progress>>,
    updates: mpsc::UnboundedReceiver<Update>,
    /// Dropping it ends the call. `None`: it was answered already, and only has to let go of
    /// the phone before the next one starts.
    stop: Option<oneshot::Sender<()>>,
}

impl Desk {
    pub fn new(out: mpsc::UnboundedSender<Event>) -> Self {
        Self {
            out,
            grant: None,
            waiting: VecDeque::new(),
            running: None,
            beside: Beside::default(),
            finger: None,
            view: watch::Sender::new(View::new(FRAME)),
            seen: Arc::default(),
            secrets: Arc::default(),
        }
    }

    /// Size of the visible picture. Also the running call goes by it.
    pub fn set_frame(&mut self, w: u32, h: u32) {
        self.view.send_modify(|view| view.set_frame((w, h)));
    }

    /// Which turn of an Android phone that picture shows: the agent sees the same one.
    pub fn set_turn(&mut self, turn: u32) {
        let changed = self.view.borrow().turn() != turn;
        self.view.send_modify(|view| view.set_turn(turn));
        if let Some(grant) = &self.grant {
            if grant.panel.is_none() {
                grant.input.set_agent_turn(turn);
            } else if changed {
                self.forget();
                *grant.still.lock().unwrap() = None;
            }
        }
    }

    /// The agent may use the phone until a person does. Also when it only looks, so that a
    /// person ends that too. Takes the place of an earlier grant.
    pub fn start(&mut self, number: u64, level: Level, input: InputHandle, reach: Reach) {
        self.let_go();
        if input.is_taken() {
            // While no agent held the phone, so nobody was told of it.
            self.forget();
        }
        reach.eyes.begin();
        self.view.send_modify(View::forget_old_turn);
        input.set_agent_turn(self.view.borrow().turn());
        // From now on worthless for what is left of an earlier call.
        let input = input.grant_agent();
        self.grant = Some(Grant {
            panel: None,
            number,
            level,
            input,
            reach,
            still: Still::default(),
        });
    }

    pub fn start_virtual(
        &mut self,
        number: u64,
        level: Level,
        input: InputHandle,
        reach: Reach,
        link: mirror_input::AndroidLink,
    ) {
        self.forget();
        self.start(number, level, input, reach);
        self.grant.as_mut().unwrap().panel = Some(link);
    }

    pub fn virtual_grant(&self) -> bool {
        self.grant.as_ref().is_some_and(|g| g.panel.is_some())
    }

    /// The phone is not free, or not there.
    pub fn refuse(&mut self, number: u64) {
        self.let_go();
        self.emit(Event::AgentRevoked { grant: number });
    }

    /// The phone belongs to the person again, who may use it where nobody here can see that.
    pub fn stop(&mut self) {
        self.forget();
        self.let_go();
    }

    /// The app took the grant back, so it does not have to be told.
    fn let_go(&mut self) {
        self.end(false, taken_over(), taken_over());
    }

    /// Another screen may be there by now, so no point on an earlier one can be used any more.
    fn forget(&self) {
        self.seen.lock().unwrap().forget();
    }

    /// A person touched the phone, or gave it to Skydive.
    pub fn taken_over(&mut self) {
        if let Some(grant) = &self.grant {
            grant.reach.eyes.pause();
        }
        self.forget();
        self.end(true, taken_over(), taken_over());
    }

    /// A person took the finger from this grant of `InputHandle`. It takes a while to lift it, so
    /// the next grant may be there already, and that one goes on.
    pub fn revoked(&mut self, input: u64) {
        let is_it = |grant: &Grant| grant.input.grant() == Some(input);
        if self.grant.as_ref().is_some_and(is_it) {
            self.taken_over();
        }
    }

    /// The control connection has ended.
    pub fn disconnected(&mut self) {
        self.forget();
        let acts = self.running.as_ref().and_then(|call| call.acts.as_ref());
        let running = match acts.is_some_and(|did| did.load(Ordering::SeqCst)) {
            true => unknown_outcome(),
            false => not_connected(),
        };
        self.end(true, running, not_connected());
        for call in self.beside.cancel_all() {
            self.answer(call.id, call.grant, Err(unknown_outcome()));
        }
    }

    /// Exactly one result follows for every call. `obstacle`: why nobody can use the phone now.
    pub fn call(&mut self, call: Call, obstacle: Option<CallError>) {
        match call.tool.as_str() {
            "cancel" => return self.cancel(call),
            "rest" => return self.rest(call),
            _ => {}
        }
        match obstacle.or_else(|| self.refusal(&call)) {
            Some(error) => self.answer(call.id, call.grant, Err(error)),
            None if apps::is_agreed(&call.tool) => self.start_beside(call),
            None => {
                let landscape = self.view.borrow().is_landscape();
                self.waiting.push_back((call, landscape));
                self.start_next();
            }
        }
    }

    /// Whether an agent could read this phone, before a person is asked. Needs no grant,
    /// because nothing is read or started.
    pub fn ready(&self, call: Call, reach: Option<Reach>) {
        let Some(Reach { eyes, .. }) = reach else {
            return self.answer(call.id, call.grant, Err(not_connected()));
        };
        let out = self.out.clone();
        tokio::spawn(async move {
            let outcome = eyes.check().await.map_err(|why| words::phone(&why));
            let _ = out.send(result(call.id, call.grant, outcome.map(|()| nothing())));
        });
    }

    /// The agent does nothing for a while, so others may read the screen. Ends the grant. With
    /// `handed_over` a person does something on the phone now, and may do it on the phone itself.
    fn rest(&mut self, call: Call) {
        if call.args["handed_over"] == true {
            self.forget();
        }
        let current = self.grant.as_ref().filter(|g| g.number == call.grant);
        if let Some(grant) = current {
            grant.reach.eyes.pause();
            self.let_go();
        }
        self.answer(call.id, call.grant, Ok(nothing()));
    }

    /// For a call that nobody could read.
    pub fn refuse_call(&self, id: u64, grant: u64, why: &str) {
        self.answer(id, grant, Err(invalid(why)));
    }

    /// The next update of a call. Cancel safe; pending while there is none.
    pub async fn next(&mut self) -> Update {
        let running = async {
            match &mut self.running {
                Some(running) => running.updates.recv().await,
                None => pending().await,
            }
        };
        tokio::select! {
            update = running => update.unwrap_or_else(|| Update::End(Err(unknown_outcome()))),
            (call, outcome) = self.beside.next() => Update::Beside(call, outcome),
        }
    }

    pub fn on_update(&mut self, update: Update) {
        match update {
            Update::Touch { phase, x, y } => self.draw_finger(phase, (x, y)),
            Update::End(outcome) => self.finish(outcome),
            Update::Beside(call, outcome) => self.answer(call.id, call.grant, outcome),
        }
    }

    fn refusal(&self, call: &Call) -> Option<CallError> {
        let current = self.grant.as_ref().filter(|g| g.number == call.grant);
        let Some(grant) = current else {
            return Some(taken_over());
        };
        if grant.panel.is_some() {
            virtual_screen::check(&call.tool, &call.args)
                .err()
                .or_else(|| permit(&call.tool, grant.level).err())
        } else {
            permit(&call.tool, grant.level).err()
        }
    }

    fn start_next(&mut self) {
        let (None, Some(grant)) = (&self.running, &self.grant) else {
            return;
        };
        let Some((call, landscape)) = self.waiting.pop_front() else {
            return;
        };
        let phone = Phone {
            input: grant.input.clone(),
            view: self.view.clone(),
            android: grant.reach.android,
        };
        let (stop, stopped) = oneshot::channel();
        let (tell, updates) = mpsc::unbounded_channel();
        let mut hands = Hands::new(phone, tell.clone());
        hands.sent_in_landscape = landscape;
        hands.draws_in_landscape = landscape;
        let panel = grant.panel.clone().map(|link| {
            virtual_screen::Panel::new(link, grant.input.clone(), self.view.borrow().turn())
        });
        let eyes: Arc<dyn Eyes> = match &panel {
            Some(p) => p.eyes.clone(),
            None => grant.reach.eyes.clone(),
        };
        let kit = Kit {
            panel,
            hands,
            eyes: Arc::new(Discreet {
                eyes: eyes.clone(),
                secrets: self.secrets.clone(),
            }),
            bare: eyes,
            secrets: self.secrets.clone(),
            apps: grant.reach.apps.clone(),
            seen: self.seen.clone(),
            still: grant.still.clone(),
            earlier: Still::default(),
            progress: Arc::default(),
            level: grant.level,
            until: Instant::now() + PATIENCE,
        };
        let acts = !tools::only_looks(&call.tool);
        self.running = Some(Running {
            id: call.id,
            grant: call.grant,
            acts: acts.then(|| kit.hands.did.clone()),
            progress: kit.progress.clone(),
            updates,
            stop: Some(stop),
        });
        tokio::spawn(run(call, kit, stopped, tell));
    }

    /// A person has agreed to this one, so nothing but `cancel`, the end of the connection and
    /// its own limit ends it.
    fn start_beside(&mut self, call: Call) {
        let Some(grant) = &self.grant else {
            return self.answer(call.id, call.grant, Err(taken_over()));
        };
        let work = apps::run_agreed(call.tool, call.args, grant.reach.apps.clone());
        self.beside.start(call.id, call.grant, work);
    }

    /// Whether the running call has no answer yet.
    fn is_open(&self) -> bool {
        self.running.as_ref().is_some_and(|c| c.stop.is_some())
    }

    fn finish(&mut self, outcome: Outcome) {
        let revoked = matches!(&outcome, Err(error) if error.code == HUMAN_TAKEOVER);
        let is_taken = |grant: &Grant| grant.input.is_taken();
        if self.is_open() && (revoked || self.grant.as_ref().is_some_and(is_taken)) {
            // We hear of it here first. This answers the call, after the app has been told, and
            // nothing gets out that it still read.
            self.taken_over();
        }
        let Some(running) = self.running.take() else {
            return;
        };
        if running.stop.is_some() {
            self.answer(running.id, running.grant, outcome);
        }
        self.start_next();
    }

    fn end(&mut self, tell: bool, running: CallError, waiting: CallError) {
        let Some(grant) = self.grant.take() else {
            return;
        };
        // After human input the finger is up already.
        if let Some(link) = &grant.panel {
            link.cancel_virtual_edit();
        }
        grant.input.revoke_agent();
        self.lift_drawn_finger();
        if tell {
            self.emit(Event::AgentRevoked {
                grant: grant.number,
            });
        }
        self.cut_short(running);
        for (call, _) in std::mem::take(&mut self.waiting) {
            self.answer(call.id, call.grant, Err(waiting.clone()));
        }
    }

    /// Always answered at once. The cancelled call is answered first.
    fn cancel(&mut self, call: Call) {
        let Some(id) = call.args["id"].as_u64() else {
            let missing = invalid("cancel needs the id of a call.");
            return self.answer(call.id, call.grant, Err(missing));
        };
        let cancelled =
            self.cancel_waiting(id) || self.cancel_running(id) || self.cancel_beside(id);
        let text = match cancelled {
            true => "Cancelled.",
            false => "That call has ended already.",
        };
        let done = Done {
            ok: json!({ "cancelled": cancelled }),
            text: text.into(),
        };
        self.answer(call.id, call.grant, Ok(done));
    }

    fn cancel_waiting(&mut self, id: u64) -> bool {
        let place = self.waiting.iter().position(|(call, _)| call.id == id);
        let Some((call, _)) = place.and_then(|place| self.waiting.remove(place)) else {
            return false;
        };
        self.answer(call.id, call.grant, Err(cancelled()));
        true
    }

    fn cancel_running(&mut self, id: u64) -> bool {
        let running = self.running.as_ref();
        if !self.is_open() || running.is_none_or(|call| call.id != id) {
            return false;
        }
        self.lift_drawn_finger();
        if let Some(link) = self.grant.as_ref().and_then(|g| g.panel.as_ref()) {
            link.cancel_virtual_edit();
        }
        self.cut_short(cancelled());
        true
    }

    fn cancel_beside(&mut self, id: u64) -> bool {
        let Some(call) = self.beside.cancel(id) else {
            return false;
        };
        self.answer(call.id, call.grant, Err(cancelled()));
        true
    }

    /// Answers the running call and lets it end.
    fn cut_short(&mut self, error: CallError) {
        let Some(running) = &mut self.running else {
            return;
        };
        if running.stop.take().is_some() {
            let (id, grant) = (running.id, running.grant);
            let error = running.progress.lock().unwrap().stopped(error);
            let outcome = self.secrets.strike(Err(error));
            self.answer(id, grant, outcome);
        }
    }

    fn draw_finger(&mut self, phase: TouchPhase, (x, y): Point) {
        // The finger of a call that was cut short is gone for the app.
        let Some(running) = self.running.as_ref().filter(|call| call.stop.is_some()) else {
            return;
        };
        let grant = running.grant;
        let down = matches!(phase, TouchPhase::Down | TouchPhase::Move);
        self.finger = down.then_some((grant, (x, y)));
        self.emit(Event::OutsideTouch { grant, phase, x, y });
    }

    fn lift_drawn_finger(&mut self) {
        if let Some((grant, (x, y))) = self.finger.take() {
            let phase = TouchPhase::Cancel;
            self.emit(Event::OutsideTouch { grant, phase, x, y });
        }
    }

    fn answer(&self, id: u64, grant: u64, outcome: Outcome) {
        self.emit(result(id, grant, outcome));
    }

    fn emit(&self, event: Event) {
        let _ = self.out.send(event);
    }
}

fn result(id: u64, grant: u64, outcome: Outcome) -> Event {
    let (done, error) = match outcome {
        Ok(done) => (Some(done), None),
        Err(error) => (None, Some(error)),
    };
    let (ok, text) = done.map(|done| (done.ok, done.text)).unzip();
    Event::AgentResult {
        id,
        grant,
        ok,
        text,
        error,
    }
}

/// For the questions of the app, which no agent reads.
fn nothing() -> Done {
    Done {
        ok: json!({}),
        text: String::new(),
    }
}

/// The finger is up and no press is left before the next call may start, however this one ends.
async fn run(
    call: Call,
    mut kit: Kit,
    stopped: oneshot::Receiver<()>,
    updates: mpsc::UnboundedSender<Update>,
) {
    let outcome = tokio::select! {
        biased;
        // Nobody reads this one: the desk has answered already.
        _ = stopped => Err(cancelled()),
        outcome = tools::run(&call.tool, call.args, &mut kit) => outcome,
    };
    kit.hands.lift().await;
    let _ = updates.send(Update::End(outcome));
}

/// Whether what the person allowed is enough for this tool.
fn permit(tool: &str, level: Level) -> Result<(), CallError> {
    if level == Level::Act || tools::only_looks(tool) {
        return Ok(());
    }
    Err(error(
        "NOT_PERMITTED",
        "The person let you look at this phone, not act on it. Ask them to allow acting in \
         AgentMobile.",
    ))
}

/// `code` is one of docs/mcp.md. The message says what the agent should do next.
pub fn error(code: &str, message: impl Into<String>) -> CallError {
    CallError {
        code: code.into(),
        message: message.into(),
        data: None,
    }
}

/// Refused before the phone was touched.
fn invalid(message: impl Into<String>) -> CallError {
    error("INVALID_ARGUMENT", message)
}

fn taken_over() -> CallError {
    error(
        HUMAN_TAKEOVER,
        "A person took over the phone. Do not try again: stop here, and tell them which step \
         you had reached and what is left.",
    )
}

/// Part of it may be on the phone.
fn unknown_outcome() -> CallError {
    error(
        "UNKNOWN_OUTCOME",
        "The phone was cut off or its screen turned in the middle of this, so part of it may \
         have happened. Look at the screen before you do anything again.",
    )
}

pub fn not_connected() -> CallError {
    error(
        "PHONE_NOT_READY",
        "No phone is connected for control in AgentMobile right now. Ask the person to \
         connect one.",
    )
}

pub fn busy_with_skydive() -> CallError {
    error(
        "DEVICE_BUSY",
        "Skydive is using this phone. Tell the person, and go on when they have ended it.",
    )
}

/// Only in this protocol: the agent does not wait for an answer any more.
fn cancelled() -> CallError {
    error("CANCELLED", "The call was cancelled.")
}

#[cfg(test)]
pub mod rig;
#[cfg(test)]
mod tests;
