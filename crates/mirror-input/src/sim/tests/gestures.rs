//! Longer and shorter touches, and those that move.

use super::*;
use crate::types::InputError;

const LONG: Duration = Duration::from_millis(800);

#[tokio::test(start_paused = true)]
async fn the_list_follows_the_finger_and_shows_what_is_visible() {
    let rig = Rig::on("", "List").await;
    let rows = || async {
        let labels = rig.labels().await.into_iter();
        let rows: Vec<_> = labels.filter(|label| label.starts_with("Row")).collect();
        (rows[0].clone(), rows[rows.len() - 1].clone(), rows.len())
    };
    assert_eq!(rows().await, ("Row 1".into(), "Row 10".into(), 10));
    let list = rig.see().await.nodes.into_iter().find(|n| n.scrollable);
    assert_eq!(list.unwrap().role, crate::tree::Role::List);

    // Half a page, a row and a half at a time.
    rig.swipe(&[(0.5, 0.9), (0.5, 0.7), (0.5, 0.5)]).await;
    assert_eq!(rows().await, ("Row 6".into(), "Row 15".into(), 10));
    rig.swipe(&[(0.5, 0.8), (0.5, 0.76)]).await;
    assert_eq!(rows().await, ("Row 6".into(), "Row 16".into(), 11));

    for _ in 0..10 {
        rig.swipe(&[(0.5, 0.9), (0.5, 0.2)]).await;
    }
    assert_eq!(rows().await, ("Row 51".into(), "Row 60".into(), 10));
    for _ in 0..10 {
        rig.swipe(&[(0.5, 0.2), (0.5, 0.9)]).await;
    }
    assert_eq!(rows().await, ("Row 1".into(), "Row 10".into(), 10));
}

/// What `mirror-helper picture --swipe` does to the app that happens to be open.
#[tokio::test(start_paused = true)]
async fn the_flicks_of_a_recording_end_where_they_began_and_choose_nothing() {
    let rig = Rig::on("", "List").await;
    let flicks = crate::iphone_picture::swipe::flick(&rig.input);
    tokio::pin!(flicks);
    tokio::select! {
        () = &mut flicks => panic!("too fast to see"),
        () = sleep(millis(4600)) => {}
    }
    // Six times 0.35 of the screen, with 12.5 rows to a screen.
    assert!(rig.shows("Row 30").await);
    assert!(!rig.shows("Row 1").await);
    flicks.await;
    assert!(rig.shows("Row 1").await);
    assert!(rig.shows("Chosen: nothing").await);
}

#[tokio::test(start_paused = true)]
async fn a_row_is_chosen_by_a_tap_and_not_by_scrolling() {
    let rig = Rig::on("platform=android", "List").await;
    rig.swipe(&[(0.5, 0.9), (0.5, 0.2)]).await;
    assert!(rig.shows("Chosen: nothing").await);
    rig.tap("Row 12").await;
    assert!(rig.shows("Chosen: Row 12").await);
}

#[tokio::test(start_paused = true)]
async fn strokes_are_noted_and_the_tree_does_not_tell() {
    // The mark of an Android phone counts the changes.
    let rig = Rig::on("platform=android", "Drawing").await;
    let before = rig.labels().await;
    let mark = rig.eyes.mark().await.unwrap();
    rig.swipe(&[(0.1, 0.5), (0.5, 0.3), (0.9, 0.5)]).await;
    rig.swipe(&[(0.2, 0.8), (0.2, 0.9)]).await;
    assert_eq!(rig.labels().await, before);
    assert_eq!(rig.eyes.mark().await.unwrap(), mark);

    rig.tap("Show strokes").await;
    let strokes = [
        "Stroke 1: 0.10 0.50 to 0.90 0.50, within 0.10 0.30 0.90 0.50, 3 points",
        "Stroke 2: 0.20 0.80 to 0.20 0.90, within 0.20 0.80 0.20 0.90, 2 points",
    ];
    for stroke in strokes {
        assert!(rig.shows(stroke).await, "{:?}", rig.labels().await);
    }
}

#[tokio::test(start_paused = true)]
async fn the_paper_keeps_the_last_twenty_strokes() {
    let rig = Rig::on("", "Drawing").await;
    for _ in 0..25 {
        rig.swipe(&[(0.2, 0.8), (0.2, 0.9)]).await;
    }
    rig.tap("Show strokes").await;
    let nodes = rig.see().await.nodes;
    let mut strokes = nodes.iter().filter(|n| n.label.starts_with("Stroke "));
    assert_eq!(strokes.clone().count(), 20);
    assert!(strokes.next_back().unwrap().area.3 < 1.0);
}

