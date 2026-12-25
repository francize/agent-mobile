//! The Runner of one iPhone for a caller that reads the screen and types. Every call blocks, and ends in time.

use super::ios::{ask_runner, greet_runner, CallError, IosAttachment, IosHostStack};
use super::ios_session::RunnerError;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Reading took 0.2 seconds on a real phone, but nobody knows how long a very long page takes. An app that hangs keeps
/// the Runner waiting.
const READ_LIMIT: Duration = Duration::from_secs(10);
/// Typing took one second, and four to empty the field. The Runner reads the screen before and after it.
const TYPE_LIMIT: Duration = Duration::from_secs(20);
/// Leaves time to tap the field and to look at the screen in the minute that an agent waits.
const LONGEST_TYPING: Duration = Duration::from_secs(45);
/// The Runner types so many letters at once, and none of the next line.
const LETTERS_AT_ONCE: usize = 20;
/// On an iPhone 14 Plus, four letters took 1.05 seconds and twenty took 1.35, whatever speed XCTest was asked for.
const EACH_PIECE: Duration = Duration::from_millis(1_000);
const EACH_LETTER: Duration = Duration::from_millis(25);
/// The Runner reads the screen before it, and until the app has turned.
const TURN_LIMIT: Duration = Duration::from_secs(20);

/// What the Runner sees.
#[derive(Debug, Clone, PartialEq)]
pub struct RunnerScreen {
    /// SpringBoard on the home screen.
    pub app: RunnerApp,
    /// The app itself. Its frame is the whole screen.
    pub root: RunnerElement,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct RunnerApp {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct RunnerElement {
    #[serde(rename = "elem_info")]
    pub info: RunnerElementInfo,
    #[serde(default)]
    pub children: Vec<RunnerElement>,
}

/// As XCTest names it. Texts are empty where there is none.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct RunnerElementInfo {
    #[serde(rename = "type")]
    pub kind: String,
    pub rect: RunnerRect,
    pub identifier: String,
    pub label: String,
    /// Of an empty field: its placeholder.
    pub value: String,
    pub placeholder: String,
    pub enabled: bool,
    pub selected: bool,
    /// Only for a switch.
    pub checked: Option<bool>,
    /// It has the keyboard.
    pub focused: bool,
}

/// In points.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct RunnerRect {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

/// Tells a text field from the others while its text changes and the keyboard moves it. The Runner compares it with
/// what it sees right before it types.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RunnerField {
    pub identifier: String,
    pub label: String,
    pub placeholder: String,
    pub password: bool,
    /// How many fields that are the same in all of this come before it.
    pub place: usize,
    /// How many fields of any kind do.
    pub index: usize,
}

/// Why the Runner did not type. Nothing changed, except that `Full` may have lost some text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunnerRefusal {
    /// No field has the keyboard, or not the one that was meant.
    Focus,
    /// The one that was meant is not on the screen.
    Gone,
    Disabled,
    /// A line break or a tab for a field of one line.
    Line,
    /// It could not be emptied.
    Full,
    /// Nobody knows which field has the keyboard, since XCTest could not read the screen.
    Unreadable,
}

/// What was in the field, and what is there now. Nothing of a password.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct RunnerTyped {
    pub password: bool,
    /// There was a box for each letter, and the other two say what is in all of them.
    #[serde(default)]
    pub boxes: bool,
    pub before: Option<String>,
    /// `None` also when the field is gone.
    pub after: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Again {
    /// Asking twice changes nothing.
    Fine,
    Never,
}

struct Request {
    method: &'static str,
    params: Value,
    limit: Duration,
    again: Again,
}

/// Whoever waits for an answer, and may hang up.
#[derive(Default)]
pub struct RunnerCaller(Mutex<Line>);

#[derive(Default)]
struct Line {
    hung_up: bool,
    /// Something was sent that must not be sent again.
    acted: bool,
    open: Option<TcpStream>,
}

impl RunnerCaller {
    /// Nothing is sent after this, and the Runner leaves out what it has not begun. Of a text, that is all but the next
    /// twenty letters. Gives whether something was sent that must not be sent again without looking first.
    pub fn hang_up(&self) -> bool {
        let mut line = self.0.lock();
        line.hung_up = true;
        if let Some(open) = line.open.take() {
            let _ = open.shutdown(Shutdown::Both);
        }
        line.acted
    }

    fn is_there(&self) -> bool {
        !self.0.lock().hung_up
    }

