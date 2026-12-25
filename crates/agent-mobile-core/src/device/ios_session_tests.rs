//! Starting and stopping, through the host as the command line tool and the app use it.

use super::super::ios_testing::{FakeIphone, Reply};
use super::super::{IdeviceHostStack, IosHostStack};
use super::*;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncReadExt, AsyncWriteExt, ReadBuf};

const PHONE: &str = "a-device-id-nobody-may-see";

struct Bench {
    phone: Arc<FakeIphone>,
    host: Arc<IdeviceHostStack>,
}

fn bench() -> Bench {
    let phone = FakeIphone::new();
    let host = phone.host();
    Bench { phone, host }
}

impl Bench {
    fn refused(&self) -> RunnerError {
        self.host.attach(PHONE).unwrap_err().into()
    }

    fn stop(&self) -> Result<(), RunnerError> {
        Ok(self.host.stop_runner(PHONE)?)
    }
}

fn hello(attachment: &IosAttachment) -> Value {
    let token = attachment.auth_token.as_deref();
    call_runner(
        &attachment.endpoint,
        token,
        "/runner/hello",
        json!({}),
        REQUEST_LIMIT,
    )
    .unwrap()
}

#[test]
fn ten_starts_in_a_row_each_reach_the_new_runner_and_leave_nothing_behind() {
    let bench = bench();
    let mut tokens = std::collections::HashSet::new();
    for round in 1..=10 {
        let attachment = bench.host.attach(PHONE).unwrap();
        let answer = hello(&attachment);
        assert_eq!(answer["token"].as_str(), attachment.auth_token.as_deref());
        assert_eq!(answer["version"], RUNNER_VERSION);
        assert!(
            tokens.insert(attachment.auth_token.unwrap()),
            "round {round} has a token of its own"
        );
        bench.stop().unwrap();
        assert_eq!(bench.phone.runners(), 0, "round {round}");
        let address = attachment.endpoint.trim_start_matches("ws://").to_owned();
        assert!(
            TcpStream::connect(address).is_err(),
            "the port of round {round} is still open"
        );
    }
    assert_eq!(bench.phone.starts(), 10);
}

#[test]
fn a_runner_that_an_earlier_session_left_is_ended_before_the_start() {
    let bench = bench();
    bench.phone.leave_a_runner();
    let attachment = bench.host.attach(PHONE).unwrap();
    assert_eq!(
        hello(&attachment)["token"].as_str(),
        attachment.auth_token.as_deref()
    );
    assert_eq!((bench.phone.starts(), bench.phone.runners()), (1, 1));
}

#[test]
fn an_old_runner_that_answers_is_recognised_ended_and_the_start_repeated_once() {
    let bench = bench();
    bench.phone.strangers_come_first(1);
    let attachment = bench.host.attach(PHONE).unwrap();
    assert_eq!(
        hello(&attachment)["token"].as_str(),
        attachment.auth_token.as_deref()
    );
    assert_eq!((bench.phone.starts(), bench.phone.runners()), (2, 1));
}

#[test]
fn an_old_runner_that_answers_twice_is_an_error() {
    let bench = bench();
    bench.phone.strangers_come_first(2);
    assert_eq!(bench.refused(), RunnerError::StillRunning);
    assert_eq!(bench.phone.starts(), 2);
}

#[test]
fn a_process_that_does_not_end_is_an_error_when_stopping() {
    let bench = bench();
    bench.host.attach(PHONE).unwrap();
    bench.phone.ends_runners(false);
    assert_eq!(bench.stop(), Err(RunnerError::StillRunning));
    assert!(bench.phone.kills() > 1, "it was tried again");
}

#[test]
fn a_stop_that_failed_is_not_forgotten() {
    let bench = bench();
    bench.host.attach(PHONE).unwrap();
    bench.phone.ends_runners(false);
    for _ in 0..2 {
        assert_eq!(bench.stop(), Err(RunnerError::StillRunning));
        assert_eq!(bench.phone.runners(), 1);
    }
    bench.phone.ends_runners(true);
    assert_eq!(bench.stop(), Ok(()));
    assert_eq!(bench.phone.runners(), 0);
}

