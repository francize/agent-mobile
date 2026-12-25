//! With a Runner that takes its time, on a phone that writes down what happens to it.

use std::sync::atomic::AtomicU32;

use tokio::time::{Instant, sleep};

use super::*;

const START: Duration = Duration::from_secs(2);
const STOP: Duration = Duration::from_millis(300);
const LATER: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Phone {
    log: Mutex<Vec<&'static str>>,
    runs: AtomicBool,
    fails: AtomicBool,
    closings: AtomicU32,
    /// Goes away with the last who uses it.
    owner: Mutex<Option<Box<dyn Send>>>,
}

impl Phone {
    fn log(&self, what: &'static str) {
        self.log.lock().unwrap().push(what);
    }

    /// Since the last time.
    fn heard(&self) -> Vec<&'static str> {
        std::mem::take(&mut self.log.lock().unwrap())
    }

    fn runs(&self) -> bool {
        self.runs.load(Ordering::SeqCst)
    }

    fn sight(self: &Arc<Self>, lane: &Lane) -> Arc<Sight> {
        let runner = Runner {
            phone: self.clone(),
            closings: AtomicU32::new(0),
        };
        Arc::new(Sight::new(Arc::new(runner), lane.clone()))
    }
}

/// Like the real one: `close` ends whatever runs on the phone, and calls off a start of its own.
struct Runner {
    phone: Arc<Phone>,
    closings: AtomicU32,
}

impl Eyes for Runner {
    fn open(&self) -> Seen<'_, ()> {
        Box::pin(async {
            if self.phone.runs() {
                return Ok(());
            }
            self.phone.log("starts");
            let closings = self.closings.load(Ordering::SeqCst);
            sleep(START).await;
            if self.closings.load(Ordering::SeqCst) != closings {
                self.phone.log("gives up");
                return Err(EyesError::NotConnected);
            }
            if self.phone.fails.load(Ordering::SeqCst) {
                return Err(EyesError::RunnerFailed("no signature".into()));
            }
            self.phone.runs.store(true, Ordering::SeqCst);
            Ok(())
        })
    }

    fn read(&self) -> Seen<'_, Tree> {
        Box::pin(async {
            match self.phone.runs() {
                true => Ok(Tree::default()),
                false => Err(EyesError::Failed("nobody there".into())),
            }
        })
    }

    fn mark(&self) -> Seen<'_, Mark> {
        Box::pin(async { Ok(Mark::default()) })
    }

    fn settled(&self, _: Mark) -> Seen<'_, Tree> {
        self.read()
    }

    fn set_text<'a>(&'a self, _: NodeKey, _: &'a str) -> Seen<'a, Typed> {
        Box::pin(async { Ok(Typed::Same) })
    }

    fn type_text<'a>(&'a self, _: NodeKey, _: &'a str) -> Seen<'a, Typed> {
        Box::pin(async { Ok(Typed::Same) })
    }

    fn submit(&self, _: Option<NodeKey>) -> Seen<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn turn(&self, landscape: bool) -> Seen<'_, bool> {
        Box::pin(async move { Ok(landscape) })
    }

    fn rest(&self) -> Soon<'_> {
        Box::pin(async { self.phone.log("rests") })
    }

    fn close(&self) -> Soon<'_> {
        Box::pin(async {
            self.closings.fetch_add(1, Ordering::SeqCst);
            self.phone.closings.fetch_add(1, Ordering::SeqCst);
            sleep(STOP).await;
            if self.phone.runs.swap(false, Ordering::SeqCst) {
                self.phone.log("ends");
            }
        })
    }
}

fn stage() -> (Arc<Phone>, Lane, Arc<Sight>) {
    let (phone, lane) = (Arc::<Phone>::default(), Lane::default());
    let sight = phone.sight(&lane);
    (phone, lane, sight)
}

const NOBODY: Result<Tree, EyesError> = Err(EyesError::NotConnected);

#[tokio::test(start_paused = true)]
async fn nothing_starts_before_a_person_agreed() {
    let (phone, _, sight) = stage();
    assert_eq!(sight.check().await, Ok(()));
    assert_eq!(sight.read().await, NOBODY);
    assert_eq!(sight.mark().await.err(), Some(EyesError::NotConnected));
    sight.pause();
    sight.end();
    sleep(LATER).await;
    assert_eq!(phone.heard(), [] as [&str; 0]);
}

#[tokio::test(start_paused = true)]
async fn it_starts_in_the_background_and_an_early_look_waits() {
    let (phone, _, sight) = stage();
    let began = Instant::now();
    sight.begin();
    assert_eq!(began.elapsed(), Duration::ZERO);
    sleep(START / 2).await;
    // A cancelled call and another grant leave it alone.
    assert!(timeout(START / 4, sight.read()).await.is_err());
    sight.begin();
    assert!(sight.read().await.is_ok());
    assert_eq!(
        began.elapsed(),
        START,
        "the first call pays for the rest only"
    );
    assert!(sight.read().await.is_ok());
    sight.begin();
    assert!(sight.read().await.is_ok());
    assert_eq!(phone.heard(), ["starts"]);
}

