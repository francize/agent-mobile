//! `scroll` on screens that the simulated phone does not have. tests/flow.rs has the rest.

use mirror_input::{Node, Role};

use super::super::stage::{LIST, List, Scene, Stage};
use super::*;
use crate::agent::look;
use crate::agent::rig::Heard;
use crate::agent::sample::{button, field, node, row};

const ROW: f64 = 0.08;
const ROWS: usize = 60;

fn length(rows: usize) -> f64 {
    rows as f64 * ROW - 0.8
}

fn rows(scene: &Scene, count: usize) -> List {
    List::rows(LIST, count, ROW, scene.down(length(count)))
}

async fn scroll(stage: &mut Stage, args: Value) -> Outcome {
    let outcome = run(args, &mut stage.kit).await;
    // Whatever comes of it.
    let last = stage.phone.timeline().pop();
    assert!(last.is_none_or(|(_, heard)| matches!(heard, Heard::Up(_))));
    outcome
}

fn label(text: &str) -> Value {
    json!({ "label": text })
}

#[tokio::test(start_paused = true)]
async fn one_screen_keeps_something_of_the_last_one_and_does_not_run_on() {
    let mut stage = Stage::showing(|scene| rows(scene, ROWS).page.0).await;
    let done = scroll(&mut stage, json!({"show": "below"})).await.unwrap();
    assert_eq!(done.ok["changed"], true);
    assert_eq!(done.ok["end"], false);
    assert!(done.text.starts_with("Scrolled. "), "{}", done.text);
    assert!(done.text.contains("“Row 11” appeared"), "{}", done.text);

    let [(from, to)] = stage.phone.fingers()[..] else {
        panic!("one finger");
    };
    let way = from.1 - to.1;
    assert!((0.6..0.8).contains(&way), "{way} of a list of 0.8");
    let timeline = stage.phone.timeline();
    let [.., (rests, Heard::Move(_)), (lifts, Heard::Up(_))] = timeline[..] else {
        panic!("{timeline:?}");
    };
    assert!(lifts - rests >= 100, "it rests before it lifts");
}

#[tokio::test(start_paused = true)]
async fn it_goes_all_four_ways() {
    for (show, across, ahead) in [
        ("below", false, true),
        ("above", false, false),
        ("right", true, true),
        ("left", true, false),
    ] {
        let mut stage = Stage::showing(move |scene| match across {
            true => cards(scene.right(4.0), 0.35),
            false => rows(scene, ROWS).page.0,
        })
        .await;
        let _ = scroll(&mut stage, json!({ "show": show })).await;
        let (from, to) = stage.phone.fingers()[0];
        let (dx, dy) = (from.0 - to.0, from.1 - to.1);
        let way = if across { dx } else { dy };
        let aside = if across { dy } else { dx };
        assert_eq!(way > 0.5, ahead, "{show}");
        assert!(way.abs() > 0.5 && aside == 0.0, "{show}");
    }
}

/// Twenty in a row, and most of the picture is theirs.
fn cards(scrolled: f64, width: f64) -> Tree {
    let mut list = List::new(LIST);
    for card in 0..20 {
        let left = (width + 0.02) * f64::from(card) - scrolled;
        let area = Area(left.max(0.0), 0.1, (left + width).min(1.0), 0.9);
        if !area.is_empty() {
            let card = button(&format!("Card {card}"), area);
            list.page.add(Some(list.list), card);
        }
    }
    list.page.0
}

/// The last row changes all the time, and the title too.
fn with_clock(scene: &Scene, count: usize) -> Tree {
    let mut list = rows(scene, count);
    let tenths = scene.time.as_millis() / 100;
    for node in &mut list.page.0.nodes {
        if node.label == format!("Row {count}") || node.label == "Title" {
            node.label = format!("{}.{} s", tenths / 10, tenths % 10);
        }
    }
    list.page.0
}

#[tokio::test(start_paused = true)]
async fn the_end_is_where_nothing_moves_also_with_a_clock_in_the_list() {
    let mut stage = Stage::showing(|scene| with_clock(scene, 12)).await;
    let done = scroll(&mut stage, json!({"show": "below"})).await.unwrap();
    // 12 rows are 0.16 longer than the list. It stopped before the finger did, which is no proof.
    assert_eq!(done.ok["changed"], true);
    assert_eq!(done.ok.get("end"), None);
    assert!(done.text.contains("may be the end. "), "{done:?}");

    let done = scroll(&mut stage, json!({"show": "below"})).await.unwrap();
    let nothing = json!({"sent": true, "changed": false, "end": true});
    assert_eq!(done.ok, nothing);
    assert_eq!(done.text, "Nothing moved, so this is the end.");
}

#[tokio::test(start_paused = true)]
async fn a_target_after_the_end_is_not_found_and_the_answer_says_where_to_look() {
    let mut stage = Stage::showing(|scene| with_clock(scene, 30)).await;
    let until = json!({"show": "below", "until": label("Rov 9")});
    let error = scroll(&mut stage, until).await.unwrap_err();
    assert_eq!(error.code, "NOT_FOUND");
    for part in ["“Rov 9”", "the end", "show set to above", "“Row 29”"] {
        assert!(error.message.contains(part), "{}", error.message);
    }
    assert!(!error.message.contains('\n'));
    let near = &error.data.unwrap()["candidates"];
    assert!(!near.as_array().unwrap().is_empty(), "what comes close");
    // 1.6 to go with fingers of about 0.7, and two more that moved nothing.
    assert_eq!(stage.phone.fingers().len(), 5);
}

