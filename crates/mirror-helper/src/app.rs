//! Routes commands to the phone and to Skydive, and their events back. The loop never waits
//! for a device or the network: whatever takes time runs in a task it listens to.

use std::collections::HashMap;
use std::future::pending;
use std::time::Duration;

use mirror_input::{ControlEvent, DeviceSummary, Picture};
use skydive_session::limits::LimitWindow;
use skydive_session::{ErrorCode, VideoFrame};
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{mpsc, watch};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::timeout;
use tracing::{debug, warn};

use crate::agent::{self, Call, Desk};
use crate::backend::Backend;
use crate::control::{Control, Target};
use crate::login::{Login, Update};
use crate::phone_video::PhoneVideo;
use crate::protocol::{
    CallError, Command, ControlState, Event, Level, LoginState, PROTOCOL, SessionState,
};
use crate::reader::{self, Inbound};
use crate::screen::Screen;
use crate::skydive::{Skydive, session};
use crate::writer;

/// The app terminates the helper 2 s after closing stdin.
const SHUTDOWN: Duration = Duration::from_millis(1700);
/// Of that, for the Runner of an iPhone. The next start ends one that is left.
const LAST_LOOK: Duration = Duration::from_millis(1500);
const LAST_WORDS: Duration = Duration::from_millis(200);

/// Protocol v1 on stdio until stdin ends, stdout breaks or a signal asks to stop.
/// Returns the exit code.
pub async fn serve(backend: Backend) -> i32 {
    let (out, writer) = writer::spawn(tokio::io::stdout());
    let mut inbound = reader::spawn();
    let mut app = App::new(backend, out);
    tokio::select! {
        () = app.run(&mut inbound) => {}
        () = stop_signal() => {}
    }
    if timeout(SHUTDOWN, app.shutdown()).await.is_err() {
        warn!("shutdown timed out");
    }
    drop(app);
    let _ = timeout(LAST_WORDS, writer).await;
    0
}

async fn stop_signal() {
    let (Ok(mut term), Ok(mut int)) = (
        signal(SignalKind::terminate()),
        signal(SignalKind::interrupt()),
    ) else {
        warn!("no signal handlers");
        return pending().await;
    };
    tokio::select! {
        _ = term.recv() => {}
        _ = int.recv() => {}
    }
}

struct App {
    backend: Backend,
    out: mpsc::UnboundedSender<Event>,
    devices: watch::Receiver<Vec<DeviceSummary>>,
    /// By UDID.
    pairing: HashMap<String, JoinHandle<()>>,
    /// Each ends with the event that answers its command.
    setup: JoinSet<Event>,
    control: Control,
    /// The picture of an Android phone.
    screen: Screen,
    visible_turn: u32,
    switching: bool,
    skydive: Skydive,
    /// Skydive's picture of it.
    phone_video: Option<PhoneVideo>,
    /// The outside agent. Never while Skydive runs.
    desk: Desk,
    /// Size of the session to start when the current one has ended.
    restart: Option<(u32, u32)>,
    login: Option<Login>,
    limits: Option<Reading>,
}

/// The allowances being read. Dropping it cancels.
struct Reading(JoinHandle<Option<Vec<LimitWindow>>>);

impl Drop for Reading {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl App {
    /// Greets the app, so `hello` is always the first line.
    fn new(backend: Backend, out: mpsc::UnboundedSender<Event>) -> Self {
        let _ = out.send(Event::Hello {
            protocol: PROTOCOL,
            version: crate::VERSION,
            virtual_screen: true,
        });
        let mut app = Self {
            devices: backend.devices(),
            pairing: HashMap::new(),
            setup: JoinSet::new(),
            control: Control::new(backend.clone()),
            screen: Screen::new(out.clone()),
            visible_turn: 0,
            switching: false,
            skydive: Skydive::new(out.clone()),
            phone_video: None,
            desk: Desk::new(out.clone()),
            restart: None,
            login: None,
            limits: None,
            backend,
            out,
        };
        app.emit_devices();
        app.emit_account();
        app
    }

