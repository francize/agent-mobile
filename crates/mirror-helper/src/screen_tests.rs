use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, DuplexStream};
use tokio::time::timeout;

use super::*;

/// A phone that is plugged in again and again. Each time the test gets the far end.
struct Phones {
    screen: Screen,
    events: mpsc::UnboundedReceiver<Event>,
    ends: mpsc::UnboundedReceiver<(DuplexStream, bool)>,
}

impl Phones {
    fn new() -> Self {
        let (out, events) = mpsc::unbounded_channel();
        let mut phones = Self {
            screen: Screen::new(out),
            events,
            ends: mpsc::unbounded_channel().1,
        };
        phones.start("X");
        phones
    }

    fn start(&mut self, id: &str) {
        let (tx, ends) = mpsc::unbounded_channel();
        self.ends = ends;
        self.screen.start_with(id.into(), move |_, stale| {
            let (phone, near) = tokio::io::duplex(1 << 16);
            tx.send((phone, stale)).unwrap();
            async { Ok(AndroidLink::over(near)) }
        });
    }

    async fn event(&mut self) -> Event {
        let event = timeout(Duration::from_secs(10), self.events.recv()).await;
        event.expect("an event").unwrap()
    }

    async fn socket(&mut self) -> String {
        assert_eq!(self.event().await, state(ScreenState::Connecting));
        match self.event().await {
            Event::Screen {
                state: ScreenState::Ready,
                socket: Some(socket),
                ..
            } => socket,
            other => panic!("{other:?}"),
        }
    }
}

fn state(state: ScreenState) -> Event {
    Event::Screen {
        state,
        socket: None,
        reason: None,
        detail: None,
    }
}

/// Length, type, event, seq, body.
async fn message(from: &mut (impl AsyncReadExt + Unpin)) -> (u8, u8, Vec<u8>) {
    let length = from.read_u32_le().await.unwrap() as usize;
    let mut all = vec![0; length];
    from.read_exact(&mut all).await.unwrap();
    (all[0], all[1], all.split_off(6))
}

async fn say(phone: &mut DuplexStream, event: u8, body: &[u8]) {
    phone.write_u32_le(6 + body.len() as u32).await.unwrap();
    phone.write_all(&[1, event, 0, 0, 0, 0]).await.unwrap();
    phone.write_all(body).await.unwrap();
}

#[tokio::test]
async fn the_picture_reaches_the_app_through_a_private_socket() {
    let mut phones = Phones::new();
    let socket = phones.socket().await;
    let folder = Path::new(&socket).parent().unwrap().to_owned();
    let mode = folder.metadata().unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
    let (mut phone, stale) = phones.ends.recv().await.unwrap();
    assert!(!stale);

    // The app may hang up and come back.
    for _ in 0..2 {
        let mut app = UnixStream::connect(&socket).await.unwrap();
        while message(&mut phone).await.1 != 12 {}
        let mut format = [0; 32];
        (format[5], format[9], format[11]) = (2, 100, 200);
        say(&mut phone, 2, &format).await;
        say(&mut phone, 3, &[&[1][..], &[0; 8], b"idr"].concat()).await;
        let (kind, event, body) = message(&mut app).await;
        assert_eq!((kind, event), (1, 2));
        assert_eq!((body[5], body[9], body[11]), (2, 100, 200));
        let (kind, event, body) = message(&mut app).await;
        assert_eq!((kind, event, &body[9..]), (1, 3, &b"idr"[..]));
    }

    assert!(phones.screen.link("X").is_some());
    assert!(phones.screen.link("Y").is_none(), "another phone");
    phones.screen.shutdown().await;
    assert!(phones.screen.link("X").is_none());
    assert!(!folder.exists());
}

#[tokio::test]
async fn a_program_that_ends_is_started_again_with_a_new_socket() {
    let mut phones = Phones::new();
    let first = phones.socket().await;
    let (phone, _) = phones.ends.recv().await.unwrap();
    drop(phone);
    let second = phones.socket().await;
    assert_ne!(first, second);
    assert!(!Path::new(&first).exists());
    phones.screen.stop();
    assert_eq!(phones.event().await, state(ScreenState::Closed));
}

#[tokio::test]
async fn a_program_that_never_lasts_is_given_up() {
    let mut phones = Phones::new();
    for _ in 0..SHORT_LIVES {
        phones.socket().await;
        drop(phones.ends.recv().await.unwrap());
    }
    let last = phones.event().await;
    assert!(
        matches!(
            last,
            Event::Screen {
                state: ScreenState::Unavailable,
                reason: Some(Unavailable::Error),
                ..
            }
        ),
        "{last:?}"
    );
}

