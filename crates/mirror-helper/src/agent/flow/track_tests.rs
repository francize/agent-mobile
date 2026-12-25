//! Which of several things that scroll is meant, and where the finger goes.

use mirror_input::Node;

use super::super::stage::List;
use super::*;
use crate::agent::sample::{Page, button, node, row};

fn scrolls(page: &mut Page, parent: Option<usize>, area: Area) -> usize {
    let node = Node {
        scrollable: true,
        ..node(Role::Other, "", area)
    };
    page.add(parent, node)
}

fn cards(page: &mut Page, row: usize, top: f64) {
    for card in 0..3 {
        let left = 0.35 * f64::from(card);
        let area = Area(left, top, (left + 0.3).min(1.0), top + 0.15);
        page.add(Some(row), button(&format!("Card {card}"), area));
    }
}

/// A page that scrolls, with a row of cards in it.
fn shelf(cards_at: f64) -> (Page, usize, usize) {
    let mut page = Page::new();
    let list = scrolls(&mut page, None, Area(0.0, 0.1, 1.0, 0.9));
    let shelf = Area(0.0, cards_at, 1.0, cards_at + 0.15);
    let shelf = scrolls(&mut page, Some(list), shelf);
    cards(&mut page, shelf, cards_at);
    for (line, top) in [0.12, 0.62, 0.7, 0.78].into_iter().enumerate() {
        page.add(Some(list), button(&format!("Row {line}"), row(top)));
    }
    (page, list, shelf)
}

fn chosen(page: &Page, show: Show) -> Option<usize> {
    Track::find(&page.0, show, MIDDLE).map(|track| track.scroller)
}

#[test]
fn a_row_of_cards_goes_sideways_and_the_page_around_it_up_and_down() {
    for cards_at in [0.45, 0.2] {
        let (page, list, shelf) = shelf(cards_at);
        assert_eq!(chosen(&page, Show::Below), Some(list));
        assert_eq!(chosen(&page, Show::Above), Some(list));
        assert_eq!(chosen(&page, Show::Right), Some(shelf), "at {cards_at}");
    }
}

#[test]
fn without_one_under_the_middle_the_largest_counts() {
    let mut page = Page::new();
    scrolls(&mut page, None, Area(0.0, 0.1, 0.2, 0.4));
    let large = scrolls(&mut page, None, Area(0.0, 0.6, 1.0, 0.9));
    scrolls(&mut page, None, Area(0.8, 0.1, 1.0, 0.45));
    assert_eq!(chosen(&page, Show::Below), Some(large));

    let mut page = Page::new();
    scrolls(&mut page, None, Area(0.0, 0.1, 0.3, 0.9));
    let middle = scrolls(&mut page, None, Area(0.3, 0.2, 1.0, 0.8));
    assert_eq!(chosen(&page, Show::Below), Some(middle), "beside a sidebar");
}

#[test]
fn the_finger_keeps_away_from_bars_the_keyboard_and_the_edges() {
    let mut list = List::rows(Area(0.0, 0.0, 1.0, 1.0), 12, 0.08, 0.0);
    let bar = |label, area| node(Role::Other, label, area);
    list.page.top(bar("Header", Area(0.0, 0.0, 1.0, 0.1)));
    list.page.top(bar("Filter", Area(0.0, 0.1, 1.0, 0.16)));
    let track = Track::find(&list.page.0, Show::Below, MIDDLE).unwrap();
    assert!(track.to.1 > 0.16 && track.from.1 < 0.95, "{:?}", track.from);

    let keys = Area(0.0, 0.6, 1.0, 1.0);
    list.page.top(node(Role::Keyboard, "", keys));
    let track = Track::find(&list.page.0, Show::Below, MIDDLE).unwrap();
    assert!(track.to.1 > 0.16 && track.from.1 < 0.6, "{:?}", track.from);

    // A page that lies over everything is no bar.
    list.page.top(bar("window", Area(0.0, 0.0, 1.0, 1.0)));
    assert!(Track::find(&list.page.0, Show::Below, MIDDLE).is_some());
    let keys = Area(0.0, 0.1, 1.0, 1.0);
    list.page.top(node(Role::Keyboard, "", keys));
    assert!(Track::find(&list.page.0, Show::Below, MIDDLE).is_none());
}

/// The keyboard leaves half of a picture that is only half as high.
#[test]
fn a_finger_in_landscape_keeps_the_same_distance_from_the_edge() {
    let mut page = Page::new();
    scrolls(&mut page, None, Area(0.0, 0.0, 1.0, 1.0));
    page.top(node(Role::Keyboard, "", Area(0.0, 0.45, 1.0, 1.0)));
    let mut highest = |landscape, show| {
        page.0.landscape = landscape;
        let track = Track::find(&page.0, show, MIDDLE).unwrap();
        track.from.1.min(track.to.1)
    };
    for show in [Show::Above, Show::Below] {
        assert!(highest(false, show) >= 0.06);
        assert!(highest(true, show) >= 0.13);
    }
}

#[test]
fn only_what_stands_side_by_side_or_alone_goes_sideways() {
    let list = List::rows(Area(0.0, 0.1, 1.0, 0.9), 12, 0.08, 0.0);
    assert_eq!(chosen(&list.page, Show::Right), None);
    assert_eq!(chosen(&list.page, Show::Below), Some(list.list));

    // A grid that goes sideways, two lines high.
    let mut page = Page::new();
    let grid = scrolls(&mut page, None, Area(0.0, 0.3, 1.0, 0.7));
    for (number, top) in [0.32, 0.52].into_iter().enumerate() {
        for column in 0..3 {
            let left = 0.35 * f64::from(column);
            let area = Area(left, top, (left + 0.3).min(1.0), top + 0.16);
            page.add(Some(grid), button(&format!("{number}, {column}"), area));
        }
    }
    assert_eq!(chosen(&page, Show::Right), Some(grid));
}
