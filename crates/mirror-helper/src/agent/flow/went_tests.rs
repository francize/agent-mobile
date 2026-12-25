//! What counts as moved.

use super::super::stage::List;
use super::super::track::{MIDDLE, Show};
use super::*;
use crate::agent::sample::{Page, button, node, row};

fn went(before: &List, after: &List) -> Went {
    let track = Track::find(&before.page.0, Show::Below, MIDDLE).unwrap();
    track.went(&before.page.0, &after.page.0)
}

#[test]
fn only_what_follows_the_finger_counts_as_moved() {
    let area = Area(0.0, 0.1, 1.0, 0.9);
    let at = |scrolled| List::rows(area, 40, 0.08, scrolled);
    assert_eq!(went(&at(0.0), &at(0.65)), Went::AllTheWay);
    assert_eq!(went(&at(0.0), &at(0.1)), Went::ALittle);
    assert_eq!(went(&at(0.0), &at(0.0)), Went::Nowhere);
    assert_eq!(went(&at(0.0), &at(0.64)), Went::AllTheWay, "by whole rows");

    // A banner that changes its picture, and a badge outside the list.
    let banner = |name: &str| {
        let mut list = at(0.0);
        list.page.0.nodes[3].label = name.into();
        list.page.top(button(name, Area(0.9, 0.0, 1.0, 0.05)));
        list
    };
    let (sale, news) = (banner("Sale"), banner("New arrivals"));
    assert_eq!(went(&sale, &news), Went::Unclear);
}

#[test]
fn a_text_that_fills_the_list_proves_nothing() {
    let area = Area(0.0, 0.1, 1.0, 0.9);
    let terms = |top: f64, more: &str| {
        let mut list = List::rows(area, 0, 0.08, 0.0);
        let text = node(Role::Text, "Terms", Area(0.0, top.max(0.1), 1.0, 0.9));
        list.page.add(Some(list.list), text);
        if !more.is_empty() {
            list.page
                .add(Some(list.list), button(more, Area(0.0, 0.82, 1.0, 0.9)));
        }
        list
    };
    assert_eq!(went(&terms(0.1, ""), &terms(0.1, "")), Went::Unclear);
    // What stands still beside it does say something.
    assert_eq!(
        went(&terms(0.1, "Accept"), &terms(0.1, "Accept")),
        Went::Nowhere
    );
    // Its beginning went out of sight.
    assert_eq!(went(&terms(0.2, ""), &terms(0.1, "")), Went::AllTheWay);
}

#[test]
fn other_numbers_in_the_same_rows_can_be_other_rows() {
    let area = Area(0.0, 0.1, 1.0, 0.9);
    let table = |first: usize| {
        let mut list = List::rows(area, 0, 0.08, 0.0);
        for line in 0..10 {
            let top = 0.1 + 0.08 * line as f64;
            let label = format!("Seat {}", first + line);
            list.page.add(Some(list.list), button(&label, row(top)));
        }
        list
    };
    assert_eq!(went(&table(0), &table(10)), Went::Unclear);
    assert_eq!(went(&table(0), &table(0)), Went::Nowhere);
}

#[test]
fn a_clock_is_quiet_and_a_switch_is_not() {
    let clock = |time: &str, right: f64, on: bool| {
        let mut page = Page::new();
        page.top(node(Role::Text, time, Area(0.1, 0.1, right, 0.2)));
        page.switch_row("Wi-Fi", "", on, 0.5);
        page.0
    };
    let before = clock("9:59", 0.3, false);
    assert!(is_quiet(&before, &clock("10:00", 0.35, false)));
    assert!(!is_quiet(&before, &clock("10:00", 0.35, true)));
    assert!(!is_quiet(&before, &clock("Time is up", 0.3, false)));
}
