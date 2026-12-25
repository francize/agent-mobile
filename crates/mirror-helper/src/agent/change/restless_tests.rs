use std::time::Duration;

use mirror_input::{Role, Tree};
use serde_json::json;
use tokio::time::Instant;

use super::super::super::find::{self, Target};
use super::super::super::observe::Observations;
use super::super::super::sample::*;
use super::*;

/// What the phone shows over time.
struct Story {
    start: Instant,
    known: Known,
}

impl Story {
    fn begin(tree: Tree) -> Self {
        let start = Instant::now();
        let known = Known::later(None, tree, start);
        Self { start, known }
    }

    /// Read at this time in milliseconds, and nothing was done since the last reading.
    fn wait(&mut self, ms: u64, tree: Tree) -> &mut Self {
        let at = self.start + Duration::from_millis(ms);
        self.known = Known::later(Some(&self.known), tree, at);
        self
    }

    /// The same after an action.
    fn act(&mut self, ms: u64, tree: Tree) -> Change {
        self.go(ms, tree, None)
    }

    fn tap(&mut self, ms: u64, label: &str, tree: Tree) -> Change {
        let target = Target::parse(&json!(label)).unwrap();
        let hit = find::aim(&mut Observations::default(), &self.known.tree, &target);
        self.go(ms, tree, Some(&hit.unwrap()))
    }

    fn go(&mut self, ms: u64, tree: Tree, hit: Option<&Hit>) -> Change {
        let at = self.start + Duration::from_millis(ms);
        let (change, known) = self.known.after_an_action(tree, hit, at);
        self.known = known;
        change
    }
}

/// A page with these texts from its top, and a button at its end.
fn page(texts: &[&str]) -> Tree {
    let mut page = Page::new();
    for (line, text) in texts.iter().enumerate() {
        page.text(text, 0.1 * line as f64);
    }
    page.button("Lap", 0.9);
    page.0
}

#[test]
fn a_clock_stays_one_when_nothing_moved_between_two_calls() {
    let mut story = Story::begin(page(&["0:01"]));
    story.wait(1000, page(&["0:02"]));
    assert!(!story.act(1800, page(&["0:03"])).changed);
    // One without a tick is no news either.
    story.wait(1810, page(&["0:03"]));
    assert!(!story.act(2600, page(&["0:03"])).changed);
    story.wait(2610, page(&["0:03"]));
    let change = story.act(3400, page(&["0:04"]));
    assert!(!change.changed, "{:?}", change.what);
    // What the action did is news all the same.
    story.wait(3410, page(&["0:04"]));
    let change = story.act(4200, page(&["0:05", "Lap 1"]));
    assert_eq!(
        change.what,
        [
            "“Lap 1” appeared",
            "“0:04” became “0:05”, which also changes by itself"
        ]
    );
}

#[test]
fn a_clock_is_the_same_one_after_something_came_before_it() {
    // In another place, but it comes first among the controls.
    let with_banner = |time: &str| {
        let mut page = page(&[time]);
        page.nodes.insert(0, node(Role::Text, "Saved", row(0.5)));
        page
    };
    let mut story = Story::begin(page(&["0:01"]));
    story.wait(1000, page(&["0:02"]));
    let change = story.act(1800, with_banner("0:03"));
    assert_eq!(change.what[0], "“Saved” appeared");
    assert_eq!(change.what.len(), 2);
    story.wait(1810, with_banner("0:03"));
    let change = story.act(2600, with_banner("0:04"));
    assert!(!change.changed, "{:?}", change.what);
}

/// A call that was refused looks too, and the next one follows at once.
#[test]
fn a_clock_that_has_ticked_once_is_known_for_a_moment() {
    let mut story = Story::begin(page(&["0:01"]));
    story.wait(1000, page(&["0:02"]));
    story.wait(1010, page(&["0:02"]));
    let change = story.act(1800, page(&["0:03"]));
    assert!(!change.changed, "{:?}", change.what);
}

