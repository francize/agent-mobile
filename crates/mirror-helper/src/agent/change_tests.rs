use mirror_input::{Area, Node, Role, Tree};
use serde_json::json;

use super::super::find::{self, Target};
use super::super::observe::Observations;
use super::super::sample::*;
use super::*;

fn hit(tree: &Tree, label: &str) -> Hit {
    let target = Target::parse(&json!(label)).unwrap();
    find::aim(&mut Observations::default(), tree, &target).unwrap()
}

/// What a tap on `label` did.
fn after(before: &Page, label: &str, act: impl FnOnce(&mut Tree)) -> Change {
    let mut now = before.0.clone();
    act(&mut now);
    between(&before.0, &now, Some(&hit(&before.0, label)), None)
}

fn counter() -> Page {
    let mut page = Page::new();
    page.text("Count 5", 0.1);
    page.button("Add", 0.3);
    page
}

/// A page that covers the whole picture, with a stopwatch on it.
fn stopwatch(time: &str) -> Page {
    let mut page = Page::new();
    page.text(time, 0.1);
    page.button("Lap", 0.3);
    page
}

#[test]
fn a_text_became_another() {
    let page = counter();
    let change = after(&page, "Add", |now| now.nodes[0].label = "Count 6".into());
    assert!(change.changed);
    assert_eq!(change.what, ["“Count 5” became “Count 6”"]);

    let mut page = Page::new();
    page.text("数 5", 0.1);
    page.button("加", 0.3);
    let change = after(&page, "加", |now| now.nodes[0].label = "数 6".into());
    assert_eq!(change.what, ["“数 5” became “数 6”"]);
}

#[test]
fn a_switch_gives_its_new_state_and_comes_first() {
    let mut page = Page::new();
    page.text("Bluetooth is off", 0.1);
    let line = page.switch_row("Bluetooth", "Off", false, 0.3);
    let change = after(&page, "Bluetooth", |now| {
        now.nodes[0].label = "Bluetooth is on".into();
        now.nodes[line + 2].label = "On".into();
        now.nodes[line + 3].checked = Some(true);
    });
    assert_eq!(
        change.what,
        [
            "“Bluetooth” is on",
            "“Bluetooth”: “Off” became “On”",
            "“Bluetooth is off” became “Bluetooth is on”",
        ]
    );
    assert_eq!(change.state, Some("on"));
}

#[test]
fn a_tab_is_selected() {
    let mut page = Page::new();
    for (label, left, on) in [("Home", 0.0, true), ("Profile", 0.5, false)] {
        page.top(Node {
            checked: Some(on),
            role: Role::Tab,
            ..button(label, Area(left, 0.9, left + 0.5, 1.0))
        });
    }
    let change = after(&page, "Profile", |now| {
        now.nodes[0].checked = Some(false);
        now.nodes[1].checked = Some(true);
    });
    assert_eq!(
        change.what,
        ["“Profile” is selected", "“Home” is not selected"]
    );
}

#[test]
fn nothing_happened() {
    let page = counter();
    let change = after(&page, "Add", |now| {
        for node in &mut now.nodes {
            node.key.reading += 1;
        }
    });
    assert_eq!((change.changed, change.what.len()), (false, 0));
    // The rest of this page is empty, so a picture may know more.
    assert!(!change.uncovered.is_empty());
}

#[test]
fn the_areas_are_only_given_when_the_tree_has_no_answer() {
    let page = counter();
    let change = after(&page, "Add", |now| now.nodes[0].label = "Count 6".into());
    assert!(change.uncovered.is_empty());

    let mut full = Page::new();
    for line in 0..16 {
        full.button(&line.to_string(), line as f64 * 0.0625);
    }
    let change = after(&full, "3", |_| ());
    assert!(!change.changed && change.uncovered.is_empty());
}

#[test]
fn something_came_and_something_went() {
    let mut page = Page::new();
    page.text("Loading", 0.1);
    page.button("Save", 0.3);
    let change = after(&page, "Save", |now| {
        now.nodes[0] = node(Role::Text, "Saved", row(0.6));
    });
    assert_eq!(change.what, ["“Saved” appeared", "“Loading” is gone"]);
}

