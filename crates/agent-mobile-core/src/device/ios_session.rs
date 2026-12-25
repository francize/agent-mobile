//! One run of the Runner on an iPhone: its start, the check that the new one answers and not one that an earlier
//! session left behind, the way back to the app of the user, and the end of its process.

use super::ios::{
    call_runner, query_runner_metrics, CallError, IosAttachment, IosScreenMetrics,
    IosTransportBackend,
};
use super::DeviceError;
use async_trait::async_trait;
use futures_util::future::{BoxFuture, FutureExt};
use serde_json::{json, Value};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{oneshot, Notify};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::{sleep, timeout, Instant};

/// The oldest Runner that can do what the host asks of it. `RunnerVersion` in Swift says what a Runner is.
pub const RUNNER_VERSION: u32 = 3;

const PHONE_LIMIT: Duration = Duration::from_secs(10);
const START_LIMIT: Duration = Duration::from_secs(15);
const END_LIMIT: Duration = Duration::from_secs(3);
const FRONT_LIMIT: Duration = Duration::from_secs(3);
const REQUEST_LIMIT: Duration = Duration::from_secs(5);
const ASK_AGAIN: Duration = Duration::from_millis(200);
const LOOK_AGAIN: Duration = Duration::from_millis(100);
/// From the moment nobody waits for a start any more until its process is there, if iOS was already asked for it.
/// Not measured.
const LATE_START: Duration = Duration::from_secs(1);

/// Why there is no Runner that does what was asked. Never contains a device id.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RunnerError {
    #[error("the Runner is not installed on this iPhone")]
    NotInstalled,
    #[error("the Runner on this iPhone has version {found}, but version {RUNNER_VERSION} is needed: update the repository, then build and install it again")]
    TooOld { found: u32 },
    /// It is installed. The text says why in plain words.
    #[error("the Runner does not start: {0}")]
    DoesNotStart(String),
    #[error("an earlier Runner, or another test program, does not end on the iPhone: close it in the app switcher or restart the iPhone")]
    StillRunning,
    #[error("another agent-mobile process already owns this iPhone")]
    InUse,
    #[error("no connection to the iPhone")]
    NotConnected,
    #[error("the iPhone did not answer in time")]
    Slow,
    /// It was sent, and must not be sent again without looking first.
    #[error("the Runner did not say whether it did this, so it may or may not be done")]
    Unknown,
    /// What the Runner or the iPhone said instead.
    #[error("{0}")]
    Failed(String),
}

impl From<DeviceError> for RunnerError {
    fn from(error: DeviceError) -> Self {
        match error {
            DeviceError::Runner(error) => error,
            // Its text has the device id.
            DeviceError::NotFound(_) => Self::NotConnected,
            other => Self::Failed(other.to_string()),
        }
    }
}

pub trait PhoneStream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + ?Sized> PhoneStream for T {}

/// Asked once the Runner is there: the process whose app went away from the front for it. `None`: no app did, as on
/// the home screen, or the phone did not say.
pub type LeftFront = BoxFuture<'static, Option<u32>>;

/// What a session needs of a phone. Tests put a pretended one in its place.
#[async_trait]
pub trait RunnerPhone: Send + Sync + 'static {
    /// Whether the Runner could start. Starts nothing.
    async fn check(&self) -> Result<IosTransportBackend, RunnerError>;
    /// One connection for looking at the processes and ending them.
    async fn processes(&self) -> Result<Box<dyn RunnerProcesses>, RunnerError>;
    /// Listens from now on. `None`: this phone tells nothing.
    async fn watch_front(&self) -> Option<LeftFront>;
    /// Starts the Runner that `check` found, and stays until it ends. Gives the reason.
    async fn run(&self, token: &str) -> RunnerError;
    /// To the port of the Runner.
    async fn connect(&self) -> std::io::Result<Box<dyn PhoneStream>>;
}

#[async_trait]
pub trait RunnerProcesses: Send {
    /// Every Runner on the phone, whoever started it.
    async fn list(&mut self) -> Result<Vec<u32>, RunnerError>;
    async fn kill(&mut self, pid: u32) -> Result<(), RunnerError>;
}

