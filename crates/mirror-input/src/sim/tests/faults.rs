//! When a reading is taken, and what goes wrong on request.

use tokio::time::Instant;

use super::*;
use crate::sim::SimOptions;
use crate::tree::{EyesError, Mark};
use crate::types::InputError;
use crate::unsupported::Unsupported;

/// The labels after a tap, and how long the phone took to settle.
async fn settle_after(rig: &Rig, button: &str) -> (Vec<String>, Duration) {
    let place = rig.place(button).await;
    let mark = rig.eyes.mark().await.unwrap();
    rig.tap_at(place).await;
    let start = Instant::now();
    let tree = rig.eyes.settled(mark).await.unwrap();
    let labels = tree.nodes.into_iter().map(|node| node.label).collect();
    (labels, start.elapsed())
}

#[tokio::test(start_paused = true)]
async fn settling_waits_for_the_effect_and_not_for_the_clock() {
    let rig = Rig::iphone().await;
    rig.tap("Demo").await;
    // A text that is another one may be a clock, like a screen where nothing happened yet.
    let (labels, time) = settle_after(&rig, "Count").await;
    assert!(labels.contains(&"Count: 1".into()));
    assert!(time < millis(1100), "{time:?}");
    let (labels, time) = settle_after(&rig, "Load").await;
    assert!(labels.contains(&"Loaded: 1".into()), "it comes late");
    assert!(time < millis(700), "{time:?}");
    // 0.8 s, and a reading that began after that.
    let (_, time) = settle_after(&rig, "Nothing").await;
    assert!(time < millis(1100), "{time:?}");
    let (labels, time) = settle_after(&rig, "Stopwatch").await;
    assert!(!labels.contains(&"Count: 1".into()), "another page");
    assert!(time < millis(500), "{time:?}");
    let (_, time) = settle_after(&rig, "Nothing").await;
    assert!(time < millis(1100), "{time:?}");
}

#[tokio::test(start_paused = true)]
async fn a_frozen_app_does_not_answer_for_three_seconds() {
    let rig = Rig::android().await;
    rig.tap("Shop").await;
    let mark = rig.eyes.mark().await.unwrap();
    rig.tap("Freeze").await;
    let start = Instant::now();
    let late = Err(EyesError::NotResponding);
    assert_eq!(rig.eyes.settled(mark).await, late);
    assert_eq!(start.elapsed(), Duration::from_secs(2));
    assert_eq!(rig.eyes.read().await, late);
    assert_eq!(start.elapsed(), millis(4500));
    assert_eq!(rig.front().await.as_deref(), Some("Shop"));

    // The rest of the phone goes on.
    rig.tap("Freeze").await;
    rig.press(Button::Home).await;
    assert_eq!(rig.front().await, None);
}

#[tokio::test(start_paused = true)]
async fn the_eyes_fail_on_request() {
    let expired = "its signature has expired".to_string();
    for (words, error) in [
        ("platform=android,tree=busy", EyesError::Busy),
        ("runner=missing", EyesError::RunnerRequired),
        ("runner=outdated", EyesError::RunnerOutdated),
        ("runner=failed", EyesError::RunnerFailed(expired)),
    ] {
        let rig = Rig::new(words).await;
        assert_eq!(rig.eyes.open().await, Err(error.clone()));
        assert_eq!(rig.eyes.read().await, Err(error.clone()));
        assert_eq!(rig.eyes.mark().await, Err(error.clone()));
        assert_eq!(rig.eyes.turn(true).await, Err(error));
        // Touches do not need them, and neither do the apps.
        rig.tap_at((0.14, 0.13)).await;
        assert_eq!(rig.apps.list().await.unwrap().len(), 3);
    }
}

#[tokio::test(start_paused = true)]
async fn a_slow_runner_starts_once_and_can_be_called_off() {
    let rig = Rig::new("runner=slow").await;
    let start = Instant::now();
    assert_eq!(rig.eyes.open().await, Ok(()));
    assert_eq!(start.elapsed(), Duration::from_secs(1));
    rig.eyes.rest().await;
    assert_eq!(rig.eyes.open().await, Ok(()));
    assert_eq!(start.elapsed(), Duration::from_secs(1));

    rig.eyes.close().await;
    let close = async {
        sleep(millis(500)).await;
        rig.eyes.close().await;
    };
    let (opened, ()) = tokio::join!(rig.eyes.open(), close);
    assert_eq!(opened, Err(EyesError::NotConnected));
}

#[tokio::test(start_paused = true)]
async fn a_cut_tree_says_so() {
    let rig = Rig::new("tree=cut").await;
    assert_eq!(rig.eyes.open().await, Ok(()));
    rig.tap("Demo").await;
    let tree = rig.see().await;
    assert!(!tree.complete);
    assert_eq!(tree.nodes.len(), 12);
    assert_eq!(tree.nodes[1].label, "Demo");
}