fn failing(reason: Unavailable, transient: bool) -> AndroidFailure {
    AndroidFailure {
        reason,
        detail: String::new(),
        transient,
    }
}

#[tokio::test(start_paused = true)]
async fn only_passing_failures_are_tried_again() {
    for (transient, least) in [(false, 1), (true, 30)] {
        let (out, mut events) = mpsc::unbounded_channel();
        let tries = Arc::new(AtomicUsize::new(0));
        let mut screen = Screen::new(out);
        let counter = tries.clone();
        screen.start_with("X".into(), move |_, _| {
            counter.fetch_add(1, Ordering::Relaxed);
            async move { Err(failing(Unavailable::Untrusted, transient)) }
        });
        assert_eq!(events.recv().await, Some(state(ScreenState::Connecting)));
        let gone = Event::Screen {
            state: ScreenState::Unavailable,
            socket: None,
            reason: Some(Unavailable::Untrusted),
            detail: None,
        };
        assert_eq!(events.recv().await, Some(gone));
        let tries = tries.load(Ordering::Relaxed);
        assert!(tries >= least && tries <= least * 2, "{tries}");
    }
}

#[tokio::test]
async fn another_phone_replaces_the_first() {
    let mut phones = Phones::new();
    phones.socket().await;
    let (mut first, _) = phones.ends.recv().await.unwrap();
    let opened = Arc::new(Mutex::new(Vec::new()));
    let seen = opened.clone();
    phones.screen.start_with("Y".into(), move |id, _| {
        seen.lock().unwrap().push(id);
        async { Err(failing(Unavailable::DeviceGone, false)) }
    });
    let mut rest = Vec::new();
    let ended = timeout(Duration::from_secs(5), first.read_to_end(&mut rest)).await;
    assert!(ended.is_ok(), "the first program is told to end");
    assert_eq!(phones.event().await, state(ScreenState::Connecting));
    phones.event().await;
    assert_eq!(*opened.lock().unwrap(), ["Y"]);
}

#[tokio::test]
async fn a_finger_left_on_a_phone_is_remembered_until_a_program_took_it_off() {
    let mut phones = Phones::new();
    phones.socket().await;
    let (mut phone, _) = phones.ends.recv().await.unwrap();
    let link = phones.screen.link("X").unwrap();
    let (events, mut control) = mpsc::unbounded_channel();
    let session = mirror_input::ControlSession::android(link, events);
    while control.recv().await.unwrap() != mirror_input::ControlEvent::Ready {}
    let input = session.input();
    input.touch(mirror_input::TouchPhase::Down, 0.5, 0.5);
    let pressed = async { while message(&mut phone).await.0 != 3 {} };
    timeout(Duration::from_secs(5), pressed).await.unwrap();
    drop(phone);

    // The user is faster than the program: another phone, and back.
    for (id, expected) in [("Y", false), ("X", true), ("X", false)] {
        phones.start(id);
        let (_phone, stale) = phones.ends.recv().await.unwrap();
        assert_eq!(stale, expected, "{id}");
        while phones.screen.link(id).is_none() {
            sleep(Duration::from_millis(5)).await;
        }
    }
}

#[tokio::test]
async fn the_app_hears_at_once_that_the_program_is_gone() {
    let mut phones = Phones::new();
    phones.socket().await;
    drop(phones.ends.recv().await.unwrap());
    let started = Instant::now();
    assert_eq!(phones.event().await, state(ScreenState::Connecting));
    assert!(started.elapsed() < PAUSE);
    assert!(phones.screen.link("X").is_none());
    assert!(phones.screen.shows("X") && !phones.screen.shows("Y"));
}

#[tokio::test]
async fn a_bound_display_that_disappears_never_reconnects_to_the_main_screen() {
    let mut phones = Phones::new();
    phones.socket().await;
    let (mut phone, _) = phones.ends.recv().await.unwrap();
    phones.screen.select("another phone", 1, "main");
    phones.screen.select("X", 7, "virtual");
    loop {
        let (kind, event, body) = message(&mut phone).await;
        if kind == 0 {
            continue;
        }
        assert_eq!((kind, event), (3, 21));
        assert_eq!(body, b"7:virtual");
        break;
    }
    drop(phone);
    assert!(matches!(
        phones.event().await,
        Event::Screen {
            state: ScreenState::Unavailable,
            ..
        }
    ));
    assert!(phones.screen.link("X").is_none());
    assert!(phones.ends.try_recv().is_err());
}
