//! What `wait_for` makes of a screen that changes by itself, or cannot be read.

use mirror_input::Role;
use serde_json::json;

use super::super::stage::{Scene, Stage};
use super::*;
use crate::agent::Done;
use crate::agent::sample::{Page, button, node, row};

const FAST: Duration = Duration::from_millis(10);

fn page(labels: &[&str]) -> Tree {
    let mut page = Page::new();
    for (line, label) in labels.iter().enumerate() {
        page.top(button(label, row(0.1 + 0.1 * line as f64)));
    }
    page.0
}

async fn wait(stage: &Stage, args: Value) -> Result<Done, CallError> {
    run(args, &stage.kit).await
}

fn loading(scene: &Scene) -> Tree {
    match scene.time.as_secs() {
        0..4 => page(&["Loading", "Cancel"]),
        _ => page(&["Welcome", "Next"]),
    }
}

#[tokio::test(start_paused = true)]
async fn it_answers_with_the_screen_as_soon_as_it_comes_or_goes() {
    for args in [
        json!({"target": {"label": "Welcome"}}),
        json!({"target": {"label": "Loading"}, "gone": true, "timeout_s": 50}),
    ] {
        let stage = Stage::showing(loading).await;
        let began = Instant::now();
        let done = wait(&stage, args).await.unwrap();
        let time = began.elapsed().as_secs_f64();
        assert!((4.0..4.5).contains(&time), "{time}");
        let labels: Vec<&Value> = done.ok["elements"]
            .as_array()
            .unwrap()
            .iter()
            .map(|one| &one["label"])
            .collect();
        assert_eq!(labels, ["Welcome", "Next"]);
        assert!(done.text.contains("e2 button “Next”"), "{}", done.text);
        // Its refs are good for the next call.
        let id = &done.ok["observation_id"];
        let next = Target::parse(&json!({"observation_id": id, "ref": "e2"})).unwrap();
        let before = look::before(&stage.kit, &[&next]).await.unwrap();
        assert_eq!(look::aim(&stage.kit, &before, &next).unwrap().label, "Next");
    }
}

#[tokio::test(start_paused = true)]
async fn it_gives_up_in_time_and_says_what_is_there_instead() {
    for (args, seconds) in [
        (json!({"target": {"label": "Welcom back"}}), 10.0),
        (
            json!({"target": {"label": "Welcom back"}, "timeout_s": 2.5}),
            2.5,
        ),
        (
            json!({"target": {"label": "Welcom back"}, "timeout_s": 50}),
            50.0,
        ),
        (
            json!({"target": {"label": "Welcom back"}, "timeout_s": 0}),
            0.0,
        ),
    ] {
        let stage = Stage::showing(|_| page(&["Welcome", "Next"])).await;
        let began = Instant::now();
        let error = wait(&stage, args).await.unwrap_err();
        let time = began.elapsed().as_secs_f64();
        assert!((seconds..seconds + 0.1).contains(&time), "{time}");
        assert_eq!(error.code, "TIMEOUT");
        assert!(!error.message.contains("batch"), "{}", error.message);
        assert!(
            error
                .message
                .contains("Settings shows “Welcome”, “Next” now."),
            "{}",
            error.message
        );
        assert!(!error.message.contains('\n'), "{}", error.message);
        let near = &error.data.unwrap()["candidates"][0];
        assert_eq!(near["label"], "Welcome");
    }
}

#[tokio::test(start_paused = true)]
async fn what_stays_is_told_too() {
    for (seconds, told) in [(3.0, "3 s"), (1.9, "1.9 s")] {
        let stage = Stage::showing(|_| page(&["Loading"])).await;
        let args = json!({"target": {"label": "Loading"}, "gone": true, "timeout_s": seconds});
        let error = wait(&stage, args).await.unwrap_err();
        assert_eq!(error.code, "TIMEOUT");
        let still = format!("“Loading” is still on the screen after {told}.");
        assert!(error.message.starts_with(&still), "{}", error.message);
    }
}

#[tokio::test(start_paused = true)]
async fn a_control_outside_the_picture_has_not_come() {
    let look = |_: &Scene| {
        let mut page = Page::new();
        page.top(button("OK", row(0.5)));
        page.top(button("Imprint", row(1.4)));
        page.0
    };
    let stage = Stage::showing(look).await;
    let args = json!({"target": {"label": "Imprint"}, "timeout_s": 1});
    let error = wait(&stage, args).await.unwrap_err();
    assert_eq!(error.code, "TIMEOUT");
    assert!(error.message.contains("Scroll"), "{}", error.message);
}

