use mirror_input::{AppsError, EyesError, Role, Tree, Typed};
use serde_json::json;

use super::super::change::{self, Change};
use super::super::find::{self, Hit, Target};
use super::super::observe::Observations;
use super::super::sample::*;
use super::*;

fn hit(tree: &Tree, target: serde_json::Value) -> Hit {
    let target = Target::parse(&target).unwrap();
    find::aim(&mut Observations::default(), tree, &target).unwrap()
}

fn say(before: &Page, target: serde_json::Value, act: impl FnOnce(&mut Tree)) -> String {
    let hit = hit(&before.0, target);
    let mut now = before.0.clone();
    act(&mut now);
    let change = change::between(&before.0, &now, Some(&hit), None);
    acted("Tapped", Some(&hit), &change)
}

#[test]
fn a_switch_says_its_new_state() {
    let mut page = Page::new();
    let line = page.switch_row("Bluetooth", "", false, 0.1);
    let turn_on = |now: &mut Tree| now.nodes[line + 2].checked = Some(true);
    assert_eq!(
        say(&page, json!("Bluetooth"), turn_on),
        "Tapped “Bluetooth” (switch). It is on now."
    );
}

#[test]
fn a_row_that_was_chosen_is_not_called_on() {
    let mut page = Page::new();
    page.button("Orders", 0.1);
    let choose = |now: &mut Tree| now.nodes[0].checked = Some(true);
    assert_eq!(
        say(&page, json!("Orders"), choose),
        "Tapped “Orders” (button). It is selected now."
    );
}

#[test]
fn everything_that_changed_is_in_the_line() {
    let mut page = Page::new();
    page.text("Count 5", 0.1);
    page.button("Add", 0.3);
    let text = say(&page, json!("Add"), |now| {
        now.nodes[0].label = "Count 6".into();
        now.nodes.push(node(Role::Text, "Saved", row(0.5)));
    });
    assert_eq!(
        text,
        "Tapped “Add” (button). “Count 5” became “Count 6”. “Saved” appeared."
    );
}

#[test]
fn nothing_changed_is_said_as_it_is() {
    let mut full = Page::new();
    for line in 0..16 {
        full.button(&format!("B{line}"), line as f64 * 0.0625);
    }
    assert_eq!(
        say(&full, json!("B3"), |_| ()),
        "Tapped “B3” (button). Nothing changed."
    );
    // The picture may still tell. The app looks, and says so.
    let mut page = Page::new();
    page.button("Draw", 0.1);
    assert_eq!(
        say(&page, json!("Draw"), |_| ()),
        "Tapped “Draw” (button). No control changed."
    );
}

#[test]
fn a_clock_is_not_taken_for_an_effect() {
    let change = Change {
        what: vec!["“0:06” became “0:07”, which also changes by itself".into()],
        ..Change::default()
    };
    assert_eq!(
        acted("Pressed home", None, &change),
        "Pressed home. Nothing changed. “0:06” became “0:07”, which also changes by itself."
    );
}

#[test]
fn more_than_ten_changes_are_counted() {
    let change = Change {
        changed: true,
        what: vec!["“A” appeared".into()],
        more: 12,
        ..Change::default()
    };
    assert_eq!(
        acted("Scrolled down", None, &change),
        "Scrolled down. “A” appeared. And 12 more changes."
    );
}

#[test]
fn a_bare_point_says_where_it_was() {
    let mut page = Page::new();
    page.button("Play", 0.1);
    let mut seen = Observations::after(0);
    seen.observe(&page.0, (1, 2));
    let mut at = |x: f64, y: f64| {
        let target = json!({"observation_id": "t1", "x": x, "y": y});
        let hit = find::aim(&mut seen, &page.0, &Target::parse(&target).unwrap()).unwrap();
        acted("Tapped", Some(&hit), &Change::default())
    };
    assert_eq!(
        at(0.25, 0.12),
        "Tapped (0.25, 0.12) on “Play” (button). Nothing changed."
    );
    assert_eq!(at(0.25, 0.7), "Tapped (0.25, 0.7). Nothing changed.");
}