    async fn run(&mut self, inbound: &mut mpsc::UnboundedReceiver<Inbound>) {
        loop {
            tokio::select! {
                biased;
                event = self.control.next() => self.on_control(event),
                message = inbound.recv() => match message {
                    Some(Inbound::Command(command)) => self.on_command(command),
                    Some(Inbound::BadCall { id, grant, why }) => {
                        self.desk.refuse_call(id, grant, why);
                    }
                    Some(Inbound::Video(frame)) => self.skydive.video(frame),
                    None => return,
                },
                update = self.skydive.next() => self.on_skydive(update),
                update = self.desk.next() => self.desk.on_update(update),
                picture = next_picture(&mut self.phone_video) => self.on_picture(picture),
                () = self.out.closed() => return,
                Ok(()) = self.devices.changed() => self.emit_devices(),
                Some(Ok(answer)) = self.setup.join_next() => self.emit(answer),
                update = next_login(&mut self.login) => self.on_login(update),
                windows = next_limits(&mut self.limits) => self.on_limits(windows),
            }
        }
    }

    /// All at once: the agents have already let go, so none has to wait for the others.
    async fn shutdown(&mut self) {
        self.login = None;
        self.stop_agents();
        self.control.disconnect();
        let ended = timeout(LAST_LOOK, self.control.eyes_ended());
        let eyes = async {
            if ended.await.is_err() {
                warn!("no time to end the Runner on the phone");
            }
        };
        let control = async {
            if self.control.shutdown().await {
                let _ = self.out.send(control_event(ControlState::Closed));
            }
        };
        tokio::join!(self.skydive.shutdown(), control, eyes);
        // The finger is up and nobody reads. Now the program on an Android phone may end.
        self.screen.shutdown().await;
    }

    fn on_command(&mut self, command: Command) {
        match command {
            Command::Connect { udid } => {
                self.stop_agents();
                match self.screen.link(&udid) {
                    Some(link) => {
                        let serial = udid;
                        self.control.connect(Target::Android { serial, link });
                    }
                    // Its program is being started again. The app asks again with the picture.
                    None if self.screen.shows(&udid) => self.disconnect(),
                    None => self.control.connect(Target::Iphone(udid)),
                }
            }
            Command::Disconnect => {
                self.stop_agents();
                self.disconnect();
            }
            Command::Pair { udid } => self.pair(udid),
            Command::ImageInstall { udid, dir, replace } => {
                let backend = self.backend.clone();
                self.setup.spawn(async move {
                    let result = backend.install_image(&udid, &dir, replace).await;
                    let error = result.err();
                    Event::ImageInstall { udid, error }
                });
            }
            Command::DeveloperModeReveal { udid } => {
                let backend = self.backend.clone();
                self.setup.spawn(async move {
                    let error = backend.reveal_developer_mode(&udid).await.err();
                    Event::DeveloperModeReveal { udid, error }
                });
            }
            Command::Keyboard { id, action } => {
                let backend = self.backend.clone();
                self.setup.spawn(async move {
                    let result = backend.keyboard(&id, action).await;
                    let error = result.err();
                    let state = result.ok();
                    Event::Keyboard { id, state, error }
                });
            }
            Command::Geometry { w, h } => self.set_frame(w, h),
            Command::AgentStart { grant, level } => self.start_agent(grant, level),
            Command::AgentVirtual { grant, level, turn } => {
                let pair = self
                    .control
                    .ready_input()
                    .zip(self.control.reach())
                    .zip(self.control.android().cloned());
                match pair {
                    Some(((input, reach), link))
                        if turn == self.visible_turn
                            && turn & 0x400000 != 0
                            && !self.switching
                            && !self.skydive.is_running()
                            && reach.android =>
                    {
                        self.desk.start_virtual(grant, level, input, reach, link);
                    }
                    _ => self.desk.refuse(grant),
                }
            }
            Command::AgentStop => {
                self.desk.stop();
                self.control.end_eyes();
            }
            Command::AgentCall {
                id,
                grant,
                tool,
                args,
            } => {
                let call = Call {
                    id,
                    grant,
                    tool,
                    args,
                };
                match call.tool.as_str() {
                    "ready" => self.desk.ready(call, self.control.reach()),
                    _ => self.desk.call(call, self.obstacle()),
                }
            }
            Command::ScreenStart { id } => {
                if self.desk.virtual_grant() {
                    self.desk.disconnected();
                }
                self.visible_turn = 0;
                self.switching = false;
                self.screen.start(id, self.backend.clone(), false);
            }
            Command::ScreenVirtual { id } => {
                self.stop_agents();
                self.visible_turn = 0;
                self.switching = true;
                self.screen.start(id, self.backend.clone(), true);
            }
            Command::ScreenTarget { id, turn, action } => {
                if turn != self.visible_turn || self.switching || !self.screen.shows(&id) {
                    return;
                }
                if !matches!(
                    action.as_str(),
                    "main"
                        | "virtual"
                        | "home"
                        | "back"
                        | "wallpaper"
                        | "move"
                        | "next"
                        | "previous"
                ) && !(action.starts_with("find:") && action.len() <= 256)
                    && !(action.starts_with("write:")
                        && action.len() <= 1030
                        && (turn & 0xe40000 == 0x400000 || turn & 0xf40000 == 0xd00000))
                {
                    return;
                }
                self.stop_agents();
                self.switching = action != "back";
                self.screen.select(&id, turn, &action);
            }
            Command::ScreenStop => {
                if self.desk.virtual_grant() {
                    self.desk.disconnected();
                }
                self.visible_turn = 0;
                self.switching = false;
                self.screen.stop();
            }
            Command::ScreenGeometry { w, h, turn } => {
                if turn != self.visible_turn {
                    if self.visible_turn & 0x400000 != 0
                        && self.skydive.is_running()
                        && !virtual_for_agents(turn)
                    {
                        self.stop_skydive();
                    }
                    if (self.visible_turn ^ turn) & 0x400000 != 0 {
                        self.desk.disconnected();
                    }
                    self.visible_turn = turn;
                    self.switching = false;
                }
                self.set_frame(w, h);
                self.control.set_turn(turn);
                self.desk.set_turn(turn);
            }
            Command::Touch { .. }
            | Command::Key { .. }
            | Command::Button { .. }
            | Command::Text { .. } => self.on_input(command),
            Command::Login => self.sign_in(),
            Command::LoginCancel => self.cancel_login(),
            Command::Logout => self.sign_out(),
            Command::Limits => self.read_limits(),
            Command::Start { w, h } => self.start_skydive((w, h)),
            Command::Stop => self.stop_skydive(),
            Command::Prompt { text } => self.skydive.text(text),
            Command::Mic { on } => self.skydive.mic(on),
            Command::Halt => self.skydive.halt(),
            Command::Pause => self.skydive.pause(),
            Command::Resume => self.skydive.resume(),
            Command::Resize { w, h } => self.resize_skydive((w, h)),
            // The reader turns it into a frame.
            Command::Video { .. } => {}
        }
    }