pub(super) struct RunnerSession {
    phone: Arc<dyn RunnerPhone>,
    pub(super) attachment: IosAttachment,
    run: OwnTask<RunnerError>,
    forward: Forward,
}

/// Why there is no session.
pub(super) struct NotStarted {
    pub why: RunnerError,
    /// Whether a Runner may be on the phone all the same.
    pub left: bool,
}

impl NotStarted {
    fn before_the_start(why: RunnerError) -> Self {
        Self { why, left: false }
    }

    fn with_a_runner_left(why: RunnerError) -> Self {
        Self { why, left: true }
    }
}

enum NotReady {
    /// A Runner answered that does not know the token of this start. This start sent an app to the background,
    /// and the next one will not see which.
    Stranger(Option<u32>),
    Failed(RunnerError),
}

impl From<RunnerError> for NotReady {
    fn from(error: RunnerError) -> Self {
        Self::Failed(error)
    }
}

impl RunnerSession {
    pub async fn start(
        phone: Arc<dyn RunnerPhone>,
        called_off: &Notify,
    ) -> Result<Self, NotStarted> {
        let backend = unless(called_off, check(&*phone))
            .await
            .map_err(NotStarted::before_the_start)?;
        unless(called_off, end_processes(&*phone, Duration::ZERO))
            .await
            .map_err(NotStarted::with_a_runner_left)?;
        let launched = match launch(&phone, called_off, None).await {
            Err((NotReady::Stranger(front), Ok(()))) => {
                tracing::warn!("an earlier iOS Runner answered; it was ended, starting once more");
                launch(&phone, called_off, front).await
            }
            launched => launched,
        };
        let Launched {
            run,
            forward,
            token,
            metrics,
        } = launched.map_err(|(why, ended)| NotStarted {
            why: match why {
                NotReady::Stranger(_) => RunnerError::StillRunning,
                NotReady::Failed(error) => error,
            },
            left: ended.is_err(),
        })?;
        let endpoint = forward.endpoint.clone();
        let attachment = IosAttachment {
            endpoint,
            metrics,
            backend,
            auth_token: Some(token),
        };
        Ok(Self {
            phone,
            attachment,
            run,
            forward,
        })
    }

    pub fn is_finished(&self) -> bool {
        self.run.0.is_finished() || self.forward.task.0.is_finished()
    }

    /// `Ok` only when no process of the Runner is left and its port is free.
    pub async fn stop(self) -> Result<(), RunnerError> {
        disconnect(self.run, self.forward).await;
        end_processes(&*self.phone, Duration::ZERO).await
    }
}

/// Does not wait for `work` once the start is called off.
async fn unless<T>(
    called_off: &Notify,
    work: impl Future<Output = Result<T, RunnerError>>,
) -> Result<T, RunnerError> {
    tokio::select! {
        biased;
        () = called_off.notified() => Err(RunnerError::NotConnected),
        done = work => done,
    }
}

/// A Runner that proved to be the one just started.
struct Launched {
    run: OwnTask<RunnerError>,
    forward: Forward,
    token: String,
    metrics: IosScreenMetrics,
}

/// `front`: the process whose app goes back to the front, unless this start sends another one away. An error comes
/// with whether the phone is clean again.
async fn launch(
    phone: &Arc<dyn RunnerPhone>,
    called_off: &Notify,
    front: Option<u32>,
) -> Result<Launched, (NotReady, Result<(), RunnerError>)> {
    let not_yet = |error: RunnerError| (error.into(), Ok(()));
    let listen = async { Ok(timeout(FRONT_LIMIT, phone.watch_front()).await) };
    let left_front = unless(called_off, listen).await.map_err(not_yet)?;
    let front = async move {
        let left = match left_front.ok().flatten() {
            Some(answer) => timeout(FRONT_LIMIT, answer).await.ok().flatten(),
            None => None,
        };
        left.or(front)
    };
    let front = front.boxed().shared();
    let forward = Forward::open(phone.clone()).await.map_err(not_yet)?;
    let token = uuid::Uuid::new_v4().to_string();
    let mut run = OwnTask::new({
        let (phone, token) = (phone.clone(), token.clone());
        async move { phone.run(&token).await }
    });
    let ready = tokio::select! {
        biased;
        () = called_off.notified() => Err(RunnerError::NotConnected.into()),
        ended = &mut run.0 => match reach(&**phone).await {
            Ok(_) => Err(NotReady::Stranger(front.clone().await)),
            Err(_) => Err(ended
                .unwrap_or_else(|error| RunnerError::Failed(error.to_string()))
                .into()),
        },
        ready = get_ready(&forward.endpoint, &token, front.clone()) => ready,
    };
    let why = match ready {
        Ok(metrics) => {
            return Ok(Launched {
                run,
                forward,
                token,
                metrics,
            })
        }
        Err(why) => why,
    };
    let late = match run.0.is_finished() {
        true => Duration::ZERO,
        false => LATE_START,
    };
    disconnect(run, forward).await;
    let ended = end_processes(&**phone, late).await;
    if let Err(error) = &ended {
        tracing::warn!(%error, "an iOS Runner that did not get ready may be left on the phone");
    }
    Err((why, ended))
}

