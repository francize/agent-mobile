//! The connection to the AgentMobile app: one JSON object per line over a Unix socket.
//!
//! It opens with the first call and again after the app came back. One task writes, so calls
//! reach the app in the order in which the agent made them. Another one reads the answers.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::UnixStream;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::timeout;

use super::error::{
    ToolError, APP_NOT_RUNNING, DEVICE_BUSY, INVALID_ARGUMENT, TIMEOUT, UNKNOWN_OUTCOME,
    VERSION_MISMATCH,
};
use super::origin;
use super::tools::Tool;

const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Of the messages on the socket.
const PROTOCOL: u32 = 1;
/// The app hangs up on whoever sends a longer line, and the consent of the person ends with that.
const LONGEST_LINE: usize = 1 << 20;
/// It does the same for more calls: the one that it works on, and 32 behind it.
const MOST_CALLS: usize = 33;
/// Together with connecting.
const HELLO_LIMIT: Duration = Duration::from_secs(5);
const WRITE_LIMIT: Duration = Duration::from_secs(5);
/// Of a call that is next. A person and the longest tools get 50 seconds each.
const ANSWER_LIMIT: Duration = Duration::from_secs(60);
/// The same for a file, which the helper gives 10 minutes.
const COPY_LIMIT: Duration = Duration::from_secs(610);
/// For reading what the app said before the connection broke.
const LAST_WORDS_LIMIT: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Image {
    pub mime: String,
    /// Base64.
    pub data: String,
}

/// What the agent gets to see.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub text: String,
    pub image: Option<Image>,
}

pub type Reply = Result<Answer, ToolError>;

#[derive(Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
enum FromApp {
    Hello {
        version: String,
    },
    Result(Outcome),
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize)]
struct Outcome {
    id: u64,
    #[serde(default)]
    text: String,
    image: Option<Image>,
    error: Option<ToolError>,
}

impl Outcome {
    fn into_reply(self) -> Reply {
        match self.error {
            Some(error) => Err(error),
            None => Ok(Answer {
                text: self.text,
                image: self.image,
            }),
        }
    }
}

enum Job {
    /// The agent gave its name.
    Client(String),
    Call(Call),
    /// Nobody waits for this answer any more.
    Forget(u64),
}

struct Call {
    id: u64,
    tool: &'static str,
    args: Value,
    place: Place,
}

/// What a call keeps in the line.
struct Place {
    /// Sent when all calls before this one are done.
    turn: Option<oneshot::Sender<()>>,
    answer: oneshot::Sender<Reply>,
}

impl Place {
    /// For a call that the app never got.
    fn refuse(self, error: ToolError) {
        let _ = self.answer.send(Err(error));
    }
}

/// The calls that the app has and did not answer yet, by their number. It does them one after
/// another, so it works on the first one.
#[derive(Default)]
struct Queue(BTreeMap<u64, Place>);

impl Queue {
    fn join(&mut self, id: u64, place: Place) {
        self.0.insert(id, place);
        self.call_next();
    }

    /// Where the answer goes, if anybody still waits for it.
    fn leave(&mut self, id: u64) -> Option<oneshot::Sender<Reply>> {
        let place = self.0.remove(&id)?;
        self.call_next();
        Some(place.answer)
    }

    fn call_next(&mut self) {
        let first = self.0.values_mut().next();
        if let Some(turn) = first.and_then(|place| place.turn.take()) {
            let _ = turn.send(());
        }
    }
}

#[derive(Clone)]
pub struct Link {
    jobs: mpsc::UnboundedSender<Job>,
    next_id: Arc<AtomicU64>,
}

impl Link {
    /// Does not connect yet.
    pub fn new(socket: PathBuf) -> Self {
        let (jobs, inbox) = mpsc::unbounded_channel();
        let courier = Courier {
            socket,
            client: "unknown".into(),
            connection: None,
        };
        tokio::spawn(courier.run(inbox));
        Self {
            jobs,
            next_id: Arc::new(AtomicU64::new(1)),
        }
    }

    pub fn introduce(&self, client: &str) {
        let _ = self.jobs.send(Job::Client(client.into()));
    }