    fn set_frame(&mut self, w: u32, h: u32) {
        self.control.set_frame(w, h);
        self.desk.set_frame(w, h);
    }

    fn start_agent(&mut self, grant: u64, level: Level) {
        match self.control.ready_input().zip(self.control.reach()) {
            Some((input, reach))
                if self.visible_turn & 0x400000 == 0 && self.obstacle().is_none() =>
            {
                self.desk.start(grant, level, input, reach);
            }
            _ => self.desk.refuse(grant),
        }
    }

    /// Why no outside agent can use the phone now, whatever it may do.
    fn obstacle(&self) -> Option<CallError> {
        if self.switching
            || self.desk.virtual_grant() != (self.visible_turn & 0x400000 != 0)
            || self.control.ready_input().is_none()
        {
            return Some(agent::not_connected());
        }
        let busy = self.skydive.is_running();
        busy.then(agent::busy_with_skydive)
    }

    fn disconnect(&mut self) {
        self.control.disconnect();
        if self.control.is_idle() {
            self.emit(control_event(ControlState::Closed));
        }
    }

    fn on_input(&self, command: Command) {
        if self.switching {
            return;
        }
        let Some(input) = self.control.input() else {
            debug!("input without a control session");
            return;
        };
        match command {
            Command::Touch { phase, x, y } => input.touch(phase, x, y),
            Command::Key { usage, down } => input.key(usage, down),
            Command::Button { name } => input.button(name),
            Command::Text { text } => input.text(text),
            _ => {}
        }
    }