#[test]
fn a_new_row_on_top_is_only_a_new_row() {
    let mut before = Page::new();
    for line in 0..8 {
        before.switch_row(&format!("Item {line}"), "Note", false, line as f64 * 0.1);
    }
    let mut now = Page::new();
    now.switch_row("New item", "Note", false, 0.0);
    for line in 0..8 {
        let top = (line + 1) as f64 * 0.1;
        now.switch_row(&format!("Item {line}"), "Note", false, top);
    }
    let change = between(&before.0, &now.0, None, None);
    assert_eq!(
        change.what,
        ["“New item, Note” appeared", "8 controls moved down"]
    );
}

#[test]
fn one_of_several_rows_with_the_same_text() {
    let mut page = Page::new();
    for title in 0..5 {
        page.switch_row("Alarm", "Every day", false, title as f64 * 0.1);
    }
    let mut now = page.0.clone();
    now.nodes[2 * 4 + 3].checked = Some(true);
    let change = between(&page.0, &now, None, None);
    assert_eq!(change.what, ["“Alarm” is on"]);
}

#[test]
fn a_list_that_was_scrolled() {
    let rows = |first: usize, offset: f64| {
        let mut page = Page::new();
        for line in 0..10 {
            let label = format!("Row {}", first + line);
            page.button(&label, line as f64 * 0.1 + offset);
        }
        page.0
    };
    let change = between(&rows(0, 0.0), &rows(3, 0.02), None, None);
    assert!(change.changed);
    assert!(
        change.what.contains(&"7 controls moved up".into()),
        "{:?}",
        change.what
    );
    assert!(change.what.contains(&"“Row 12” appeared".into()));
    assert!(change.what.contains(&"“Row 0” is gone".into()));
    assert!(!change.what.iter().any(|line| line.contains("became")));

    // By a whole page: other rows, not rows with another text.
    let change = between(&rows(0, 0.0), &rows(10, 0.0), None, None);
    assert_eq!((change.what.len(), change.more), (10, 10));
    assert!(change.what.iter().all(|line| line.ends_with("appeared")));
}

#[test]
fn what_leaves_the_picture_is_gone() {
    // An iPhone also tells about rows that are outside.
    let mut page = Page::new();
    page.button("First", 0.0);
    page.button("Last", 1.02);
    let mut now = page.0.clone();
    for node in &mut now.nodes {
        node.area.1 -= 0.1;
        node.area.3 -= 0.1;
    }
    let change = between(&page.0, &now, None, None);
    assert_eq!(change.what, ["“Last” appeared", "“First” is gone"]);
}

#[test]
fn an_app_opened_or_closed() {
    let page = counter();
    let mut other = Page::new();
    other.text("Inbox", 0.1);
    other.0.app = Some(app("Mail"));
    let change = between(&page.0, &other.0, None, None);
    assert_eq!(
        (change.changed, change.what),
        (true, vec!["Mail opened".into()])
    );

    let mut home = Page::new();
    home.button("Phone", 0.9);
    home.0.app = None;
    let change = between(&page.0, &home.0, None, None);
    assert_eq!(change.what, ["Settings is not in front any more"]);
    let change = between(&home.0, &page.0, None, None);
    assert_eq!(change.what, ["Settings opened"]);
}

#[test]
fn an_app_without_a_name_goes_by_its_id() {
    let page = counter();
    let mut other = page.0.clone();
    other.app = Some(mirror_input::FrontApp {
        name: String::new(),
        id: "com.example.nameless".into(),
    });
    let change = between(&page.0, &other, None, None);
    assert_eq!(change.what, ["com.example.nameless opened"]);
}