/// It came late, and the agent has seen it since.
#[test]
fn what_changed_only_once_is_no_habit() {
    let mut story = Story::begin(page(&["Count 1"]));
    story.wait(3000, page(&["Count 2"]));
    story.wait(3500, page(&["Count 2"]));
    assert!(story.act(4300, page(&["Count 3"])).changed);

    let question = page(&["Count 1", "May it?", "Yes"]);
    let mut story = Story::begin(page(&["Count 1"]));
    story.wait(3000, question.clone());
    story.wait(3500, question);
    assert!(story.act(4300, page(&["Count 1"])).changed);
}

#[test]
fn what_stood_still_for_a_while_has_no_habit_any_more() {
    let mut story = Story::begin(page(&["Count 1"]));
    story.wait(3000, page(&["Count 2"]));
    story.act(3800, page(&["Count 3"]));
    story.wait(3000 + 2900, page(&["Count 3"]));
    assert!(story.act(6700, page(&["Count 4"])).changed);

    // Also when something else goes on all the time.
    let mut story = Story::begin(page(&["0:01", "Count 1"]));
    story.wait(1000, page(&["0:02", "Count 2"]));
    story.act(1800, page(&["0:03", "Count 3"]));
    for second in 3..=5 {
        let clock = format!("0:0{second}");
        story.wait(1000 * second, page(&[&clock, "Count 3"]));
    }
    let change = story.act(5800, page(&["0:06", "Count 4"]));
    assert_eq!(
        change.what,
        [
            "“Count 3” became “Count 4”",
            "“0:05” became “0:06”, which also changes by itself"
        ]
    );
}

#[test]
fn other_words_end_a_habit() {
    let mut story = Story::begin(page(&["1 % done"]));
    story.wait(1000, page(&["2 % done"]));
    assert!(!story.act(1800, page(&["3 % done"])).changed);
    assert!(story.act(2600, page(&["Finished 1"])).changed);
    story.wait(2610, page(&["Finished 1"]));
    assert!(story.act(3400, page(&["Finished 2"])).changed);
}

#[test]
fn a_light_that_blinks_is_known_for_longer_too() {
    let (on, off) = (page(&["Title", "REC"]), page(&["Title"]));
    let mut story = Story::begin(on.clone());
    story.wait(1000, off.clone());
    for (ms, now) in [(1800, &on), (2600, &off), (3400, &on)] {
        let change = story.act(ms, now.clone());
        assert!(!change.changed, "{ms}: {:?}", change.what);
        story.wait(ms + 10, now.clone());
    }
}

#[test]
fn what_a_log_pushes_up_is_known_for_longer_too() {
    let log = |first: usize| {
        let lines: Vec<String> = (first..first + 7).map(|n| format!("line {n}")).collect();
        page(&lines.iter().map(String::as_str).collect::<Vec<&str>>())
    };
    let mut story = Story::begin(log(1));
    story.wait(1000, log(2));
    for step in 3..6 {
        let ms = 1000 * step as u64;
        let change = story.act(ms, log(step));
        assert!(!change.changed, "{step}: {:?}", change.what);
        story.wait(ms + 10, log(step));
    }
}

/// A question of the phone that came after the last call had ended.
#[test]
fn what_the_agent_taps_is_not_what_blinks() {
    let mut question = page(&["Title", "May it?"]);
    question.nodes.push(button("Yes", row(0.5)));
    let mut story = Story::begin(page(&["Title"]));
    story.wait(3000, question);
    let change = story.tap(3800, "Yes", page(&["Title"]));
    assert!(change.changed, "{:?}", change.what);
    // The next one is news again.
    story.wait(3810, page(&["Title"]));
    assert!(story.act(4600, page(&["Title", "May it?"])).changed);
}

#[test]
fn a_page_that_was_slow_to_come_is_not_what_blinks() {
    let list = page(&["One", "Two", "Three", "Four", "Five", "Six"]);
    let mut other = Page::new();
    for (line, part) in ["a", "b", "c", "d", "e", "f"].iter().enumerate() {
        other.text(&format!("Part {part}"), 0.1 * line as f64);
    }
    let mut story = Story::begin(list.clone());
    story.wait(3000, other.0);
    // By a key, so nothing was hit.
    let change = story.act(3800, list);
    assert!(change.changed, "{:?}", change.what);
}