#[tokio::test(start_paused = true)]
async fn two_taps_count_only_in_quick_succession() {
    let rig = Rig::on("", "Gestures").await;
    let here = rig.place("Double tap here").await;
    let taps = [
        // Pause before the tap, and the double taps after it.
        (0, 0),
        (400, 0),
        (100, 1),
        // A third one does not make another pair.
        (100, 1),
        (100, 2),
    ];
    for (pause, count) in taps {
        sleep(millis(pause)).await;
        rig.tap_at(here).await;
        let label = format!("Double taps: {count}");
        assert!(rig.shows(&label).await, "{pause}: {:?}", rig.labels().await);
    }
}

#[tokio::test(start_paused = true)]
async fn a_long_press_opens_the_menu() {
    let rig = Rig::on("platform=android", "Gestures").await;
    let photo = rig.place("Photo").await;
    rig.tap_at(photo).await;
    assert!(!rig.shows("Delete").await, "a tap is too short");
    rig.hold(&[photo, (0.3, 0.8)], millis(100)).await;
    assert!(!rig.shows("Delete").await, "it moved");

    // It opens under the finger.
    rig.input.agent_touch(Down, photo.0, photo.1).await.unwrap();
    sleep(LONG).await;
    assert!(rig.shows("Delete").await);
    rig.input.agent_touch(Up, photo.0, photo.1).await.unwrap();
    assert!(rig.shows("Delete").await);
    rig.press(Button::Back).await;
    assert!(!rig.shows("Delete").await);

    rig.hold(&[photo], LONG).await;
    rig.tap("Delete").await;
    assert!(rig.shows("Photo: deleted").await);
    assert!(!rig.shows("Delete").await);
}

#[tokio::test(start_paused = true)]
async fn the_menu_closes_when_the_page_goes_away() {
    let rig = Rig::on("platform=android", "Gestures").await;
    let photo = rig.place("Photo").await;
    rig.hold(&[photo], LONG).await;
    assert!(rig.shows("Delete").await);
    rig.press(Button::Home).await;
    rig.apps.open("com.example.settings").await.unwrap();
    rig.press(Button::Back).await;
    assert_eq!(rig.front().await, None, "one press is enough");
    rig.apps.open("com.example.demo").await.unwrap();
    assert!(rig.shows("Photo").await && !rig.shows("Delete").await);
}

/// The page went away before the finger had been on the photo for long enough.
#[tokio::test(start_paused = true)]
async fn a_long_press_ends_with_its_page() {
    for button in [Button::Home, Button::Lock, Button::Back] {
        let rig = Rig::on("platform=android", "Gestures").await;
        let photo = rig.place("Photo").await;
        rig.input.agent_touch(Down, photo.0, photo.1).await.unwrap();
        sleep(millis(100)).await;
        rig.press(button).await;
        rig.input.agent_touch(Up, photo.0, photo.1).await.unwrap();
        match button {
            Button::Home => rig.apps.open("com.example.demo").await.unwrap(),
            Button::Lock => rig.swipe(&[(0.5, 0.9), (0.5, 0.4)]).await,
            // A menu that nobody sees would take this one.
            _ => rig.press(Button::Back).await,
        }
        let shown = rig.shows("Photo: untouched").await;
        assert_eq!(shown, button != Button::Back, "{button:?}");
        assert!(!rig.shows("Delete").await, "{button:?}");
        assert!(!rig.shows("Count").await, "{button:?}");
    }
}

/// The rest of a gesture does not reach what comes up under it.
#[tokio::test(start_paused = true)]
async fn a_gesture_ends_with_its_page() {
    for words in ["", "platform=android"] {
        let rig = Rig::on(words, "Drawing").await;
        rig.input.agent_touch(Down, 0.5, 0.9).await.unwrap();
        rig.input.agent_touch(Move, 0.5, 0.6).await.unwrap();
        rig.press(Button::Home).await;
        // An icon is here.
        rig.input.agent_touch(Move, 0.14, 0.13).await.unwrap();
        rig.input.agent_touch(Up, 0.14, 0.13).await.unwrap();
        assert_eq!(rig.front().await, None);
        rig.tap("Demo").await;
        rig.tap("Show strokes").await;
        let first = "Stroke 1: 0.50 0.90 to 0.50 0.60, within 0.50 0.60 0.50 0.90, 2 points";
        assert!(rig.shows(first).await, "{:?}", rig.labels().await);

        // An app that is stopped forgets the stroke as well.
        rig.tap("Back").await;
        rig.input.agent_touch(Down, 0.5, 0.9).await.unwrap();
        rig.apps.stop("com.example.demo").await.unwrap();
        rig.input.agent_touch(Up, 0.5, 0.9).await.unwrap();
        for page in ["Demo", "Drawing", "Show strokes"] {
            rig.tap(page).await;
        }
        assert_eq!(rig.labels().await, ["Back", "Strokes"]);
    }
}

