//! What ends a batch, and what the agent hears of the steps before. tests/flow.rs has the rest.

use mirror_input::{Area, EyesError, FrontApp, Tree};

use super::super::stage::{List, Scene, Stage};
use super::*;
use crate::agent::sample::{Page, button, field, row};
use crate::protocol::Level;

fn counter(scene: &Scene) -> Tree {
    let mut page = Page::new();
    page.button("Count", 0.2);
    page.text(&format!("Count: {}", scene.fingers.len()), 0.4);
    page.top(field("Name", "correct horse", row(0.6)));
    page.0
}

async fn batch(stage: &mut Stage, steps: Value) -> Outcome {
    run(json!({ "steps": steps }), &mut stage.kit).await
}

fn step(tool: &str, args: Value) -> Value {
    json!({"tool": tool, "args": args})
}

fn count() -> Value {
    step("tap_text", json!({"text": "Count", "role": "button"}))
}

fn drawing(seconds: f64) -> Value {
    // 1.5 screen widths a second, back and forth.
    let times = (seconds * 1.5 / 0.8).round() as usize;
    let path = format!("M0 0 {}", "H10 H0 ".repeat(times / 2));
    step(
        "draw",
        json!({"path": path, "view_box": [0, 0, 10, 10], "frame": [0.1, 0.1, 0.9, 0.5]}),
    )
}