#[test]
fn a_ref_that_is_stale_says_what_to_do_next() {
    let error: CallError = Miss::Stale("t3".into()).into();
    assert_eq!(error.code, "STALE_REF");
    assert!(error.message.contains("t3"));
    assert!(error.message.contains("observe") && error.message.contains("tap_text"));
}

#[test]
fn every_error_of_the_phone_has_a_code_and_a_next_step() {
    let expected = [
        (EyesError::Busy, "TREE_BUSY"),
        (EyesError::NotResponding, "APP_NOT_RESPONDING"),
        (EyesError::RunnerRequired, "RUNNER_REQUIRED"),
        (EyesError::RunnerOutdated, "RUNNER_OUTDATED"),
        (EyesError::RunnerFailed("expired".into()), "RUNNER_FAILED"),
        (
            EyesError::FieldRefused("only digits belong there"),
            "FIELD_REFUSED",
        ),
        (EyesError::NotEmptied, "FIELD_REFUSED"),
        (EyesError::Gone, "STALE_REF"),
        (EyesError::Unsupported, "UNSUPPORTED"),
        (EyesError::NotConnected, "PHONE_NOT_READY"),
        (EyesError::Failed("no answer".into()), "PHONE_NOT_READY"),
    ];
    for (error, code) in expected {
        let told = phone(&error);
        assert_eq!(told.code, code);
        // What happened, then what to do.
        assert!(told.message.matches(". ").count() >= 1, "{}", told.message);
    }
    assert!(
        phone(&EyesError::RunnerFailed("expired".into()))
            .message
            .contains("expired")
    );
    let refused = EyesError::FieldRefused("only digits belong there");
    assert!(phone(&refused).message.contains("only digits belong there"));
}

/// The same build again would be as old as before.
#[test]
fn a_runner_that_is_too_old_is_built_from_newer_sources() {
    let message = phone(&EyesError::RunnerOutdated).message;
    let steps = ["update", "build", "install"].map(|step| message.find(step));
    assert!(steps.iter().all(Option::is_some), "{message}");
    assert!(steps.is_sorted(), "{message}");
}

#[test]
fn the_seven_days_are_only_named_when_the_signature_is_the_reason() {
    let told = |why: &str| phone(&EyesError::RunnerFailed(why.into())).message;
    for why in [
        "its signature ended on 2026-01-02; build and install it again",
        "iOS does not accept its signature. Either it has ended, then build and install it again",
    ] {
        assert!(told(why).contains("7 days"), "{why}");
    }
    for why in [
        "the iPhone is locked; unlock it and try again",
        "it did not start in time",
    ] {
        assert!(!told(why).contains("7 days"), "{why}");
        assert!(told(why).contains("docs/runner.md"), "{why}");
    }
}

#[test]
fn an_unknown_outcome_is_not_sent_again() {
    let page = {
        let mut page = Page::new();
        page.button("Pay", 0.1);
        page
    };
    let error = unknown("Tapped", Some(&hit(&page.0, json!("Pay"))));
    assert_eq!(error.code, "UNKNOWN_OUTCOME");
    assert!(error.message.starts_with("Tapped “Pay” (button), but"));
    assert!(error.message.contains("observe"));
}

/// The field says something else, and the agent has to see that it is the line break.
#[test]
fn a_line_break_that_the_app_changed_is_told() {
    let told = differs("a b", "a\nb");
    assert!(told.contains("says “a b”"), "{told}");
    let told = differs("a\r\n\n b, c", "a\n\nb, c");
    assert!(told.contains(r"says “a\n\n b, c”"), "{told}");
    let long = "word\n".repeat(40);
    let told = differs(&long.replacen("\n", ", ", 1), &long);
    assert!(told.contains("“word, word"), "{told}");
    assert!(told.contains(r"instead of “word\nword"), "{told}");
}

#[test]
fn a_reading_that_was_cut_does_not_say_that_nothing_changed() {
    let mut page = Page::new();
    page.button("Pay", 0.1);
    page.0.complete = false;
    let text = say(&page, json!("Pay"), |_| ());
    assert!(!text.contains("Nothing changed"), "{text}");
    assert!(text.contains("not be read to its end"), "{text}");
}