#[test]
fn an_app_that_was_slow_to_open_is_not_what_blinks() {
    let shop = |texts: &[&str]| Tree {
        app: Some(app("Shop")),
        ..page(texts)
    };
    let mut story = Story::begin(page(&["Title"]));
    story.wait(3000, shop(&["Title", "Welcome"]));
    let change = story.act(3800, shop(&["Title"]));
    assert!(change.changed, "{:?}", change.what);
}

/// The first action on a page: no two readings were there to show that it runs.
#[test]
fn a_time_that_was_not_watched_may_run_by_itself() {
    for (was, is) in [
        ("1.5 s", "2.4 s"),
        ("0:59", "1:00"),
        ("Rest 1:30", "Rest 1:29"),
        ("56 sec left", "55 sec left"),
        ("3 秒", "2 秒"),
    ] {
        let change = Story::begin(page(&[was])).act(900, page(&[is]));
        assert!(change.changed && change.may_run, "{is}: {change:?}");
    }
    for (was, is) in [
        ("Count: 1", "Count: 2"),
        ("$1.50", "$2.50"),
        ("Room 4 seats", "Room 5 seats"),
        ("1:30", "Done"),
        ("1:30", "1:30"),
    ] {
        let change = Story::begin(page(&[was])).act(900, page(&[is]));
        assert!(!change.may_run, "{is}: {change:?}");
    }
    // What an agent types is no clock.
    let of = |says: &str| {
        let mut page = Page::new();
        page.top(field("Rest", says, row(0.2)));
        page.0
    };
    let change = Story::begin(of("3 min")).act(900, of("5 min"));
    assert!(change.changed && !change.may_run, "{change:?}");
    // Something else happened too, so the action did something.
    let change = Story::begin(page(&["0:01"])).act(900, page(&["0:02", "Lap 1"]));
    assert!(change.changed && !change.may_run, "{change:?}");
}

#[test]
fn a_time_that_stood_still_for_a_second_was_set_by_the_action() {
    let mut story = Story::begin(page(&["0:01"]));
    story.wait(500, page(&["0:01"]));
    story.wait(1000, page(&["0:01"]));
    let change = story.act(1800, page(&["0:00"]));
    assert!(change.changed && !change.may_run, "{change:?}");
    // From here on it is watched anew.
    story.wait(1810, page(&["0:00"]));
    let change = story.act(2700, page(&["0:01"]));
    assert!(change.changed && change.may_run, "{change:?}");
}

/// The last reading was from before it came, however long ago that was.
#[test]
fn a_time_that_came_with_the_last_reading_was_not_watched() {
    let elsewhere = |tree: Tree| Tree {
        app: Some(app("Clock")),
        ..tree
    };
    let loading = page(&["Loading"]);
    let few = [page(&["3.0 s"]), page(&["3.3 s"])];
    let below = [page(&["Loading", "3.0 s"]), page(&["Loading", "3.3 s"])];
    let many = ["3.0 s", "3.3 s"].map(|time| page(&["One", time, "Two", "Three", "Four", "Five"]));
    let another = few.clone().map(elsewhere);
    for [was, is] in [few, below, many, another] {
        let mut story = Story::begin(loading.clone());
        story.wait(3000, was);
        let change = story.act(3800, is);
        assert!(change.changed && change.may_run, "{change:?}");
    }
}

#[test]
fn a_time_that_was_there_before_something_else_came_was_watched() {
    let mut story = Story::begin(page(&["Rest 3 min", "0:01"]));
    story.wait(1500, page(&["Rest 3 min", "0:02", "Saved"]));
    let change = story.act(2300, page(&["Rest 4 min", "0:03", "Saved"]));
    assert!(change.changed && !change.may_run, "{change:?}");
}