#[test]
fn a_clock_alone_is_no_effect() {
    let (earlier, before, now) = (stopwatch("0:05"), stopwatch("0:06"), stopwatch("0:07"));
    let lap = hit(&before.0, "Lap");
    let change = between(&before.0, &now.0, Some(&lap), Some(&earlier.0));
    assert!(!change.changed);
    assert_eq!(
        change.what,
        ["“0:06” became “0:07”, which also changes by itself"]
    );
    assert!(!change.uncovered.is_empty());

    // The effect is told first, and it counts.
    let mut now = now;
    now.text("Lap 1", 0.5);
    let change = between(&before.0, &now.0, Some(&lap), Some(&earlier.0));
    assert!(change.changed);
    assert_eq!(change.what[0], "“Lap 1” appeared");
    assert_eq!(change.what.len(), 2);

    // Nobody saw it tick before: then it may be an effect.
    let now = stopwatch("0:07");
    let change = between(&before.0, &now.0, Some(&lap), None);
    assert!(change.changed);
}

#[test]
fn a_progress_that_moves_by_itself() {
    let page = |value: &str| {
        let mut page = Page::new();
        page.top(Node {
            value: Some(value.into()),
            ..node(Role::Progress, "Download", row(0.1))
        });
        page.button("Pause", 0.3);
        page
    };
    let (earlier, before, now) = (page("10%"), page("20%"), page("30%"));
    let change = between(&before.0, &now.0, None, Some(&earlier.0));
    assert!(!change.changed);
    let mut now = now.0;
    now.nodes[1].label = "Resume".into();
    let change = between(&before.0, &now, None, Some(&earlier.0));
    assert!(change.changed);
    assert_eq!(change.what[0], "“Pause” became “Resume”");
}

#[test]
fn a_progress_inside_a_row_is_a_text_of_the_row() {
    let page = |value: &str| {
        let mut page = Page::new();
        let line = page.top(button("", row(0.1)));
        page.add(
            Some(line),
            node(Role::Text, "Download", part(0.1, 0.1, 0.4)),
        );
        page.add(
            Some(line),
            Node {
                value: Some(value.into()),
                ..node(Role::Progress, "", part(0.1, 0.5, 0.9))
            },
        );
        page.0
    };
    let change = between(&page("40%"), &page("45%"), None, None);
    assert_eq!(change.what, ["“Download”: “40%” became “45%”"]);
    let change = between(&page("40%"), &page("45%"), None, Some(&page("35%")));
    assert!(!change.changed);
}

#[test]
fn a_label_that_repeats_its_texts_is_told_once() {
    // As an iPhone gives buttons and rows.
    let page = |count: &str, net: &str| {
        let mut page = Page::new();
        let add = page.top(button(count, row(0.1)));
        page.add(Some(add), node(Role::Text, count, part(0.1, 0.4, 0.6)));
        let line = page.top(button(&format!("Wi-Fi, {net}"), row(0.3)));
        page.add(Some(line), node(Role::Text, "Wi-Fi", part(0.3, 0.1, 0.3)));
        page.add(Some(line), node(Role::Text, net, part(0.3, 0.6, 0.9)));
        page.0
    };
    let change = between(
        &page("Count 5", "Home"),
        &page("Count 6", "Off"),
        None,
        None,
    );
    assert_eq!(
        change.what,
        [
            "“Count 5” became “Count 6”",
            "“Wi-Fi, Home” became “Wi-Fi, Off”"
        ]
    );
}

#[test]
fn other_words_where_numbers_ran_are_an_effect() {
    let page = |text: &str| {
        let mut page = Page::new();
        page.text(text, 0.1);
        page.button("Cancel", 0.3);
        page.0
    };
    let (earlier, before) = (page("9.5 % done"), page("10 % done"));
    let change = between(&before, &page("Cancelled"), None, Some(&earlier));
    assert!(change.changed);
    assert_eq!(change.what, ["“10 % done” became “Cancelled”"]);
    let change = between(&before, &page("11 % done"), None, Some(&earlier));
    assert!(!change.changed);

    // Headlines that take turns have no numbers.
    let (earlier, before) = (page("Rain in the north"), page("Sun in the south"));
    let change = between(&before, &page("Wind"), None, Some(&earlier));
    assert!(!change.changed);
}

