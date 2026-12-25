//! A pretended iPhone whose Runner answers over a real port of this Mac. Everything the host does on the way to a
//! real one runs for real, except for USB.

use super::ios_session::{
    LeftFront, PhoneStream, RunnerError, RunnerPhone, RunnerProcesses, RUNNER_VERSION,
};
use super::{IdeviceHostStack, IosTransportBackend};
use async_trait::async_trait;
use parking_lot::Mutex;
pub use serde_json::{json, Value};
use std::io::ErrorKind;
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;
use tungstenite::Message;

/// What the Runner does with a request.
pub enum Reply {
    Result(Value),
    Late(Duration, Value),
    Error(&'static str),
    /// The Runner ends without an answer.
    Die,
    /// The Runner hangs.
    Silence,
}

type Answer = Box<dyn FnMut(&str, &Value) -> Option<Reply> + Send>;

pub struct FakeIphone {
    state: Mutex<State>,
    leases: tempfile::TempDir,
}

struct State {
    check: Result<IosTransportBackend, RunnerError>,
    refuses_start: Option<RunnerError>,
    /// `None`: a Runner that does not know the question.
    version: Option<u32>,
    front: Option<u32>,
    immortal: bool,
    /// From the request to start until the process is there.
    delay: Duration,
    strangers: u32,
    starts: u32,
    kills: u32,
    next_pid: u32,
    runners: Vec<Process>,
    requests: Vec<(String, Value)>,
    answer: Answer,
}

struct Process {
    pid: u32,
    /// Only the first one gets the port.
    port: Option<SocketAddr>,
    open: Vec<TcpStream>,
    ended: Arc<tokio::sync::Notify>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            check: Ok(IosTransportBackend::LocalMock),
            refuses_start: None,
            version: Some(RUNNER_VERSION),
            front: None,
            immortal: false,
            delay: Duration::ZERO,
            strangers: 0,
            starts: 0,
            kills: 0,
            next_pid: 100,
            runners: Vec::new(),
            requests: Vec::new(),
            answer: Box::new(|_, _| None),
        }
    }
}

impl FakeIphone {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::default(),
            leases: tempfile::tempdir().expect("a folder"),
        })
    }

    /// The host of the product, with this phone at the other end. Another one is another program.
    pub fn host(self: &Arc<Self>) -> Arc<IdeviceHostStack> {
        let phone = self.clone();
        let phones =
            move |_: &str| -> Arc<dyn RunnerPhone> { Arc::new(FakeIphoneHandle(phone.clone())) };
        let host = IdeviceHostStack::with_phones(phones, self.leases.path().to_owned());
        Arc::new(host.expect("a runtime"))
    }

    /// Answers for the routes the test is about. `None` leaves it to the phone.
    pub fn answer(&self, answer: impl FnMut(&str, &Value) -> Option<Reply> + Send + 'static) {
        self.state.lock().answer = Box::new(answer);
    }

    pub fn is_not_ready(&self, why: RunnerError) {
        self.state.lock().check = Err(why);
    }

    pub fn refuses_to_start(&self, why: Option<RunnerError>) {
        self.state.lock().refuses_start = why;
    }

    pub fn has_version(&self, version: Option<u32>) {
        self.state.lock().version = version;
    }

    /// The process of the app in front. It goes to the background when the Runner comes.
    pub fn shows(&self, pid: Option<u32>) {
        self.state.lock().front = pid;
    }

    pub fn ends_runners(&self, does: bool) {
        self.state.lock().immortal = !does;
    }

    /// The process comes later, whether or not somebody still waits for it.
    pub fn starts_slowly(&self, delay: Duration) {
        self.state.lock().delay = delay;
    }

    /// Before each of the next starts, a Runner of somebody else takes the port unseen.
    pub fn strangers_come_first(&self, times: u32) {
        self.state.lock().strangers = times;
    }

    /// A Runner that an earlier session did not end.
    pub fn leave_a_runner(self: &Arc<Self>) {
        self.start("of an earlier session");
    }

    pub fn runner_crashes(&self) {
        self.end(|_| true);
    }

    pub fn runners(&self) -> usize {
        self.state.lock().runners.len()
    }

    pub fn starts(&self) -> u32 {
        self.state.lock().starts
    }

    pub fn kills(&self) -> u32 {
        self.state.lock().kills
    }

    /// Method and params of what the Runner was asked, without the greeting.
    pub fn requests(&self) -> Vec<(String, Value)> {
        let all = self.state.lock();
        let told = all
            .requests
            .iter()
            .filter(|(method, _)| method != "/runner/hello" && method != "/runner/deviceInfo");
        told.cloned().collect()
    }

    fn start(self: &Arc<Self>, token: &str) -> Arc<tokio::sync::Notify> {
        let mut state = self.state.lock();
        state.front = None;
        let is_first = state.runners.iter().all(|runner| runner.port.is_none());
        let listener = is_first.then(|| TcpListener::bind("127.0.0.1:0").expect("a port"));
        state.next_pid += 1;
        let process = Process {
            pid: state.next_pid,
            port: listener
                .as_ref()
                .map(|listener| listener.local_addr().expect("an address")),
            open: Vec::new(),
            ended: Arc::default(),
        };
        let (pid, ended) = (process.pid, process.ended.clone());
        state.runners.push(process);
        if let Some(listener) = listener {
            let (phone, token) = (self.clone(), token.to_owned());
            std::thread::spawn(move || phone.listen(&listener, pid, &token));
        } else {
            // The real one ends too when it cannot listen.
            ended.notify_one();
        }
        ended
    }

    fn end(&self, which: impl Fn(u32) -> bool) {
        let mut state = self.state.lock();
        let (ending, staying) = std::mem::take(&mut state.runners)
            .into_iter()
            .partition(|runner| which(runner.pid));
        state.runners = staying;
        drop(state);
        for runner in ending as Vec<Process> {
            for stream in &runner.open {
                let _ = stream.shutdown(Shutdown::Both);
            }
            runner.ended.notify_one();
            // Wakes the thread that listens, which then finds itself gone.
            runner.port.map(TcpStream::connect);
        }
    }

    fn listen(self: &Arc<Self>, listener: &TcpListener, pid: u32, token: &str) {
        for stream in listener.incoming().flatten() {
            let mut state = self.state.lock();
            let Some(process) = state.runners.iter_mut().find(|runner| runner.pid == pid) else {
                return;
            };
            process.open.extend(stream.try_clone());
            drop(state);
            let (phone, token) = (self.clone(), token.to_owned());
            std::thread::spawn(move || phone.serve(stream, pid, &token));
        }
    }

    /// `None` when the other side is gone.
    fn serve(self: &Arc<Self>, stream: TcpStream, pid: u32, token: &str) -> Option<()> {
        let mut socket = tungstenite::accept(stream).ok()?;
        let greeting = socket.read().ok()?;
        if greeting.to_text().ok()? != format!("auth:{token}") {
            return socket.send(Message::text("auth_failed")).ok();
        }
        socket.send(Message::text("auth_ok")).ok()?;
        loop {
            let request = socket.read().ok()?;
            let request: Value = serde_json::from_str(request.to_text().ok()?).ok()?;
            let method = request["method"].as_str()?;
            let answer = match self.reply(method, &request["params"], token) {
                Reply::Result(result) => {
                    json!({"jsonrpc": "2.0", "id": request["id"], "result": result})
                }
                Reply::Late(after, result) => {
                    std::thread::sleep(after);
                    json!({"jsonrpc": "2.0", "id": request["id"], "result": result})
                }
                Reply::Error(message) => {
                    json!({"jsonrpc": "2.0", "id": request["id"], "error": {"code": -32603, "message": message}})
                }
                Reply::Die => {
                    self.end(|other| other == pid);
                    return None;
                }
                Reply::Silence => continue,
            };
            socket.send(Message::text(answer.to_string())).ok()?;
        }
    }

    fn reply(&self, method: &str, params: &Value, token: &str) -> Reply {
        let mut state = self.state.lock();
        state.requests.push((method.to_owned(), params.clone()));
        if let Some(reply) = (state.answer)(method, params) {
            return reply;
        }
        match (method, state.version) {
            ("/runner/hello", Some(version)) => {
                Reply::Result(json!({"version": version, "token": token}))
            }
            ("/runner/bringBack", _) => {
                state.front = params["pid"].as_u64().and_then(|pid| pid.try_into().ok());
                Reply::Result(json!({"ok": true}))
            }
            ("/runner/deviceInfo", _) => {
                Reply::Result(json!({"widthPixels": 1_170, "heightPixels": 2_532, "scale": 3.0}))
            }
            _ => Reply::Error("Unknown method"),
        }
    }
}