/// The app has filled it in, and that is no habit.
#[test]
fn nothing_writes_into_a_field_by_itself() {
    let form = |says: &str| {
        let mut page = Page::new();
        page.top(field("City", says, row(0.2)));
        page.button("Clear", 0.4);
        page.0
    };
    let mut story = Story::begin(form(""));
    story.wait(3000, form("Berlin"));
    let change = story.tap(3800, "Clear", form(""));
    assert!(change.changed, "{:?}", change.what);
    assert_eq!(change.what, ["“City” is empty"]);
}

/// The agent aimed at what it says now, so it took that for something that stays.
#[test]
fn a_button_that_was_slow_to_load_does_not_change_by_itself() {
    let post = |button: &str, likes: &str| {
        let mut page = page(&["Ada", likes]);
        page.nodes
            .push(super::super::super::sample::button(button, row(0.5)));
        page
    };
    let mut story = Story::begin(post("Loading", "1 like"));
    story.wait(3000, post("Follow", "1 like"));
    let change = story.tap(3800, "Follow", post("Following", "1 like"));
    assert_eq!(change.what, ["“Follow” became “Following”"]);
    // Neither does what the first tap did explain the second one.
    story.wait(3810, post("Following", "1 like"));
    let change = story.tap(4600, "Following", post("Follow", "1 like"));
    assert!(change.changed, "{:?}", change.what);

    // One that has done so again and again does.
    let mut story = Story::begin(post("Tap", "1 like"));
    story.wait(1000, post("Hold", "1 like"));
    story.wait(2000, post("Tap", "1 like"));
    let change = story.tap(2800, "Tap", post("Hold", "1 like"));
    assert!(!change.changed, "{:?}", change.what);
    // And so do numbers.
    let mut story = Story::begin(post("Stop 0:01", "1 like"));
    story.wait(1000, post("Stop 0:02", "1 like"));
    let change = story.tap(1800, "Stop 0:02", post("Stop 0:03", "1 like"));
    assert!(!change.changed, "{:?}", change.what);
}

// What an action did, and what then ended by itself

/// The same action again and again, some seconds apart. Between them the page is as it is at rest.
fn every_time(rest: &Tree, done: &Tree) {
    let mut story = Story::begin(rest.clone());
    for time in 0..4 {
        let ms = 6000 * time;
        story.wait(ms, rest.clone());
        let change = story.act(ms + 900, done.clone());
        assert!(change.changed, "{time}: {:?}", change.what);
        let by_itself = |line: &String| line.contains("by itself");
        assert!(!change.what.iter().any(by_itself), "{:?}", change.what);
    }
}

#[test]
fn what_an_action_brings_and_what_then_leaves_is_told_every_time() {
    let rest = page(&["Tea", "Ready", "Basket 0"]);
    // A toast, a snackbar with a button that pushes another one up, and a spinner without a name.
    let mut toast = rest.clone();
    toast
        .nodes
        .push(node(Role::Text, "Added to cart", row(0.8)));
    every_time(&rest, &toast);
    let with_plus = |top: f64, snackbar: bool| {
        let mut page = rest.clone();
        page.nodes.push(button("+", part(top, 0.8, 0.95)));
        if snackbar {
            page.nodes
                .push(node(Role::Text, "Item deleted", part(0.8, 0.05, 0.5)));
            page.nodes.push(button("Undo", part(0.8, 0.6, 0.9)));
        }
        page
    };
    every_time(&with_plus(0.8, false), &with_plus(0.7, true));
    // Only what it pushes up is known, because nothing tells of the snackbar.
    every_time(&with_plus(0.8, false), &with_plus(0.7, false));
    let mut spinner = rest.clone();
    spinner
        .nodes
        .push(node(Role::Progress, "", part(0.8, 0.4, 0.6)));
    every_time(&rest, &spinner);
    // A text that says it for a moment, also as a number.
    every_time(&rest, &page(&["Tea", "Saved", "Basket 0"]));
    every_time(&rest, &page(&["Tea", "Ready", "Basket 1"]));
    // What it takes away for a moment.
    every_time(&rest, &page(&["Tea", "Ready"]));
    // What it chooses for a moment.
    let mut chosen = rest.clone();
    chosen.nodes[0].checked = Some(true);
    every_time(&rest, &chosen);
}