/// The phone has to do something else as well, whatever a reading costs there.
#[tokio::test(start_paused = true)]
async fn it_asks_gently() {
    for (reading, most) in [(FAST, 40), (Duration::from_millis(200), 18)] {
        let stage = Stage::new(reading, |_| Ok(page(&["OK"]))).await;
        let args = json!({"target": {"label": "Done"}, "timeout_s": 10});
        assert_eq!(wait(&stage, args).await.unwrap_err().code, "TIMEOUT");
        let readings = stage.phone.readings();
        assert!((most / 2..=most).contains(&readings), "{readings}");
    }
}

/// The first reading also starts the Runner, and that says nothing about the next one.
#[tokio::test(start_paused = true)]
async fn a_slow_reading_does_not_make_it_blind_for_long() {
    const SLOW: Duration = Duration::from_secs(5);
    let late = |scene: &Scene| match scene.time.as_secs() {
        0..6 => Ok(page(&["Loading"])),
        _ => Ok(page(&["Welcome"])),
    };
    let stage = Stage::new(SLOW, late).await;
    let began = Instant::now();
    let args = json!({"target": {"label": "Welcome"}, "timeout_s": 50});
    wait(&stage, args).await.unwrap();
    let time = began.elapsed().as_secs_f64();
    assert!(time <= 11.1, "a look, a second, and the next look: {time}");

    // Also in between.
    let stage = Stage::new(SLOW, |_| Ok(page(&["Loading"]))).await;
    let args = json!({"target": {"label": "Welcome"}, "timeout_s": 40});
    wait(&stage, args).await.unwrap_err();
    assert!(stage.phone.readings() >= 6, "{}", stage.phone.readings());
}

#[tokio::test(start_paused = true)]
async fn a_phone_that_does_not_answer_for_a_moment_does_not_end_it() {
    for why in [
        EyesError::NotResponding,
        EyesError::NotConnected,
        EyesError::Busy,
        EyesError::Failed("it is just turning".into()),
    ] {
        let look = move |scene: &Scene| match scene.reading {
            1 | 3 | 4 => Err(why.clone()),
            _ => Ok(loading(scene)),
        };
        let stage = Stage::new(FAST, look).await;
        let args = json!({"target": {"label": "Welcome"}});
        assert!(wait(&stage, args).await.is_ok());
    }
}

#[tokio::test(start_paused = true)]
async fn a_phone_that_never_answers_is_told_with_its_reason() {
    let look = |_: &Scene| Err(EyesError::NotResponding);
    let stage = Stage::new(Duration::from_millis(2500), look).await;
    let args = json!({"target": {"label": "Welcome"}, "timeout_s": 8});
    let error = wait(&stage, args).await.unwrap_err();
    assert_eq!(error.code, "APP_NOT_RESPONDING");

    for (why, code) in [
        (EyesError::RunnerRequired, "RUNNER_REQUIRED"),
        (EyesError::RunnerFailed("expired".into()), "RUNNER_FAILED"),
        (EyesError::Unsupported, "UNSUPPORTED"),
    ] {
        let stage = Stage::new(FAST, move |_| Err(why.clone())).await;
        let args = json!({"target": {"label": "Welcome"}, "timeout_s": 50});
        assert_eq!(wait(&stage, args).await.unwrap_err().code, code);
        assert_eq!(stage.phone.readings(), 1, "waiting does not help");
    }
}

/// A Runner that has to start first gets some seconds for it, and no more than that.
#[tokio::test(start_paused = true)]
async fn the_first_reading_cannot_take_as_long_as_it_likes() {
    for (reading, timeout, comes, most) in [
        (8, 1, true, 8.5),
        (28, 1, false, 12.0),
        (300, 50, false, 52.0),
    ] {
        let look = |_: &Scene| Ok(page(&["Welcome"]));
        let stage = Stage::new(Duration::from_secs(reading), look).await;
        let began = Instant::now();
        let args = json!({"target": {"label": "Welcome"}, "timeout_s": timeout});
        let outcome = wait(&stage, args).await;
        let time = began.elapsed().as_secs_f64();
        assert!(time < most, "{reading}: {time}");
        let code = outcome.err().map(|why| why.code);
        let hangs = Some("APP_NOT_RESPONDING".to_owned());
        assert_eq!(code, hangs.filter(|_| !comes), "{reading}");
    }
}