#[tokio::test(start_paused = true)]
async fn it_stops_as_soon_as_the_target_is_there() {
    let mut stage = Stage::showing(|scene| rows(scene, ROWS).page.0).await;
    let until = json!({"show": "below", "until": label("Row 33")});
    let done = scroll(&mut stage, until).await.unwrap();
    assert_eq!(done.ok["found"]["label"], "Row 33");
    let y = done.ok["found"]["at"][1].as_f64().unwrap();
    assert!((LIST.1..LIST.3).contains(&y));
    assert!(done.text.contains("“Row 33” (cell) is on the screen"));
    let fingers = stage.phone.fingers().len();
    assert!((3..=4).contains(&fingers), "{fingers}");

    // Nothing to do, and nothing done.
    let until = json!({"show": "below", "until": label("Row 33")});
    let done = scroll(&mut stage, until).await.unwrap();
    assert_eq!(done.ok["sent"], false);
    assert!(done.text.starts_with("Nothing was scrolled. "));
    assert_eq!(stage.phone.fingers().len(), fingers);
}

#[tokio::test(start_paused = true)]
async fn of_several_that_fit_it_says_which_ones() {
    let mut stage = Stage::showing(|scene| rows(scene, ROWS).page.0).await;
    let until = json!({"show": "below", "until": label("Row 2")});
    let done = scroll(&mut stage, until).await.unwrap();
    assert_eq!(
        done.ok["found"]["label"], "Row 2",
        "the whole text comes first"
    );
    let until = json!({"show": "below", "until": label("Row")});
    let done = scroll(&mut stage, until).await.unwrap();
    assert!(done.text.ends_with("\nAnd more."), "{}", done.text);
    let head = done.text.lines().next().unwrap();
    for part in [
        "Several controls fit “Row”",
        "say more than that",
        "scroll on without until",
    ] {
        assert!(head.contains(part), "{head}");
    }
}

// Only a part of a text

/// Row 1 is above all of 10 to 19, and those come first on the way up.
#[tokio::test(start_paused = true)]
async fn a_longer_number_is_another_one() {
    let mut stage = Stage::showing(|scene| rows(scene, ROWS).page.0).await;
    let until = json!({"show": "below", "until": label("Row 60")});
    scroll(&mut stage, until).await.unwrap();
    let until = json!({"show": "above", "until": label("Row 1")});
    let done = scroll(&mut stage, until).await.unwrap();
    assert_eq!(done.ok["found"]["label"], "Row 1", "{}", done.text);
    assert!(!done.text.contains("more than"), "{}", done.text);
}

#[tokio::test(start_paused = true)]
async fn a_longer_number_counts_when_there_is_no_other() {
    // It ends with 51 to 60.
    let mut stage = Stage::showing(|scene| rows(scene, ROWS).page.0).await;
    let down = json!({"show": "below"});
    scroll(&mut stage, down.clone()).await.unwrap();
    let until = json!({"show": "below", "until": label("Row 6")});
    let done = scroll(&mut stage, until).await.unwrap();
    assert_eq!(done.ok["found"]["label"], "Row 60", "{}", done.text);
    let told = "It says more than “Row 6”. This is the end. If another one is meant, it is the other way, with show \
                set to above.";
    assert!(done.text.ends_with(told), "{}", done.text);
    // Of several too.
    let until = json!({"show": "below", "until": label("Row 5")});
    let done = scroll(&mut stage, until).await.unwrap();
    let head = done.text.lines().next().unwrap();
    assert!(
        head.starts_with("Nothing moved. Several controls fit “Row 5”"),
        "{head}"
    );
    assert!(
        head.ends_with("it is the other way, with show set to above:"),
        "{head}"
    );

    // One that was passed is told.
    let mut stage = Stage::showing(|scene| rows(scene, ROWS).page.0).await;
    scroll(&mut stage, down).await.unwrap();
    let until = json!({"show": "below", "until": label("Row 3")});
    let error = scroll(&mut stage, until).await.unwrap_err();
    assert_eq!(error.code, "NOT_FOUND");
    let told = "On the way there was “Row 30”, which has “Row 3” in a longer number.";
    assert!(error.message.contains(told), "{}", error.message);

    // Nothing scrolls, so this is all there is.
    let page = |_: &Scene| {
        let mut page = crate::agent::sample::Page::new();
        page.top(button("Room 12", row(0.2)));
        page.0
    };
    let mut stage = Stage::showing(page).await;
    let until = json!({"show": "below", "until": label("Room 1")});
    let done = scroll(&mut stage, until).await.unwrap();
    assert_eq!(done.ok["found"]["label"], "Room 12", "{}", done.text);
    assert_eq!(done.ok["sent"], false);
    assert!(
        done.text
            .contains("nothing there says that it scrolls. Use swipe"),
        "{done:?}"
    );
    assert!(!done.text.contains("scroll on"), "{}", done.text);
}

#[tokio::test(start_paused = true)]
async fn a_longer_number_under_a_dialog_is_told_with_the_dialog() {
    let mut stage = Stage::showing(|_| under_a_dialog(rows_from(40, 10))).await;
    let until = json!({"show": "above", "until": label("Row 4")});
    let done = scroll(&mut stage, until).await.unwrap();
    let head = done.text.lines().next().unwrap();
    assert!(head.contains("“Rate this app?” lies over"), "{head}");
    assert!(head.contains("Close it first"), "{head}");
    assert!(
        !head.contains("scroll on") && !head.contains("the other way"),
        "{head}"
    );
}

/// A finger there would open a tab.
#[tokio::test(start_paused = true)]
async fn a_longer_number_that_no_finger_gets_to_does_not_count() {
    // The bar covers the last row for good.
    let look = |scene: &Scene| with_tab_bar_over(scene, length(ROWS) - 0.2);
    for mut stage in [Stage::showing(look).await, Stage::iphone(look).await] {
        scroll(&mut stage, json!({"show": "below"})).await.unwrap();
        let until = json!({"show": "below", "until": label("Row 6")});
        let error = scroll(&mut stage, until).await.unwrap_err();
        assert_eq!(error.code, "NOT_FOUND");
        for part in [
            "show set to above",
            "there was “Row 60”",
            "give its whole text",
        ] {
            assert!(error.message.contains(part), "{}", error.message);
        }
        // It is not what was looked for that is covered.
        assert!(!error.message.contains("on top of “Row 6”"), "{error:?}");
        let until = json!({"show": "below", "until": label("Row 60")});
        let error = scroll(&mut stage, until).await.unwrap_err();
        assert!(error.message.contains("on top of “Row 60”"), "{error:?}");
    }
}