async fn get_ready(
    endpoint: &str,
    token: &str,
    front: impl Future<Output = Option<u32>>,
) -> Result<IosScreenMetrics, NotReady> {
    let is_stranger = match greet(endpoint, token, START_LIMIT).await {
        Ok(()) => false,
        Err(NotReady::Stranger(_)) => true,
        Err(why) => return Err(why),
    };
    let front = front.await;
    if is_stranger {
        return Err(NotReady::Stranger(front));
    }
    let params = front.map_or(json!({}), |pid| json!({ "pid": pid }));
    // The Runner itself works, so whatever goes wrong here is no reason to stop.
    if let Err(error) = ask(endpoint, token, "/runner/bringBack", params).await {
        tracing::warn!(%error, "the app of the user did not come back to the front");
    }
    let (endpoint, token) = (endpoint.to_owned(), token.to_owned());
    let metrics = blocking(move || query_runner_metrics(&endpoint, Some(&token))).await?;
    Ok(metrics.map_err(|error| RunnerError::Failed(error.to_string()))?)
}

/// Waits until the Runner answers, and makes sure that it is the right one.
async fn greet(endpoint: &str, token: &str, limit: Duration) -> Result<(), NotReady> {
    let deadline = Instant::now() + limit;
    loop {
        match ask(endpoint, token, "/runner/hello", json!({})).await {
            Ok(hello) => return check_hello(&hello, token),
            Err(CallError::Stranger) => return Err(NotReady::Stranger(None)),
            // The first version does not know this route.
            Err(CallError::Refused(_)) => return Err(RunnerError::TooOld { found: 1 }.into()),
            Err(error) if Instant::now() >= deadline => {
                let seconds = limit.as_secs();
                let why = format!("it did not answer within {seconds} seconds ({error})");
                return Err(RunnerError::DoesNotStart(why).into());
            }
            Err(_) => sleep(ASK_AGAIN).await,
        }
    }
}

fn check_hello(hello: &Value, token: &str) -> Result<(), NotReady> {
    if hello["token"].as_str() != Some(token) {
        return Err(NotReady::Stranger(None));
    }
    let found = hello["version"]
        .as_u64()
        .and_then(|found| u32::try_from(found).ok())
        .unwrap_or(1);
    if found < RUNNER_VERSION {
        return Err(RunnerError::TooOld { found }.into());
    }
    Ok(())
}