#[test]
fn what_moves_by_itself_is_no_effect() {
    let page = |left: f64| {
        let mut page = Page::new();
        page.top(node(
            Role::Text,
            "Breaking news",
            Area(left, 0.1, left + 0.3, 0.2),
        ));
        page.button("Follow", 0.3);
        page.0
    };
    let change = between(&page(0.4), &page(0.3), None, Some(&page(0.5)));
    assert!(!change.changed, "{:?}", change.what);
    let change = between(&page(0.4), &page(0.3), None, None);
    assert_eq!(change.what, ["“Breaking news” moved left"]);
}

#[test]
fn a_clock_in_a_row_does_not_hide_the_switch_of_that_row() {
    let page = |time: &str, on| {
        let mut page = Page::new();
        page.switch_row("Timer", time, on, 0.1);
        page.0
    };
    let (earlier, before) = (page("0:05", true), page("0:06", true));
    let change = between(&before, &page("0:07", true), None, Some(&earlier));
    assert!(!change.changed);
    let change = between(&before, &page("0:07", false), None, Some(&earlier));
    assert!(change.changed);
    assert_eq!(change.what[0], "“Timer” is off");
}

#[test]
fn a_field_that_was_filled() {
    let mut page = Page::new();
    page.top(field("Email", "", row(0.1)));
    let change = after(&page, "Email", |now| now.nodes[0].focused = true);
    assert_eq!(change.what, ["“Email” is focused"]);

    let mut now = page.0.clone();
    now.nodes[0].value = Some("a@example.com".into());
    let change = between(&page.0, &now, None, None);
    assert_eq!(change.what, ["“Email” says “a@example.com”"]);
    let change = between(&now, &page.0, None, None);
    assert_eq!(change.what, ["“Email” is empty"]);
    let mut other = now.clone();
    other.nodes[0].value = Some("b@example.com".into());
    let change = between(&now, &other, None, None);
    assert_eq!(change.what, ["“Email” says “b@example.com”"]);
}

#[test]
fn a_password_is_never_told() {
    let mut page = Page::new();
    page.top(Node {
        password: true,
        ..field("Password", "", row(0.1))
    });
    let mut now = page.0.clone();
    now.nodes[0].value = Some("hunter2".into());
    let change = between(&page.0, &now, None, None);
    assert!(
        !change.what.concat().contains("hunter2"),
        "{:?}",
        change.what
    );
}

#[test]
fn the_keyboard_is_told_once() {
    let mut page = Page::new();
    page.top(field("Name", "", row(0.1)));
    let mut open = page.0.clone();
    open.nodes[0].focused = true;
    let mut with_keys = Page(open);
    let keys = with_keys.top(node(Role::Keyboard, "", Area(0.0, 0.6, 1.0, 1.0)));
    for (index, key) in ["q", "w", "e"].into_iter().enumerate() {
        let left = index as f64 * 0.1;
        with_keys.add(Some(keys), button(key, part(0.6, left, left + 0.1)));
    }
    let change = between(&page.0, &with_keys.0, None, None);
    assert_eq!(change.what, ["“Name” is focused", "The keyboard opened"]);
    // Capital letters.
    let mut capitals = with_keys.0.clone();
    for node in &mut capitals.nodes[2..] {
        node.label = node.label.to_uppercase();
    }
    assert!(!between(&with_keys.0, &capitals, None, None).changed);
    let change = between(&with_keys.0, &page.0, None, None);
    assert_eq!(
        change.what,
        ["“Name” is not focused any more", "The keyboard closed"]
    );
}

#[test]
fn a_button_that_can_be_used_now() {
    let mut page = Page::new();
    page.switch_row("I agree", "", false, 0.1);
    let next = page.button("Next", 0.3);
    page.0.nodes[next].enabled = false;
    let change = after(&page, "I agree", |now| {
        now.nodes[2].checked = Some(true);
        now.nodes[next].enabled = true;
    });
    assert_eq!(change.what, ["“I agree” is on", "“Next” is enabled"]);
}