/// An agent often knows only a part of a text that it has not seen yet, and a feed has no end.
#[tokio::test(start_paused = true)]
async fn a_part_of_the_words_is_enough_and_the_answer_says_so() {
    let look = |scene: &Scene| {
        let mut list = rows(scene, ROWS);
        for node in &mut list.page.0.nodes {
            match &*node.label {
                "Row 30" => node.label = "Wi-Fi & Bluetooth".into(),
                "Row 50" => node.label = "Hotspot, Off".into(),
                _ => {}
            }
        }
        list.page.0
    };
    let mut stage = Stage::showing(look).await;
    let until = json!({"show": "below", "until": label("bluetooth")});
    let done = scroll(&mut stage, until).await.unwrap();
    assert_eq!(done.ok["found"]["label"], "Wi-Fi & Bluetooth");
    for part in ["It says more than “bluetooth”", "scroll on without until"] {
        assert!(done.text.contains(part), "{}", done.text);
    }
    assert!(stage.phone.fingers().len() < 5);

    // As an iPhone joins what stands in a row. That is no other one.
    let until = json!({"show": "below", "until": label("Hotspot")});
    let done = scroll(&mut stage, until).await.unwrap();
    assert_eq!(done.ok["found"]["label"], "Hotspot, Off");
    assert!(!done.text.contains("more than"), "{}", done.text);
    // And several of them, or all, are no part of a text either.
    let until = json!({"show": "below", "until": label("Hotspot, Off")});
    let done = scroll(&mut stage, until).await.unwrap();
    assert_eq!(done.ok["found"]["label"], "Hotspot, Off");
    assert!(!done.text.contains("more than"), "{}", done.text);
}

// Turns

/// Somebody turned the phone back, or the app never agreed.
#[tokio::test(start_paused = true)]
async fn a_turn_that_never_came_does_not_keep_it_from_scrolling() {
    let mut stage = Stage::showing(|scene| rows(scene, ROWS).page.0).await;
    stage.kit.hands.expect_turn(Some(true));
    tokio::time::sleep(Duration::from_secs(10)).await;
    stage.kit.until = Instant::now() + crate::agent::PATIENCE;
    let began = Instant::now();
    let done = scroll(&mut stage, json!({"show": "below"})).await.unwrap();
    assert_eq!(done.ok["changed"], true);
    assert!(began.elapsed() < Duration::from_secs(2));
}

/// An app that turns by itself after the second finger, and a picture that does not follow.
#[tokio::test(start_paused = true)]
async fn it_stops_before_the_finger_that_would_go_sideways() {
    let look = |scene: &Scene| Tree {
        landscape: scene.fingers.len() >= 2,
        ..rows(scene, ROWS).page.0
    };
    let mut stage = Stage::iphone(look).await;
    let until = json!({"show": "below", "until": label("Row 60")});
    let error = scroll(&mut stage, until).await.unwrap_err();
    assert_eq!(error.code, "PHONE_NOT_READY");
    let begin = "Scrolled 2 times, and stopped before the next finger. ";
    assert!(error.message.starts_with(begin), "{}", error.message);
    assert!(error.message.contains("it was turned"), "{error:?}");
    assert_eq!(stage.phone.fingers().len(), 2);
}

// What changes by itself

#[tokio::test(start_paused = true)]
async fn a_clock_stays_known_over_a_scroll() {
    let below = json!({"show": "below"});
    let until = json!({"show": "below", "until": label("Row 40")});
    for (args, row) in [(below, "Row 15"), (until, "Row 40")] {
        let mut stage = Stage::showing(|scene| with_clock(scene, ROWS)).await;
        let kit = &mut stage.kit;
        tools::run("observe", json!({}), kit).await.unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        let done = tools::run("scroll", args, kit).await.unwrap();
        assert_eq!(done.ok["changed"], true);
        // This does nothing.
        let tapped = tools::run("tap_text", json!({ "text": row }), kit).await;
        let tapped = tapped.unwrap();
        assert_eq!(tapped.ok["changed"], false, "{}", tapped.text);
        assert!(tapped.text.contains("also changes by itself"), "{tapped:?}");
    }
}

/// A row for each name, and each row has the same button.
fn people(scene: &Scene) -> Tree {
    let mut list = List::new(LIST);
    let scrolled = scene.down(length(40));
    for row in 0..40 {
        let top = LIST.1 + ROW * f64::from(row) - scrolled;
        if top >= LIST.1 && top + ROW <= LIST.3 {
            let line = list.page.add(
                Some(list.list),
                node(Role::Cell, "", Area(0.0, top, 1.0, top + ROW)),
            );
            let name = match row {
                21 => "Anna".into(),
                22 => "Bert".into(),
                _ => format!("Nobody {row}"),
            };
            let name = node(Role::Text, &name, Area(0.05, top, 0.4, top + ROW));
            list.page.add(Some(line), name);
            if row == 21 || row == 22 {
                let area = Area(0.7, top + 0.01, 0.9, top + 0.07);
                list.page.add(Some(line), button("Follow", area));
            }
        }
    }
    list.page.0
}