/// Closed by the agent, and then the app shows it again.
#[test]
fn a_banner_that_comes_back_is_closed_every_time() {
    let without = page(&["Title"]);
    let with = page(&["Title", "Try our new app"]);
    every_time(&with, &without);
}

#[test]
fn a_status_that_goes_on_after_the_action_is_no_habit() {
    let status = |text: &str| page(&["Tea", text]);
    // “Saving…” and then for good “Saved”: the next time it says the same again.
    let mut story = Story::begin(status("Not saved"));
    assert!(story.act(900, status("Saving…")).changed);
    story.wait(6000, status("Saved"));
    let change = story.act(6900, status("Saving…"));
    assert!(change.changed, "{:?}", change.what);
    // Or the opposite of it.
    let mut story = Story::begin(status("Disconnected"));
    story.act(900, status("Connecting…"));
    story.wait(6000, status("Connected"));
    let change = story.act(6900, status("Disconnected"));
    assert!(change.changed, "{:?}", change.what);
    // Also when somebody looked at every step of it, and when it is quicker the second time.
    for next in ["Saving…", "Saved"] {
        let mut story = Story::begin(status("Ready"));
        story.act(900, status("Saving…"));
        story.wait(4000, status("Saved"));
        story.wait(6000, status("Ready"));
        let change = story.act(6900, status(next));
        assert!(change.changed, "{next}: {:?}", change.what);
    }
    // In something that the action has brought.
    let mut story = Story::begin(page(&["Tea"]));
    story.act(900, status("Saving…"));
    story.wait(4000, status("Saved"));
    let change = story.act(4900, status("Saving…"));
    assert!(change.changed, "{:?}", change.what);
    let mut story = Story::begin(page(&["Tea"]));
    story.act(900, status("Saving…"));
    story.wait(4000, status("Saved"));
    story.wait(6000, page(&["Tea"]));
    let change = story.act(6900, status("Saved"));
    assert!(change.changed, "{:?}", change.what);
}

/// The first action on a page is the only one that may take these for its own.
#[test]
fn what_runs_is_known_after_an_action_as_well() {
    let clock = |time: &str| page(&["Rest", time]);
    let mut story = Story::begin(clock("0:00"));
    story.act(900, clock("0:01"));
    story.wait(4000, clock("0:04"));
    let change = story.act(4900, clock("0:05"));
    assert!(!change.changed, "{:?}", change.what);

    let log = |first: usize| {
        let lines: Vec<String> = (first..first + 7).map(|n| format!("line {n}")).collect();
        page(&lines.iter().map(String::as_str).collect::<Vec<&str>>())
    };
    let mut story = Story::begin(log(1));
    story.act(900, log(2));
    story.wait(4000, log(3));
    let change = story.act(4900, log(4));
    assert!(!change.changed, "{:?}", change.what);

    let ticker = |left: f64| {
        let mut page = page(&["Rest"]);
        page.nodes.push(node(
            Role::Text,
            "Breaking news",
            part(0.5, left, left + 0.3),
        ));
        page
    };
    let mut story = Story::begin(ticker(0.6));
    story.act(900, ticker(0.5));
    story.wait(4000, ticker(0.3));
    let change = story.act(4900, ticker(0.2));
    assert!(!change.changed, "{:?}", change.what);
}