    fn on_control(&mut self, event: ControlEvent) {
        let event = match event {
            // Only one of them has something to lose.
            ControlEvent::AgentRevoked(grant) => {
                self.desk.revoked(grant);
                return self.skydive.taken_over();
            }
            ControlEvent::VirtualWait(turn) => return self.emit(Event::VirtualWait { turn }),
            ControlEvent::PasteRefused => return self.emit(Event::PasteRefused),
            ControlEvent::Ready => return self.emit(control_event(ControlState::Ready)),
            ControlEvent::Connecting => control_event(ControlState::Connecting),
            ControlEvent::Closed => control_event(ControlState::Closed),
            ControlEvent::Unavailable(reason, detail) => Event::Control {
                state: ControlState::Unavailable,
                reason: Some(reason),
                detail: Some(detail).filter(|d| !d.is_empty()),
            },
        };
        self.desk.disconnected();
        self.emit(event);
        self.skydive.stop(Some(not_ready()));
        self.watch_phone();
    }

    fn start_skydive(&mut self, size: (u32, u32)) {
        if self.switching
            || (self.visible_turn & 0x400000 != 0 && !virtual_for_agents(self.visible_turn))
        {
            return self.emit(session(SessionState::Closed, Some(not_ready())));
        }
        if self.skydive.is_running() {
            self.restart = Some(size);
            self.skydive.stop(None);
            return self.watch_phone();
        }
        let Some(input) = self.control.ready_input() else {
            return self.emit(session(SessionState::Closed, Some(not_ready())));
        };
        self.desk.taken_over();
        let peer = self.backend.peer();
        match self.control.android().cloned() {
            Some(link) => {
                self.phone_video = Some(PhoneVideo::new(link.clone()));
                self.skydive.start_android(peer, input, size, link);
            }
            None => self.skydive.start(peer, input, size),
        }
        self.watch_phone();
    }

    /// An Android phone encodes for Skydive only while Skydive looks.
    fn watch_phone(&mut self) {
        if let Some(video) = &mut self.phone_video {
            video.run(self.skydive.is_watching());
        }
        if !self.skydive.is_running() {
            self.phone_video = None;
        }
    }

    /// `None`: the phone cannot encode it, or is gone.
    fn on_picture(&mut self, picture: Option<Picture>) {
        let (Some(video), Some(input)) = (&mut self.phone_video, self.control.input()) else {
            return;
        };
        let Some(picture) = picture else {
            self.skydive.stop(Some((
                ErrorCode::Device,
                "the phone stopped sending its picture".into(),
            )));
            return self.watch_phone();
        };
        let format = picture.format;
        if self.switching
            || (format.turn ^ self.visible_turn) & 0x400000 != 0
            || (format.turn & 0x400000 != 0 && self.visible_turn != format.turn)
        {
            return;
        }
        if video.turned(format) {
            // The session first: until the phone hears of the turn it refuses the agent's touches.
            self.skydive.resize(format.width, format.height);
            input.set_agent_turn(format.turn);
        }
        self.skydive.video(VideoFrame {
            ts_ns: picture.pts_us * 1000,
            key: picture.key,
            data: picture.data,
        });
    }

    /// Before the phone goes away.
    fn stop_agents(&mut self) {
        self.stop_skydive();
        self.desk.disconnected();
    }

    fn stop_skydive(&mut self) {
        self.restart = None;
        self.skydive.stop(None);
        self.watch_phone();
    }

    fn resize_skydive(&mut self, size: (u32, u32)) {
        match &mut self.restart {
            Some(next) => *next = size,
            None => self.skydive.resize(size.0, size.1),
        }
    }

    fn on_skydive(&mut self, update: skydive_session::Event) {
        self.skydive.on_update(update);
        self.watch_phone();
        if self.skydive.is_running() {
            return;
        }
        if let Some(size) = self.restart.take() {
            self.start_skydive(size);
        }
    }

    /// One dialog per phone at a time: a locked one may take a minute, and another phone must
    /// not wait for it. The device list shows how it goes.
    fn pair(&mut self, udid: String) {
        self.pairing.retain(|_, task| !task.is_finished());
        let backend = self.backend.clone();
        self.pairing
            .entry(udid.clone())
            .or_insert_with(|| tokio::spawn(async move { backend.pair(&udid).await }));
    }

    /// Asking again while a sign-in runs shows its page again.
    fn sign_in(&mut self) {
        match &self.login {
            None => self.login = Some(Login::start(self.backend.clone())),
            Some(Login { url: Some(url), .. }) => self.emit(waiting(url.clone())),
            Some(_) => {}
        }
    }

