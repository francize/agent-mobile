//! What is on each page, and what a tap does there.

use tokio::time::Instant;

use super::*;
use crate::orientation::in_frame;
use crate::tree::Role;
use crate::types::InputError;

const BOTH: [&str; 2] = ["", "platform=android"];

#[tokio::test(start_paused = true)]
async fn icons_open_apps_and_home_leaves_them() {
    for words in BOTH {
        let rig = Rig::new(words).await;
        assert_eq!(rig.labels().await, ["Demo", "Settings", "Shop"]);
        assert_eq!(rig.front().await, None);
        for (app, id) in [
            ("Demo", "com.example.demo"),
            ("Settings", "com.example.settings"),
            ("Shop", "com.example.shop"),
        ] {
            rig.tap(app).await;
            let front = rig.see().await.app.unwrap();
            assert_eq!((&*front.name, &*front.id), (app, id));
            rig.press(Button::Home).await;
            assert_eq!(rig.front().await, None);
        }
    }
}

/// Whatever a reading shows can be aimed at.
#[tokio::test(start_paused = true)]
async fn readings_hold_together_on_every_page() {
    let pages = [
        "Fields",
        "List",
        "Stopwatch",
        "Drawing",
        "Gestures",
        "Sign up",
    ];
    for words in BOTH {
        let mut trees = vec![Rig::new(words).await.see().await];
        for app in ["Demo", "Settings", "Shop"] {
            let rig = Rig::new(words).await;
            rig.tap(app).await;
            trees.push(rig.see().await);
        }
        for page in pages {
            trees.push(Rig::on(words, page).await.see().await);
        }
        for tree in trees {
            assert!(tree.complete && !tree.landscape);
            for (index, node) in tree.nodes.iter().enumerate() {
                assert_eq!(node.key.index as usize, index);
                assert_eq!(node.parent.is_none(), index == 0, "{node:?}");
                assert!(node.parent.is_none_or(|parent| parent < index), "{node:?}");
                let (corner, end) = ((node.area.0, node.area.1), (node.area.2, node.area.3));
                assert!(in_frame(corner.0, corner.1) && in_frame(end.0, end.1));
                assert!(!node.area.is_empty(), "{node:?}");
                assert!(node.enabled || !node.password, "{node:?}");
            }
            let buttons = tree.nodes.iter().filter(|n| n.role == Role::Button);
            for (index, one) in buttons.clone().enumerate() {
                let covered = |other: &Node| {
                    let ((x, y), area) = (one.area.center(), other.area);
                    (area.0..area.2).contains(&x) && (area.1..area.3).contains(&y)
                };
                assert_eq!(buttons.clone().position(covered), Some(index), "{one:?}");
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn the_counter_counts_and_dead_buttons_change_nothing() {
    let rig = Rig::iphone().await;
    rig.tap("Demo").await;
    assert_eq!(rig.node("count_text").await.label, "Count: 0");
    rig.tap("Count").await;
    rig.tap("Count").await;
    assert!(rig.shows("Count: 2").await);

    let before = rig.labels().await;
    assert!(!rig.node("Unavailable").await.enabled);
    rig.tap("Unavailable").await;
    rig.tap("Nothing").await;
    assert_eq!(rig.labels().await, before);
}

#[tokio::test(start_paused = true)]
async fn a_switch_sits_in_a_row_with_its_label() {
    for words in BOTH {
        let rig = Rig::new(words).await;
        rig.tap("Demo").await;
        let (label, switch) = (rig.node("Wi-Fi").await, rig.node("wifi").await);
        assert_eq!((label.role, switch.role), (Role::Text, Role::Switch));
        assert_eq!(label.parent, switch.parent);
        assert_eq!((&*switch.label, switch.checked), ("", Some(false)));
        rig.tap("wifi").await;
        assert_eq!(rig.node("wifi").await.checked, Some(true));

        // Only Android takes a tap anywhere in the row.
        let row = rig.see().await.nodes[label.parent.unwrap()].clone();
        assert_eq!(row.clickable, words == "platform=android");
        rig.tap("Wi-Fi").await;
        assert_eq!(rig.node("wifi").await.checked, Some(!row.clickable));
    }
}

#[tokio::test(start_paused = true)]
async fn three_rows_have_the_same_button() {
    let rig = Rig::iphone().await;
    rig.tap("Demo").await;
    let nodes = rig.see().await.nodes;
    let edits: Vec<_> = nodes.iter().filter(|n| n.label == "Edit").collect();
    assert_eq!(edits.len(), 3);
    for (edit, name) in edits.iter().zip(["Notifications", "Sounds", "Privacy"]) {
        let named = rig.node(name).await;
        assert_eq!(edit.parent, named.parent);
        rig.tap_at(edit.area.center()).await;
        assert_eq!(rig.node("editing").await.label, format!("Editing: {name}"));
    }
}

#[tokio::test(start_paused = true)]
async fn a_result_appears_later() {
    let rig = Rig::android().await;
    rig.tap("Demo").await;
    rig.tap("Load").await;
    let start = Instant::now();
    while !rig.shows("Loaded: 1").await {
        assert!(start.elapsed() < millis(400));
        sleep(millis(10)).await;
    }
    assert!(start.elapsed() >= millis(290));
}

#[tokio::test(start_paused = true)]
async fn the_stopwatch_ticks_by_itself() {
    let rig = Rig::on("", "Stopwatch").await;
    let time = || async {
        let label = rig.node("elapsed").await.label;
        let seconds: f64 = label.strip_suffix(" s").unwrap().parse().unwrap();
        seconds
    };
    let before = time().await;
    sleep(millis(2500)).await;
    assert!((time().await - before - 2.5).abs() < 0.11);
}

#[tokio::test(start_paused = true)]
async fn settings_speak_chinese() {
    let rig = Rig::iphone().await;
    rig.tap("Settings").await;
    let switch = rig.node("蓝牙").await;
    assert_eq!((switch.role, switch.checked), (Role::Switch, Some(false)));
    rig.tap("蓝牙").await;
    assert_eq!(rig.node("蓝牙").await.checked, Some(true));
    rig.tap("WLAN，MyNet").await;
    assert!(rig.shows("已连接").await);

    // It is a setting of the phone, so it outlives the app.
    rig.apps.stop("com.example.settings").await.unwrap();
    rig.tap("Settings").await;
    assert_eq!(rig.node("蓝牙").await.checked, Some(true));
}

#[tokio::test(start_paused = true)]
async fn signing_up_takes_two_pages() {
    let rig = Rig::on("", "Sign up").await;
    rig.tap("Next").await;
    assert!(rig.shows("Enter an email").await);
    rig.tap("Email").await;
    let email = rig.node("Email").await.key;
    rig.eyes.set_text(email, "ada@example.com").await.unwrap();
    rig.tap("Next").await;

    rig.tap("Display name").await;
    let name = rig.node("Display name").await.key;
    rig.eyes.set_text(name, "Ada").await.unwrap();
    rig.tap("Create account").await;
    assert!(!rig.shows("Welcome, Ada").await, "nobody agreed yet");
    assert_eq!(rig.node("I agree").await.checked, Some(false));
    rig.tap("I agree").await;
    assert_eq!(rig.node("I agree").await.checked, Some(true));
    rig.tap("Create account").await;
    assert!(rig.shows("Welcome, Ada").await);
}

#[tokio::test(start_paused = true)]
async fn back_leads_one_page_up() {
    let rig = Rig::on("platform=android", "Drawing").await;
    rig.tap("Show strokes").await;
    for page in ["Drawing", "Demo"] {
        rig.press(Button::Back).await;
        assert!(rig.shows(page).await);
        assert!(rig.front().await.is_some());
    }
    rig.press(Button::Back).await;
    assert_eq!(rig.front().await, None);

    let rig = Rig::on("", "List").await;
    let refused = InputError::Refused("the phone has no such button");
    assert_eq!(rig.input.agent_button(Button::Back).await, Err(refused));
    assert!(rig.shows("Row 1").await);
    rig.tap("Back").await;
    assert!(rig.shows("Count").await);
}

#[tokio::test(start_paused = true)]
async fn the_switcher_shows_what_runs() {
    for words in BOTH {
        let rig = Rig::on(words, "List").await;
        rig.press(Button::Home).await;
        rig.tap("Settings").await;
        rig.press(Button::AppSwitcher).await;
        assert_eq!(rig.labels().await, ["Settings", "Demo"]);
        assert_eq!(rig.front().await, None);
        rig.tap("Demo").await;
        assert!(rig.shows("Row 1").await, "it is where it was left");
    }
}

#[tokio::test(start_paused = true)]
async fn a_locked_phone_opens_with_a_swipe() {
    for words in BOTH {
        let rig = Rig::new(words).await;
        rig.tap("Demo").await;
        let count = rig.place("Count").await;
        rig.press(Button::Lock).await;
        assert_eq!(rig.labels().await, ["Locked"]);
        assert_eq!(rig.front().await, None);
        rig.tap_at(count).await;
        rig.press(Button::Home).await;
        assert_eq!(rig.labels().await, ["Locked"]);
        rig.swipe(&[(0.5, 0.9), (0.5, 0.4)]).await;
        assert!(rig.shows("Count: 0").await);
    }
}

#[tokio::test(start_paused = true)]
async fn only_some_apps_turn() {
    for words in BOTH {
        let rig = Rig::new(words).await;
        assert_eq!(rig.eyes.turn(true).await, Ok(false), "not the home screen");
        rig.tap("Demo").await;
        assert!(!rig.see().await.landscape, "and nothing is left of it");
        assert_eq!(rig.eyes.turn(true).await, Ok(true));
        assert!(rig.see().await.landscape);

        // The finger lands where it is aimed, once the frame is the turned one.
        rig.input.set_frame(LANDSCAPE.0, LANDSCAPE.1);
        sleep(millis(100)).await;
        rig.tap("Count").await;
        assert!(rig.shows("Count: 1").await, "{words}");
        rig.press(Button::Home).await;
        assert!(!rig.see().await.landscape);
    }
}

/// To the left and to the right: the same corner of the picture is another one of the panel.
#[tokio::test(start_paused = true)]
async fn a_phone_that_is_held_sideways_is_touched_where_it_shows_things() {
    for words in [
        "turned=left",
        "turned=right",
        "platform=android,turned=right",
    ] {
        let rig = Rig::new(words).await;
        assert!(!rig.see().await.landscape, "not the home screen");
        rig.tap("Demo").await;
        assert!(rig.see().await.landscape);
        rig.input.set_frame(LANDSCAPE.0, LANDSCAPE.1);
        sleep(millis(100)).await;
        rig.tap("Count").await;
        assert!(rig.shows("Count: 1").await, "{words}");
    }
}

/// The panel of an iPhone does not turn with the picture.
#[tokio::test(start_paused = true)]
async fn an_old_frame_misses_on_a_turned_iphone() {
    let rig = Rig::iphone().await;
    rig.tap("Demo").await;
    rig.eyes.turn(true).await.unwrap();
    rig.tap("Count").await;
    assert!(rig.shows("Count: 0").await);
}
