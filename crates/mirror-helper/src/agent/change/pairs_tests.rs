use mirror_input::{Area, Node, Role, Tree};
use serde_json::json;

use super::super::super::find::{self, Hit, Target};
use super::super::super::observe::Observations;
use super::super::super::sample::*;
use super::super::{Change, between};

/// How an app builds a row of a text and a switch that has no name of its own.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Layout {
    /// Only side by side, as Compose does.
    Loose,
    SwitchFirst,
    /// As an iPhone does.
    Cell,
}

const LAYOUTS: [Layout; 3] = [Layout::Loose, Layout::SwitchFirst, Layout::Cell];

fn switches(layout: Layout, rows: &[(&str, bool)]) -> Page {
    let mut page = Page::new();
    page.text("Connections", 0.0);
    for (line, &(title, on)) in rows.iter().enumerate() {
        let top = 0.1 + line as f64 * 0.1;
        let text = node(Role::Text, title, part(top, 0.05, 0.4));
        let knob = switch("", on, part(top, 0.8, 0.95));
        let mut nodes = [text, knob];
        if layout == Layout::SwitchFirst {
            nodes.reverse();
        }
        let cell = (layout == Layout::Cell).then(|| {
            let cell = page.top(button("", row(top)));
            page.0.nodes[cell].role = Role::Cell;
            cell
        });
        for node in nodes {
            page.add(cell, node);
        }
    }
    page.text("Version", 0.9);
    page
}

fn switch_of(tree: &Tree, title: &str) -> Hit {
    let target = json!({"label": title, "role": "switch"});
    let target = Target::parse(&target).unwrap();
    find::aim(&mut Observations::default(), tree, &target).unwrap()
}

fn tells_a_state(change: &Change) -> bool {
    let states = [
        " is on",
        " is off",
        " is selected",
        " is not selected",
        " is enabled",
        " is disabled",
    ];
    let states_of = |line: &String| states.iter().any(|state| line.ends_with(state));
    change.state.is_some() || change.what.iter().any(states_of)
}

#[test]
fn a_new_row_on_top_leaves_switches_without_a_name_alone() {
    let rows = [("Wi-Fi", false), ("Bluetooth", true), ("NFC", true)];
    for layout in LAYOUTS {
        let before = switches(layout, &rows);
        let more = [("MyNet", true), rows[0], rows[1], rows[2]];
        let now = switches(layout, &more);
        let hit = switch_of(&before.0, "Bluetooth");
        let change = between(&before.0, &now.0, Some(&hit), None);
        assert!(!tells_a_state(&change), "{layout:?}: {:?}", change.what);
        assert!(change.what.contains(&"“MyNet” appeared".into()));
        assert!(!change.what.iter().any(|line| line.ends_with("gone")));

        // And when it was really switched, that is what counts.
        let mut now = now.0;
        let on = switch_of(&now, "Bluetooth").node.unwrap();
        now.nodes[on].checked = Some(false);
        let change = between(&before.0, &now, Some(&hit), None);
        assert_eq!(change.state, Some("off"), "{layout:?}: {:?}", change.what);
        assert_eq!(change.what[0], "The switch next to “Bluetooth” is off");
        let states = change.what.iter().filter(|line| line.contains(" is o"));
        assert_eq!(states.count(), 1, "{layout:?}: {:?}", change.what);
    }
}

#[test]
fn a_row_right_below_the_switch_that_made_it_come() {
    for layout in LAYOUTS {
        let before = switches(layout, &[("Wi-Fi", false), ("Bluetooth", false)]);
        let rows = [("Wi-Fi", true), ("MyNet", false), ("Bluetooth", false)];
        let now = switches(layout, &rows);
        let hit = switch_of(&before.0, "Wi-Fi");
        let change = between(&before.0, &now.0, Some(&hit), None);
        assert_eq!(change.state, Some("on"), "{layout:?}: {:?}", change.what);
        let states = change.what.iter().filter(|line| line.contains(" is o"));
        assert_eq!(states.count(), 1, "{layout:?}: {:?}", change.what);
    }
}

#[test]
fn a_row_that_was_deleted_leaves_the_other_switches_alone() {
    let rows = [("A", true), ("B", false), ("C", true), ("D", false)];
    for layout in LAYOUTS {
        for gone in 0..rows.len() {
            let mut fewer = rows.to_vec();
            let (title, _) = fewer.remove(gone);
            let (before, now) = (switches(layout, &rows), switches(layout, &fewer));
            let change = between(&before.0, &now.0, None, None);
            assert!(!tells_a_state(&change), "{layout:?}: {:?}", change.what);
            let line = format!("“{title}” is gone");
            assert!(change.what.contains(&line), "{layout:?}: {:?}", change.what);
            assert!(!change.what.iter().any(|line| line.ends_with("appeared")));
        }
    }
}