    fn cancel_login(&mut self) {
        if self.login.take().is_some() {
            self.emit(login_event(LoginState::Cancelled, None));
            // It may have completed at the last moment.
            self.emit_account();
        }
    }

    /// One request at a time, and its answer serves everyone who asked.
    fn read_limits(&mut self) {
        let backend = self.backend.clone();
        self.limits
            .get_or_insert_with(|| Reading(tokio::spawn(async move { backend.limits().await })));
    }

    fn on_limits(&mut self, windows: Option<Vec<LimitWindow>>) {
        self.limits = None;
        self.emit(Event::Limits { windows });
    }

    fn sign_out(&mut self) {
        self.login = None;
        self.limits = None;
        self.stop_skydive();
        if let Err(error) = self.backend.logout() {
            warn!("sign-out: {error}");
        }
        self.emit_account();
    }

    fn on_login(&mut self, update: Update) {
        let event = match update {
            Update::Waiting(url) => {
                if let Some(login) = &mut self.login {
                    login.url = Some(url.clone());
                }
                return self.emit(waiting(url));
            }
            Update::Done => login_event(LoginState::Done, None),
            Update::Failed(error) => login_event(LoginState::Failed, Some(error)),
        };
        self.login = None;
        // It may be reading for the account before this one.
        self.limits = None;
        self.emit(event);
        self.emit_account();
    }

    fn emit_account(&self) {
        let account = self.backend.account();
        self.emit(Event::Account {
            signed_in: account.signed_in,
            email: account.email,
            plan: account.plan,
        });
    }

    fn emit_devices(&mut self) {
        let devices = self.devices.borrow_and_update().clone();
        self.emit(Event::Devices { devices });
    }

    fn emit(&self, event: Event) {
        let _ = self.out.send(event);
    }
}

async fn next_limits(limits: &mut Option<Reading>) -> Option<Vec<LimitWindow>> {
    match limits {
        Some(reading) => (&mut reading.0).await.unwrap_or_default(),
        None => pending().await,
    }
}

async fn next_picture(video: &mut Option<PhoneVideo>) -> Option<Picture> {
    match video {
        Some(video) => video.next().await,
        None => pending().await,
    }
}

async fn next_login(login: &mut Option<Login>) -> Update {
    match login {
        Some(login) => login.next().await,
        None => pending().await,
    }
}

/// The virtual desktop and every app on it. Not one that Android only lets people watch.
fn virtual_for_agents(turn: u32) -> bool {
    turn & 0x440000 == 0x400000
}

fn not_ready() -> (ErrorCode, String) {
    (ErrorCode::Device, "the phone is not connected".into())
}

fn control_event(state: ControlState) -> Event {
    Event::Control {
        state,
        reason: None,
        detail: None,
    }
}

fn waiting(url: String) -> Event {
    Event::Login {
        state: LoginState::Waiting,
        url: Some(url),
        error: None,
    }
}

fn login_event(state: LoginState, error: Option<String>) -> Event {
    Event::Login {
        state,
        url: None,
        error,
    }
}

#[cfg(test)]
mod tests {
    use mirror_input::AndroidLink;
    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

    use super::*;
    use crate::agent::rig::{Droid, Heard};

    fn phone_over(link: AndroidLink) -> Target {
        let serial = "DROID-0001".into();
        Target::Android { serial, link }
    }

    #[test]
    fn agents_use_the_virtual_desktop_and_every_app_on_it() {
        for turn in [0x600001, 0x400002, 0xc00003, 0xd00004, 0x680005] {
            assert!(virtual_for_agents(turn), "{turn:x}");
        }
        for turn in [0, 7, 0x040001, 0x440002, 0xc40003] {
            assert!(!virtual_for_agents(turn), "{turn:x}");
        }
    }

    #[tokio::test]
    async fn a_phone_that_is_still_pairing_does_not_keep_another_from_pairing() {
        let (out, _events) = mpsc::unbounded_channel();
        let mut app = App::new(Backend::simulated(), out);
        let waiting = tokio::spawn(pending());
        let id = waiting.id();
        app.pairing.insert("locked".into(), waiting);
        app.pair("other".into());
        app.pair("locked".into());
        assert!(app.pairing.contains_key("other"));
        assert_eq!(app.pairing["locked"].id(), id, "no second dialog");
    }

