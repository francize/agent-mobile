//! The run loop: one task owns the phone, the user's controls and the service's commands.
use crate::{
    ActionName, ActionStatus, Control, ErrorCode, Event, Phase, PhoneError, PhoneInput, VideoFrame,
    actions::{Driver, action_name},
    audio::{self, OpenMic},
    loopback,
    messages::{
        self, Command, CommandResult, CommandUpdate, ServerEvent, command_results, typed_text,
        unix_millis,
    },
    peer::{self, Failure, Inbound, Link, Wire, fatal_service_error, written},
    video,
};
use serde_json::Value;
use std::{
    collections::{HashMap, VecDeque},
    convert::Infallible,
    path::PathBuf,
    pin::pin,
};
use tokio::{
    sync::{
        mpsc::{Receiver, UnboundedReceiver, UnboundedSender, unbounded_channel},
        watch,
    },
    time::{Duration, Instant, sleep_until, timeout},
};

const READY_TIMEOUT: Duration = Duration::from_secs(15);
const ACTION_TIMEOUT: Duration = Duration::from_secs(4);
/// A finger left down without a further command is lifted.
const DRAG_TIMEOUT: Duration = Duration::from_secs(4);
/// Commands that waited longer than this were meant for a screen that has changed since.
const STALE_AFTER: Duration = Duration::from_secs(2);
const FLUSH_TIMEOUT: Duration = Duration::from_millis(500);
/// Results kept to answer a repeated command without running it again.
const REMEMBERED_RESULTS: usize = 1024;

// Result codes. The service rejects a failed result without one.
const CANCELLED: &str = "cancelled";
const ACTION_FAILED: &str = "action_failed";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Peer {
    /// The Skydive service, with the ChatGPT sign-in stored in `auth_file`.
    Cloud { auth_file: PathBuf },
    /// A scripted peer inside this process. No network, no credentials, no real microphone.
    Loopback,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionConfig {
    pub peer: Peer,
    /// Encoded video size in pixels. Commands use the same coordinates.
    pub size: (u32, u32),
}

/// What may leave this Mac now. Starts closed and opens when the connection is up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Uplink {
    pub streaming: bool,
    /// The user's wish. It outlives a pause, but nothing is recorded while not `streaming`.
    pub mic: bool,
}

/// Runs one session until `Control::Stop`, a closed `control` channel or a failure.
///
/// Ends with exactly one `Event::Closed`. Never reconnects. Stop it through `control` rather than
/// dropping the future: only the former lifts the finger and says goodbye to the service.
///
/// The caller re-arms the phone (`InputHandle::grant_agent`) before it sends the `Resume`, `Text`
/// or `Mic(true)` that follows a `Paused`.
pub async fn run<P: PhoneInput + 'static>(
    cfg: SessionConfig,
    phone: P,
    control: Receiver<Control>,
    video: Receiver<VideoFrame>,
    events: UnboundedSender<Event>,
) {
    let Peer::Cloud { auth_file } = cfg.peer else {
        let link = loopback::connect(Default::default());
        let mic = loopback::microphone();
        return drive(link, cfg.size, phone, control, video, mic, events).await;
    };
    let link = peer::connect(&auth_file);
    let mic = audio::microphone();
    drive(link, cfg.size, phone, control, video, mic, events).await
}

/// `run` with its outside world passed in.
pub(crate) async fn drive<P: PhoneInput>(
    link: impl Future<Output = Result<Link, Failure>>,
    size: (u32, u32),
    phone: P,
    control: Receiver<Control>,
    video: Receiver<VideoFrame>,
    mic: OpenMic,
    events: UnboundedSender<Event>,
) {
    let (outbox, outgoing) = unbounded_channel();
    let mut session = Session::new(phone, size, control, outbox, events.clone());
    let end = match session.connect(link).await {
        Ok(link) => session.stream(link, outgoing, video, mic).await,
        Err(end) => end,
    };
    let error = end.map(|failure| (failure.code, failure.message));
    let _ = events.send(Event::Closed { error });
}

/// Why the loop ended: a failure, or None when the user stopped it.
type End = Option<Failure>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Latch {
    Open,
    /// Commands are refused. Streaming goes on.
    Halted,
    /// Commands are refused and nothing leaves this Mac.
    Paused,
}

/// What a control message asks of the finger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Continue,
    Lift,
    Resize(u32, u32),
    Stop,
}

/// Everything but the phone, so controls can be handled while an action borrows it.
struct State {
    events: UnboundedSender<Event>,
    outbox: UnboundedSender<String>,
    uplink: watch::Sender<Uplink>,
    ready: bool,
    /// Controls that came before `ready`, in order.
    early: Vec<Control>,
    latch: Latch,
    /// Commands received up to here are refused.
    cut: Option<Instant>,
}