/// A person takes over in the middle of a stroke. What was drawn is there, the rest is not.
#[tokio::test(start_paused = true)]
async fn a_cancelled_stroke_stays_as_far_as_it_came() {
    for words in ["", "platform=android"] {
        let mut rig = Rig::on(words, "Drawing").await;
        rig.input.agent_touch(Down, 0.2, 0.5).await.unwrap();
        rig.input.agent_touch(Move, 0.4, 0.5).await.unwrap();
        rig.input.agent_touch(Move, 0.6, 0.5).await.unwrap();
        let (x, y) = rig.place("Show strokes").await;
        rig.input.touch(Down, x, y);
        rig.input.touch(Up, x, y);
        rig.is_taken_over().await;
        let rest = rig.input.agent_touch(Move, 0.8, 0.5).await;
        assert_eq!(rest, Err(InputError::Revoked));
        let drawn = "Stroke 1: 0.20 0.50 to 0.60 0.50, within 0.20 0.50 0.60 0.50, 3 points";
        assert_eq!(rig.labels().await, ["Back", "Strokes", drawn]);
    }

    // The same when the link drops, with the sixth write.
    let rig = Rig::on("link=drops_after:6", "Drawing").await;
    rig.input.agent_touch(Down, 0.2, 0.5).await.unwrap();
    rig.input.agent_touch(Move, 0.4, 0.5).await.unwrap();
    let rig = Rig::connect(rig.phone).await;
    rig.tap("Show strokes").await;
    let drawn = "Stroke 1: 0.20 0.50 to 0.40 0.50, within 0.20 0.50 0.40 0.50, 2 points";
    assert_eq!(rig.labels().await, ["Back", "Strokes", drawn]);
}

#[tokio::test(start_paused = true)]
async fn a_parcel_is_dragged_only_after_a_long_press() {
    let rig = Rig::on("", "Gestures").await;
    let (parcel, target) = (rig.place("Parcel").await, rig.place("box").await);
    rig.swipe(&[parcel, target]).await;
    assert!(rig.shows("Box: empty").await);
    rig.hold(&[parcel, (0.5, 0.9)], LONG).await;
    assert!(rig.shows("Box: empty").await, "dropped beside it");
    rig.hold(&[parcel, target], LONG).await;
    assert!(rig.shows("Box: parcel").await);
    assert!(!rig.shows("Parcel").await);
}

/// A person takes over in the middle of a tap.
#[tokio::test(start_paused = true)]
async fn a_cancelled_touch_is_no_tap() {
    for words in ["platform=android", ""] {
        let rig = Rig::new(words).await;
        cancel_a_tap(rig).await;
    }
}

async fn cancel_a_tap(mut rig: Rig) {
    rig.tap("Demo").await;
    let count = rig.place("Count").await;
    let sounds = rig.see().await.nodes;
    let edit = sounds.iter().rfind(|node| node.label == "Edit").unwrap();
    let edit = edit.area.center();
    rig.input.agent_touch(Down, count.0, count.1).await.unwrap();
    rig.input.touch(Down, edit.0, edit.1);
    rig.input.touch(Up, edit.0, edit.1);
    rig.is_taken_over().await;
    sleep(millis(100)).await;
    assert!(rig.shows("Count: 0").await);
    assert!(rig.shows("Editing: Privacy").await);
}

/// It is on a row of the list, and a row can be chosen. The finger is on its way already, but
/// not far enough to say so.
#[tokio::test(start_paused = true)]
async fn a_finger_that_is_taken_away_at_once_chooses_nothing() {
    for words in ["", "platform=android"] {
        for moved in [0.0, 0.01, 0.02, 0.05] {
            for ends in [
                (|rig| rig.input.revoke_agent()) as fn(&Rig),
                |rig| rig.input.agent_lets_go(),
                |rig| rig.input.key(0x04, true),
            ] {
                let rig = Rig::on(words, "List").await;
                rig.input.agent_touch(Down, 0.5, 0.8).await.unwrap();
                rig.input.agent_touch(Move, 0.5, 0.8 - moved).await.unwrap();
                ends(&rig);
                sleep(millis(100)).await;
                assert!(rig.shows("Chosen: nothing").await, "{words}, {moved}");
            }
        }
    }
}