/// Pages of a carousel, or an answer that is still being written: the first action seems to have done it, and
/// so may the second one. From then on it is known, whatever the actions meet.
#[test]
fn words_that_change_again_and_again_become_known() {
    let texts = [
        "Rain", "Sun", "Wind", "Snow", "Fog", "Hail", "Ice", "Heat", "Mist", "Dew",
    ];
    let mut story = Story::begin(page(&["News", texts[0]]));
    let mut told = Vec::new();
    for (step, pair) in texts[1..].chunks(2).enumerate() {
        let ms = 4000 * step as u64;
        told.push(story.act(ms + 900, page(&["News", pair[0]])).changed);
        if let Some(next) = pair.get(1) {
            story.wait(ms + 4000, page(&["News", next]));
        }
    }
    assert_eq!(told, [true, true, false, false, false]);

    // Seen twice without an action between them.
    let mut story = Story::begin(page(&["News", "Rain"]));
    story.act(900, page(&["News", "Sun"]));
    story.wait(3000, page(&["News", "Wind"]));
    story.wait(6000, page(&["News", "Snow"]));
    let change = story.act(6900, page(&["News", "Fog"]));
    assert!(!change.changed, "{:?}", change.what);
}

/// It went out just when the agent tapped, and came back by itself. What it does then nobody has to do.
#[test]
fn a_light_that_an_action_seemed_to_switch_becomes_known() {
    let (on, off) = (page(&["Title", "REC"]), page(&["Title"]));
    for (first, second) in [(&on, &off), (&off, &on)] {
        let mut story = Story::begin(first.clone());
        assert!(story.act(900, second.clone()).changed);
        story.wait(2000, first.clone());
        story.wait(3000, second.clone());
        let change = story.act(3900, first.clone());
        assert!(!change.changed, "{:?}", change.what);
        story.wait(5000, second.clone());
        let change = story.act(5900, first.clone());
        assert!(!change.changed, "{:?}", change.what);
    }
}

/// Now an action meets it, now a look does. Once it has done so by itself twice, no action is an excuse for it.
#[test]
fn what_goes_on_and_off_is_known_although_actions_meet_it_too() {
    let says = |text: &str| page(&["Title", text]);
    let arrow = |top: f64| {
        let mut page = page(&["Title"]);
        page.nodes.push(node(Role::Text, "Up", part(top, 0.4, 0.6)));
        page
    };
    for (on, off) in [
        (says("REC"), page(&["Title"])),
        (says("Swipe up"), says("Tap to open")),
        (arrow(0.5), arrow(0.54)),
    ] {
        let mut story = Story::begin(on.clone());
        let mut ms = 0;
        // What an action finds after it, and what the next look finds.
        let mut round = |all: [[&Tree; 2]; 3]| {
            all.map(|[done, seen]| {
                ms += 3900;
                let change = story.act(ms - 3000, done.clone());
                story.wait(ms, seen.clone());
                change.changed
            })
        };
        round([[&off, &off], [&on, &off], [&off, &on]]);
        round([[&off, &off], [&on, &off], [&off, &on]]);
        for _ in 0..3 {
            // Before the second action it had stood still for longer than a habit is known.
            let told = round([[&off, &off], [&on, &off], [&off, &on]]);
            assert_eq!(told, [false, true, false]);
        }
    }
}

/// The agent has closed it and opened it again, so nothing is left of that when it comes by itself.
#[test]
fn what_an_action_brought_back_is_not_missing_any_more() {
    let (with, without) = (page(&["Title", "REC"]), page(&["Title"]));
    let mut story = Story::begin(with.clone());
    story.act(900, without.clone());
    story.act(1800, with.clone());
    story.wait(5000, without.clone());
    story.wait(8000, with);
    let change = story.act(8900, without);
    assert!(!change.changed, "{:?}", change.what);
}

/// The answer of the last action has come to its end, and that of the next one may go on as well.
#[test]
fn a_status_with_a_step_in_between_is_told_every_time() {
    let status = |text: &str| page(&["Tea", text]);
    for pause in [3000, 200] {
        let mut story = Story::begin(status("Saved"));
        let mut ms = 0;
        for time in 0..5 {
            for (done, then) in [("Unsaved changes", "Unsaved changes"), ("Saving…", "Saved")] {
                let change = story.act(ms + 900, status(done));
                assert!(change.changed, "{pause}, {time}: {:?}", change.what);
                ms += 900 + pause;
                story.wait(ms, status(then));
            }
        }
    }
}