#[tokio::test(start_paused = true)]
async fn the_end_leaves_nothing_on_the_phone() {
    let (phone, lane, sight) = stage();
    sight.begin();
    assert!(sight.read().await.is_ok());
    sight.end();
    assert_eq!(sight.read().await, NOBODY);
    lane.idle().await;
    assert!(!phone.runs());
    assert_eq!(phone.heard(), ["starts", "ends"]);
}

#[tokio::test(start_paused = true)]
async fn an_end_in_the_middle_of_a_start_calls_it_off() {
    let (phone, lane, sight) = stage();
    sight.begin();
    let waiting = sight.clone();
    let waiting = tokio::spawn(async move { waiting.read().await });
    sleep(START / 2).await;
    sight.end();
    lane.idle().await;
    assert_eq!(waiting.await.unwrap(), NOBODY);
    sleep(LATER).await;
    assert!(!phone.runs());
    assert_eq!(phone.heard(), ["starts", "gives up"]);
}

#[tokio::test(start_paused = true)]
async fn a_fast_stop_and_start_does_not_end_the_new_one() {
    for wait in [Duration::ZERO, START / 2, START * 2] {
        let (phone, _, sight) = stage();
        sight.begin();
        sleep(wait).await;
        sight.end();
        sight.begin();
        assert!(sight.read().await.is_ok(), "{wait:?}");
        sleep(LATER).await;
        assert!(phone.runs(), "{wait:?}");
        assert!(sight.read().await.is_ok(), "{wait:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_end_of_the_last_connection_does_not_end_the_eyes_of_the_next() {
    let (phone, lane, old) = stage();
    old.begin();
    assert!(old.read().await.is_ok());
    old.end();
    let new = phone.sight(&lane);
    new.begin();
    assert!(new.read().await.is_ok());
    drop(old);
    sleep(LATER).await;
    assert!(phone.runs());
    assert_eq!(phone.heard(), ["starts", "ends", "starts"]);
}

#[tokio::test(start_paused = true)]
async fn a_start_that_is_not_wanted_any_more_never_begins() {
    let (phone, lane, sight) = stage();
    sight.begin();
    assert!(sight.read().await.is_ok());
    sight.end();
    sight.begin();
    sight.end();
    lane.idle().await;
    sleep(LATER).await;
    assert!(!phone.runs());
    assert_eq!(phone.heard(), ["starts", "ends"]);
}

/// The next connection to the same phone may be gone before the last one has let go.
#[tokio::test(start_paused = true)]
async fn an_end_before_the_start_had_its_turn_touches_nothing() {
    let (phone, lane, old) = stage();
    old.begin();
    assert!(old.read().await.is_ok());
    old.end();
    let new = phone.sight(&lane);
    new.begin();
    new.end();
    lane.idle().await;
    assert_eq!(phone.closings.load(Ordering::SeqCst), 1, "of the old one");
    sleep(LATER).await;
    assert_eq!(phone.heard(), ["starts", "ends"]);
}

/// Waiting for a Runner to end takes a while, and the last owner may be the loop of the helper.
#[tokio::test]
async fn dropping_it_holds_nobody_up() {
    struct Slow(std::sync::mpsc::Sender<()>);
    impl Drop for Slow {
        fn drop(&mut self) {
            std::thread::sleep(Duration::from_millis(300));
            self.0.send(()).unwrap();
        }
    }
    let (tell, dropped) = std::sync::mpsc::channel();
    let phone = Arc::<Phone>::default();
    *phone.owner.lock().unwrap() = Some(Box::new(Slow(tell)));
    let sight = phone.sight(&Lane::default());
    drop(phone);
    let began = std::time::Instant::now();
    drop(sight);
    assert!(began.elapsed() < Duration::from_millis(200));
    dropped.recv_timeout(Duration::from_secs(10)).unwrap();
}

#[tokio::test(start_paused = true)]
async fn between_two_grants_nobody_looks_but_the_runner_stays() {
    let (phone, lane, sight) = stage();
    sight.begin();
    assert!(sight.read().await.is_ok());
    sight.pause();
    sight.pause();
    assert_eq!(sight.read().await, NOBODY);
    lane.idle().await;
    assert!(phone.runs());
    sight.begin();
    assert!(sight.read().await.is_ok());
    assert_eq!(phone.heard(), ["starts", "rests"]);

    // Whoever stops while nobody looks still ends it.
    sight.pause();
    sight.end();
    lane.idle().await;
    assert!(!phone.runs());
    assert_eq!(phone.heard(), ["rests", "ends"]);
}

#[tokio::test(start_paused = true)]
async fn a_start_that_failed_says_why_and_the_next_look_tries_again() {
    let (phone, _, sight) = stage();
    let failed = Err(EyesError::RunnerFailed("no signature".into()));
    phone.fails.store(true, Ordering::SeqCst);
    sight.begin();
    assert_eq!(sight.read().await, failed);
    assert_eq!(sight.read().await, failed);
    phone.fails.store(false, Ordering::SeqCst);
    assert!(sight.read().await.is_ok());
    assert_eq!(phone.heard(), ["starts", "starts", "starts"]);
}