#[test]
fn at_most_ten_and_the_nearest_ones() {
    let mut page = Page::new();
    for line in 0..15 {
        page.switch_row(&format!("Option {line}"), "", false, line as f64 * 0.066);
    }
    let change = after(&page, "Option 7", |now| {
        for node in &mut now.nodes {
            node.checked = node.checked.map(|_| true);
        }
    });
    assert_eq!((change.what.len(), change.more), (10, 5));
    assert_eq!(change.what[0], "“Option 7” is on");
    let second_and_third = &change.what[1..3];
    assert!(second_and_third.contains(&"“Option 6” is on".into()));
    assert!(second_and_third.contains(&"“Option 8” is on".into()));
    assert!(!change.what.contains(&"“Option 14” is on".into()));
}

#[test]
fn the_phone_was_turned() {
    let page = counter();
    let mut now = page.0.clone();
    now.landscape = true;
    now.nodes[1].area = Area(0.2, 0.5, 0.6, 0.7);
    let change = between(&page.0, &now, None, None);
    assert_eq!(change.what, ["The phone is in landscape"]);
    let change = between(&now, &page.0, None, None);
    assert_eq!(change.what, ["The phone is in portrait"]);
}

#[test]
fn half_a_reading_does_not_make_things_come_or_go() {
    let mut page = counter();
    page.button("Reset", 0.5);
    let mut cut = page.0.clone();
    cut.nodes.pop();
    cut.complete = false;
    let change = between(&page.0, &cut, None, None);
    assert!(!change.changed, "{:?}", change.what);
    let change = between(&cut, &page.0, None, None);
    assert!(!change.changed, "{:?}", change.what);
}

#[test]
fn the_result_has_the_shape_of_the_contract() {
    let page = counter();
    let add = hit(&page.0, "Add");
    let change = after(&page, "Add", |now| now.nodes[0].label = "Count 6".into());
    assert_eq!(
        change.result(Some(&add)),
        json!({"sent": true, "hit": {"label": "Add", "role": "button", "at": [0.5, 0.33]},
            "changed": true, "what": ["“Count 5” became “Count 6”"]})
    );
    let change = after(&page, "Add", |_| ());
    let result = change.result(None);
    assert_eq!(result["changed"], false);
    assert_eq!((result.get("hit"), result.get("what")), (None, None));
    assert!(!result["uncovered"].as_array().unwrap().is_empty());
}

#[test]
fn five_thousand_nodes_in_no_time() {
    let before = long(5000);
    let mut few = before.clone();
    for node in few.nodes.iter_mut().step_by(7) {
        node.checked = node.checked.map(|on| !on);
        node.label.push('!');
    }
    let mut all = before.clone();
    for node in &mut all.nodes {
        node.label.push('?');
    }
    let add = hit(&before, "Setting 40");
    for now in [&before, &few, &all] {
        let took = quickest(|| drop(between(&before, now, Some(&add), Some(&before))));
        assert!(took < LIMIT, "{took:?}");
    }
}

#[test]
fn another_page_that_could_not_be_read_to_its_end() {
    let page = |name: &str| {
        let mut page = Page::new();
        for line in 0..12 {
            page.button(&format!("{name} {line}"), line as f64 * 0.08);
        }
        page.0.complete = false;
        page
    };
    let change = between(
        &page("News").0,
        &page("Sports").0,
        Some(&hit(&page("News").0, "News 3")),
        None,
    );
    assert!(change.changed);
    assert_eq!(change.what.len(), 1);
    assert!(
        change.what[0].starts_with("Other controls"),
        "{:?}",
        change.what
    );

    let mut before = long(5000);
    before.complete = false;
    let mut now = before.clone();
    for node in &mut now.nodes {
        node.label = node
            .label
            .replace("Setting", "Article")
            .replace("Note", "By");
    }
    assert!(between(&before, &now, None, None).changed);
}

#[test]
fn what_two_cut_readings_can_tell_and_what_not() {
    let page = |labels: &[&str]| cut_off(labels).0;
    // Both got further than this place.
    let change = between(
        &page(&["One", "Loading", "Two"]),
        &page(&["One", "Saved", "Done", "Two"]),
        None,
        None,
    );
    assert!(change.changed);
    assert!(
        change.what.contains(&"“Done” appeared".into()),
        "{:?}",
        change.what
    );

    // One of them only got further than the other, or this is new. A picture can tell.
    let change = between(
        &page(&["One", "Two"]),
        &page(&["One", "Two", "Saved"]),
        None,
        None,
    );
    assert!(!change.changed && change.cut);
    assert_eq!(change.uncovered[0], Area(0.0, 0.16, 1.0, 0.22));
    let change = between(&page(&["One", "Two"]), &page(&["One", "Two"]), None, None);
    assert!(!change.changed && change.cut);
}