    /// Asked right before something is sent, so that it is either not sent or known to be.
    fn lets_send(&self, over: &TcpStream, again: Again) -> bool {
        let mut line = self.0.lock();
        if line.hung_up {
            return false;
        }
        line.open = over.try_clone().ok();
        line.acted |= again == Again::Never;
        true
    }
}

pub struct RunnerClient {
    host: Arc<dyn IosHostStack>,
    serial: String,
    /// `None` until it is opened. The Runner does one thing at a time.
    live: Mutex<Option<IosAttachment>>,
    closed: AtomicBool,
}

impl RunnerClient {
    pub fn new(host: Arc<dyn IosHostStack>, serial: impl Into<String>) -> Self {
        Self {
            host,
            serial: serial.into(),
            live: Mutex::new(None),
            closed: AtomicBool::new(true),
        }
    }

    /// Whether the Runner could start. Starts nothing.
    pub fn check(&self) -> Result<(), RunnerError> {
        Ok(self.host.check_runner(&self.serial)?)
    }

    /// Starts the Runner, unless it runs.
    pub fn open(&self, caller: &RunnerCaller) -> Result<(), RunnerError> {
        if !caller.is_there() {
            return Err(NOBODY_WAITS);
        }
        self.closed.store(false, Ordering::SeqCst);
        let mut live = self.live.lock();
        *live = None;
        *live = Some(self.attach()?);
        Ok(())
    }

    /// Ends it. Does not wait for a call that is on its way: that one fails.
    pub fn close(&self) -> Result<(), RunnerError> {
        self.closed.store(true, Ordering::SeqCst);
        Ok(self.host.stop_runner(&self.serial)?)
    }

    pub fn screen(&self, caller: &RunnerCaller) -> Result<RunnerScreen, RunnerError> {
        let mut tree = self.call(
            caller,
            Request {
                method: "/runner/getUITree",
                params: json!({}),
                limit: READ_LIMIT,
                again: Again::Fine,
            },
        )?;
        let app = tree.get_mut("app").map(Value::take).unwrap_or_default();
        Ok(RunnerScreen {
            app: read(app).unwrap_or_default(),
            root: read(tree)?,
        })
    }

    /// Into the field that has the keyboard, and only if it is this one. `clear`: instead of what is there.
    pub fn enter(
        &self,
        caller: &RunnerCaller,
        text: &str,
        clear: bool,
        field: Option<&RunnerField>,
    ) -> Result<Result<RunnerTyped, RunnerRefusal>, RunnerError> {
        self.act(
            caller,
            "/runner/enterText",
            json!({ "content": text, "clear": clear, "field": field }),
            typing_limit(text, clear),
        )
    }

    /// The Return key, for the field that has the keyboard, and only if it is this one.
    pub fn submit(
        &self,
        caller: &RunnerCaller,
        field: Option<&RunnerField>,
    ) -> Result<Result<(), RunnerRefusal>, RunnerError> {
        let params = json!({ "field": field });
        let done = self.act::<Value>(caller, "/runner/submit", params, TYPE_LIMIT)?;
        Ok(done.map(drop))
    }

    /// Gives whether the screen is landscape afterwards.
    pub fn turn(&self, caller: &RunnerCaller, landscape: bool) -> Result<bool, RunnerError> {
        let answer = self.call(
            caller,
            Request {
                method: "/runner/setOrientation",
                params: json!({ "landscape": landscape }),
                limit: TURN_LIMIT,
                again: Again::Fine,
            },
        )?;
        read(answer.get("landscape").cloned().unwrap_or_default())
    }

    /// What must not be done twice.
    fn act<T: for<'a> Deserialize<'a>>(
        &self,
        caller: &RunnerCaller,
        method: &'static str,
        params: Value,
        limit: Duration,
    ) -> Result<Result<T, RunnerRefusal>, RunnerError> {
        let answer = self.call(
            caller,
            Request {
                method,
                params,
                limit,
                again: Again::Never,
            },
        )?;
        let answer = match answer.get("refused") {
            Some(why) => read(why.clone()).map(Err),
            None => read(answer).map(Ok),
        };
        answer.map_err(|_| RunnerError::Unknown)
    }

    /// A Runner that went away is started again, once.
    fn call(&self, caller: &RunnerCaller, request: Request) -> Result<Value, RunnerError> {
        let mut live = self.live.lock();
        let attachment = match &*live {
            Some(attachment) if !self.closed.load(Ordering::SeqCst) => attachment,
            _ => return Err(RunnerError::NotConnected),
        };
        match send(attachment, caller, &request) {
            Err(CallError::Gone(_) | CallError::Stranger) => {}
            Err(CallError::Lost(_)) if request.again == Again::Fine => {}
            done => return done.map_err(|error| plain(error, request.again)),
        }
        // Starting it takes the screen of the phone for a moment.
        if !caller.is_there() {
            return Err(NOBODY_WAITS);
        }
        tracing::warn!("the iOS Runner went away; starting it again");
        let attachment = live.insert(self.attach()?);
        send(attachment, caller, &request).map_err(|error| plain(error, request.again))
    }