    /// The call takes its place in the line now. The future waits for the answer, and dropping it
    /// tells the app to stop.
    pub fn call(&self, tool: &'static Tool, args: Value) -> impl Future<Output = Reply> + 'static {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (turn, is_next) = oneshot::channel();
        let (answer, reply) = oneshot::channel();
        let _ = self.jobs.send(Job::Call(Call {
            id,
            tool: tool.name,
            args,
            place: Place {
                turn: Some(turn),
                answer,
            },
        }));
        let interest = Interest {
            id,
            jobs: self.jobs.clone(),
        };
        async move {
            let _interest = interest;
            // An error means that it left the line before its turn, and then `reply` is ready.
            let _ = is_next.await;
            match timeout(answer_limit(tool), reply).await {
                Ok(Ok(reply)) => reply,
                Ok(Err(_)) => Err(lost(tool)),
                Err(_) => Err(overdue(tool)),
            }
        }
    }
}

/// Lives as long as somebody waits for the answer.
struct Interest {
    id: u64,
    jobs: mpsc::UnboundedSender<Job>,
}

impl Drop for Interest {
    fn drop(&mut self) {
        let _ = self.jobs.send(Job::Forget(self.id));
    }
}

/// The task that owns the connection and writes to it.
struct Courier {
    socket: PathBuf,
    client: String,
    connection: Option<Connection>,
}

impl Courier {
    async fn run(mut self, mut inbox: mpsc::UnboundedReceiver<Job>) {
        while let Some(job) = inbox.recv().await {
            match job {
                Job::Client(name) => self.client = name,
                Job::Call(call) => self.deliver(call).await,
                Job::Forget(id) => self.forget(id).await,
            }
        }
    }

    async fn deliver(&mut self, call: Call) {
        let place = call.place;
        let message =
            json!({"t": "call", "id": call.id, "tool": call.tool, "args": call.args}).to_string();
        if message.len() > LONGEST_LINE {
            return place.refuse(too_long());
        }
        let connection = match self.connect().await {
            Ok(connection) => connection,
            Err(error) => return place.refuse(error),
        };
        if place.answer.is_closed() {
            return; // Cancelled while it stood in line.
        }
        // Never fewer than the app counts: a call leaves this line after it left that of the app.
        if connection.queue.lock().0.len() >= MOST_CALLS {
            return place.refuse(too_many());
        }
        connection.queue.lock().join(call.id, place);
        let Err(error) = connection.write(message).await else {
            return;
        };
        // The app never got the whole line, so nothing happened and this one is not lost.
        let unsent = connection.queue.lock().leave(call.id);
        if let Some(answer) = unsent {
            let _ = answer.send(Err(error));
        }
        self.hang_up().await;
    }

    async fn forget(&mut self, id: u64) {
        let Some(connection) = &mut self.connection else {
            return;
        };
        let answer = connection.queue.lock().leave(id);
        if answer.is_none() {
            return; // Answered, or never sent.
        }
        let cancel = json!({"t": "cancel", "id": id});
        if connection.write(cancel.to_string()).await.is_err() {
            self.hang_up().await;
        }
    }

    /// Ends a connection that takes nothing any more, and with it everything that waits on it.
    /// What the app answered before still counts.
    async fn hang_up(&mut self) {
        if let Some(mut connection) = self.connection.take() {
            let _ = timeout(LAST_WORDS_LIMIT, &mut connection.reader).await;
        }
    }

    async fn connect(&mut self) -> Result<&mut Connection, ToolError> {
        let connection = match self.connection.take().filter(Connection::is_open) {
            Some(connection) => connection,
            None => Connection::open(&self.socket, &self.hello()).await?,
        };
        Ok(self.connection.insert(connection))
    }

    fn hello(&self) -> Value {
        json!({
            "t": "hello",
            "v": PROTOCOL,
            "version": VERSION,
            "client": self.client,
            "launcher": origin::launcher(),
        })
    }
}

struct Connection {
    writer: OwnedWriteHalf,
    queue: Arc<Mutex<Queue>>,
    reader: JoinHandle<()>,
}

impl Connection {
    async fn open(socket: &PathBuf, hello: &Value) -> Result<Self, ToolError> {
        let greeting = timeout(HELLO_LIMIT, async {
            let stream = UnixStream::connect(socket)
                .await
                .map_err(|_| not_running())?;
            let (read, mut writer) = stream.into_split();
            let mut lines = BufReader::new(read).lines();
            let version = greet(&mut writer, &mut lines, hello).await;
            Ok((writer, lines, version.ok_or_else(refused)?))
        });
        let (writer, lines, version) = greeting.await.map_err(|_| silent())??;
        if version != VERSION {
            return Err(mismatch(&version));
        }
        let queue = Arc::<Mutex<Queue>>::default();
        let reader = tokio::spawn(read(lines, queue.clone()));
        Ok(Self {
            writer,
            queue,
            reader,
        })
    }