#[test]
fn what_a_failed_start_left_behind_is_not_forgotten_either() {
    let bench = bench();
    bench.phone.has_version(None);
    bench.phone.ends_runners(false);
    assert_eq!(bench.refused(), RunnerError::TooOld { found: 1 });
    assert_eq!(bench.stop(), Err(RunnerError::StillRunning));
    bench.phone.ends_runners(true);
    assert_eq!(bench.stop(), Ok(()));
    assert_eq!(bench.phone.runners(), 0);
}

#[test]
fn a_runner_that_another_program_started_meanwhile_is_left_alone() {
    let bench = bench();
    bench.host.attach(PHONE).unwrap();
    bench.phone.ends_runners(false);
    assert_eq!(bench.stop(), Err(RunnerError::StillRunning));
    bench.phone.ends_runners(true);
    let other = bench.phone.host();
    other.attach(PHONE).unwrap();
    assert_eq!(bench.stop(), Ok(()));
    assert_eq!(bench.phone.runners(), 1);
}

#[test]
fn an_old_process_that_does_not_end_is_an_error_when_starting() {
    let bench = bench();
    bench.phone.leave_a_runner();
    bench.phone.ends_runners(false);
    assert_eq!(bench.refused(), RunnerError::StillRunning);
    assert_eq!(bench.phone.starts(), 0);
}

#[test]
fn stopping_what_never_ran_is_fine() {
    assert_eq!(bench().stop(), Ok(()));
}

#[test]
fn what_is_wrong_with_the_installed_runner_is_told_before_anything_starts() {
    let expired = RunnerError::DoesNotStart("its signature ended".into());
    for why in [
        RunnerError::NotInstalled,
        RunnerError::TooOld { found: 1 },
        expired,
    ] {
        let bench = bench();
        bench.phone.is_not_ready(why.clone());
        assert_eq!(
            RunnerError::from(bench.host.check_runner(PHONE).unwrap_err()),
            why
        );
        assert_eq!(bench.refused(), why);
        assert_eq!(bench.phone.starts(), 0);
    }
}

#[test]
fn looking_at_the_runner_does_not_start_it() {
    let bench = bench();
    bench.host.check_runner(PHONE).unwrap();
    assert_eq!(bench.phone.starts(), 0);
}

#[test]
fn a_start_that_ios_refuses_passes_on_the_reason_at_once() {
    let bench = bench();
    let why = RunnerError::DoesNotStart("this iPhone does not trust the account".into());
    bench.phone.refuses_to_start(Some(why.clone()));
    let begun = Instant::now();
    assert_eq!(bench.refused(), why);
    assert!(begun.elapsed() < Duration::from_secs(3));
}

#[test]
fn a_runner_that_is_too_old_says_so_itself_and_is_ended() {
    for (version, found) in [(None, 1), (Some(RUNNER_VERSION - 1), RUNNER_VERSION - 1)] {
        let bench = bench();
        bench.phone.has_version(version);
        assert_eq!(bench.refused(), RunnerError::TooOld { found });
        assert_eq!(bench.phone.runners(), 0);
    }
}

#[test]
fn a_newer_runner_is_welcome() {
    let bench = bench();
    bench.phone.has_version(Some(RUNNER_VERSION + 1));
    bench.host.attach(PHONE).unwrap();
}

#[test]
fn the_app_that_was_in_front_comes_back() {
    let bench = bench();
    bench.phone.shows(Some(4_711));
    bench.host.attach(PHONE).unwrap();
    assert_eq!(
        bench.phone.requests(),
        [("/runner/bringBack".into(), json!({"pid": 4_711}))]
    );
}

#[test]
fn the_app_that_was_in_front_comes_back_after_a_repeated_start_too() {
    let bench = bench();
    bench.phone.strangers_come_first(1);
    bench.phone.shows(Some(4_711));
    bench.host.attach(PHONE).unwrap();
    assert_eq!(bench.phone.starts(), 2);
    assert_eq!(
        bench.phone.requests(),
        [("/runner/bringBack".into(), json!({"pid": 4_711}))]
    );
}

#[test]
fn the_home_screen_comes_back_when_no_app_was_in_front() {
    let bench = bench();
    bench.phone.shows(None);
    bench.host.attach(PHONE).unwrap();
    assert_eq!(
        bench.phone.requests(),
        [("/runner/bringBack".into(), json!({}))]
    );
}

#[test]
fn an_app_that_does_not_come_back_does_not_stop_the_runner() {
    let bench = bench();
    bench
        .phone
        .answer(|method, _| (method == "/runner/bringBack").then_some(Reply::Error("no")));
    bench.host.attach(PHONE).unwrap();
}