#[tokio::test(start_paused = true)]
async fn it_tells_each_step_in_a_line_and_the_screen_at_the_end() {
    let mut stage = Stage::showing(counter).await;
    let done = batch(
        &mut stage,
        json!([count(), step("observe", json!({})), count()]),
    );
    let done = done.await.unwrap();
    let lines: Vec<&str> = done.text.lines().collect();
    assert!(lines[0].starts_with("1. tap_text: Tapped “Count” (button). "));
    assert_eq!(lines[1], "2. observe: Read the screen.");
    assert!(lines[2].starts_with("3. tap_text: "), "{}", done.text);
    assert!(lines[3].starts_with("Observation t"), "{}", done.text);
    assert!(done.text.contains("“Count: 2”"), "{}", done.text);
    assert!(lines[..3].iter().all(|line| line.chars().count() < 200));
    let steps = done.ok["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 3);
    assert_eq!(steps[0]["ok"]["changed"], true);
    assert_eq!(done.ok["screen"]["source"], "tree");
}

#[tokio::test(start_paused = true)]
async fn a_step_that_shows_the_screen_is_the_last_word() {
    let mut stage = Stage::showing(counter).await;
    let wait = step("wait_for", json!({"target": {"label": "Count: 1"}}));
    let done = batch(&mut stage, json!([count(), wait])).await.unwrap();
    assert!(done.text.contains("\n2. wait_for: It is there.\nObserv"));
    assert_eq!(done.text.matches("Observation t").count(), 1);
}

#[tokio::test(start_paused = true)]
async fn the_first_step_that_fails_ends_it() {
    let mut stage = Stage::showing(counter).await;
    let missing = step("tap_text", json!({"text": "Cound"}));
    let steps = json!([count(), missing, count(), count()]);
    let error = batch(&mut stage, steps).await.unwrap_err();
    assert_eq!(error.code, "NOT_FOUND");
    for part in [
        "stopped at step 2 of 4, tap_text. Nothing on the screen says “Cound”",
        "Done before it:\n1. tap_text: Tapped “Count”",
        "not started",
        "Settings shows “Count”, “Count: 1”, “Name” now.",
    ] {
        assert!(error.message.contains(part), "{}", error.message);
    }
    assert!(!error.message.contains("horse"), "never what was typed");
    let data = error.data.unwrap();
    assert_eq!((&data["step"], &data["steps"]), (&json!(2), &json!(4)));
    assert!(!data["candidates"].as_array().unwrap().is_empty());
    assert_eq!(stage.phone.fingers().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn every_step_needs_the_permission_that_it_needs_alone() {
    let mut stage = Stage::showing(counter).await;
    stage.kit.level = Level::View;
    let steps = json!([step("observe", json!({})), count()]);
    let error = batch(&mut stage, steps).await.unwrap_err();
    assert_eq!(error.code, "NOT_PERMITTED");
    assert!(error.message.contains("step 2 of 2"), "{}", error.message);
    assert!(stage.phone.fingers().is_empty());
}

#[tokio::test(start_paused = true)]
async fn what_cannot_be_a_step_is_refused_before_the_first_one() {
    let mut stage = Stage::showing(counter).await;
    let other = [
        ("batch", json!({"steps": [count()]}), "no other batch"),
        ("ask_human", json!({"reason": "help"}), "waits for a person"),
        (
            "install_app",
            json!({"path": "/a.apk"}),
            "waits for a person",
        ),
        (
            "uninstall_app",
            json!({"name": "Demo"}),
            "waits for a person",
        ),
        ("record_screen", json!({"on": true}), "a call of its own"),
        (
            "push_file",
            json!({"from": "a", "to": "b"}),
            "a call of its own",
        ),
        (
            "pull_file",
            json!({"from": "a", "to": "b"}),
            "a call of its own",
        ),
        ("shell", json!({"command": "ls"}), "a call of its own"),
        ("stop_app", json!({"name": "Demo"}), "a call of its own"),
        (
            "open_url",
            json!({"url": "https://example.com"}),
            "a call of its own",
        ),
        ("phone_status", json!({}), "a call of its own"),
        (
            "virtual_desktop",
            json!({"action":"home"}),
            "a call of its own",
        ),
        ("list_phones", json!({}), "a call of its own"),
        ("observe", json!({"image": true}), "after the batch"),
        ("observe", json!({"source": "ocr"}), "after the batch"),
        // Those that only the app may ask.
        ("inspect_app", json!({"path": "/a.apk"}), "no such tool"),
        ("rest", json!({}), "no such tool"),
        ("cancel", json!({"id": 1}), "no such tool"),
    ];
    for (tool, args, why) in other {
        let error = batch(&mut stage, json!([count(), step(tool, args)])).await;
        let error = error.unwrap_err();
        assert_eq!(error.code, "INVALID_ARGUMENT", "{tool}");
        assert!(error.message.contains("Step 2 "), "{}", error.message);
        assert!(error.message.contains(why), "{}", error.message);
    }
    for steps in [
        json!([]),
        json!(null),
        json!([count(), {}]),
        json!(["home"]),
    ] {
        let error = batch(&mut stage, steps).await.unwrap_err();
        assert_eq!(error.code, "INVALID_ARGUMENT");
    }
    assert!(stage.phone.fingers().is_empty());
    assert_eq!(stage.phone.readings(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_target_that_never_works_is_refused_before_the_first_step_too() {
    let mut stage = Stage::showing(counter).await;
    let point = json!({"observation_id": "t1", "x": 0.5, "y": 0.5});
    let control = json!({"observation_id": "t1", "ref": "e1"});
    let word = json!({"observation_id": "o1", "ref": "o2"});
    let other = [
        ("wait_for", json!({"target": point}), "Coordinates do not"),
        ("wait_for", json!({"target": control}), "set gone"),
        ("wait_for", json!({}), "exactly one way"),
        (
            "wait_for",
            json!({"target": {"label": "OK"}, "timeout_s": 60}),
            "0 to 50",
        ),
        (
            "scroll",
            json!({"show": "below", "until": point}),
            "Coordinates do not",
        ),
        ("scroll", json!({"show": "down"}), "arguments are wrong"),
        ("tap", json!({}), "exactly one way"),
        ("tap_text", json!({"text": ""}), "not empty"),
        ("tap", json!({ "at": word }), "Use its x and y"),
        (
            "swipe",
            json!({"from": word, "to": point}),
            "Use its x and y",
        ),
        (
            "type_text",
            json!({"text": "a", "into": word}),
            "Use its x and y",
        ),
    ];
    for (tool, args, why) in other {
        let error = batch(&mut stage, json!([count(), step(tool, args)])).await;
        let error = error.unwrap_err();
        assert_eq!(error.code, "INVALID_ARGUMENT", "{tool}: {error:?}");
        for part in ["Step 2", tool, why, "Nothing was done."] {
            assert!(error.message.contains(part), "{}", error.message);
        }
    }
    assert!(stage.phone.fingers().is_empty());
    assert_eq!(stage.phone.readings(), 0);
}

#[tokio::test(start_paused = true)]
async fn an_observation_that_nobody_gave_is_refused_wherever_it_is_named() {
    let mut stage = Stage::showing(counter).await;
    let nowhere = json!({"observation_id": "foo", "ref": "e1"});
    for (tool, args) in [
        ("tap", json!({ "at": nowhere })),
        ("double_tap", json!({ "at": nowhere })),
        ("long_press", json!({ "at": nowhere })),
        ("swipe", json!({"from": nowhere, "to": "Name"})),
        ("swipe", json!({"from": "Name", "to": nowhere})),
        ("type_text", json!({"text": "a", "into": nowhere})),
        ("scroll", json!({"show": "below", "until": nowhere})),
        ("wait_for", json!({"target": nowhere, "gone": true})),
    ] {
        let error = batch(&mut stage, json!([count(), step(tool, args)])).await;
        let error = error.unwrap_err();
        assert_eq!(error.code, "INVALID_ARGUMENT", "{tool}: {error:?}");
        let start = format!("Step 2 is wrong, {tool}: There is no observation foo.");
        assert!(error.message.starts_with(&start), "{}", error.message);
    }
    assert!(stage.phone.fingers().is_empty());
    assert_eq!(stage.phone.readings(), 0);
}

/// The agent did get it, and whether it still fits is a matter of the screen.
#[tokio::test(start_paused = true)]
async fn an_old_observation_is_told_in_its_turn() {
    let mut stage = Stage::showing(counter).await;
    let seen = batch(&mut stage, json!([step("observe", json!({}))])).await;
    let id = seen.unwrap().ok["screen"]["observation_id"].clone();
    let tap = step("tap", json!({"at": {"observation_id": id, "ref": "e1"}}));
    batch(&mut stage, json!([tap])).await.unwrap();
    for forgotten in [false, true] {
        if forgotten {
            stage.kit.seen.lock().unwrap().forget();
        }
        let error = batch(&mut stage, json!([count(), tap])).await.unwrap_err();
        assert_eq!(error.code, "STALE_REF", "{error:?}");
        assert!(error.message.contains("step 2 of 2"), "{}", error.message);
    }
    assert_eq!(stage.phone.fingers().len(), 3);
}

/// A list rolls on after a swipe, for less than a second. "Pay" is in it.
fn rolling(scene: &Scene) -> Tree {
    let mut page = Page::new();
    let quiet = scene.quiet.unwrap_or_default().as_secs_f64();
    let moved = (quiet / 0.9).min(1.0);
    page.button("Pay", 0.6 - 0.3 * moved);
    page.0
}

fn swipe() -> Value {
    // Chosen in a picture, so that it works when the controls cannot be read either.
    let at = |y: f64| json!({"observation_id": "o1", "x": 0.5, "y": y});
    step("swipe", json!({"from": at(0.8), "to": at(0.5)}))
}

#[tokio::test(start_paused = true)]
async fn the_screen_comes_to_rest_after_a_step_that_only_sends() {
    let second = Duration::from_secs(1);
    let mut stage = Stage::moving(second, rolling).await;
    let done = batch(&mut stage, json!([swipe()])).await.unwrap();
    assert!(done.text.contains("“Pay” (0.5, 0.33)"), "{}", done.text);
    assert_eq!(done.ok["screen"]["source"], "tree");

    let mut stage = Stage::moving(second, rolling).await;
    let pay = step("tap_text", json!({"text": "Pay"}));
    batch(&mut stage, json!([swipe(), pay])).await.unwrap();
    assert_eq!(stage.phone.fingers()[1].0, (0.5, 0.33));

    let home = step("press", json!({"key": "home"}));
    let mut stage = Stage::moving(second, |scene| {
        let mut page = Page::new();
        let is_home = scene.quiet.is_some_and(|quiet| quiet.as_secs_f64() > 0.5);
        page.button(if is_home { "Phone" } else { "Pay" }, 0.6);
        page.0
    })
    .await;
    let done = batch(&mut stage, json!([home])).await.unwrap();
    assert!(done.text.contains("“Phone”"), "{}", done.text);
}

/// On an iPhone 14 Plus, neither was there for 0.3 s.
#[tokio::test(start_paused = true)]
async fn the_app_below_a_question_is_waited_for() {
    let mut stage = Stage::iphone(|scene| {
        let quiet = scene.quiet.map_or(0.0, |quiet| quiet.as_secs_f64());
        let mut page = Page::new();
        page.0.app = None;
        if scene.quiet.is_none() {
            page.button("Allow", 0.6);
            let id = "com.apple.springboard".into();
            page.0.app = Some(FrontApp {
                name: "a question of iOS".into(),
                id,
            });
        } else if quiet > 0.6 {
            page = Page::new();
            page.button("Pay", 0.6);
        }
        page.0
    })
    .await;
    let steps = json!([step("tap_text", json!({"text": "Allow"}))]);
    let done = batch(&mut stage, steps).await.unwrap();
    assert!(done.text.contains(" opened."), "{done:?}");
    assert!(!done.text.contains("is not in front any more"), "{done:?}");
}

/// What the app does until then is not what the key did.
#[tokio::test(start_paused = true)]
async fn the_home_key_is_not_done_before_the_app_has_gone() {
    let press = || step("press", json!({"key": "home"}));
    for loads in [false, true] {
        let mut stage = Stage::iphone(move |scene| {
            let mut page = Page::new();
            let quiet = scene.quiet.map_or(0.0, |quiet| quiet.as_secs_f64());
            page.button("Pay", 0.6);
            if loads && quiet > 0.2 {
                page.button("Loaded", 0.8);
            }
            if quiet > 1.1 {
                page = Page::new();
                page.button("Phone", 0.9);
                page.0.app = None;
            }
            page.0
        })
        .await;
        let done = batch(&mut stage, json!([press()])).await.unwrap();
        assert!(done.text.contains("is not in front any more"), "{done:?}");
        assert!(!done.text.contains("Loaded"), "{done:?}");
    }

    // One that never goes away does not take the time of the whole call.
    let mut stage = Stage::iphone(counter).await;
    let begun = Instant::now();
    batch(&mut stage, json!([press()])).await.unwrap();
    assert!(begun.elapsed().as_secs() < 4, "{:?}", begun.elapsed());
}

#[tokio::test(start_paused = true)]
async fn a_step_that_was_sent_stays_done_when_the_screen_cannot_be_read() {
    for look in [
        |_: &Scene| Err(EyesError::NotResponding),
        |_: &Scene| Err(EyesError::Unsupported),
    ] {
        let mut stage = Stage::new(Duration::ZERO, look).await;
        let done = batch(&mut stage, json!([swipe(), swipe()])).await.unwrap();
        assert!(done.text.ends_with("cannot be read right now."), "{done:?}");
        assert_eq!(stage.phone.fingers().len(), 2);
    }
    let mut stage = Stage::hanging(|_| true, rolling_or_error).await;
    let began = Instant::now();
    let error = batch(&mut stage, json!([swipe()])).await.unwrap_err();
    assert_eq!(error.code, "UNKNOWN_OUTCOME");
    assert!(began.elapsed().as_secs_f64() < 57.0);
}

fn rolling_or_error(scene: &Scene) -> Result<Tree, EyesError> {
    Ok(rolling(scene))
}

#[tokio::test(start_paused = true)]
async fn a_step_that_cannot_finish_in_time_is_not_started() {
    let mut stage = Stage::showing(counter).await;
    let began = Instant::now();
    let steps = json!([drawing(30.0), drawing(30.0), count()]);
    let error = batch(&mut stage, steps).await.unwrap_err();
    assert_eq!(error.code, "TIMEOUT");
    for part in ["step 2 of 3, draw", "not started", "50 s", "1. draw: Drew"] {
        assert!(error.message.contains(part), "{}", error.message);
    }
    assert_eq!(stage.phone.fingers().len(), 1);
    let time = began.elapsed().as_secs_f64();
    assert!((25.0..35.0).contains(&time), "{time}");
}

/// On an iPhone the letters go out one by one. Half of a text in a field is worse than none.
#[tokio::test(start_paused = true)]
async fn a_long_text_is_not_started_without_the_time_for_it() {
    let types = |letters: usize| {
        step(
            "type_text",
            json!({"text": "a".repeat(letters), "into": "Name"}),
        )
    };
    let nothing_was_typed = |error: CallError| match error.code.as_str() {
        "TIMEOUT" => assert!(error.message.contains("not started"), "{}", error.message),
        code => panic!("{code}: {}", error.message),
    };
    // 20 s are left, and 300 letters take 22.
    let mut stage = Stage::iphone(counter).await;
    let steps = json!([drawing(30.0), types(300)]);
    nothing_was_typed(batch(&mut stage, steps).await.unwrap_err());
    assert_eq!(
        stage.phone.fingers().len(),
        1,
        "it did not even tap the field"
    );

    // Here the phone says that it takes no text at all, so it was asked.
    for (seconds, letters) in [(30.0, 100), (0.0, 400), (0.0, 20_000)] {
        let mut stage = Stage::iphone(counter).await;
        let steps = json!([drawing(seconds), types(letters)]);
        let error = batch(&mut stage, steps).await.unwrap_err();
        assert_ne!(error.code, "TIMEOUT", "{letters}: {}", error.message);
    }
    // An Android phone gets the whole text at once.
    let mut stage = Stage::showing(counter).await;
    let steps = json!([drawing(30.0), types(600)]);
    let error = batch(&mut stage, steps).await.unwrap_err();
    assert_ne!(error.code, "TIMEOUT", "{}", error.message);
}

/// The step has read the screen once it was still, and nothing was done since.
#[tokio::test(start_paused = true)]
async fn what_the_last_step_read_is_the_screen_at_the_end() {
    let mut stage = Stage::showing(counter).await;
    let done = batch(&mut stage, json!([count()])).await.unwrap();
    assert!(done.text.contains("“Count: 1”"), "{}", done.text);
    assert_eq!(stage.phone.readings(), 2, "before the tap, and after it");
    // The refs are good for the next call.
    let id = &done.ok["screen"]["observation_id"];
    let tap = step("tap", json!({"at": {"observation_id": id, "ref": "e1"}}));
    batch(&mut stage, json!([tap])).await.unwrap();

    // An app that hangs from then on takes nothing back.
    let mut stage = Stage::hanging(|scene| scene.reading > 2, |scene| Ok(counter(scene))).await;
    let done = batch(&mut stage, json!([count()])).await.unwrap();
    assert!(done.text.contains("“Count: 1”"), "{}", done.text);
}

#[tokio::test(start_paused = true)]
async fn it_ends_after_fifty_seconds_whatever_its_steps_do() {
    let far = step(
        "scroll",
        json!({"show": "below", "until": {"label": "Nowhere"}}),
    );
    let never = json!({"target": {"label": "Nowhere"}, "timeout_s": 50});
    for last in [far, step("wait_for", never)] {
        let look = |scene: &Scene| {
            let area = Area(0.0, 0.1, 1.0, 0.9);
            let mut list = List::rows(area, 1000, 0.08, scene.down(79.0));
            list.page.top(button("Count", Area(0.0, 0.92, 1.0, 1.0)));
            list.page.0
        };
        let mut stage = Stage::showing(look).await;
        let began = Instant::now();
        let steps = json!([drawing(20.0), last, count()]);
        let error = batch(&mut stage, steps).await.unwrap_err();
        assert_eq!(error.code, "TIMEOUT");
        assert!(error.message.contains("step 2 of 3"), "{}", error.message);
        let time = began.elapsed().as_secs_f64();
        assert!((44.0..52.0).contains(&time), "{time}");
        // A taps down here would be the step after it.
        let fingers = stage.phone.fingers();
        assert!(fingers.iter().all(|(from, _)| from.1 < 0.9));
    }
}

#[tokio::test(start_paused = true)]
async fn it_says_when_the_batch_and_not_the_step_ended_the_wait() {
    let done = json!({"label": "Done"});
    let mut stage = Stage::showing(counter).await;
    let wait = step("wait_for", json!({"target": done, "timeout_s": 40}));
    let steps = json!([drawing(30.0), wait]);
    let error = batch(&mut stage, steps).await.unwrap_err();
    assert_eq!(error.code, "TIMEOUT");
    for part in ["of its 50 s", "Call wait_for again"] {
        assert!(error.message.contains(part), "{}", error.message);
    }

    // Its own time was over.
    let mut stage = Stage::showing(counter).await;
    let wait = step("wait_for", json!({"target": done, "timeout_s": 5}));
    let error = batch(&mut stage, json!([count(), wait])).await.unwrap_err();
    assert!(!error.message.contains("50 s"), "{}", error.message);
}

#[tokio::test(start_paused = true)]
async fn a_phone_that_hangs_cannot_hold_it_longer() {
    let look = |_: &Scene| Err(EyesError::NotResponding);
    let mut stage = Stage::new(Duration::from_secs(600), look).await;
    let began = Instant::now();
    let error = batch(&mut stage, json!([count(), count()])).await;
    let error = error.unwrap_err();
    assert_eq!(error.code, "UNKNOWN_OUTCOME");
    assert!(error.message.contains("cut off"), "{}", error.message);
    assert!(began.elapsed().as_secs_f64() < 57.0);
}

#[tokio::test(start_paused = true)]
async fn after_a_step_a_lost_phone_leaves_the_outcome_open() {
    for (lost_after, code) in [(0, "PHONE_NOT_READY"), (1, "UNKNOWN_OUTCOME")] {
        let look = move |scene: &Scene| match scene.reading {
            // One before the tap, and one after it.
            reading if reading > 2 * lost_after => Err(EyesError::NotConnected),
            _ => Ok(counter(scene)),
        };
        let mut stage = Stage::new(Duration::from_millis(10), look).await;
        let error = batch(&mut stage, json!([count(), count()])).await;
        let error = error.unwrap_err();
        assert_eq!(error.code, code);
        let warns = error.message.contains("do not send the whole batch again");
        assert_eq!(warns, lost_after > 0, "{}", error.message);
    }
    // To look does nothing that could be done twice.
    let look = |scene: &Scene| match scene.reading {
        1 => Ok(counter(scene)),
        _ => Err(EyesError::NotConnected),
    };
    let mut stage = Stage::new(Duration::from_millis(10), look).await;
    let steps = json!([step("observe", json!({})), count()]);
    let error = batch(&mut stage, steps).await.unwrap_err();
    assert_eq!(error.code, "PHONE_NOT_READY", "{}", error.message);
}

/// The desk asks for this at any moment.
#[test]
fn it_says_how_far_it_was_wherever_it_ended() {
    let lost = || error("UNKNOWN_OUTCOME", "Lost.");
    let steps = |lines: &[&str]| Progress {
        tools: vec!["tap".into(), "press".into()],
        lines: lines.iter().map(|&line| line.into()).collect(),
    };
    let first = steps(&[]).stopped(lost());
    let expected = "The batch stopped at step 1 of 2, tap. Lost.\nNothing was done before it.\n\
                    What comes after it was not started.";
    assert_eq!(first.message, expected);
    assert_eq!(first.data, Some(json!({"step": 1, "steps": 2})));
    // While it read the screen at the end.
    let last = steps(&["1. tap", "2. press"]).stopped(lost());
    let expected = "The batch stopped after the last of its 2 steps. Lost.\nDone before it:\n\
                    1. tap\n2. press";
    assert_eq!(last.message, expected);
    assert_eq!(last.data, Some(json!({"step": 2, "steps": 2})));

    assert_eq!(steps(&["1. tap"]).stopped(cancelled()), cancelled());
    assert_eq!(Progress::default().stopped(lost()), lost(), "no batch");
}
