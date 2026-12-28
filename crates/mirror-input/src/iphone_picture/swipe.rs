//! Makes the screen move while it is recorded, through the touch code of the app. That also shows
//! whether touches arrive when no Mac captures the phone, which is how it will be on Windows.

use std::future::pending;
use std::time::Duration;

use tokio::sync::mpsc::unbounded_channel;
use tokio::time::sleep;

use crate::session::{ControlEvent, ControlSession, InputHandle};
use crate::types::TouchPhase::{Down, Move, Up};

/// The stream comes first. The phone takes no touches before it runs, and the still screen is
/// worth seeing too.
const STILL: Duration = Duration::from_secs(3);
const FLICKS: usize = 6;
const STEPS: u32 = 8;
const STEP: Duration = Duration::from_millis(10);
/// The page goes on by itself for a while.
const GLIDE: Duration = Duration::from_millis(700);
/// Of the height. Clear of the edges, which mean something to an iPhone.
const LOW: f64 = 0.7;
const HIGH: f64 = 0.35;

/// Flicks up, then down as often, then waits until it is dropped. That lifts the finger.
pub(super) async fn swipe(udid: String, told: &mut String) {
    sleep(STILL).await;
    let (events, mut heard) = unbounded_channel();
    let session = ControlSession::open(udid, events);
    *told = "could not connect".into();
    while let Some(event) = heard.recv().await {
        match event {
            ControlEvent::Connecting => continue,
            ControlEvent::Ready => {
                *told = "connected".into();
                flick(&session.input()).await;
                *told = format!("{} sent", 2 * FLICKS);
            }
            other => *told = format!("{told}, then {other:?}"),
        }
    }
    pending().await
}

pub(crate) async fn flick(input: &InputHandle) {
    // Any upright size will do.
    input.set_frame(9, 19);
    for (from, to) in [(LOW, HIGH), (HIGH, LOW)] {
        for _ in 0..FLICKS {
            input.touch(Down, 0.5, from);
            for step in 1..=STEPS {
                sleep(STEP).await;
                let part = f64::from(step) / f64::from(STEPS);
                input.touch(Move, 0.5, from + (to - from) * part);
            }
            input.touch(Up, 0.5, to);
            sleep(GLIDE).await;
        }
    }
}