#[test]
fn attaching_again_keeps_the_runner() {
    let bench = bench();
    let first = bench.host.attach(PHONE).unwrap();
    assert_eq!(bench.host.attach(PHONE).unwrap(), first);
    assert_eq!(bench.phone.starts(), 1);
}

#[test]
fn a_runner_that_is_gone_is_replaced_when_attaching_again() {
    let bench = bench();
    let first = bench.host.attach(PHONE).unwrap();
    bench.phone.runner_crashes();
    let second = bench.host.attach(PHONE).unwrap();
    assert_ne!(first.auth_token, second.auth_token);
    assert_eq!((bench.phone.starts(), bench.phone.runners()), (2, 1));
}

#[test]
fn a_failed_replacement_leaves_no_session_behind() {
    let bench = bench();
    bench.host.attach(PHONE).unwrap();
    bench.phone.runner_crashes();
    let why = RunnerError::DoesNotStart("no".into());
    bench.phone.refuses_to_start(Some(why.clone()));
    assert_eq!(bench.refused(), why);
    bench.phone.refuses_to_start(None);
    bench.host.attach(PHONE).unwrap();
}

#[test]
fn stopping_closes_connections_that_are_still_open() {
    let bench = bench();
    let attachment = bench.host.attach(PHONE).unwrap();
    let mut open = TcpStream::connect(attachment.endpoint.trim_start_matches("ws://")).unwrap();
    open.write_all(b"GET / HTTP/1.1\r\n").unwrap();
    open.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    bench.stop().unwrap();
    assert!(
        !matches!(open.read(&mut [0; 16]), Ok(1..)),
        "it still carries something"
    );
}

#[test]
fn a_second_program_cannot_take_the_phone_until_the_first_one_stops() {
    let bench = bench();
    let other = bench.phone.host();
    bench.host.attach(PHONE).unwrap();
    let error = other.attach(PHONE).unwrap_err();
    assert!(matches!(error, DeviceError::Runner(RunnerError::InUse)));
    assert!(!error.to_string().contains(PHONE));
    bench.stop().unwrap();
    other.attach(PHONE).unwrap();
}

#[test]
fn dropping_the_host_ends_the_runner_on_the_phone() {
    let bench = bench();
    bench.host.attach(PHONE).unwrap();
    drop(bench.host);
    assert_eq!(bench.phone.runners(), 0);
}

#[test]
fn stopping_calls_off_a_start_that_is_on_its_way() {
    let bench = bench();
    bench
        .phone
        .answer(|method, _| (method == "/runner/hello").then_some(Reply::Silence));
    std::thread::scope(|scope| {
        let start = scope.spawn(|| bench.refused());
        while bench.phone.runners() == 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
        let begun = Instant::now();
        bench.stop().unwrap();
        assert!(begun.elapsed() < Duration::from_secs(3));
        assert_eq!(start.join().unwrap(), RunnerError::NotConnected);
    });
    assert_eq!(bench.phone.runners(), 0);
    bench.phone.answer(|_, _| None);
    bench.host.attach(PHONE).unwrap();
}

#[test]
fn dropping_the_host_tries_again_what_a_stop_could_not() {
    let bench = bench();
    bench.host.attach(PHONE).unwrap();
    bench.phone.ends_runners(false);
    assert_eq!(bench.stop(), Err(RunnerError::StillRunning));
    bench.phone.ends_runners(true);
    drop(bench.host);
    assert_eq!(bench.phone.runners(), 0);
}

#[test]
fn a_start_that_is_called_off_leaves_no_process_that_comes_late() {
    let bench = bench();
    let late = Duration::from_millis(400);
    bench.phone.starts_slowly(late);
    std::thread::scope(|scope| {
        let start = scope.spawn(|| bench.refused());
        while bench.phone.starts() == 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
        bench.stop().unwrap();
        assert_eq!(start.join().unwrap(), RunnerError::NotConnected);
    });
    std::thread::sleep(late);
    assert_eq!(bench.phone.runners(), 0);
}

/// Refuses the start with a reason. Its port is closed at first, and then does not even answer that.
#[derive(Default)]
struct HalfDeafPhone(std::sync::atomic::AtomicU32);

#[async_trait]
impl RunnerPhone for HalfDeafPhone {
    async fn check(&self) -> Result<IosTransportBackend, RunnerError> {
        Ok(IosTransportBackend::LocalMock)
    }