async fn ask(
    endpoint: &str,
    token: &str,
    method: &'static str,
    params: Value,
) -> Result<Value, CallError> {
    let (endpoint, token) = (endpoint.to_owned(), token.to_owned());
    let call = move || call_runner(&endpoint, Some(&token), method, params, REQUEST_LIMIT);
    blocking(call)
        .await
        .unwrap_or_else(|error| Err(CallError::Gone(error.to_string())))
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, RunnerError> {
    let done = tokio::task::spawn_blocking(work).await;
    done.map_err(|error| RunnerError::Failed(error.to_string()))
}

pub(super) async fn check(phone: &dyn RunnerPhone) -> Result<IosTransportBackend, RunnerError> {
    within(PHONE_LIMIT, phone.check()).await
}

async fn within<T>(
    limit: Duration,
    work: impl Future<Output = Result<T, RunnerError>>,
) -> Result<T, RunnerError> {
    timeout(limit, work).await.unwrap_or(Err(RunnerError::Slow))
}

/// Closes this side first: the one that closes first keeps the port busy for a while, and that must not be the phone.
async fn disconnect(run: OwnTask<RunnerError>, forward: Forward) {
    run.end().await;
    forward.close().await;
}

/// Ends every Runner on the phone. An old one would answer in place of the next. `late`: how long one may take that
/// is not there yet.
pub(super) async fn end_processes(
    phone: &dyn RunnerPhone,
    late: Duration,
) -> Result<(), RunnerError> {
    let end = async {
        let mut processes = phone.processes().await?;
        let begun = Instant::now();
        loop {
            let left = processes.list().await?;
            let is_clean = left.is_empty() && phone.connect().await.is_err();
            if is_clean && begun.elapsed() >= late {
                return Ok(());
            }
            if !is_clean && begun.elapsed() >= late + END_LIMIT {
                return Err(RunnerError::StillRunning);
            }
            for pid in left {
                // It may have ended by itself since. Only the next look counts.
                let _ = processes.kill(pid).await;
            }
            sleep(LOOK_AGAIN).await;
        }
    };
    within(PHONE_LIMIT, end).await
}

/// To the port of the Runner, or not at all.
async fn reach(phone: &dyn RunnerPhone) -> std::io::Result<Box<dyn PhoneStream>> {
    timeout(REQUEST_LIMIT, phone.connect()).await?
}

/// Ends with its owner, so that a start that is called off leaves nothing behind.
pub(super) struct OwnTask<T>(JoinHandle<T>);

impl<T: Send + 'static> OwnTask<T> {
    pub fn new(work: impl Future<Output = T> + Send + 'static) -> Self {
        Self(tokio::spawn(work))
    }

    async fn end(mut self) {
        self.0.abort();
        if !self.0.is_finished() {
            let _ = (&mut self.0).await;
        }
    }
}

impl<T> Drop for OwnTask<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// A port of this Mac that leads to the Runner.
struct Forward {
    endpoint: String,
    task: OwnTask<()>,
    close: oneshot::Sender<()>,
}

impl Forward {
    async fn open(phone: Arc<dyn RunnerPhone>) -> Result<Self, RunnerError> {
        let failed = |error: std::io::Error| {
            RunnerError::Failed(format!("open a port for the iOS Runner: {error}"))
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(failed)?;
        let endpoint = format!("ws://{}", listener.local_addr().map_err(failed)?);
        let (close, mut closed) = oneshot::channel();
        let task = OwnTask::new(async move {
            let mut connections = JoinSet::new();
            loop {
                tokio::select! {
                    _ = &mut closed => break,
                    accepted = listener.accept() => match accepted {
                        Ok((local, _)) => { connections.spawn(carry(local, phone.clone())); }
                        Err(error) => {
                            tracing::warn!(%error, "the port for the iOS Runner stopped");
                            break;
                        }
                    },
                    _ = connections.join_next(), if !connections.is_empty() => {}
                }
            }
            connections.shutdown().await;
        });
        Ok(Self {
            endpoint,
            task,
            close,
        })
    }

    /// Returns when no connection to the phone is left.
    async fn close(mut self) {
        let _ = self.close.send(());
        let _ = (&mut self.task.0).await;
    }
}

/// Ends with the first side that hangs up. The Runner stops typing only once its connection is gone, and USB may keep
/// to itself that this side has nothing more to say.
async fn carry(mut local: tokio::net::TcpStream, phone: Arc<dyn RunnerPhone>) {
    let carried = async {
        let (mut from_runner, mut to_runner) = tokio::io::split(reach(&*phone).await?);
        let (mut from_host, mut to_host) = local.split();
        tokio::select! {
            asked = tokio::io::copy(&mut from_host, &mut to_runner) => asked,
            answered = tokio::io::copy(&mut from_runner, &mut to_host) => answered,
        }
    };
    if let Err(error) = carried.await {
        tracing::debug!(%error, "a connection to the iOS Runner closed");
    }
}

#[cfg(test)]
#[path = "ios_session_tests.rs"]
mod tests;