#[test]
fn a_scrolled_list_of_switches_without_a_name() {
    let rows = [
        ("A1", true),
        ("B2", false),
        ("C3", true),
        ("D4", false),
        ("E5", true),
        ("F6", true),
        ("G7", false),
        ("H8", true),
        ("I9", false),
    ];
    for layout in LAYOUTS {
        for by in 1..4 {
            let before = switches(layout, &rows[..6]);
            let now = switches(layout, &rows[by..by + 6]);
            for (was, is) in [(&before, &now), (&now, &before)] {
                let change = between(&was.0, &is.0, None, None);
                assert!(change.changed);
                assert!(
                    !tells_a_state(&change),
                    "{layout:?} {by}: {:?}",
                    change.what
                );
            }
        }
    }
}

/// Cards of a feed. What stands next to “Like” is the same in every one of them.
fn feed(cells: bool, posts: &[(&str, bool)], tall: f64) -> Page {
    let mut page = Page::new();
    for (line, &(text, liked)) in posts.iter().enumerate() {
        let top = line as f64 * tall;
        let area = Area(0.0, top, 1.0, top + tall);
        let card = cells.then(|| page.top(node(Role::Cell, "", area)));
        page.add(card, node(Role::Text, text, part(top, 0.05, 0.9)));
        let bottom = top + tall - 0.05;
        let like = Node {
            checked: Some(liked),
            ..button("Like", part(bottom, 0.0, 0.3))
        };
        page.add(card, like);
        page.add(card, button("Comment", part(bottom, 0.35, 0.65)));
        let buy = Node {
            enabled: liked,
            ..button("Buy", part(bottom, 0.7, 0.95))
        };
        page.add(card, buy);
    }
    page
}

#[test]
fn a_scrolled_feed_with_the_same_buttons_on_every_card() {
    let posts = [
        ("Alice went out", true),
        ("Bob is home", false),
        ("Carol cooks", true),
        ("Dave sleeps", false),
        ("Erin reads", false),
        ("Frank runs", true),
    ];
    for cells in [false, true] {
        // The last one shows a single card at a time.
        for (count, tall) in [(4, 0.25), (3, 0.3), (2, 0.5), (1, 0.6)] {
            for by in 1..=2 {
                let before = feed(cells, &posts[..count], tall);
                let mut now = feed(cells, &posts[by..by + count], tall);
                let change = between(&before.0, &now.0, None, None);
                assert!(change.changed);
                if count > 1 {
                    assert!(
                        !tells_a_state(&change),
                        "{cells} {count}: {:?}",
                        change.what
                    );
                }
                // And not by whole cards.
                for node in &mut now.0.nodes {
                    (node.area.1, node.area.3) = (node.area.1 + 0.07, node.area.3 + 0.07);
                }
                let change = between(&before.0, &now.0, None, None);
                assert!(
                    !tells_a_state(&change),
                    "{cells} {count}: {:?}",
                    change.what
                );
            }
        }
    }
}

#[test]
fn one_of_the_same_buttons_was_tapped() {
    let posts = [("Alice went out", false), ("Bob is home", false)];
    let more = [posts[0], posts[1], ("Carol cooks", true)];
    for cells in [false, true] {
        let before = feed(cells, &posts, 0.3);
        // Of the second card.
        let at = before.0.nodes.iter().rposition(|node| node.label == "Like");
        let hit = Hit {
            node: at,
            label: "Like".into(),
            role: Role::Button,
            at: (0.15, 0.575),
            called: "“Like” (button)".into(),
        };
        for posts in [&posts[..], &more[..]] {
            let mut now = feed(cells, posts, 0.3);
            now.0.nodes[at.unwrap()].checked = Some(true);
            let change = between(&before.0, &now.0, Some(&hit), None);
            assert_eq!(change.state, Some("selected"), "{cells}: {:?}", change.what);
            assert_eq!(change.what[0], "“Like” is selected");
        }
    }
}

#[test]
fn fields_with_the_same_hint_keep_their_content() {
    let page = |amounts: &[&str]| {
        let mut page = Page::new();
        for (line, amount) in amounts.iter().enumerate() {
            page.top(field("Amount", amount, row(0.1 + 0.1 * line as f64)));
        }
        page.0
    };
    let change = between(&page(&["100", ""]), &page(&["", "100", ""]), None, None);
    assert_eq!(change.what, ["“Amount” appeared"]);
    // The same number of them, all where they were.
    let change = between(&page(&["100", ""]), &page(&["100", "20"]), None, None);
    assert_eq!(change.what, ["“Amount” says “20”"]);
}