#[async_trait]
impl RunnerPhone for FakeIphoneHandle {
    async fn check(&self) -> Result<IosTransportBackend, RunnerError> {
        self.0.state.lock().check.clone()
    }

    async fn processes(&self) -> Result<Box<dyn RunnerProcesses>, RunnerError> {
        Ok(Box::new(FakeProcesses(self.0.clone())))
    }

    async fn watch_front(&self) -> Option<LeftFront> {
        let pid = self.0.state.lock().front;
        Some(Box::pin(async move { pid }))
    }

    async fn run(&self, token: &str) -> RunnerError {
        let (stranger, delay) = {
            let mut state = self.0.state.lock();
            state.starts += 1;
            if let Some(why) = state.refuses_start.clone() {
                return why;
            }
            let stranger = state.strangers > 0;
            state.strangers -= u32::from(stranger);
            (stranger, state.delay)
        };
        if stranger {
            self.0.start("of somebody else");
        }
        let (phone, token) = (self.0.clone(), token.to_owned());
        // Goes on when nobody waits for it any more, like iOS.
        let started = tokio::task::spawn_blocking(move || {
            std::thread::sleep(delay);
            phone.start(&token)
        });
        started.await.expect("a process").notified().await;
        RunnerError::DoesNotStart("it ended by itself".into())
    }

    async fn connect(&self) -> std::io::Result<Box<dyn PhoneStream>> {
        let port = self
            .0
            .state
            .lock()
            .runners
            .iter()
            .find_map(|runner| runner.port);
        let port = port.ok_or(ErrorKind::ConnectionRefused)?;
        Ok(Box::new(tokio::net::TcpStream::connect(port).await?))
    }
}

/// The trait needs the shared phone.
struct FakeIphoneHandle(Arc<FakeIphone>);

struct FakeProcesses(Arc<FakeIphone>);

#[async_trait]
impl RunnerProcesses for FakeProcesses {
    async fn list(&mut self) -> Result<Vec<u32>, RunnerError> {
        Ok(self
            .0
            .state
            .lock()
            .runners
            .iter()
            .map(|runner| runner.pid)
            .collect())
    }

    async fn kill(&mut self, pid: u32) -> Result<(), RunnerError> {
        let immortal = {
            let mut state = self.0.state.lock();
            state.kills += 1;
            state.immortal
        };
        if !immortal {
            self.0.end(|other| other == pid);
        }
        Ok(())
    }
}