#[test]
fn many_things_that_tick() {
    let page = |second: usize, count: usize| {
        let mut page = Page::new();
        page.text("Timers", 0.0);
        for line in 0..count {
            let text = format!("{line}:00:{second:02}");
            page.text(&text, 0.08 + 0.05 * line as f64);
        }
        page.button("Lap", 0.8);
        page.button("Stop", 0.9);
        page
    };
    for count in [1, 4, 5, 8, 14] {
        let (earlier, before) = (page(0, count), page(1, count));
        let mut now = page(2, count);
        let lap = hit(&before.0, "Lap");
        let change = between(&before.0, &now.0, Some(&lap), Some(&earlier.0));
        assert!(!change.changed, "{count}: {:?}", change.what);
        assert_eq!(change.what.len() + change.more, count);
        let alone = |line: &String| line.ends_with("which also changes by itself");
        assert!(change.what.iter().all(alone), "{:?}", change.what);

        now.text("Lap 1", 0.85);
        let change = between(&before.0, &now.0, Some(&lap), Some(&earlier.0));
        assert!(change.changed);
        assert_eq!(change.what[0], "“Lap 1” appeared");
    }
}

#[test]
fn prices_that_tick_in_their_rows() {
    let page = |cents: usize| {
        let mut page = Page::new();
        page.button("Edit", 0.0);
        for line in 0..8 {
            let label = format!("Stock{line}, 100.{:02}", cents + line);
            page.top(node(Role::Cell, &label, row(0.1 + 0.1 * line as f64)));
        }
        page
    };
    let before = page(17);
    let edit = hit(&before.0, "Edit");
    let change = between(&before.0, &page(27).0, Some(&edit), Some(&page(7).0));
    assert!(!change.changed, "{:?}", change.what);

    // The page behind the button has other rows.
    let mut other = Page::new();
    for line in 0..9 {
        other.button(&format!("Remove number {line}"), 0.1 * line as f64);
    }
    let change = between(&before.0, &other.0, Some(&edit), Some(&page(7).0));
    assert!(change.changed);
}

#[test]
fn what_blinks_is_no_effect() {
    let page = |label: Option<&str>| {
        let mut page = counter();
        if let Some(label) = label {
            page.text(label, 0.7);
        }
        page.0
    };
    let (on, off) = (page(Some("REC")), page(None));
    let change = between(&off, &on, None, Some(&on));
    assert!(!change.changed, "{:?}", change.what);
    assert_eq!(
        change.what,
        ["“REC” appeared, which also changes by itself"]
    );
    let change = between(&on, &off, None, Some(&off));
    assert!(!change.changed, "{:?}", change.what);
    // Something else in that place is news.
    let change = between(&off, &page(Some("Failed")), None, Some(&on));
    assert!(change.changed);
    // And so is the same text in another place.
    let mut now = off.clone();
    now.nodes.push(node(Role::Text, "REC", row(0.5)));
    assert!(between(&off, &now, None, Some(&on)).changed);
}

#[test]
fn a_log_that_scrolls_by_itself() {
    let page = |last: usize| {
        let mut page = Page::new();
        for line in 0..7 {
            page.text(&format!("line {}", last + line), 0.1 * line as f64);
        }
        page.button("Clear", 0.9);
        page.0
    };
    let change = between(&page(2), &page(3), None, Some(&page(1)));
    assert!(!change.changed, "{:?}", change.what);
}