fn told(read_back: &Typed, secret: bool) -> Text<'_> {
    Text {
        read_back,
        added: false,
        secret,
        wanted: "12",
        notes: &[],
    }
}

/// What an agent reads of a field that says something else.
fn differs(held: &str, wanted: &str) -> String {
    let read_back = Typed::Differs(held.into());
    let text = Text {
        wanted,
        ..told(&read_back, false)
    };
    typed(None, &text, &Change::default())
}

#[test]
fn a_long_text_that_the_app_changed_is_told_to_the_letter() {
    let words: String = (0..40).map(|n| format!("word{n:02} ")).collect();
    let words = words.trim();

    // Cut here, or by the app?
    let short = differs(&words[..120], words);
    assert!(
        short.contains("only the first 120 of the 279 characters"),
        "{short}"
    );
    assert!(short.contains("ord16 w”"), "where it ends: {short}");

    let shouted = differs(&words.to_uppercase(), words);
    assert!(
        shouted.contains(&format!("“{}”", words.to_uppercase())),
        "{shouted}"
    );
    assert!(shouted.contains("from character 1 on"), "{shouted}");

    let other = words.replace("word30", "WORD30");
    let other = differs(&format!("{other} {}", "tail ".repeat(20)), words);
    assert!(
        other.contains("380 characters instead of 279"),
        "too long to be shown whole: {other}"
    );
    assert!(other.contains("from character 211 on"), "{other}");
    assert!(
        other.contains("WORD30") && other.contains("word30"),
        "{other}"
    );

    let empty = differs("", words);
    assert!(
        empty.contains("says “”, which is not what was typed. "),
        "{empty}"
    );

    let plain = differs("ADA", "Ada");
    assert!(
        plain.contains("says “ADA”, which is not what was typed. "),
        "{plain}"
    );
    assert!(!plain.contains("character"), "{plain}");
}

#[test]
fn what_was_typed_and_what_the_field_says() {
    let mut page = Page::new();
    page.top(field("Amount", "", row(0.1)));
    let hit = hit(&page.0, json!("Amount"));
    let mut now = page.0.clone();
    now.nodes[0].value = Some("12".into());
    let change = change::between(&page.0, &now, Some(&hit), None);
    let say =
        |read_back: Typed, secret: bool| typed(Some(&hit), &told(&read_back, secret), &change);
    assert_eq!(
        say(Typed::Same, false),
        "Typed into “Amount” (text_field). The field has exactly this text now. “Amount” says “12”."
    );
    assert_eq!(
        say(Typed::InBoxes, false),
        "Typed into “Amount” (text_field). Each box from there on has one letter of it now. “Amount” says “12”."
    );
    let differs = say(Typed::Differs("12".into()), false);
    assert!(
        differs.contains("“12”, which is not what was typed"),
        "{differs}"
    );
    let (mut was, mut is) = (page.0.clone(), now.clone());
    change::hide(&mut was, &mut is, 0);
    let hidden = change::between(&was, &is, Some(&hit), None);
    let secret = typed(
        Some(&hit),
        &told(&Typed::Differs("12".into()), true),
        &hidden,
    );
    assert!(!secret.contains("12"), "{secret}");
    let unknown = say(Typed::Unknown, false);
    assert!(unknown.contains("could not be read back"), "{unknown}");
    let text = Text {
        added: true,
        notes: &["It rained"],
        ..told(&Typed::Same, false)
    };
    let anywhere = typed(None, &text, &Change::default());
    assert!(anywhere.starts_with("Typed. "), "{anywhere}");
    assert!(
        anywhere.contains("behind what was there. It rained. "),
        "{anywhere}"
    );
}