/// What the page did once while it loaded is not held against the actions on it.
#[test]
fn what_was_slow_to_come_once_is_told_every_time_too() {
    let status = |text: &str| page(&["Tea", text]);
    let mut story = Story::begin(status("Loading"));
    story.wait(1000, status("Ready"));
    let again = |mut story: Story, rest: &Tree, done: &Tree| {
        for time in 0..4 {
            let ms = 6000 + 4000 * time;
            story.wait(ms, rest.clone());
            let change = story.act(ms + 900, done.clone());
            assert!(change.changed, "{time}: {:?}", change.what);
        }
    };
    again(story, &status("Ready"), &status("Saved"));
    // The first toast came after its action had been answered.
    let (rest, toast) = (page(&["Tea"]), page(&["Tea", "Added to cart"]));
    let mut story = Story::begin(rest.clone());
    story.wait(1000, toast.clone());
    story.wait(3000, rest.clone());
    story.wait(5500, rest.clone());
    again(story, &rest, &toast);
}

/// The toast outlives the next action, which has nothing to do with it.
#[test]
fn what_ends_after_another_action_is_told_every_time_too() {
    let (rest, toast) = (["Tea", "Ready"], ["Tea", "Saved", "Added to cart"]);
    let mut story = Story::begin(page(&rest));
    for time in 0..3 {
        let ms = 9000 * time;
        story.wait(ms, page(&rest));
        let change = story.act(ms + 900, page(&toast));
        assert!(change.changed, "{time}: {:?}", change.what);
        let mut other = page(&toast);
        other.nodes[0].label = "Milk".into();
        assert!(story.act(ms + 2000, other).changed);
        story.act(ms + 3000, page(&toast));
    }
}

/// The page that an action opened is no answer of it that goes away again.
#[test]
fn what_runs_on_a_page_that_was_just_opened_is_known_as_soon_as_before() {
    let news = |text: &str| page(&["News", "a", "b", "c", "d", text]);
    let mut story = Story::begin(page(&["Title"]));
    story.act(900, news("Rain"));
    story.wait(4000, news("Sun"));
    let change = story.act(4900, news("Wind"));
    assert!(!change.changed, "{:?}", change.what);
    // Also when the first look came before it changed.
    let mut story = Story::begin(page(&["Title"]));
    story.act(900, news("Rain"));
    story.wait(1500, news("Rain"));
    story.wait(4000, news("Sun"));
    let change = story.act(4900, news("Wind"));
    assert!(!change.changed, "{:?}", change.what);
}

/// What is done there has an answer that goes on, as anywhere else.
#[test]
fn a_status_on_a_page_that_was_just_opened_is_told_every_time() {
    let form = |status: &str| page(&["Address", "a", "b", "c", "d", status]);
    let mut story = Story::begin(page(&["Title"]));
    story.act(900, form("Ready"));
    story.wait(4000, form("Ready"));
    for time in 0..4 {
        let ms = 4900 + 4000 * time;
        let change = story.act(ms, form("Saving…"));
        assert!(change.changed, "{time}: {:?}", change.what);
        story.wait(ms + 3000, form("Saved"));
    }
}

/// One of several chips was chosen by the action and fell back. That says nothing of the others.
#[test]
fn a_choice_that_falls_back_does_not_speak_for_the_others() {
    let chips = |chosen: Option<usize>| {
        let mut page = page(&["Size 1", "Size 2", "Size 3"]);
        if let Some(chosen) = chosen {
            page.nodes[chosen].checked = Some(true);
        }
        page
    };
    let mut story = Story::begin(chips(Some(0)));
    assert!(story.act(900, chips(Some(1))).changed);
    story.wait(1500, chips(Some(0)));
    let change = story.act(2300, chips(Some(2)));
    assert!(change.changed, "{:?}", change.what);
    let by_itself = |line: &String| line.contains("by itself");
    assert!(!change.what.iter().any(by_itself), "{:?}", change.what);
}