impl State {
    fn emit(&self, event: Event) {
        let _ = self.events.send(event);
    }

    fn action(&self, name: Option<ActionName>, status: ActionStatus) {
        if let Some(name) = name {
            self.emit(Event::Action { name, status });
        }
    }

    /// None is a closed channel: the owner is gone.
    fn control(&mut self, control: Option<Control>) -> Verdict {
        match control {
            None | Some(Control::Stop) => return Verdict::Stop,
            Some(control) if !self.ready => {
                if control == Control::Pause {
                    self.uplink.send_modify(|u| u.streaming = false);
                }
                self.early.push(control);
            }
            Some(Control::Text(text)) => {
                self.reopen();
                self.send(typed_text(&text));
            }
            Some(Control::Mic(on)) => {
                if on {
                    self.reopen();
                }
                self.uplink.send_modify(|u| u.mic = on);
            }
            Some(Control::Resume) => self.reopen(),
            Some(Control::Halt) => {
                self.cut_off();
                if self.latch == Latch::Open {
                    self.latch = Latch::Halted;
                }
                return Verdict::Lift;
            }
            Some(Control::Pause) => {
                self.pause();
                return Verdict::Lift;
            }
            Some(Control::Resize(w, h)) => {
                self.cut_off();
                return Verdict::Resize(w, h);
            }
        }
        Verdict::Continue
    }

    fn send(&self, message: Value) {
        let _ = self.outbox.send(message.to_string());
    }

    /// Video starts before the service says it is ready: it may be waiting for a picture.
    fn open_uplink(&self) {
        if !self.early.contains(&Control::Pause) {
            self.uplink.send_modify(|u| u.streaming = true);
            self.emit(Event::Streaming);
        }
    }

    fn cut_off(&mut self) {
        self.cut = Some(Instant::now());
    }

    fn pause(&mut self) {
        self.cut_off();
        if self.latch != Latch::Paused {
            self.latch = Latch::Paused;
            self.uplink.send_modify(|u| u.streaming = false);
            self.emit(Event::Paused);
        }
    }

    /// Clears a halt or pause. What the service sent before it stays refused.
    fn reopen(&mut self) {
        match self.latch {
            Latch::Open => return,
            Latch::Halted => {}
            Latch::Paused => {
                self.uplink.send_modify(|u| u.streaming = true);
                self.emit(Event::Resumed);
            }
        }
        self.latch = Latch::Open;
        self.cut_off();
    }
}

/// Bounded memory of results by command id.
#[derive(Default)]
struct Results {
    by_id: HashMap<String, CommandResult>,
    order: VecDeque<String>,
}

impl Results {
    fn insert(&mut self, result: CommandResult) {
        if self.order.len() == REMEMBERED_RESULTS
            && let Some(oldest) = self.order.pop_front()
        {
            self.by_id.remove(&oldest);
        }
        self.order.push_back(result.command_id.clone());
        self.by_id.insert(result.command_id.clone(), result);
    }
}

struct Session<P> {
    driver: Driver<P>,
    control: Receiver<Control>,
    state: State,
    results: Results,
    /// A drag has been announced and not yet ended.
    dragging: bool,
    /// Last successful command, for the drag timeout.
    active: Instant,
}

/// How a command ended.
enum Step {
    Done,
    Failed(&'static str),
    End(End),
}

enum Outcome {
    Finished(Result<(), PhoneError>),
    Interrupted(Verdict),
}

impl<P: PhoneInput> Session<P> {
    fn new(
        phone: P,
        size: (u32, u32),
        control: Receiver<Control>,
        outbox: UnboundedSender<String>,
        events: UnboundedSender<Event>,
    ) -> Self {
        Self {
            driver: Driver::new(phone, size, events.clone()),
            control,
            state: State {
                events,
                outbox,
                uplink: watch::Sender::new(Uplink::default()),
                ready: false,
                early: Vec::new(),
                latch: Latch::Open,
                cut: None,
            },
            results: Results::default(),
            dragging: false,
            active: Instant::now(),
        }
    }

    /// Waits for the link, but not for one the user no longer wants.
    async fn connect(
        &mut self,
        link: impl Future<Output = Result<Link, Failure>>,
    ) -> Result<Link, End> {
        let mut link = pin!(link);
        loop {
            tokio::select! {
                biased;
                control = self.control.recv() => {
                    let verdict = self.state.control(control);
                    self.settle(verdict).await?;
                }
                link = &mut link => return link.map_err(Some),
            }
        }
    }