#[test]
fn every_error_about_apps_has_a_code_and_a_next_step() {
    let expected = [
        (AppsError::Unsupported, "UNSUPPORTED"),
        (AppsError::NoSuchApp, "NOT_FOUND"),
        (AppsError::Refused("it is older".into()), "INVALID_ARGUMENT"),
        (AppsError::Timeout, "TIMEOUT"),
        (AppsError::DidNotOpen("it crashed".into()), "TIMEOUT"),
        (AppsError::NotConnected, "PHONE_NOT_READY"),
        (AppsError::Failed("no answer".into()), "PHONE_NOT_READY"),
    ];
    for (error, code) in expected {
        let told = apps(&error);
        assert_eq!(told.code, code);
        assert!(told.message.matches(". ").count() >= 1, "{}", told.message);
    }
    let refused = apps(&AppsError::Refused("it is older".into()));
    assert!(refused.message.contains("it is older"));
}

/// Whoever hears that it may have been done looks for an effect that there cannot be.
#[test]
fn a_question_that_took_too_long_can_be_asked_again() {
    let told = asked(&AppsError::Timeout);
    assert_eq!(told.code, "TIMEOUT");
    assert!(told.message.contains("Nothing was changed"), "{told:?}");
    assert!(told.message.contains("Try again once"), "{told:?}");
    for other in [AppsError::NoSuchApp, AppsError::Failed("no answer".into())] {
        assert_eq!(asked(&other), apps(&other));
    }
}

/// An Android phone looks by itself whether an app has come. Nothing else is about the app.
#[test]
fn only_an_app_that_did_not_open_leads_to_the_crash_reports() {
    let why = "the app crashed at once: no basket";
    let told = apps(&AppsError::DidNotOpen(why.into()));
    let expected = "It did not open. The app crashed at once: no basket. If it crashed, \
                    crash_logs says why.";
    assert_eq!(told.message, expected);
    let untrusted = "The phone does not trust this Mac. Ask the person to pair it.";
    for why in [untrusted, "no answer"] {
        let told = apps(&AppsError::Failed(why.into()));
        assert_eq!(told.code, "PHONE_NOT_READY");
        assert!(!told.message.contains("crash"), "{}", told.message);
    }
}

/// Such as "Open it with open_app, then call read_logs again."
#[test]
fn a_reason_that_already_says_what_to_do_stays_as_it_is() {
    let why = "the phone is locked. Ask the person to unlock it.";
    let said = "The phone is locked. Ask the person to unlock it.";
    for error in [
        AppsError::Refused(why.into()),
        AppsError::Failed(why.into()),
    ] {
        assert_eq!(apps(&error).message, said);
    }
}

#[test]
fn emptying_a_field_says_so() {
    let mut page = Page::new();
    page.top(field("Notes", "Ada", row(0.1)));
    let hit = hit(&page.0, json!("Notes"));
    let mut now = page.0.clone();
    now.nodes[0].value = Some(String::new());
    let gone = change::between(&page.0, &now, Some(&hit), None);
    let nothing = change::between(&page.0, &page.0, Some(&hit), None);
    let say = |read_back: Typed, secret: bool, change: &Change| {
        let text = Text {
            wanted: "",
            ..told(&read_back, secret)
        };
        typed(Some(&hit), &text, change)
    };
    assert_eq!(
        say(Typed::Same, false, &gone),
        "Emptied “Notes” (text_field). “Notes” is empty."
    );
    let refused = say(Typed::Differs("Ada".into()), false, &nothing);
    assert!(
        refused
            .starts_with("Tried to empty “Notes” (text_field). But the field still says “Ada”. "),
        "{refused}"
    );
    let secret = say(Typed::Differs("Ada".into()), true, &nothing);
    assert!(!secret.contains("Ada"), "{secret}");
    assert!(secret.contains("still a text in it"), "{secret}");
    let unread = say(Typed::Unknown, false, &nothing);
    assert!(unread.contains("could not be read back"), "{unread}");
}

/// Right after a page opened, one reading cannot tell a clock from an effect.
#[test]
fn a_time_that_may_run_is_told_as_one() {
    let mut page = Page::new();
    page.text("1.5 s", 0.1);
    page.button("Nothing", 0.3);
    let text = say(&page, json!("Nothing"), |now| {
        now.nodes[0].label = "2.4 s".into();
    });
    let begin = "Tapped “Nothing” (button). “1.5 s” became “2.4 s”. That may be a clock";
    assert!(text.starts_with(begin), "{text}");
}