#[test]
fn what_was_loaded_by_itself_can_still_be_changed() {
    let page = |texts: &[&str]| {
        let mut page = Page::new();
        page.button("Add", 0.9);
        for (line, text) in texts.iter().enumerate() {
            page.text(text, 0.1 * line as f64);
        }
        page.0
    };
    let (loading, before) = (page(&["Loading"]), page(&["Count 5"]));
    let change = between(&before, &page(&["Count 6"]), None, Some(&loading));
    assert!(change.changed, "{:?}", change.what);

    let items = ["Item 1", "Item 2", "Item 3", "Item 4"];
    let before = page(&items[..3]);
    let change = between(&before, &page(&items), None, Some(&page(&[])));
    assert!(change.changed, "{:?}", change.what);
}

#[test]
fn the_lines_of_a_content_stay_lines() {
    let page = |value: &str| {
        let mut page = Page::new();
        page.top(field("Notes", value, row(0.1)));
        page.top(Node {
            value: Some(value.into()),
            ..node(Role::Other, "Preview", row(0.3))
        });
        page.0
    };
    let change = between(&page("a, b"), &page("a\n\nb"), None, None);
    let told = [
        r"“Notes” says “a\n\nb”",
        r"“Preview”: “a, b” became “a\n\nb”",
    ];
    assert_eq!(change.what, told);
}

#[test]
fn a_password_that_is_shown_now_is_not_repeated() {
    let page = |password: bool, value: &str| {
        let mut page = Page::new();
        page.top(Node {
            password,
            ..field("Password", value, row(0.1))
        });
        page.button("Show", 0.3);
        page
    };
    let (hidden, shown) = (page(true, ""), page(false, "hunter2"));
    let show = hit(&hidden.0, "Show");
    let change = between(&hidden.0, &shown.0, Some(&show), None);
    assert!(change.changed);
    assert_eq!(change.what, ["The text of “Password” is shown now"]);
    let change = between(&shown.0, &hidden.0, Some(&show), None);
    assert_eq!(change.what, ["The text of “Password” is hidden now"]);
}

#[test]
fn a_secret_stays_one_when_the_field_moves() {
    let page = |value: &str, error: bool| {
        let mut page = Page::new();
        if error {
            page.text("Wrong code", 0.05);
        }
        let top = if error { 0.2 } else { 0.1 };
        page.top(field("Name", "Basil", row(top)));
        page.top(field("Code", value, row(top + 0.1)));
        page.0
    };
    let (mut before, mut now) = (page("", false), page("hunter2", true));
    hide(&mut before, &mut now, 1);
    let change = between(&before, &now, None, None);
    assert!(change.what.contains(&"“Wrong code” appeared".into()));
    assert!(!change.what.concat().contains("hunter2"));
    let shown = Observations::after(0).observe(&now, (1080, 2400));
    assert!(!shown.text.contains("hunter2") && shown.text.contains("Basil"));
}

#[test]
fn a_list_that_was_loaded_by_itself_and_then_scrolled_a_little() {
    let page = |offset: Option<f64>| {
        let mut page = Page::new();
        page.text("Inbox", 0.0);
        for line in 0..6 {
            if let Some(offset) = offset {
                page.button(&format!("Mail {line}"), 0.1 + 0.1 * line as f64 - offset);
            }
        }
        page.0
    };
    let (loading, before, now) = (page(None), page(Some(0.0)), page(Some(0.03)));
    let change = between(&before, &now, None, Some(&loading));
    assert_eq!(change.what, ["6 controls moved up"]);
    assert!(change.changed);
}

#[test]
fn a_secret_in_one_of_two_fields_that_look_alike() {
    let page = |values: &[&str]| {
        let mut page = Page::new();
        for (line, value) in values.iter().enumerate() {
            page.top(field("Code", value, row(0.1 + 0.1 * line as f64)));
        }
        page.0
    };
    let (mut before, mut now) = (page(&["", ""]), page(&["", "", "hunter2"]));
    hide(&mut before, &mut now, 1);
    let shown = Observations::after(0).observe(&now, (1080, 2400));
    assert!(!shown.text.contains("hunter2"), "{}", shown.text);
}