    /// Messages of the program on the phone: length, type, event, seq, body.
    async fn hears(phone: &mut DuplexStream, expected: (u8, u8)) {
        const PING: (u8, u8) = (0, 1);
        const KEY_FRAME: (u8, u8) = (6, 12);
        loop {
            let length = phone.read_u32_le().await.unwrap();
            let mut message = vec![0; length as usize];
            phone.read_exact(&mut message).await.unwrap();
            match (message[0], message[1]) {
                heard if heard == expected => return,
                PING | KEY_FRAME => {}
                other => panic!("{other:?}"),
            }
        }
    }

    async fn says(phone: &mut DuplexStream, event: u8, body: &[u8]) {
        let mut message = (6 + body.len() as u32).to_le_bytes().to_vec();
        message.extend([6, event, 0, 0, 0, 0]);
        message.extend(body);
        phone.write_all(&message).await.unwrap();
    }

    fn format(width: u16, height: u16, turn: u8) -> [u8; 32] {
        let mut body = [0; 32];
        body[5] = turn;
        body[9..11].copy_from_slice(&width.to_le_bytes());
        body[11..13].copy_from_slice(&height.to_le_bytes());
        body
    }

    #[tokio::test]
    async fn an_android_phone_encodes_for_skydive_only_while_it_looks() {
        const START: (u8, u8) = (6, 4);
        const STOP: (u8, u8) = (6, 6);
        let (mut phone, near) = tokio::io::duplex(1 << 16);
        let (out, mut events) = mpsc::unbounded_channel();
        let mut app = App::new(Backend::simulated(), out);
        app.control.connect(phone_over(AndroidLink::over(near)));
        while !matches!(app.control.next().await, ControlEvent::Ready) {}

        let (commands, mut inbound) = mpsc::unbounded_channel();
        let running = tokio::spawn(async move {
            app.run(&mut inbound).await;
            app
        });
        let send = |command| commands.send(Inbound::Command(command)).unwrap();
        let until = async |events: &mut mpsc::UnboundedReceiver<Event>, state| {
            loop {
                let event = events.recv().await.unwrap();
                assert_ne!(event, Event::Keyframe, "the app does not encode");
                if event == session(state, None) {
                    return;
                }
            }
        };
        let limit = Duration::from_secs(20);
        timeout(limit, async {
            send(Command::Start { w: 720, h: 1600 });
            hears(&mut phone, START).await;
            says(&mut phone, 2, &format(480, 1056, 1)).await;
            says(
                &mut phone,
                3,
                &[&[1; 1][..], &[0; 8], b"\0\0\0\x01\x65"].concat(),
            )
            .await;
            until(&mut events, SessionState::Ready).await;
            // The session wants one now and then, and only the phone can make it.
            hears(&mut phone, (6, 12)).await;

            send(Command::Pause);
            until(&mut events, SessionState::Paused).await;
            hears(&mut phone, STOP).await;
            send(Command::Resume);
            hears(&mut phone, START).await;

            // It cannot encode a second picture. That ends the session, not the control.
            says(&mut phone, 0, b"no encoder").await;
            hears(&mut phone, STOP).await;
            let failure = (
                ErrorCode::Device,
                "the phone stopped sending its picture".to_owned(),
            );
            let closed = session(SessionState::Closed, Some(failure));
            while events.recv().await.unwrap() != closed {}
        })
        .await
        .unwrap();
        drop(commands);
        let app = running.await.unwrap();
        assert!(app.control.ready_input().is_some());
        assert!(app.phone_video.is_none());
    }