    fn is_open(&self) -> bool {
        !self.reader.is_finished()
    }

    async fn write(&mut self, mut message: String) -> Result<(), ToolError> {
        message.push('\n');
        let written = timeout(WRITE_LIMIT, self.writer.write_all(message.as_bytes())).await;
        written.map_err(|_| silent())?.map_err(|_| not_running())
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

/// The version of the app.
async fn greet(
    writer: &mut OwnedWriteHalf,
    lines: &mut Lines<BufReader<OwnedReadHalf>>,
    hello: &Value,
) -> Option<String> {
    let line = format!("{hello}\n");
    writer.write_all(line.as_bytes()).await.ok()?;
    while let Ok(Some(line)) = lines.next_line().await {
        if let Ok(FromApp::Hello { version }) = serde_json::from_str(&line) {
            return Some(version);
        }
    }
    None
}

/// Ends with the connection. Whoever still waits then learns it from the dropped sender.
async fn read(mut lines: Lines<BufReader<OwnedReadHalf>>, queue: Arc<Mutex<Queue>>) {
    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(FromApp::Result(outcome)) = serde_json::from_str(&line) else {
            continue;
        };
        let answer = queue.lock().leave(outcome.id);
        if let Some(answer) = answer {
            let _ = answer.send(outcome.into_reply());
        }
    }
    queue.lock().0.clear();
}

fn not_running() -> ToolError {
    ToolError::app_is_gone(
        "AgentMobile is not running on this Mac. Call phone_status with launch: true to start it, or ask the person to open it.",
    )
}

fn silent() -> ToolError {
    ToolError::new(
        APP_NOT_RUNNING,
        "AgentMobile is open but does not answer. Ask the person to quit it and open it again.",
    )
}

/// It hung up without a greeting. It does so at once when it has too many connections.
fn refused() -> ToolError {
    ToolError::new(
        APP_NOT_RUNNING,
        "AgentMobile refused the connection, maybe because too many agents are connected. Ask the person to close agents that they no longer use.",
    )
}

/// In the words of the helper, for the same case.
fn too_long() -> ToolError {
    ToolError::new(
        INVALID_ARGUMENT,
        "This call is longer than 1 MiB, and nothing of it was done. Send less at once: a drawing can be split.",
    )
}

fn too_many() -> ToolError {
    ToolError::new(
        DEVICE_BUSY,
        "You have too many calls open at once. This one was not sent and nothing was done. Wait for the answers to the others.",
    )
}

fn mismatch(app: &str) -> ToolError {
    ToolError::new(
        VERSION_MISMATCH,
        format!("AgentMobile is version {app}, but this MCP server is version {VERSION}. Ask the person to restart this agent, so that it starts the MCP server of the app."),
    )
}

fn lost(tool: &Tool) -> ToolError {
    if tool.acts {
        return ToolError::new(
            UNKNOWN_OUTCOME,
            format!(
                "The connection to AgentMobile ended before the answer. {}",
                whether_done(tool)
            ),
        );
    }
    ToolError::app_is_gone(
        "AgentMobile quit before it answered. Call phone_status with launch: true to start it again, or ask the person to open it.",
    )
}

fn overdue(tool: &Tool) -> ToolError {
    let limit = answer_limit(tool).as_secs();
    let late = format!("AgentMobile did not answer within {limit} seconds.");
    if tool.acts {
        return ToolError::new(UNKNOWN_OUTCOME, format!("{late} {}", whether_done(tool)));
    }
    // The app answers these two alone and at once. Any other may wait for the phone or a person,
    // and whoever quits a healthy app ends the consent.
    let next_step = match tool.name {
        "phone_status" | "list_phones" => "Ask the person to quit it and open it again.",
        _ => "Call phone_status to see whether it still works, then try again.",
    };
    ToolError::new(TIMEOUT, format!("{late} {next_step}"))
}

fn answer_limit(tool: &Tool) -> Duration {
    match copies_a_file(tool) {
        true => COPY_LIMIT,
        false => ANSWER_LIMIT,
    }
}

/// For an action without an answer, and what to do next.
fn whether_done(tool: &Tool) -> &'static str {
    match copies_a_file(tool) {
        true => "The file has arrived as a whole or not at all. Copying it again does no harm.",
        false => "The phone may have done it or not. Do not repeat it. Look at the screen first.",
    }
}

fn copies_a_file(tool: &Tool) -> bool {
    matches!(tool.name, "push_file" | "pull_file")
}

#[cfg(test)]
mod tests {
    use super::super::tools;
    use super::*;
    use tokio::net::UnixListener;