    /// Runs media and commands side by side in this task. The first to end, ends the session.
    async fn stream(
        &mut self,
        link: Link,
        mut outgoing: UnboundedReceiver<String>,
        video: Receiver<VideoFrame>,
        mic: OpenMic,
    ) -> End {
        let Link {
            wire,
            mut inbound,
            mut lost,
            refresh,
        } = link;
        let wire = &*wire;
        self.state.open_uplink();
        let uplink = self.state.uplink.clone();
        let events = self.state.events.clone();
        let mut end = tokio::select! {
            biased;
            reason = lost.recv() => {
                Some(Failure::new(ErrorCode::Network, reason.unwrap_or("connection lost")))
            }
            failure = deliver(wire, &mut outgoing) => Some(failure),
            Err(end) = self.serve(&mut inbound) => end,
            failure = audio::pump(wire, &uplink, mic, events.clone()) => Some(failure),
            failure = video::pump(wire, uplink.subscribe(), video, refresh, events) => {
                Some(failure)
            }
        };
        if let Err(failure) = self.lift().await {
            end = end.or(Some(failure));
        }
        let _ = timeout(FLUSH_TIMEOUT, flush(wire, &mut outgoing)).await;
        wire.close().await;
        end
    }

    async fn serve(&mut self, inbound: &mut Receiver<Inbound>) -> Result<Infallible, End> {
        let ready_by = Instant::now() + READY_TIMEOUT;
        loop {
            let holding = self.driver.holding();
            tokio::select! {
                biased;
                control = self.control.recv() => {
                    let verdict = self.state.control(control);
                    self.settle(verdict).await?;
                }
                _ = sleep_until(ready_by), if !self.state.ready => {
                    let message = "the service did not start the session";
                    return Err(Some(Failure::new(ErrorCode::Service, message)));
                }
                _ = sleep_until(self.active + DRAG_TIMEOUT), if holding => {
                    tracing::warn!("drag abandoned by the service");
                    self.state.cut_off();
                    self.lift().await.map_err(Some)?;
                }
                Some((at, raw)) = inbound.recv() => self.receive(at, &raw).await?,
            }
        }
    }

    async fn settle(&mut self, verdict: Verdict) -> Result<(), End> {
        if verdict == Verdict::Continue {
            return Ok(());
        }
        self.lift().await.map_err(Some)?;
        match verdict {
            Verdict::Resize(w, h) => self.driver.resize((w, h)),
            Verdict::Stop => return Err(None),
            Verdict::Continue | Verdict::Lift => {}
        }
        Ok(())
    }

    /// Takes the agent's finger off the glass without completing its gesture.
    async fn lift(&mut self) -> Result<(), Failure> {
        let result = self.driver.lift(Phase::Cancel).await;
        self.end_drag(ActionStatus::Skipped);
        match result {
            Err(PhoneError::Fatal(e)) => Err(Failure::new(ErrorCode::Device, e)),
            _ => Ok(()),
        }
    }

    fn end_drag(&mut self, status: ActionStatus) {
        if std::mem::take(&mut self.dragging) {
            self.state.action(Some(ActionName::Drag), status);
        }
    }

    async fn receive(&mut self, at: Instant, raw: &str) -> Result<(), End> {
        let Some(event) = messages::parse(raw) else {
            tracing::warn!("ignored a message that is not JSON");
            return Ok(());
        };
        match event {
            ServerEvent::Ready => return self.begin().await,
            ServerEvent::Commands(updates) => return self.batch(at, updates).await,
            ServerEvent::Accepted => self.state.emit(Event::Accepted),
            ServerEvent::Safety { active } => self.state.emit(Event::Safety { active }),
            ServerEvent::Error(code) => {
                tracing::warn!("service error: {code:?}");
                if let Some(failure) = fatal_service_error(&code) {
                    return Err(Some(failure));
                }
            }
            ServerEvent::Closed => {
                let message = "the service ended the session";
                return Err(Some(Failure::new(ErrorCode::Service, message)));
            }
            ServerEvent::Other(kind) => {
                tracing::debug!("ignored a service event: {kind:?}");
            }
        }
        Ok(())
    }

    /// The service is ready: open the uplink, then catch up on what the user did meanwhile.
    async fn begin(&mut self) -> Result<(), End> {
        if std::mem::replace(&mut self.state.ready, true) {
            return Ok(());
        }
        self.state.emit(Event::Ready);
        // A decoder that starts only now needs a whole picture.
        if self.state.uplink.borrow().streaming {
            self.state.emit(Event::KeyframeNeeded);
        }
        for control in std::mem::take(&mut self.state.early) {
            let verdict = self.state.control(Some(control));
            self.settle(verdict).await?;
        }
        Ok(())
    }