    /// The black box has no Android phone.
    #[tokio::test(start_paused = true)]
    async fn an_outside_agent_goes_back_and_aims_at_the_turn_that_is_shown() {
        let (droid, link) = Droid::new();
        let (out, mut events) = mpsc::unbounded_channel();
        let mut app = App::new(Backend::simulated(), out);
        // The simulated one has an iPhone behind every link. No device is asked for this one.
        app.control = Control::new(Backend::live());
        app.control.connect(phone_over(link));
        while !matches!(app.control.next().await, ControlEvent::Ready) {}

        let (commands, mut inbound) = mpsc::unbounded_channel();
        let running = tokio::spawn(async move { app.run(&mut inbound).await });
        let send = |command| commands.send(Inbound::Command(command)).unwrap();
        let mut call = async |id, tool: &str, args| {
            send(Command::AgentCall {
                id,
                grant: 7,
                tool: tool.into(),
                args,
            });
            loop {
                if let Event::AgentResult { error, .. } = events.recv().await.unwrap() {
                    return assert_eq!(error, None, "{tool}");
                }
            }
        };
        let geometry = |turn| Command::ScreenGeometry {
            w: 1000,
            h: 2000,
            turn,
        };
        let tap = json!({"at": {"observation_id": "o1", "x": 0.5, "y": 0.5}});
        timeout(Duration::from_secs(20), async {
            send(geometry(3));
            send(Command::AgentStart {
                grant: 7,
                level: Level::Act,
            });
            call(1, "tap", tap.clone()).await;
            send(geometry(4));
            call(2, "tap", tap).await;
            call(3, "press", json!({"key": "back"})).await;
        })
        .await
        .unwrap();
        drop(commands);
        running.await.unwrap();
        let middle = (0.5, 0.5);
        let heard = [
            Heard::Down(middle, 3),
            Heard::Up(middle),
            Heard::Down(middle, 4),
            Heard::Up(middle),
            Heard::Key(4),
        ];
        assert_eq!(droid.heard(), heard);
    }

    #[tokio::test]
    async fn an_android_phone_without_its_program_is_never_taken_for_an_iphone() {
        let (out, mut events) = mpsc::unbounded_channel();
        let mut app = App::new(Backend::simulated(), out);
        app.screen.start_with("DROID".into(), |_, _| pending());
        app.on_command(Command::Connect {
            udid: "DROID".into(),
        });
        assert!(app.control.is_idle());
        let events: Vec<Event> = std::iter::from_fn(|| events.try_recv().ok()).collect();
        assert_eq!(events.last(), Some(&control_event(ControlState::Closed)));
        app.on_command(Command::Connect {
            udid: "IPHONE".into(),
        });
        assert!(!app.control.is_idle());
    }

    /// Whoever keeps the link keeps the program on the phone running.
    #[tokio::test]
    async fn a_session_that_ended_lets_go_of_the_phone() {
        let (mut phone, near) = tokio::io::duplex(1 << 16);
        let (out, _events) = mpsc::unbounded_channel();
        let mut app = App::new(Backend::simulated(), out);
        app.control.connect(phone_over(AndroidLink::over(near)));
        while !matches!(app.control.next().await, ControlEvent::Ready) {}
        app.start_skydive((720, 1600));
        assert!(app.skydive.is_running());
        app.stop_skydive();
        while app.skydive.is_running() {
            let update = app.skydive.next().await;
            app.on_skydive(update);
        }
        app.control.disconnect();
        while !app.control.is_idle() {
            app.control.next().await;
        }
        let mut rest = Vec::new();
        let ended = timeout(Duration::from_secs(10), phone.read_to_end(&mut rest)).await;
        assert!(ended.is_ok(), "the program is told to end");
    }

    /// The simulated phone writes down in the log of "Settings" who looks at it.
    struct Eyes {
        app: App,
        backend: Backend,
    }

    impl Eyes {
        /// A person agreed.
        async fn open(words: &str) -> Self {
            let backend = Backend::simulating(words.parse().unwrap());
            let (out, _) = mpsc::unbounded_channel();
            let mut app = App::new(backend.clone(), out);
            app.control.connect(Target::Iphone("ONE".into()));
            while !matches!(app.control.next().await, ControlEvent::Ready) {}
            let mut eyes = Self { app, backend };
            assert_eq!(eyes.log().await, [] as [&str; 0], "not before");
            eyes.start(1);
            eyes
        }

        fn start(&mut self, grant: u64) {
            let level = Level::Act;
            self.app.on_command(Command::AgentStart { grant, level });
        }

        async fn log(&self) -> Vec<String> {
            let phone = self.backend.apps(&Target::Iphone("ONE".into()));
            let logs = phone.logs("com.example.settings", Duration::from_secs(600));
            let lines = logs.await.unwrap().lines.into_iter();
            let texts = lines.map(|line| line.text);
            texts.filter(|text| text.starts_with("eyes")).collect()
        }
    }