    /// The app's end of a connection.
    struct Peer {
        writer: OwnedWriteHalf,
        lines: Lines<BufReader<OwnedReadHalf>>,
    }

    impl Peer {
        async fn accept(listener: &UnixListener) -> Self {
            let (stream, _) = listener.accept().await.unwrap();
            let (read, writer) = stream.into_split();
            let lines = BufReader::new(read).lines();
            let mut peer = Self { writer, lines };
            assert_eq!(peer.next().await["t"], "hello");
            let hello = json!({"t": "hello", "v": 1, "version": VERSION});
            let line = format!("{hello}\n");
            peer.writer.write_all(line.as_bytes()).await.unwrap();
            peer
        }

        async fn next(&mut self) -> Value {
            let line = self.lines.next_line().await.unwrap().unwrap();
            serde_json::from_str(&line).unwrap()
        }

        async fn answer(&mut self, id: &Value, text: &str) {
            let result = json!({"t": "result", "id": id, "ok": {}, "text": text});
            let line = format!("{result}\n");
            self.writer.write_all(line.as_bytes()).await.unwrap();
        }
    }

    /// Calls that the agent makes at once, to an app that greets.
    async fn asked<const N: usize>(calls: [(&str, Value); N]) -> (Link, Peer, [Waiter; N]) {
        let folder = tempfile::Builder::new().prefix("am").tempdir().unwrap();
        let listener = UnixListener::bind(folder.path().join("s")).unwrap();
        let link = Link::new(folder.path().join("s"));
        let waiters = calls.map(|(name, args)| ask(&link, name, args));
        let peer = Peer::accept(&listener).await;
        (link, peer, waiters)
    }

    type Waiter = JoinHandle<Reply>;

    fn ask(link: &Link, name: &str, args: Value) -> Waiter {
        tokio::spawn(link.call(tools::find(name).unwrap(), args))
    }

    async fn code(waiter: Waiter) -> String {
        let error = waiter.await.unwrap().unwrap_err();
        error.code.into_owned()
    }

    async fn text(waiter: Waiter) -> String {
        waiter.await.unwrap().unwrap().text
    }

    /// Moves the clock, which stands still only here: messages on a socket need the real one.
    async fn pass(seconds: u64) {
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(seconds)).await;
        tokio::time::resume();
    }

    #[tokio::test]
    async fn when_the_app_quits_an_action_may_have_happened() {
        let (_link, mut peer, [tap]) = asked([("tap_text", json!({"text": "Pay"}))]).await;
        assert_eq!(peer.next().await["args"], json!({"text": "Pay"}));
        drop(peer);
        assert_eq!(code(tap).await, "UNKNOWN_OUTCOME");
    }

    #[tokio::test]
    async fn when_the_app_quits_a_look_has_no_outcome() {
        let (_link, mut peer, [look]) = asked([("observe", json!({}))]).await;
        peer.next().await;
        drop(peer);
        assert_eq!(code(look).await, "APP_NOT_RUNNING");
    }

    #[tokio::test]
    async fn what_the_app_answered_before_it_quit_counts() {
        let (link, mut peer, [first]) = asked([("tap_text", json!({}))]).await;
        let id = peer.next().await["id"].clone();
        peer.answer(&id, "Tapped.").await;
        drop(peer);
        // The next call finds the closed connection before anybody read that answer.
        let second = ask(&link, "tap_text", json!({}));
        assert_eq!(text(first).await, "Tapped.");
        assert_eq!(code(second).await, "APP_NOT_RUNNING", "it was never sent");
    }

