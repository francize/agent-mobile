//! What comes to the front when, which the simulated phone cannot vary.

use std::future::ready;
use std::pin::Pin;

use mirror_input::*;

use super::*;

type Soon<'a> = Pin<Box<dyn Future<Output = ()> + Send + 'a>>;

const BASIL: &str = "com.example.basil";
const OTHER: &str = "com.example.other";
const ASKS: &str = "com.example.permissions";
/// Shows what the system says about an app.
const ANDROID: &str = "android";

/// Shows each app from its time on, in milliseconds. `None`: the home screen.
struct Phone {
    began: Instant,
    shows: &'static [(u64, Option<&'static str>)],
}

fn screen(id: Option<&str>) -> Tree {
    let app = |id: &str| FrontApp {
        name: "An app".into(),
        id: id.into(),
    };
    Tree {
        app: id.map(app),
        ..Tree::default()
    }
}

fn no<'a, T: Send + 'a>() -> Seen<'a, T> {
    Box::pin(ready(Err(EyesError::Unsupported)))
}

impl Eyes for Phone {
    fn settled(&self, _: Mark) -> Seen<'_, Tree> {
        Box::pin(async {
            sleep(Duration::from_millis(100)).await;
            let passed = self.began.elapsed().as_millis() as u64;
            let shown = self.shows.iter().rev().find(|(from, _)| *from <= passed);
            shown.map_or(Err(EyesError::NotResponding), |(_, id)| Ok(screen(*id)))
        })
    }
    fn open(&self) -> Seen<'_, ()> {
        no()
    }
    fn read(&self) -> Seen<'_, Tree> {
        no()
    }
    fn mark(&self) -> Seen<'_, Mark> {
        no()
    }
    fn set_text<'a>(&'a self, _: NodeKey, _: &'a str) -> Seen<'a, Typed> {
        no()
    }
    fn type_text<'a>(&'a self, _: NodeKey, _: &'a str) -> Seen<'a, Typed> {
        no()
    }
    fn submit(&self, _: Option<NodeKey>) -> Seen<'_, ()> {
        no()
    }
    fn turn(&self, _: bool) -> Seen<'_, bool> {
        no()
    }
    fn rest(&self) -> Soon<'_> {
        Box::pin(ready(()))
    }
    fn close(&self) -> Soon<'_> {
        Box::pin(ready(()))
    }
}

type Shows = &'static [(u64, Option<&'static str>)];

/// What it comes to, and after how many milliseconds. The other app was in front before.
async fn opening(shows: Shows) -> (Arrival, u128) {
    opening_from(shows, was(OTHER)).await
}

async fn opening_from(shows: Shows, before: Before) -> (Arrival, u128) {
    let began = Instant::now();
    let phone = Phone { began, shows };
    let arrival = wait(&phone, &before, BASIL).await;
    (arrival, began.elapsed().as_millis())
}

fn was(id: &str) -> Before {
    Before::of(screen(Some(id)), Some(Mark(0)))
}

/// The screen could not be read before.
fn unread() -> Before {
    Before::of(Tree::default(), None)
}

fn in_front(id: &str) -> Tree {
    screen(Some(id))
}

#[tokio::test(start_paused = true)]
async fn an_app_that_takes_a_while_is_waited_for() {
    let (arrival, took) = opening(&[(0, Some(OTHER)), (2500, Some(BASIL))]).await;
    assert_eq!(arrival, Arrival::InFront(in_front(BASIL)));
    assert!((3200..4000).contains(&took), "{took}");
}

#[tokio::test(start_paused = true)]
async fn an_app_that_goes_right_after_its_first_picture_has_closed() {
    let shows = &[(0, None), (300, Some(BASIL)), (800, None)];
    assert_eq!(opening(shows).await.0, Arrival::Closed(screen(None)));
    // Back to where the person was.
    let shows = &[(0, Some(BASIL)), (400, Some(OTHER))];
    assert_eq!(opening(shows).await.0, Arrival::Closed(in_front(OTHER)));
}

#[tokio::test(start_paused = true)]
async fn a_gap_between_two_pages_is_no_end() {
    let shows = &[(0, Some(BASIL)), (300, None), (600, Some(BASIL))];
    assert_eq!(opening(shows).await.0, Arrival::InFront(in_front(BASIL)));
}