    /// The host looks first whether the Runner still answers.
    fn attach(&self) -> Result<IosAttachment, RunnerError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(RunnerError::NotConnected);
        }
        let attachment = self.host.attach(&self.serial)?;
        if self.closed.load(Ordering::SeqCst) {
            self.host.stop_runner(&self.serial)?;
            return Err(RunnerError::NotConnected);
        }
        Ok(attachment)
    }
}

/// How long this text is on its way to a real iPhone, when it goes well.
pub fn typing_time(text: &str) -> Duration {
    let times = |each: Duration, count: usize| {
        each.saturating_mul(u32::try_from(count).unwrap_or(u32::MAX))
    };
    let lines = text.split(['\n', '\t']).map(|line| line.chars().count());
    lines.fold(Duration::ZERO, |time, letters| {
        let pieces = letters.div_ceil(LETTERS_AT_ONCE).max(1);
        time.saturating_add(times(EACH_PIECE, pieces))
            .saturating_add(times(EACH_LETTER, letters))
    })
}

/// `clear`: nobody here knows how much there is to delete, which may go in pieces too.
fn typing_limit(text: &str, clear: bool) -> Duration {
    if clear {
        return LONGEST_TYPING;
    }
    let limit = TYPE_LIMIT.saturating_add(typing_time(text));
    limit.min(LONGEST_TYPING)
}

/// No one gets to see it.
const NOBODY_WAITS: RunnerError = RunnerError::NotConnected;

fn send(to: &IosAttachment, caller: &RunnerCaller, request: &Request) -> Result<Value, CallError> {
    let deadline = Instant::now() + request.limit;
    let mut socket = greet_runner(&to.endpoint, to.auth_token.as_deref(), deadline)?;
    if !caller.lets_send(socket.get_ref(), request.again) {
        return Err(CallError::Gone("nobody waits for the answer".into()));
    }
    ask_runner(
        &mut socket,
        request.method,
        request.params.clone(),
        deadline,
    )
}

fn plain(error: CallError, again: Again) -> RunnerError {
    match error {
        CallError::Slow | CallError::Lost(_) | CallError::Garbled(_) if again == Again::Never => {
            RunnerError::Unknown
        }
        CallError::Slow => RunnerError::Slow,
        CallError::Lost(_) | CallError::Gone(_) | CallError::Stranger => {
            RunnerError::DoesNotStart("it went away twice in a row".into())
        }
        CallError::Garbled(why) => unreadable(&why),
        CallError::Refused(answer) => {
            let said = answer
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("no reason given");
            RunnerError::Failed(format!("the Runner answered: {said}"))
        }
    }
}

fn read<T: for<'a> Deserialize<'a>>(answer: Value) -> Result<T, RunnerError> {
    serde_json::from_value(answer).map_err(|error| unreadable(&error))
}

fn unreadable(why: &dyn std::fmt::Display) -> RunnerError {
    RunnerError::Failed(format!(
        "the Runner answered something that cannot be read: {why}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_text_gets_the_time_it_takes_and_the_agent_an_answer() {
        // As measured on an iPhone 14 Plus, with a moment for what comes before and after.
        for (text, seconds) in [
            ("a".to_owned(), 3),
            ("a".repeat(100), 8),
            ("a".repeat(400), 28),
            ("a\n".repeat(20), 25),
        ] {
            let limit = typing_limit(&text, false);
            assert!(limit > Duration::from_secs(seconds), "{text}: {limit:?}");
        }
        assert_eq!(typing_limit("a", true), LONGEST_TYPING, "a long old text");
        for clear in [false, true] {
            assert!(typing_limit(&"a\n".repeat(100_000), clear) < Duration::from_secs(50));
        }
    }

    #[test]
    fn the_time_a_text_takes_is_known_before() {
        for (text, least, most) in [
            ("a".to_owned(), 0.8, 1.2),
            ("a".repeat(100), 6.0, 8.0),
            ("One\nTwo\nThree\n\nFour".to_owned(), 5.0, 6.5),
            ("张".repeat(400), 25.0, 32.0),
        ] {
            let time = typing_time(&text).as_secs_f64();
            assert!((least..most).contains(&time), "{text}: {time}");
        }
    }
}