#[tokio::test(start_paused = true)]
async fn the_link_drops_after_so_many_writes() {
    let mut rig = Rig::new("link=drops_after:3").await;
    // Two of them make a tap, and the third one leaves the finger down.
    rig.tap("Demo").await;
    let (x, y) = rig.place("Count").await;
    rig.input.agent_touch(Down, x, y).await.unwrap();
    assert_eq!(
        rig.input.agent_touch(Up, x, y).await,
        Err(InputError::NotConnected)
    );
    assert_eq!(rig.events.recv().await, Some(ControlEvent::Closed));
    assert_eq!(rig.eyes.read().await, Err(EyesError::NotConnected));
    assert!(rig.apps.list().await.is_err());

    // The next connection starts to count again, and the phone is as it was.
    let rig = Rig::connect(rig.phone).await;
    assert!(rig.shows("Count: 0").await);
    rig.tap("Count").await;
    assert!(rig.shows("Count: 1").await);
}

/// How many writes an action takes, as docs/development.md says.
#[tokio::test(start_paused = true)]
async fn the_link_drops_in_the_middle_of_a_paste_and_of_a_button() {
    // Two taps lead to the page, and the third one into the field.
    for (words, writes) in [("", 5), ("platform=android", 1)] {
        for count in 1..=writes {
            let drop = format!("{words},link=drops_after:{}", 6 + count);
            let rig = Rig::on(&drop, "Fields").await;
            rig.tap("name").await;
            let pasted = rig.input.agent_text("hello".into()).await;
            assert_eq!(pasted.is_ok(), count == writes, "{drop}");
            let rig = Rig::connect(rig.phone).await;
            let there = words.contains("android") || count >= 3;
            let shown = if there { "hello" } else { "" };
            assert_eq!(rig.value("name").await.as_deref(), Some(shown), "{drop}");
        }
    }
    for (words, writes) in [("", 4), ("platform=android", 2)] {
        for count in [writes - 1, writes] {
            let rig = Rig::new(&format!("{words},link=drops_after:{count}")).await;
            let pressed = rig.input.agent_button(Button::AppSwitcher).await;
            assert_eq!(pressed.is_ok(), count == writes, "{words} {count}");
        }
    }
}

/// A test cannot look whether somebody looks.
#[tokio::test(start_paused = true)]
async fn the_log_of_settings_tells_who_reads_the_screen() {
    let rig = Rig::iphone().await;
    let told = || async {
        let logs = rig.apps.logs("com.example.settings", millis(3_600_000));
        let lines = logs.await.unwrap().lines.into_iter();
        lines.map(|line| line.text).collect::<Vec<_>>()
    };
    rig.eyes.rest().await;
    rig.eyes.close().await;
    assert!(told().await.is_empty(), "nobody has looked yet");
    rig.eyes.open().await.unwrap();
    rig.see().await;
    rig.see().await;
    assert_eq!(told().await, ["eyes open"]);
    rig.eyes.rest().await;
    rig.eyes.rest().await;
    rig.see().await;
    rig.eyes.close().await;
    let all = ["eyes open", "eyes at rest", "eyes open", "eyes closed"];
    assert_eq!(told().await, all);
}

#[tokio::test(start_paused = true)]
async fn nobody_holds_a_finger_or_a_key_after_the_drop() {
    const COMMAND: u16 = 0xE3;
    let rig = Rig::new("link=drops_after:6").await;
    rig.tap("Demo").await;
    rig.tap("Gestures").await;
    let photo = rig.place("Photo").await;
    rig.input.key(COMMAND, true);
    rig.input.agent_touch(Down, photo.0, photo.1).await.unwrap();
    sleep(Duration::from_secs(1)).await;
    let rig = Rig::connect(rig.phone).await;
    assert!(!rig.shows("Delete").await);
    rig.tap("Back").await;
    rig.tap("Fields").await;
    let rig = Rig::connect(rig.phone).await;
    rig.tap("name").await;
    rig.input.agent_key(0x04).await.unwrap();
    assert_eq!(rig.value("name").await.as_deref(), Some("a"));
}

#[tokio::test(start_paused = true)]
async fn closing_keeps_the_phone_as_it_is() {
    let rig = Rig::iphone().await;
    rig.tap("Demo").await;
    rig.tap("Count").await;
    rig.session.close().await;
    let rig = Rig::connect(rig.phone).await;
    assert!(rig.shows("Count: 1").await);
}

#[test]
fn unknown_words_are_refused() {
    let parse = |words: &str| words.parse::<SimOptions>();
    assert_eq!(parse(""), Ok(SimOptions::default()));
    for words in [
        "platform=android,tree=busy,install=ask",
        "platform=android , tree=cut",
        "runner=missing,link=drops_after:12",
        "runner=outdated",
        "runner=failed",
    ] {
        assert!(parse(words).is_ok(), "{words}");
    }
    for words in [
        "platform=windows",
        "tree",
        "tree=busy,typo",
        "link=drops_after:",
        "link=drops_after:-1",
        "platform=android,runner=missing",
    ] {
        assert!(parse(words).is_err(), "{words}");
    }
}

#[tokio::test]
async fn the_stand_in_answers_unsupported() {
    let (eyes, apps): (&dyn Eyes, &dyn Apps) = (&Unsupported, &Unsupported);
    assert_eq!(eyes.open().await, Err(EyesError::Unsupported));
    assert_eq!(
        eyes.settled(Mark::default()).await,
        Err(EyesError::Unsupported)
    );
    assert!(apps.list().await.is_err());
    eyes.rest().await;
    eyes.close().await;
}