#[tokio::test(start_paused = true)]
async fn of_several_that_fit_it_says_where_each_of_them_is() {
    let mut stage = Stage::showing(people).await;
    let until = json!({"show": "below", "until": label("Follow")});
    let done = scroll(&mut stage, until).await.unwrap();
    let lines: Vec<&str> = done.text.lines().collect();
    let id = done.ok["observation_id"].as_str().unwrap();
    assert!(lines[0].starts_with("Scrolled "), "{}", done.text);
    assert!(lines[0].contains("“Follow”") && lines[0].contains(id));
    assert!(lines[1].contains("button “Follow” (0.8, "), "{}", lines[1]);
    assert!(lines[1].ends_with("next to “Anna”"), "{}", lines[1]);
    assert!(lines[2].ends_with("next to “Bert”"), "{}", lines[2]);
    assert_eq!(done.ok["candidates"].as_array().unwrap().len(), 2);
    // Its refs are good for the next call.
    let reference = lines[2].split(' ').next().unwrap();
    let second = Target::parse(&json!({"observation_id": id, "ref": reference})).unwrap();
    let before = look::before(&stage.kit, &[&second]).await.unwrap();
    let hit = look::aim(&stage.kit, &before, &second).unwrap();
    assert!(lines[2].contains(&words::point(hit.at)), "{}", lines[2]);
}

/// Five tabs with gaps between them, on a bar that does not react.
fn with_tab_bar(scene: &Scene) -> Tree {
    with_tab_bar_over(scene, length(ROWS) - 0.1)
}

fn with_tab_bar_over(scene: &Scene, length: f64) -> Tree {
    let whole = Area(0.0, 0.0, 1.0, 1.0);
    let mut list = List::rows(whole, ROWS, ROW, scene.down(length));
    let bar = list.page.top(Node {
        label: "Tab Bar".into(),
        ..node(Role::Other, "", Area(0.0, 0.9, 1.0, 1.0))
    });
    for tab in 0..5 {
        let left = 0.2 * f64::from(tab);
        let area = Area(left, 0.91, left + 0.08, 0.95);
        let tab = Node {
            role: Role::Tab,
            ..button(&format!("Tab {tab}"), area)
        };
        list.page.add(Some(bar), tab);
    }
    list.page.0
}

#[tokio::test(start_paused = true)]
async fn a_target_under_a_bar_is_brought_out() {
    let mut stage = Stage::showing(with_tab_bar).await;
    // From 0.88 to 0.96, and the middle is under the bar between two tabs.
    let until = json!({"show": "below", "until": label("Row 12")});
    let done = scroll(&mut stage, until).await.unwrap();
    let y = done.ok["found"]["at"][1].as_f64().unwrap();
    assert!((0.06..0.9).contains(&y), "{y}");
    let fingers = stage.phone.fingers();
    assert_eq!(fingers.len(), 1);
    assert!(fingers[0].0.1 < 0.9, "the finger does not start on the bar");

    // The bar itself is no obstacle to its own tabs.
    let until = json!({"show": "below", "until": label("Tab 3")});
    let done = scroll(&mut stage, until).await.unwrap();
    assert_eq!(done.ok["sent"], false);
}

#[tokio::test(start_paused = true)]
async fn a_target_that_only_begins_to_show_is_brought_in() {
    // Of row 11 there is 0.02, and then the end.
    let look = |scene: &Scene| {
        let list = Area(0.0, 0.1, 1.0, 0.92);
        List::rows(list, 11, ROW, scene.down(0.06)).page.0
    };
    let mut stage = Stage::showing(look).await;
    let until = json!({"show": "below", "until": label("Row 11")});
    let done = scroll(&mut stage, until).await.unwrap();
    assert_eq!(done.ok["found"]["at"][1], 0.88);

    // Where it cannot get any better, that has to do.
    let look = |_: &Scene| List::rows(Area(0.0, 0.1, 1.0, 0.92), 11, ROW, 0.0).page.0;
    let mut stage = Stage::showing(look).await;
    let until = json!({"show": "below", "until": label("Row 11")});
    let done = scroll(&mut stage, until).await.unwrap();
    assert_eq!(done.ok["found"]["label"], "Row 11");
}

#[tokio::test(start_paused = true)]
async fn a_list_that_loads_more_at_its_end_goes_on() {
    let look = |scene: &Scene| {
        let more = scene.time.as_secs() / 3;
        rows(scene, ROWS.min(12 + 10 * more as usize)).page.0
    };
    let mut stage = Stage::showing(look).await;
    let until = json!({"show": "below", "until": label("Row 31")});
    let done = scroll(&mut stage, until).await;
    // It gets to the end of 12 rows at once, and the next ones come after three seconds.
    assert_eq!(done.unwrap().ok["found"]["label"], "Row 31");
}

#[tokio::test(start_paused = true)]
async fn a_list_without_an_end_is_given_up_in_time() {
    let look = |scene: &Scene| {
        let scrolled = scene.down(f64::INFINITY);
        let first = (scrolled / ROW) as usize;
        let mut list = List::new(LIST);
        for row in first..first + 12 {
            let top = LIST.1 + row as f64 * ROW - scrolled;
            list.put(&format!("Post {row}"), top, ROW);
        }
        list.page.0
    };
    let mut stage = Stage::showing(look).await;
    let began = Instant::now();
    let until = json!({"show": "below", "until": label("Nowhere")});
    let error = scroll(&mut stage, until).await.unwrap_err();
    assert_eq!(error.code, "TIMEOUT");
    assert!(error.message.contains("Call scroll again"), "{error:?}");
    let time = began.elapsed().as_secs_f64();
    assert!((40.0..=50.0).contains(&time), "{time}");
}