#[test]
fn rows_that_are_all_alike_tell_no_state_when_one_more_is_there() {
    let page = |states: &[bool]| {
        let mut page = Page::new();
        page.text("Alarms", 0.0);
        for (line, &on) in states.iter().enumerate() {
            page.switch_row("Alarm", "Every day", on, 0.1 + 0.1 * line as f64);
        }
        page.button("Add", 0.9);
        page.0
    };
    let before = page(&[true, false, true]);
    let change = between(&before, &page(&[false, true, false, true]), None, None);
    assert_eq!(change.what, ["“Alarm, Every day” appeared"]);
    let change = between(&before, &page(&[true, true, true]), None, None);
    assert_eq!(change.what, ["“Alarm” is on"]);
}

#[test]
fn a_row_that_grows_does_not_hide_its_switch() {
    let mut before = switches(Layout::Loose, &[("Wi-Fi", false), ("Bluetooth", false)]);
    let hit = switch_of(&before.0, "Bluetooth");
    let knob = hit.node.unwrap();
    let mut now = before.0.clone();
    now.nodes[knob].checked = Some(true);
    (now.nodes[knob].area.1, now.nodes[knob].area.3) = (0.225, 0.255);
    now.nodes.push(node(
        Role::Text,
        "Looking for devices",
        part(0.24, 0.05, 0.4),
    ));
    let change = between(&before.0, &now, Some(&hit), None);
    assert_eq!(change.state, Some("on"), "{:?}", change.what);

    // Also when no text stands next to it.
    before.0.nodes[knob - 1].label = String::new();
    now.nodes[knob - 1].label = String::new();
    let change = between(&before.0, &now, Some(&hit), None);
    assert_eq!(change.state, Some("on"), "{:?}", change.what);
}

#[test]
fn another_page_with_the_same_buttons_in_the_same_places() {
    let page = |name: &str, liked: bool| {
        let texts: Vec<String> = (0..6).map(|line| format!("{name} {line}")).collect();
        let posts: Vec<(&str, bool)> = texts.iter().map(|text| (&text[..], liked)).collect();
        let mut page = feed(false, &posts, 0.15);
        page.text("Menu", 0.93);
        page.0
    };
    let change = between(&page("News", false), &page("Sports", true), None, None);
    assert!(change.changed);
    assert!(!tells_a_state(&change), "{:?}", change.what);
}

#[test]
fn the_same_buttons_while_something_blinks_between_them() {
    let page = |liked: bool, blinks: bool| {
        let mut page = Page::new();
        page.text("Photos", 0.0);
        for (line, on) in [false, liked].into_iter().enumerate() {
            let place = part(0.2 + 0.3 * line as f64, 0.6, 0.9);
            page.top(switch("Like", on, place));
            if line == 0 && blinks {
                page.text("REC", 0.35);
            }
        }
        page.text("Menu", 0.9);
        page.0
    };
    let change = between(
        &page(false, false),
        &page(true, true),
        None,
        Some(&page(false, true)),
    );
    assert!(change.changed);
    assert_eq!(change.what[0], "“Like” is on");
    let change = between(
        &page(false, false),
        &page(false, true),
        None,
        Some(&page(false, true)),
    );
    assert!(!change.changed);
}

#[test]
fn one_of_the_same_buttons_has_another_text_now() {
    let page = |middle: &str| {
        let mut page = Page::new();
        for (line, label) in ["Follow", middle, "Follow"].into_iter().enumerate() {
            page.button(label, 0.2 + 0.2 * line as f64);
        }
        page.0
    };
    let change = between(&page("Follow"), &page("Following"), None, None);
    assert_eq!(change.what, ["“Follow” became “Following”"]);
}

#[test]
fn five_thousand_nodes_that_look_alike_in_no_time() {
    // Texts and switches side by side, and all of the texts tick.
    let page = |second: usize| {
        let mut page = Page::new();
        for line in 0..2500 {
            let top = line as f64 / 2500.0;
            let place = |left: f64, right: f64| Area(left, top, right, top + 0.0004);
            let text = format!("Timer {line} {second}");
            page.top(node(Role::Text, &text, place(0.0, 0.4)));
            page.top(switch("", line % 2 == 0, place(0.8, 0.9)));
        }
        page.0
    };
    let (earlier, before, now) = (page(1), page(2), page(3));
    let took = quickest(|| drop(between(&before, &now, None, Some(&earlier))));
    assert!(took < LIMIT, "{took:?}");
}