    /// Only `phone_status` and `list_phones` are answered by the app alone and at once. Every other
    /// tool may be waiting for the phone or for a person, while the app is in good health.
    #[tokio::test]
    async fn an_app_that_never_answers_is_told_to_stop() {
        let quit = "Ask the person to quit it";
        for (tool, limit, expected, next_step) in [
            ("press", 60, "UNKNOWN_OUTCOME", "Look at the screen first"),
            ("phone_status", 60, "TIMEOUT", quit),
            ("list_phones", 60, "TIMEOUT", quit),
            ("wait_for", 60, "TIMEOUT", "Call phone_status"),
            ("push_file", 610, "UNKNOWN_OUTCOME", "The file has arrived"),
            ("pull_file", 610, "UNKNOWN_OUTCOME", "The file has arrived"),
        ] {
            let (_link, mut peer, [waiter]) = asked([(tool, json!({}))]).await;
            let id = peer.next().await["id"].clone();
            tokio::time::pause(); // The clock now jumps to the next limit.
            let waited = tokio::time::Instant::now();
            let error = waiter.await.unwrap().unwrap_err();
            assert_eq!(error.code, expected, "{tool}");
            let message = error.message;
            assert!(message.contains(next_step), "{tool}: {message}");
            assert_eq!(message.contains(quit), next_step == quit, "{message}");
            // Its time began a moment before the clock stood still.
            let waited = waited.elapsed().as_secs_f64().round();
            assert_eq!(waited as u64, limit, "{tool}");
            tokio::time::resume();
            assert_eq!(peer.next().await, json!({"t": "cancel", "id": id}));
        }
    }

    /// The helper gives it 10 minutes.
    #[tokio::test]
    async fn a_large_file_has_the_time_that_it_needs() {
        let (_link, mut peer, [copy]) = asked([("pull_file", json!({}))]).await;
        let id = peer.next().await["id"].clone();
        pass(600).await;
        peer.answer(&id, "Copied.").await;
        assert_eq!(text(copy).await, "Copied.");
    }

    #[tokio::test]
    async fn a_file_is_not_on_the_screen() {
        let (_link, mut peer, [copy]) = asked([("push_file", json!({}))]).await;
        peer.next().await;
        drop(peer);
        let error = copy.await.unwrap().unwrap_err();
        assert_eq!(error.code, "UNKNOWN_OUTCOME");
        assert!(!error.message.contains("screen"), "{}", error.message);
        assert!(error.message.contains("The file has arrived"));
    }

    #[tokio::test]
    async fn the_time_of_a_call_starts_when_the_one_before_it_is_done() {
        let calls = [("observe", json!({})), ("tap_text", json!({}))];
        let (_link, mut peer, [first, second]) = asked(calls).await;
        let (one, two) = (peer.next().await, peer.next().await);
        pass(50).await;
        peer.answer(&one["id"], "Seen.").await;
        assert_eq!(text(first).await, "Seen.");
        pass(50).await;
        peer.answer(&two["id"], "Tapped.").await;
        assert_eq!(text(second).await, "Tapped.");
    }

    #[tokio::test]
    async fn the_next_call_has_its_own_time_after_one_that_was_given_up() {
        let calls = [("observe", json!({})), ("tap_text", json!({}))];
        let (_link, mut peer, [first, second]) = asked(calls).await;
        let (one, two) = (peer.next().await, peer.next().await);
        pass(61).await;
        assert_eq!(code(first).await, "TIMEOUT");
        assert_eq!(peer.next().await, json!({"t": "cancel", "id": one["id"]}));
        pass(50).await;
        peer.answer(&two["id"], "Tapped.").await;
        assert_eq!(text(second).await, "Tapped.");
    }

    #[tokio::test]
    async fn a_call_that_was_never_sent_has_no_unknown_outcome() {
        let folder = tempfile::Builder::new().prefix("am").tempdir().unwrap();
        let _never_greets = UnixListener::bind(folder.path().join("s")).unwrap();
        let link = Link::new(folder.path().join("s"));
        tokio::time::pause();
        // Each of them takes the 5 seconds of a greeting that does not come.
        let calls = [(); 13].map(|()| ask(&link, "tap_text", json!({})));
        for call in calls {
            assert_eq!(code(call).await, "APP_NOT_RUNNING");
        }
    }
}