/// Close to the edge of the picture a finger would not start to scroll, but it can tap there.
#[tokio::test(start_paused = true)]
async fn a_target_at_the_edge_of_the_picture_counts() {
    let chips = |scene: &Scene| {
        let mut list = List::new(Area(0.0, 0.1, 1.0, 0.25));
        // It starts at its end.
        let back: f64 = scene.fingers.iter().map(|(from, to)| to.0 - from.0).sum();
        let scrolled = (0.6 - back).clamp(0.0, 0.6);
        for (chip, left) in ["All", "Music", "Games", "News", "Live", "Sport"]
            .iter()
            .zip([0.04, 0.17, 0.45, 0.75, 1.05, 1.35])
        {
            let width = if *chip == "All" { 0.11 } else { 0.24 };
            let left = left - scrolled;
            let area = Area(left.max(0.0), 0.12, (left + width).min(1.0), 0.23);
            if !area.is_empty() {
                list.page.add(Some(list.list), button(chip, area));
            }
        }
        list.page.0
    };
    let mut stage = Stage::showing(chips).await;
    let until = json!({"show": "left", "until": label("All")});
    let done = scroll(&mut stage, until).await.unwrap();
    assert_eq!(done.ok["found"]["at"][0], 0.095, "{}", done.text);

    let small = 44.0 / 667.0;
    let look = move |scene: &Scene| {
        let whole = Area(0.0, 0.1, 1.0, 1.0);
        let length = 30.0 * small - 0.9;
        List::rows(whole, 30, small, scene.down(length)).page.0
    };
    let mut stage = Stage::showing(look).await;
    let until = json!({"show": "below", "until": label("Row 30")});
    let done = scroll(&mut stage, until).await.unwrap();
    assert_eq!(done.ok["found"]["at"][1], 0.967, "{}", done.text);
}

/// The phone tells only of the part that is in the picture, so it looks as if it had not moved.
fn terms(scene: &Scene) -> Tree {
    let mut list = List::new(LIST);
    let screens = 2.4 * 0.8;
    let top = LIST.1 - scene.down(screens + ROW - 0.8);
    list.put("You agree to everything", top, screens);
    list.put("Accept", top + screens, ROW);
    list.page.0
}

#[tokio::test(start_paused = true)]
async fn a_text_longer_than_the_screen_does_not_look_like_the_end() {
    let mut stage = Stage::showing(terms).await;
    let done = scroll(&mut stage, json!({"show": "below"})).await.unwrap();
    assert_eq!(done.ok.get("end"), None, "{}", done.text);
    let asks = json!([[0.0, 0.1, 1.0, 0.9]]);
    assert_eq!(done.ok["uncovered"], asks, "the app looks at the picture");
    assert!(!done.text.contains("so this is the end"), "{}", done.text);
    assert_eq!(stage.phone.fingers().len(), 1);

    let mut stage = Stage::showing(terms).await;
    let until = json!({"show": "below", "until": label("Accept")});
    let done = scroll(&mut stage, until).await.unwrap();
    assert_eq!(done.ok["found"]["label"], "Accept");
    assert!(done.text.starts_with("Scrolled "), "{}", done.text);
}

/// Six buttons are in the same place on every page. One finger, one page, however far it goes.
fn videos(scene: &Scene, in_one: bool) -> Tree {
    let mut list = List::new(LIST);
    let ways = scene.fingers.iter().map(|(from, to)| from.1 - to.1);
    let page = ways.map(|way| way.signum() * f64::from(way.abs() > 0.2));
    let page = page.fold(0.0, |at: f64, one| (at + one).clamp(0.0, 4.0)) as usize;
    let whole = list.page.add(Some(list.list), node(Role::Other, "", LIST));
    for (line, name) in ["Like", "Dislike", "Comments", "Share", "Remix", "Subscribe"]
        .iter()
        .enumerate()
    {
        let top = 0.3 + 0.08 * line as f64;
        list.page
            .add(Some(whole), button(name, Area(0.85, top, 0.98, top + 0.06)));
    }
    let (author, title) = [
        ("anna", "My cat"),
        ("bert", "Pasta"),
        ("cleo", "Surfing"),
        ("dora", "Piano"),
        ("emil", "Chess"),
    ][page];
    let about = Area(0.03, 0.78, 0.6, 0.88);
    let around = match in_one {
        true => list.page.add(Some(whole), node(Role::Other, "", about)),
        false => whole,
    };
    for (text, top) in [(author, 0.78), (title, 0.83)] {
        let area = Area(0.03, top, 0.6, top + 0.04);
        list.page.add(Some(around), node(Role::Text, text, area));
    }
    list.page.0
}

#[tokio::test(start_paused = true)]
async fn pages_that_look_alike_go_by_one_at_a_time() {
    for in_one in [false, true] {
        let look = move |scene: &Scene| videos(scene, in_one);
        let mut stage = Stage::showing(look).await;
        let done = scroll(&mut stage, json!({"show": "below"})).await.unwrap();
        assert_eq!(stage.phone.fingers().len(), 1, "none is skipped");
        assert_eq!(done.ok["changed"], true);
        assert_ne!(done.ok["end"], true, "{}", done.text);
        assert!(!done.text.contains("Nothing moved"), "{}", done.text);
        assert!(done.text.contains("“Pasta”"), "{}", done.text);

        let until = json!({"show": "below", "until": label("Chess")});
        let done = scroll(&mut stage, until).await.unwrap();
        assert_eq!(done.ok["found"]["label"], "Chess");
        assert_eq!(stage.phone.fingers().len(), 4);

        // The last one. No control says what is in the middle, so the picture decides.
        let done = scroll(&mut stage, json!({"show": "below"})).await.unwrap();
        assert_eq!(done.ok["changed"], false, "{}", done.text);
        assert!(done.ok["uncovered"].is_array(), "{}", done.text);
    }
}