    #[tokio::test(start_paused = true)]
    async fn stopping_the_agent_ends_what_ran_for_it_on_the_phone() {
        for words in ["", "platform=android"] {
            let mut eyes = Eyes::open(words).await;
            eyes.app.control.eyes_ended().await;
            assert_eq!(eyes.log().await, ["eyes open"], "without any call");
            eyes.app.on_command(Command::AgentStop);
            eyes.app.control.eyes_ended().await;
            assert_eq!(eyes.log().await, ["eyes open", "eyes closed"]);
            eyes.start(2);
            eyes.app.control.eyes_ended().await;
            let log = ["eyes open", "eyes closed", "eyes open"];
            assert_eq!(eyes.log().await, log);
        }
    }

    /// Not closed: the Runner of an iPhone takes seconds to come back.
    #[tokio::test(start_paused = true)]
    async fn nobody_looks_after_a_person_took_over_or_while_the_agent_rests() {
        let rest = || Command::AgentCall {
            id: 1,
            grant: 1,
            tool: "rest".into(),
            args: json!({}),
        };
        for words in ["", "platform=android"] {
            let mut eyes = Eyes::open(words).await;
            eyes.app.control.eyes_ended().await;
            let input = eyes.app.control.input().unwrap();
            input.touch(mirror_input::TouchPhase::Down, 0.5, 0.5);
            let event = eyes.app.control.next().await;
            assert!(matches!(event, ControlEvent::AgentRevoked(_)));
            eyes.app.on_control(event);
            eyes.app.control.eyes_ended().await;
            let mut log = vec!["eyes open", "eyes at rest"];
            assert_eq!(eyes.log().await, log);
            eyes.start(2);
            eyes.app.control.eyes_ended().await;
            eyes.start(3);
            eyes.app.on_command(rest());
            eyes.app.control.eyes_ended().await;
            log.push("eyes open");
            assert_eq!(eyes.log().await, log, "of an older grant");
        }
        for words in ["", "platform=android"] {
            let mut eyes = Eyes::open(words).await;
            eyes.app.on_command(rest());
            eyes.app.control.eyes_ended().await;
            assert_eq!(eyes.log().await, ["eyes open", "eyes at rest"]);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_end_of_the_connection_ends_what_ran_for_the_agent() {
        let ends: [fn(&mut App); 2] = [
            |app| app.on_command(Command::Disconnect),
            |app| app.on_command(Command::Connect { udid: "TWO".into() }),
        ];
        for end in ends {
            let mut eyes = Eyes::open("runner=slow").await;
            // In the middle of the start as well.
            end(&mut eyes.app);
            eyes.app.control.eyes_ended().await;
            assert_eq!(eyes.log().await, [] as [&str; 0]);
        }
        for end in ends {
            let mut eyes = Eyes::open("").await;
            eyes.app.control.eyes_ended().await;
            end(&mut eyes.app);
            eyes.app.control.eyes_ended().await;
            assert_eq!(eyes.log().await, ["eyes open", "eyes closed"]);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_link_that_drops_ends_what_ran_for_the_agent() {
        let mut eyes = Eyes::open("link=drops_after:1").await;
        eyes.app.control.eyes_ended().await;
        let button = mirror_input::Button::Home;
        for _ in 0..2 {
            eyes.app.on_command(Command::Button { name: button });
        }
        while eyes.app.control.next().await != ControlEvent::Closed {}
        eyes.app.control.eyes_ended().await;
        // Its log can be read again once it is back.
        eyes.app.control.connect(Target::Iphone("ONE".into()));
        while eyes.app.control.next().await != ControlEvent::Ready {}
        assert_eq!(eyes.log().await, ["eyes open", "eyes closed"]);
    }

    #[tokio::test(start_paused = true)]
    async fn the_end_of_the_helper_ends_what_ran_for_the_agent() {
        for (words, log) in [
            ("", &["eyes open", "eyes closed"][..]),
            ("runner=slow", &[]),
            ("platform=android", &["eyes open", "eyes closed"]),
        ] {
            let mut eyes = Eyes::open(words).await;
            tokio::time::sleep(Duration::from_millis(100)).await;
            let ended = timeout(SHUTDOWN, eyes.app.shutdown()).await;
            assert!(ended.is_ok(), "{words}");
            assert_eq!(eyes.log().await, log, "{words}");
        }
    }
}
