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

use crate::backend::Backend;
use crate::control::{Control, Target};
use crate::login::{Login, Update};
use crate::phone_video::PhoneVideo;
use crate::protocol::{Command, ControlState, Event, LoginState, PROTOCOL, SessionState};
use crate::reader::{self, Inbound};
use crate::screen::Screen;
use crate::skydive::{Skydive, session};
use crate::writer;

/// The app terminates the helper 2 s after closing stdin.
const SHUTDOWN: Duration = Duration::from_millis(1700);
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
    skydive: Skydive,
    /// Skydive's picture of it.
    phone_video: Option<PhoneVideo>,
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
        });
        let mut app = Self {
            devices: backend.devices(),
            pairing: HashMap::new(),
            setup: JoinSet::new(),
            control: Control::new(backend.clone()),
            screen: Screen::new(out.clone()),
            skydive: Skydive::new(out.clone()),
            phone_video: None,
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
                    Some(Inbound::Video(frame)) => self.skydive.video(frame),
                    None => return,
                },
                update = self.skydive.next() => self.on_skydive(update),
                picture = next_picture(&mut self.phone_video) => self.on_picture(picture),
                () = self.out.closed() => return,
                Ok(()) = self.devices.changed() => self.emit_devices(),
                Some(Ok(answer)) = self.setup.join_next() => self.emit(answer),
                update = next_login(&mut self.login) => self.on_login(update),
                windows = next_limits(&mut self.limits) => self.on_limits(windows),
            }
        }
    }

    /// Both at once: the agent has already let go, so neither has to wait for the other.
    async fn shutdown(&mut self) {
        self.login = None;
        self.stop_skydive();
        let control = async {
            if self.control.shutdown().await {
                let _ = self.out.send(control_event(ControlState::Closed));
            }
        };
        tokio::join!(self.skydive.shutdown(), control);
        // The finger is up. Now the program on the phone may end.
        self.screen.shutdown().await;
    }

    fn on_command(&mut self, command: Command) {
        match command {
            Command::Connect { udid } => {
                self.stop_skydive();
                match self.screen.link(&udid) {
                    Some(link) => self.control.connect(Target::Android(link)),
                    // Its program is being started again. The app asks again with the picture.
                    None if self.screen.shows(&udid) => self.disconnect(),
                    None => self.control.connect(Target::Iphone(udid)),
                }
            }
            Command::Disconnect => {
                self.stop_skydive();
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
            Command::Geometry { w, h } => self.control.set_frame(w, h),
            Command::ScreenStart { id } => self.screen.start(id),
            Command::ScreenStop => self.screen.stop(),
            Command::ScreenGeometry { w, h, turn } => {
                self.control.set_frame(w, h);
                self.control.set_turn(turn);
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

    fn disconnect(&mut self) {
        self.control.disconnect();
        if self.control.is_idle() {
            self.emit(control_event(ControlState::Closed));
        }
    }

    fn on_input(&self, command: Command) {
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
            ControlEvent::AgentRevoked => return self.skydive.taken_over(),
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
        self.emit(event);
        self.skydive.stop(Some(not_ready()));
        self.watch_phone();
    }

    fn start_skydive(&mut self, size: (u32, u32)) {
        if self.skydive.is_running() {
            self.restart = Some(size);
            self.skydive.stop(None);
            return self.watch_phone();
        }
        let Some(input) = self.control.ready_input() else {
            return self.emit(session(SessionState::Closed, Some(not_ready())));
        };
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
    use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

    use super::*;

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
        app.control
            .connect(Target::Android(AndroidLink::over(near)));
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
        app.control
            .connect(Target::Android(AndroidLink::over(near)));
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
}