#[tokio::test(start_paused = true)]
async fn a_banner_that_changes_by_itself_does_not_keep_it_going() {
    let look = |scene: &Scene| {
        let mut tree = rows(scene, 12).page.0;
        let banner = tree.nodes.iter().position(|node| node.label == "Row 11");
        if let Some(banner) = banner {
            let shown = ["Sale", "New arrivals", "Free delivery"];
            tree.nodes[banner].label = shown[scene.time.as_secs() as usize / 4 % 3].into();
        }
        tree
    };
    let mut stage = Stage::showing(look).await;
    let until = json!({"show": "below", "until": label("Nowhere")});
    let error = scroll(&mut stage, until).await.unwrap_err();
    assert_eq!(error.code, "NOT_FOUND", "{}", error.message);
    assert!(stage.phone.fingers().len() < 10);
}

/// A finger that goes sideways over a mail removes it.
#[tokio::test(start_paused = true)]
async fn it_does_not_go_sideways_over_the_rows_of_a_list() {
    for wrapped in [false, true] {
        let look = move |_: &Scene| {
            let mut list = List::rows(LIST, 10, ROW, 0.0);
            // As an iPhone tells it.
            let bar = Area(0.92, 0.1, 1.0, 0.9);
            let bar = node(Role::Other, "Vertical scroll bar, 1 page", bar);
            list.page.add(Some(list.list), bar);
            if wrapped {
                list.page.0.nodes[list.list].scrollable = false;
                let around = Node {
                    scrollable: true,
                    ..node(Role::Other, "", LIST)
                };
                list.page.0.nodes.insert(list.list, around);
                for node in &mut list.page.0.nodes[list.list + 1..] {
                    node.parent = Some(node.parent.map_or(list.list, |parent| parent + 1));
                }
            }
            list.page.0
        };
        for show in ["left", "right"] {
            for args in [
                json!({"show": show}),
                json!({"show": show, "until": label("Archive")}),
            ] {
                let mut stage = Stage::showing(look).await;
                let error = scroll(&mut stage, args).await.unwrap_err();
                assert_eq!(error.code, "NOT_FOUND");
                assert!(error.message.contains("Use swipe"), "{}", error.message);
                assert!(stage.phone.fingers().is_empty(), "{show}, {wrapped}");
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_page_that_stands_alone_can_go_sideways() {
    let look = |scene: &Scene| {
        let mut list = List::new(LIST);
        let page = list.page.add(Some(list.list), node(Role::Other, "", LIST));
        let shown = scene.right(2.0 * 0.6) / 0.6;
        let (title, about) = [
            ("Welcome", "It is free"),
            ("Your photos", "They stay here"),
            ("Ready", "Have fun"),
        ][shown.round() as usize];
        for (text, top) in [(title, 0.3), (about, 0.5)] {
            let area = Area(0.1, top, 0.9, top + 0.1);
            list.page.add(Some(page), node(Role::Text, text, area));
        }
        list.page.add(Some(page), button("Next", row(0.7)));
        list.page.0
    };
    let mut stage = Stage::showing(look).await;
    let until = json!({"show": "right", "until": label("Ready")});
    let done = scroll(&mut stage, until).await.unwrap();
    assert_eq!(done.ok["found"]["label"], "Ready");
    assert_eq!(stage.phone.fingers().len(), 2);
}

/// They snap, one card for one finger.
#[tokio::test(start_paused = true)]
async fn cards_that_go_one_by_one_are_not_at_their_end() {
    let look = |scene: &Scene| {
        let ways = scene.fingers.iter().map(|(from, to)| from.0 - to.0);
        let moved: f64 = ways.map(|way| f64::from(way > 0.1)).sum();
        cards(0.32 * moved.min(17.0), 0.3)
    };
    let mut stage = Stage::showing(look).await;
    let done = scroll(&mut stage, json!({"show": "right"})).await.unwrap();
    assert_eq!(done.ok["changed"], true);
    assert_eq!(done.ok.get("end"), None, "{}", done.text);
    assert!(!done.text.contains("to the end"), "{}", done.text);
    assert_eq!(stage.phone.fingers().len(), 1);
    let until = json!({"show": "right", "until": label("Card 12")});
    let done = scroll(&mut stage, until).await.unwrap();
    assert_eq!(done.ok["found"]["label"], "Card 12");
}

/// Pictures that nobody has given a name.
#[tokio::test(start_paused = true)]
async fn a_gallery_scrolls_too() {
    let look = |scene: &Scene| {
        let mut list = List::new(LIST);
        for line in 0..10 {
            let top = 0.1 + 0.3 * f64::from(line) - scene.down(2.2);
            let seen = Area(0.0, top.max(0.1), 1.0, (top + 0.28).min(0.9));
            if !seen.is_empty() {
                list.page.add(Some(list.list), node(Role::Image, "", seen));
            }
        }
        list.page.0
    };
    let mut stage = Stage::showing(look).await;
    let done = scroll(&mut stage, json!({"show": "below"})).await.unwrap();
    assert_eq!(done.ok["changed"], true, "{}", done.text);
    assert_eq!(done.ok["end"], false, "{}", done.text);
    assert!(!done.text.contains("changed"), "{}", done.text);
}

fn under_a_dialog(mut list: List) -> Tree {
    let card = Area(0.1, 0.35, 0.9, 0.7);
    let card = list.page.top(node(Role::Other, "", card));
    for (text, top) in [("Rate this app?", 0.4), ("Not now", 0.6)] {
        let area = Area(0.35, top, 0.65, top + 0.06);
        list.page.add(Some(card), button(text, area));
    }
    list.page.0
}

fn rows_from(first: usize, count: usize) -> List {
    let mut list = List::new(LIST);
    for row in 0..count {
        list.put(&format!("Row {}", first + row), 0.1 + row as f64 * ROW, ROW);
    }
    list
}

#[tokio::test(start_paused = true)]
async fn a_dialog_over_the_list_is_not_its_end() {
    let look = |_: &Scene| under_a_dialog(List::rows(LIST, ROWS, ROW, 0.0));
    let mut stage = Stage::showing(look).await;
    let done = scroll(&mut stage, json!({"show": "below"})).await.unwrap();
    assert_eq!(done.ok["changed"], false);
    assert_eq!(done.ok.get("end"), None, "{}", done.text);
    assert!(done.text.contains("“Rate this app?” lies over"), "{done:?}");

    let until = json!({"show": "below", "until": label("Row 40")});
    let error = scroll(&mut stage, until).await.unwrap_err();
    assert_eq!(error.code, "NOT_FOUND");
    for part in ["“Rate this app?” lies over", "Close it first", "“Row 40”"] {
        assert!(error.message.contains(part), "{}", error.message);
    }
    assert!(!error.message.contains("the other way"), "{error:?}");
}

/// A round button in a corner is always there.
#[tokio::test(start_paused = true)]
async fn a_button_over_the_list_does_not_hide_its_end() {
    for left in [0.4, 0.8] {
        let look = move |scene: &Scene| {
            let mut list = rows(scene, 12);
            let area = Area(left, 0.7, left + 0.15, 0.78);
            list.page.top(button("New message", area));
            list.page.0
        };
        let mut stage = Stage::showing(look).await;
        scroll(&mut stage, json!({"show": "below"})).await.unwrap();
        let done = scroll(&mut stage, json!({"show": "below"})).await.unwrap();
        assert_eq!(done.ok["end"], true, "{left}: {}", done.text);
    }
}

/// Something in the middle takes the finger for itself.
fn around_a_map(scene: &Scene) -> Tree {
    let around = scene.fingers.iter().filter(|(from, _)| from.0 < 0.4);
    let scene = Scene {
        fingers: around.copied().collect(),
        ..*scene
    };
    rows(&scene, ROWS).page.0
}

#[tokio::test(start_paused = true)]
async fn without_the_time_for_a_second_finger_nobody_knows_the_end() {
    let mut stage = Stage::showing(around_a_map).await;
    stage.kit.until = Instant::now() + Duration::from_secs(4);
    let until = json!({"show": "below", "until": label("Row 40")});
    let error = scroll(&mut stage, until).await.unwrap_err();
    assert_eq!(error.code, "TIMEOUT", "{}", error.message);
    assert!(error.message.contains("Call scroll again"), "{error:?}");
    assert!(!error.message.contains("the other way"), "{error:?}");
    assert_eq!(stage.phone.fingers().len(), 1);

    let mut stage = Stage::showing(around_a_map).await;
    stage.kit.until = Instant::now() + Duration::from_secs(4);
    let done = scroll(&mut stage, json!({"show": "below"})).await.unwrap();
    assert_eq!(done.ok.get("end"), None, "{}", done.text);
}

/// The other end gives up after 60 s, and then nobody hears the answer.
#[tokio::test(start_paused = true)]
async fn a_slow_phone_gets_no_more_time() {
    for (seconds, codes) in [
        (6, &["TIMEOUT"][..]),
        (22, &["TIMEOUT"][..]),
        (28, &["TIMEOUT", "UNKNOWN_OUTCOME"][..]),
        (300, &["APP_NOT_RESPONDING"][..]),
    ] {
        let look = |scene: &Scene| Ok(rows(scene, ROWS).page.0);
        let mut stage = Stage::new(Duration::from_secs(seconds), look).await;
        let began = Instant::now();
        let until = json!({"show": "below", "until": label("Nope")});
        let error = scroll(&mut stage, until).await.unwrap_err();
        let time = began.elapsed().as_secs_f64();
        assert!(time < 55.0, "{seconds}: {time}");
        assert!(codes.contains(&&*error.code), "{seconds}: {error:?}");
    }
    // It answers at first, and hangs after the second finger.
    let look = |scene: &Scene| match scene.fingers.len() {
        0 | 1 => Ok(rows(scene, ROWS).page.0),
        _ => panic!("nobody gets to see this"),
    };
    let hangs = |scene: &Scene| scene.fingers.len() > 1;
    let mut stage = Stage::hanging(hangs, look).await;
    let began = Instant::now();
    let until = json!({"show": "below", "until": label("Nope")});
    let error = scroll(&mut stage, until).await.unwrap_err();
    assert_eq!(error.code, "UNKNOWN_OUTCOME");
    assert!(began.elapsed().as_secs_f64() < 55.0);
}

/// One post fills the list, so nothing of the last one stays.
#[tokio::test(start_paused = true)]
async fn pages_without_anything_in_common_have_moved() {
    let look = |scene: &Scene| {
        let mut list = List::new(LIST);
        let page = scene.down(3.0 * 0.8) / 0.8;
        list.put(
            ["Anna", "Bert", "Cleo", "Dora"][page.round() as usize],
            0.1,
            0.8,
        );
        list.page.0
    };
    let mut stage = Stage::showing(look).await;
    let until = json!({"show": "below", "until": label("Dora")});
    let done = scroll(&mut stage, until).await.unwrap();
    assert_eq!(done.ok["found"]["label"], "Dora");
}

#[tokio::test(start_paused = true)]
async fn a_row_of_cards_is_scrolled_sideways() {
    let look = |scene: &Scene| {
        let mut list = List::rows(LIST, 5, ROW, 0.0);
        let shelf = Node {
            scrollable: true,
            ..node(Role::Other, "", Area(0.0, 0.6, 1.0, 0.8))
        };
        let shelf = list.page.add(Some(list.list), shelf);
        for card in 0..10 {
            let left = 0.4 * f64::from(card) - scene.right(10.0 * 0.4 - 1.0);
            let area = Area(left.max(0.0), 0.6, (left + 0.35).min(1.0), 0.8);
            if !area.is_empty() {
                let card = button(&format!("Card {card}"), area);
                list.page.add(Some(shelf), card);
            }
        }
        list.page.0
    };
    let mut stage = Stage::showing(look).await;
    let until = json!({"show": "right", "until": label("Card 9")});
    let done = scroll(&mut stage, until).await.unwrap();
    assert_eq!(done.ok["found"]["label"], "Card 9");
    let fingers = stage.phone.fingers();
    assert!(
        fingers
            .iter()
            .all(|(from, to)| from.1 == 0.7 && to.1 == 0.7)
    );
    let until = json!({"show": "right", "until": label("Card 0")});
    let error = scroll(&mut stage, until).await.unwrap_err();
    assert!(error.message.contains("show set to left"), "{error:?}");
}

#[tokio::test(start_paused = true)]
async fn something_in_the_middle_that_takes_the_finger_is_not_the_end() {
    let mut stage = Stage::showing(around_a_map).await;
    let done = scroll(&mut stage, json!({"show": "below"})).await.unwrap();
    assert_eq!(done.ok["end"], false);
    assert_eq!(stage.phone.fingers().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn where_nothing_scrolls_no_finger_goes_down() {
    let look = |_: &Scene| {
        let mut page = crate::agent::sample::Page::new();
        page.button("OK", 0.5);
        page.0
    };
    let mut stage = Stage::showing(look).await;
    for args in [
        json!({"show": "below"}),
        json!({"show": "below", "until": label("Cancel")}),
    ] {
        let error = scroll(&mut stage, args).await.unwrap_err();
        assert_eq!(error.code, "NOT_FOUND");
        assert!(error.message.contains("Use swipe"), "{error:?}");
    }
    assert!(stage.phone.fingers().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_map_is_left_to_the_picture() {
    let look = |_: &Scene| List::new(LIST).page.0;
    let mut stage = Stage::showing(look).await;
    let done = scroll(&mut stage, json!({"show": "below"})).await.unwrap();
    assert_eq!(done.ok["changed"], false);
    assert_eq!(done.ok.get("end"), None, "nobody knows");
    assert!(!done.ok["uncovered"].as_array().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_app_that_closes_meanwhile_is_told() {
    let look = |scene: &Scene| {
        let mut tree = rows(scene, ROWS).page.0;
        if !scene.fingers.is_empty() {
            (tree.app, tree.nodes) = (None, Vec::new());
        }
        tree
    };
    let mut stage = Stage::showing(look).await;
    let done = scroll(&mut stage, json!({"show": "below"})).await.unwrap();
    assert_eq!(
        done.ok["what"],
        json!(["Settings is not in front any more"])
    );
    assert_eq!(done.ok["end"], false, "{}", done.text);

    let mut stage = Stage::showing(look).await;
    let until = json!({"show": "below", "until": label("Row 40")});
    let error = scroll(&mut stage, until).await.unwrap_err();
    assert_eq!(error.code, "NOT_FOUND");
    assert!(error.message.contains("The home screen"), "{error:?}");
    assert_eq!(stage.phone.fingers().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_phone_that_is_lost_after_a_finger_leaves_the_outcome_open() {
    let slow = Duration::from_millis(10);
    let look = |scene: &Scene| match scene.fingers.len() {
        0 | 1 => Ok(rows(scene, ROWS).page.0),
        _ => Err(EyesError::NotConnected),
    };
    let mut stage = Stage::new(slow, look).await;
    let until = json!({"show": "below", "until": label("Row 40")});
    let error = scroll(&mut stage, until).await.unwrap_err();
    assert_eq!(error.code, "UNKNOWN_OUTCOME");

    let mut stage = Stage::new(slow, |_| Err(EyesError::NotConnected)).await;
    let error = scroll(&mut stage, json!({"show": "below"}))
        .await
        .unwrap_err();
    assert_eq!(error.code, "PHONE_NOT_READY", "nothing was sent");
}

#[tokio::test(start_paused = true)]
async fn a_ref_can_be_looked_for_and_a_point_cannot() {
    let look = |scene: &Scene| {
        let mut list = rows(scene, ROWS);
        list.page.0.nodes[0].label = format!("Page {}", scene.fingers.len());
        list.page.top(button("Edit", row(0.92)));
        list.page
            .top(field("Search", "", Area(0.6, 0.0, 1.0, 0.05)));
        list.page.0
    };
    let mut stage = Stage::showing(look).await;
    let seen = look::read(&stage.kit).await.unwrap();
    let shown = look::show(&stage.kit, &seen);
    let elements = shown.ok["elements"].as_array().unwrap();
    let row = elements.iter().find(|one| one["label"] == "Row 1").unwrap();
    let id = &shown.ok["observation_id"];
    scroll(&mut stage, json!({"show": "below"})).await.unwrap();
    let back = json!({"observation_id": id, "ref": row["ref"]});
    let done = scroll(&mut stage, json!({"show": "above", "until": back})).await;
    let done = done.unwrap();
    assert_eq!(done.ok["changed"], true);
    // The old ref is worth nothing by now, so say what it is and where.
    assert_eq!(done.ok["found"]["label"], "Row 1");
    assert_eq!(done.ok["found"]["at"], json!([0.5, 0.14]));
    let there = "“Row 1” (cell) is on the screen, at (0.5, 0.14).";
    assert!(done.text.ends_with(there), "{}", done.text);

    let fingers = stage.phone.fingers().len();
    let point = json!({"observation_id": id, "x": 0.5, "y": 0.5});
    let error = scroll(&mut stage, json!({"show": "above", "until": point})).await;
    assert_eq!(error.unwrap_err().code, "INVALID_ARGUMENT");
    for args in [
        json!({}),
        json!({"show": "down"}),
        json!({"show": "below", "until": {}}),
    ] {
        let error = scroll(&mut stage, args).await.unwrap_err();
        assert_eq!(error.code, "INVALID_ARGUMENT");
    }
    assert_eq!(stage.phone.fingers().len(), fingers);
}