    /// Runs commands in order and reports each. One that does not succeed cancels the rest of its
    /// batch and everything already queued: they were planned on its result.
    async fn batch(&mut self, at: Instant, updates: Vec<CommandUpdate>) -> Result<(), End> {
        let mut runnable = self.accepts(at).await.map_err(Some)?;
        let mut end = Ok(());
        let mut reports = Vec::with_capacity(updates.len());
        for CommandUpdate {
            command_id,
            command,
        } in updates
        {
            if command_id.is_empty() {
                tracing::warn!("ignored a command without id");
                continue;
            }
            if let Some(known) = self.results.by_id.get(&command_id) {
                reports.push(known.clone());
                continue;
            }
            let started = unix_millis();
            let step = if runnable {
                self.perform(&command).await
            } else {
                Step::Failed(CANCELLED)
            };
            runnable &= matches!(step, Step::Done) && command != Command::Stop;
            let result = match step {
                Step::Done => CommandResult::succeeded(command_id, started),
                Step::Failed(code) => CommandResult::failed(command_id, started, code),
                Step::End(reason) => {
                    let code = if reason.is_some() {
                        ACTION_FAILED
                    } else {
                        CANCELLED
                    };
                    end = Err(reason);
                    CommandResult::failed(command_id, started, code)
                }
            };
            self.results.insert(result.clone());
            reports.push(result);
        }
        if !reports.is_empty() {
            self.state.send(command_results(&reports));
        }
        end
    }

    /// Whether a batch received `at` may still touch the phone.
    async fn accepts(&mut self, at: Instant) -> Result<bool, Failure> {
        let state = &self.state;
        if !state.ready || state.latch != Latch::Open || state.cut.is_some_and(|cut| at <= cut) {
            return Ok(false);
        }
        if at.elapsed() <= STALE_AFTER {
            return Ok(true);
        }
        tracing::warn!("refused commands that waited {:?}", at.elapsed());
        self.state.cut_off();
        self.lift().await?;
        Ok(false)
    }

    /// Runs one command while listening to the user, who can cut it short.
    async fn perform(&mut self, command: &Command) -> Step {
        let name = action_name(command);
        if name != Some(ActionName::Unsupported) {
            self.state.action(name, ActionStatus::Started);
        }
        let outcome = {
            let mut action = pin!(timeout(
                ACTION_TIMEOUT + self.driver.input_wait(),
                self.driver.apply(command)
            ));
            loop {
                tokio::select! {
                    biased;
                    control = self.control.recv() => match self.state.control(control) {
                        Verdict::Continue => {}
                        verdict => break Outcome::Interrupted(verdict),
                    },
                    result = &mut action => break Outcome::Finished(result.unwrap_or_else(|_| {
                        Err(PhoneError::Fatal("the phone did not finish an action in time".into()))
                    })),
                }
            }
        };
        let (verdict, status, step) = match outcome {
            Outcome::Finished(Ok(())) => {
                self.finish(command, name);
                return Step::Done;
            }
            Outcome::Finished(Err(PhoneError::Refused(reason))) => {
                tracing::warn!("refused {name:?}: {reason}");
                self.state.cut_off();
                let step = Step::Failed(ACTION_FAILED);
                (Verdict::Lift, ActionStatus::Skipped, step)
            }
            Outcome::Finished(Err(PhoneError::TakenOver)) => {
                self.state.pause();
                (
                    Verdict::Lift,
                    ActionStatus::Skipped,
                    Step::Failed(CANCELLED),
                )
            }
            Outcome::Finished(Err(PhoneError::Fatal(e))) => {
                let end = Some(Failure::new(ErrorCode::Device, e));
                (Verdict::Lift, ActionStatus::Failed, Step::End(end))
            }
            Outcome::Interrupted(verdict) => {
                (verdict, ActionStatus::Skipped, Step::Failed(CANCELLED))
            }
        };
        let settled = self.settle(verdict).await;
        self.state.action(name, status);
        match (step, settled) {
            (Step::Failed(_), Err(end)) => Step::End(end),
            (step, _) => step,
        }
    }

    fn finish(&mut self, command: &Command, name: Option<ActionName>) {
        self.active = Instant::now();
        if matches!(command, Command::Drag(_)) {
            self.dragging = true;
            return;
        }
        if !self.driver.holding() {
            self.end_drag(ActionStatus::Done);
        }
        self.state.action(name, ActionStatus::Done);
    }
}

/// Sends queued messages in order, so that the network never delays the user's controls.
async fn deliver(wire: &dyn Wire, outgoing: &mut UnboundedReceiver<String>) -> Failure {
    while let Some(text) = outgoing.recv().await {
        if let Err(failure) = written(wire.text(text)).await {
            return failure;
        }
    }
    std::future::pending().await
}

/// The last results still go out when the session ends.
async fn flush(wire: &dyn Wire, outgoing: &mut UnboundedReceiver<String>) {
    while let Ok(text) = outgoing.try_recv() {
        if written(wire.text(text)).await.is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests;