/// As much of a long page as the phone got to read. A phone gives every window as one tree.
fn cut_off(labels: &[&str]) -> Page {
    let mut page = Page::new();
    let window = page.top(node(Role::Other, "", Area(0.0, 0.0, 1.0, 1.0)));
    for (line, label) in labels.iter().enumerate() {
        page.add(Some(window), button(label, row(line as f64 * 0.08)));
    }
    page.0.complete = false;
    page
}

/// An Android phone reads what is on top first, so there the cut is before that.
#[test]
fn a_keyboard_does_not_prove_that_a_cut_page_was_read_to_its_end() {
    let rows = [
        "Row 1", "Row 2", "Row 3", "Row 4", "Row 5", "Row 6", "Row 7",
    ];
    let page = |count: usize, dialog: Option<&str>| {
        let mut page = cut_off(&rows[..count]);
        if let Some(text) = dialog {
            let dialog = page.top(node(Role::Other, "", Area(0.1, 0.6, 0.9, 0.8)));
            page.add(Some(dialog), node(Role::Text, text, part(0.62, 0.2, 0.8)));
            page.add(Some(dialog), button("OK", part(0.7, 0.2, 0.8)));
        }
        page.top(node(Role::Keyboard, "", Area(0.0, 0.8, 1.0, 1.0)));
        page.0
    };
    for (was, is) in [(7, 4), (4, 7)] {
        for dialog in [None, Some("Name it")] {
            let change = between(&page(was, dialog), &page(is, dialog), None, None);
            assert!(!change.changed, "{was} {is}: {:?}", change.what);
            assert_eq!(change.what.len(), 0);
            // There a picture can tell.
            assert_eq!(change.uncovered[0], Area(0.0, 0.32, 1.0, 0.54));
        }
    }
    // Within a window the end of the other one is known.
    let (was, is) = (page(7, Some("Name it")), page(4, Some("It has a name")));
    let mut is = is;
    is.nodes[6].role = Role::Image;
    let change = between(&was, &is, None, None);
    let told = ["“It has a name” appeared", "“Name it” is gone"];
    assert_eq!(change.what, told);
}

/// Both kinds of phones say of most controls only that they are chosen, never that they are not.
#[test]
fn what_is_chosen_without_being_a_switch_is_told_too() {
    // A page without a gap, so that no picture is compared.
    let page = |chosen: Option<usize>| {
        let mut page = Page::new();
        for line in 0..16 {
            let one = page.button(&format!("Size {line}"), line as f64 * 0.0625);
            page.0.nodes[one].checked = (chosen == Some(line)).then_some(true);
        }
        page
    };
    let hit = hit(&page(None).0, "Size 3");
    let change = between(&page(None).0, &page(Some(3)).0, Some(&hit), None);
    assert!(change.changed);
    assert_eq!((change.what.len(), change.state), (1, Some("selected")));
    assert_eq!(change.what[0], "“Size 3” is selected");
    let change = between(&page(Some(3)).0, &page(None).0, Some(&hit), None);
    assert!(change.changed);
    assert_eq!(
        (&*change.what[0], change.state),
        ("“Size 3” is not selected", Some("not selected"))
    );
    let change = between(&page(Some(5)).0, &page(Some(3)).0, Some(&hit), None);
    assert_eq!(
        change.what,
        ["“Size 3” is selected", "“Size 5” is not selected"]
    );
    // A phone that says that it is not chosen says nothing new.
    let mut off = page(None).0;
    off.nodes[3].checked = Some(false);
    assert!(!between(&page(None).0, &off, None, None).changed);
}

/// The dots below pictures that take turns.
#[test]
fn what_chooses_itself_is_no_effect() {
    let page = |on: usize| {
        let mut page = counter();
        for dot in 0..4 {
            let left = 0.4 + 0.05 * dot as f64;
            let one = page.top(button("", Area(left, 0.7, left + 0.04, 0.72)));
            page.0.nodes[one].checked = (dot == on).then_some(true);
        }
        page.0
    };
    let change = between(&page(1), &page(2), None, Some(&page(0)));
    assert!(!change.changed, "{:?}", change.what);
    assert_eq!(change.what.len(), 2);
    // Nobody saw them do so.
    assert!(between(&page(1), &page(2), None, None).changed);
}