#[tokio::test(start_paused = true)]
async fn a_question_over_a_new_app_is_not_waited_for_long() {
    for shows in [
        &[(0, None), (300, Some(ASKS))][..],
        &[(0, Some(BASIL)), (400, Some(ASKS))],
    ] {
        let (arrival, took) = opening(shows).await;
        assert_eq!(arrival, Arrival::Covered(in_front(ASKS)));
        assert!(took < 2000, "{took}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_app_that_never_comes_ends_the_wait() {
    let (arrival, took) = opening(&[(0, Some(OTHER))]).await;
    assert_eq!(arrival, Arrival::Missing(in_front(OTHER)));
    assert!((4000..5000).contains(&took), "{took}");
}

#[tokio::test(start_paused = true)]
async fn an_app_that_does_not_answer_yet_gets_time() {
    let (arrival, _) = opening(&[(3000, Some(BASIL))]).await;
    assert_eq!(arrival, Arrival::InFront(in_front(BASIL)));
    let (arrival, took) = opening(&[(60_000, None)]).await;
    assert_eq!(arrival, Arrival::Unknown);
    assert!(took < 5000, "{took}");
}

#[tokio::test(start_paused = true)]
async fn a_message_of_the_system_over_a_new_app_is_no_question_of_an_app() {
    for shows in [
        &[(0, Some(BASIL)), (500, Some(ANDROID))][..],
        &[(0, None), (300, Some(ANDROID))],
    ] {
        let (arrival, took) = opening(shows).await;
        assert_eq!(arrival, Arrival::Warned);
        assert!(took < 2000, "{took}");
    }
    let told = |crash| not_there("Opened “Basil”", "a message of the system is there", crash);
    for (crash, says) in [
        (None, "If it crashed, crash_logs says why."),
        (Some("E: x".into()), "It crashed: E: x. crash_logs says"),
    ] {
        let told = told(crash);
        assert_eq!(told.code, "TIMEOUT");
        assert!(told.message.contains(says), "{told:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_app_is_also_waited_for_when_nobody_knows_what_was_there() {
    let shows = &[(1500, Some(OTHER)), (2500, Some(BASIL))];
    let (arrival, _) = opening_from(shows, unread()).await;
    assert_eq!(arrival, Arrival::InFront(in_front(BASIL)));
    // It may have been there all the time, so it does not count as something that came.
    let (arrival, _) = opening_from(&[(0, Some(OTHER))], unread()).await;
    assert_eq!(arrival, Arrival::Missing(in_front(OTHER)));
    let shows = &[(0, Some(BASIL)), (400, Some(OTHER))];
    let (arrival, _) = opening_from(shows, unread()).await;
    assert_eq!(arrival, Arrival::Closed(in_front(OTHER)));
}

/// What a link shows, and after how many milliseconds.
async fn following(shows: Shows) -> (Outcome, u128) {
    let began = Instant::now();
    let phone = Phone { began, shows };
    let shown = wait_for_change(&phone, &was(OTHER), Mark(0), "Opened the link").await;
    (shown, began.elapsed().as_millis())
}

#[tokio::test(start_paused = true)]
async fn an_app_that_a_link_has_to_start_first_is_waited_for() {
    let (shown, took) = following(&[(0, Some(OTHER)), (1500, Some(BASIL))]).await;
    assert_eq!(shown.unwrap().text, "Opened the link. An app opened.");
    assert!((1500..2000).contains(&took), "{took}");

    let (shown, took) = following(&[(0, Some(OTHER))]).await;
    assert_eq!(shown.unwrap().ok["changed"], false);
    assert!((4000..5000).contains(&took), "{took}");

    // One that hangs meanwhile.
    let (shown, _) = following(&[(3000, Some(BASIL))]).await;
    assert_eq!(shown.unwrap().ok["changed"], true);
    let (shown, took) = following(&[(60_000, None)]).await;
    assert_eq!(shown.unwrap_err().code, "UNKNOWN_OUTCOME");
    assert!(took < 5000, "{took}");
}