#[tokio::test(start_paused = true)]
async fn half_a_screen_does_not_prove_that_something_is_gone() {
    let look = |scene: &Scene| match scene.time.as_secs() {
        0..2 => page(&["Loading"]),
        // Between two pages.
        2..4 => Tree {
            complete: true,
            ..Tree::default()
        },
        4..6 => Tree {
            complete: false,
            ..page(&["Next"])
        },
        _ => page(&["Next"]),
    };
    let stage = Stage::showing(look).await;
    let began = Instant::now();
    let args = json!({"target": {"label": "Loading"}, "gone": true});
    wait(&stage, args).await.unwrap();
    assert!(began.elapsed().as_secs_f64() >= 6.0);
}

#[tokio::test(start_paused = true)]
async fn a_ref_can_only_go_and_a_point_is_no_target() {
    // Several that say nothing, so only a ref tells them apart from the rest.
    let look = |scene: &Scene| {
        let mut page = Page::new();
        page.top(button("OK", row(0.8)));
        if scene.time.as_secs() < 4 {
            page.top(node(Role::Progress, "", row(0.5)));
        }
        page.0
    };
    let stage = Stage::showing(look).await;
    let tree = look::read(&stage.kit).await.unwrap();
    let shown = look::show(&stage.kit, &tree);
    let id = &shown.ok["observation_id"];
    let spinner = json!({"observation_id": id, "ref": "e2"});
    let began = Instant::now();
    let args = json!({"target": spinner, "gone": true});
    wait(&stage, args).await.unwrap();
    assert!(began.elapsed().as_secs_f64() > 3.0);

    let readings = stage.phone.readings();
    let point = json!({"observation_id": id, "x": 0.5, "y": 0.5});
    for (args, advice) in [
        (json!({"target": spinner}), "set gone"),
        (json!({"target": point}), "the text or the id"),
        (json!({"target": point, "gone": true}), "the text or the id"),
        (
            json!({"target": {"label": "OK"}, "timeout_s": 51}),
            "0 to 50",
        ),
        (
            json!({"target": {"label": "OK"}, "timeout_s": -1}),
            "0 to 50",
        ),
        (json!({}), "exactly one way"),
    ] {
        let error = wait(&stage, args).await.unwrap_err();
        assert_eq!(error.code, "INVALID_ARGUMENT");
        assert!(error.message.contains(advice), "{}", error.message);
    }
    assert_eq!(stage.phone.readings(), readings, "refused before a look");
}

/// Its number goes on, also with another unit, and that is no reason to stop waiting.
#[tokio::test(start_paused = true)]
async fn a_ref_that_counts_on_has_not_gone() {
    let look = |scene: &Scene| match scene.time.as_secs() {
        0..2 => page(&["Files", "700 KB of 3 MB"]),
        2 => page(&["Files", "900 KB of 3 MB"]),
        3..5 => page(&["Files", "1.2 MB of 3 MB"]),
        _ => page(&["Files", "3 MB uploaded"]),
    };
    let stage = Stage::showing(look).await;
    let tree = look::read(&stage.kit).await.unwrap();
    let id = look::show(&stage.kit, &tree).ok["observation_id"].clone();
    let began = Instant::now();
    let args = json!({"target": {"observation_id": id, "ref": "e2"}, "gone": true});
    wait(&stage, args).await.unwrap();
    assert!(began.elapsed().as_secs_f64() > 4.0);
}

#[tokio::test(start_paused = true)]
async fn in_a_batch_it_ends_with_the_batch() {
    let mut stage = Stage::showing(|_| page(&["OK"])).await;
    stage.kit.until = Instant::now() + Duration::from_secs(5);
    let began = Instant::now();
    let args = json!({"target": {"label": "Done"}, "timeout_s": 50});
    let error = wait(&stage, args).await.unwrap_err();
    assert_eq!(error.code, "TIMEOUT");
    assert!(began.elapsed().as_secs_f64() < 5.2);
}