    async fn processes(&self) -> Result<Box<dyn RunnerProcesses>, RunnerError> {
        Ok(Box::new(NoProcesses))
    }

    async fn watch_front(&self) -> Option<LeftFront> {
        None
    }

    async fn run(&self, _token: &str) -> RunnerError {
        RunnerError::DoesNotStart("the iPhone is locked".into())
    }

    async fn connect(&self) -> std::io::Result<Box<dyn PhoneStream>> {
        if self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst) > 0 {
            std::future::pending::<()>().await;
        }
        Err(std::io::ErrorKind::ConnectionRefused.into())
    }
}

struct NoProcesses;

#[async_trait]
impl RunnerProcesses for NoProcesses {
    async fn list(&mut self) -> Result<Vec<u32>, RunnerError> {
        Ok(Vec::new())
    }

    async fn kill(&mut self, _pid: u32) -> Result<(), RunnerError> {
        Ok(())
    }
}

#[tokio::test(start_paused = true)]
async fn a_phone_that_stops_answering_cannot_hold_up_a_start() {
    let nobody = Notify::new();
    let start = RunnerSession::start(Arc::new(HalfDeafPhone::default()), &nobody);
    let started = timeout(Duration::from_secs(60), start).await;
    let Ok(Err(failed)) = started.map(|started| started.map(drop)) else {
        panic!("it waits for ever, or started")
    };
    assert_eq!(
        failed.why,
        RunnerError::DoesNotStart("the iPhone is locked".into())
    );
    assert!(failed.left, "nobody saw that the phone is clean");
}

#[tokio::test]
async fn a_runner_that_never_answers_ends_the_start_in_time() {
    let greeted = greet("ws://127.0.0.1:1", "token", Duration::from_millis(300)).await;
    let Err(NotReady::Failed(RunnerError::DoesNotStart(why))) = greeted else {
        panic!("it was greeted")
    };
    assert!(why.contains("did not answer"), "{why}");
}

/// Its Runner hears only that a connection is gone, not that one side has nothing more to say.
#[derive(Default)]
struct PhoneWithoutHalves(parking_lot::Mutex<Option<tokio::io::DuplexStream>>);

struct WithoutHalves(tokio::io::DuplexStream);

impl AsyncRead for WithoutHalves {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context,
        into: &mut ReadBuf,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_read(context, into)
    }
}

impl AsyncWrite for WithoutHalves {
    fn poll_write(
        mut self: Pin<&mut Self>,
        context: &mut Context,
        from: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(context, from)
    }

    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(context)
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

#[async_trait]
impl RunnerPhone for PhoneWithoutHalves {
    async fn check(&self) -> Result<IosTransportBackend, RunnerError> {
        Ok(IosTransportBackend::LocalMock)
    }

    async fn processes(&self) -> Result<Box<dyn RunnerProcesses>, RunnerError> {
        Ok(Box::new(NoProcesses))
    }

    async fn watch_front(&self) -> Option<LeftFront> {
        None
    }

    async fn run(&self, _token: &str) -> RunnerError {
        std::future::pending().await
    }

    async fn connect(&self) -> std::io::Result<Box<dyn PhoneStream>> {
        let (host, runner) = tokio::io::duplex(1024);
        *self.0.lock() = Some(runner);
        Ok(Box::new(WithoutHalves(host)))
    }
}

/// Otherwise it goes on typing.
#[tokio::test]
async fn the_runner_hears_at_once_that_somebody_hung_up() {
    let phone = Arc::new(PhoneWithoutHalves::default());
    let forward = Forward::open(phone.clone()).await.unwrap();
    let address = forward.endpoint.trim_start_matches("ws://").to_owned();
    let mut caller = tokio::net::TcpStream::connect(address).await.unwrap();
    caller.write_all(b"text").await.unwrap();
    let mut runner = loop {
        if let Some(runner) = phone.0.lock().take() {
            break runner;
        }
        sleep(Duration::from_millis(5)).await;
    };
    let mut heard = Vec::new();
    // Still open, as in `RunnerCaller::hang_up` until the thread that reads from it notices.
    caller.shutdown().await.unwrap();
    let heard_all = timeout(Duration::from_secs(1), runner.read_to_end(&mut heard)).await;
    heard_all.expect("it still waits").unwrap();
    assert_eq!(heard, b"text");
}
