//! Which app the agent means. Only the whole name or the id will do: another one that opens,
//! stops or goes instead would be somebody's app.

use mirror_input::{AppInfo, Apps, is_runner_app};
use serde_json::json;

use super::super::find::{ALIKE, NEAR, fold, is_unseen, likeness};
use super::super::{error, invalid, words};
use crate::protocol::CallError;

/// Without them there is no screen or no phone. Our own program on an Android phone is part of
/// its shell.
const NEEDED: [&str; 4] = [
    "android",
    "com.android.shell",
    "com.android.systemui",
    "com.apple.springboard",
];

/// An Android phone tells the name of an app only in the list of all, which takes a while. So one that is named by its
/// id has that for a name here.
pub async fn find(apps: &dyn Apps, wanted: &str) -> Result<AppInfo, CallError> {
    if let Some(app) = by_id(apps, wanted).await? {
        return Ok(app);
    }
    let all = list(apps).await?;
    let app = pick(&all, wanted)?.cloned();
    app.ok_or_else(|| not_found(&all, wanted))
}

async fn list(apps: &dyn Apps) -> Result<Vec<AppInfo>, CallError> {
    apps.list().await.map_err(|why| words::asked(&why))
}

async fn by_id(apps: &dyn Apps, wanted: &str) -> Result<Option<AppInfo>, CallError> {
    match is_id(wanted) {
        true => apps.find(wanted).await.map_err(|why| words::asked(&why)),
        false => Ok(None),
    }
}

/// For an app that is to be stopped.
pub async fn find_to_end(apps: &dyn Apps, wanted: &str) -> Result<AppInfo, CallError> {
    refuse_needed(wanted, "")?;
    let app = find(apps, wanted).await?;
    refuse_needed(&app.id, &app.name)?;
    Ok(app)
}

/// For an app that is to be removed. A person has to agree to that, and knows it by its name.
pub async fn find_to_remove(apps: &dyn Apps, wanted: &str) -> Result<AppInfo, CallError> {
    refuse_needed(wanted, "")?;
    let all = list(apps).await?;
    let app = match pick(&all, wanted)?.cloned() {
        Some(app) => Some(app),
        // One without an icon is not in the list.
        None => by_id(apps, wanted).await?,
    };
    let app = app.ok_or_else(|| not_found(&all, wanted))?;
    refuse_needed(&app.id, &app.name)?;
    Ok(app)
}

/// Also for an installer, because it would take the place of the app.
pub fn refuse_needed(id: &str, name: &str) -> Result<(), CallError> {
    if is_runner_app(id, name) {
        return Err(invalid(
            "This is the Runner of AgentMobile, which reads the screen of this phone. An agent \
             can neither stop, remove nor replace it.",
        ));
    }
    if NEEDED.contains(&id) {
        return Err(invalid(
            "This belongs to the system of the phone and has to keep running, so nothing was \
             done.",
        ));
    }
    Ok(())
}

/// An id counts first, because an app can call itself anything.
fn pick<'a>(all: &'a [AppInfo], wanted: &str) -> Result<Option<&'a AppInfo>, CallError> {
    if let Some(app) = all.iter().find(|app| app.id == wanted) {
        return Ok(Some(app));
    }
    let name = seen(wanted);
    let named = all.iter().filter(|app| seen(&app.name) == name);
    let named: Vec<&AppInfo> = named.filter(|_| !name.is_empty()).collect();
    match named[..] {
        [] => Ok(None),
        [app] => Ok(Some(app)),
        _ => {
            let count = named.len();
            let called = words::quoted(wanted);
            let message = format!(
                "{count} apps are called {called}, so nothing was done. Choose one of the \
                 candidates by its id."
            );
            Err(with_candidates(error("AMBIGUOUS", message), &named))
        }
    }
}

/// As it looks: nobody sees marks for the direction of writing, or which kind of space it is.
fn seen(name: &str) -> String {
    let name: String = name.chars().filter(|&letter| !is_unseen(letter)).collect();
    let words: Vec<&str> = name.split_whitespace().collect();
    words.join(" ")
}

fn is_id(text: &str) -> bool {
    let fits = |letter: char| letter.is_ascii_alphanumeric() || "._-".contains(letter);
    text.contains('.') && text.chars().all(fits)
}

fn not_found(all: &[AppInfo], wanted: &str) -> CallError {
    let near = near(all, wanted);
    let next = match near.is_empty() {
        true => "Call list_apps for the names.",
        false => "The candidates come close. Name one by its whole name or its id.",
    };
    let called = words::quoted(wanted);
    let message = format!("No app is called exactly {called}, so nothing was done. {next}");
    with_candidates(error("NOT_FOUND", message), &near)
}

fn with_candidates(error: CallError, apps: &[&AppInfo]) -> CallError {
    let candidate = |app: &&AppInfo| json!({"name": app.name, "id": app.id});
    let candidates: Vec<_> = apps.iter().map(candidate).collect();
    CallError {
        data: (!candidates.is_empty()).then(|| json!({ "candidates": candidates })),
        ..error
    }
}

/// Closest first.
fn near<'a>(all: &'a [AppInfo], wanted: &str) -> Vec<&'a AppInfo> {
    let wanted = fold(wanted);
    let scores = all.iter().map(|app| (closeness(app, &wanted), app));
    let mut near: Vec<_> = scores.filter(|(score, _)| *score >= ALIKE).collect();
    near.sort_by(|a, b| b.0.total_cmp(&a.0));
    near.into_iter().take(NEAR).map(|(_, app)| app).collect()
}

/// First the same in other letters, then names with the wanted text in them, then ids, then what
/// is only like it. `likeness` is at most 1.
fn closeness(app: &AppInfo, wanted: &str) -> f64 {
    let (name, id) = (fold(&app.name), fold(&app.id));
    let (by_name, by_id) = (likeness(wanted, &name), likeness(wanted, &id));
    if wanted.is_empty() {
        return 0.0;
    }
    if name == wanted || id == wanted {
        return 3.0;
    }
    if name.contains(wanted) {
        return 2.0 + by_name;
    }
    if id.contains(wanted) {
        return 1.0 + by_id;
    }
    let is_part = !name.is_empty() && wanted.contains(&name);
    let least = if is_part { ALIKE } else { 0.0 };
    // Ids share so much that only another id can be like one.
    let by_id = if is_id(wanted) { by_id } else { 0.0 };
    by_name.max(by_id).max(least)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str, id: &str) -> AppInfo {
        AppInfo {
            name: name.into(),
            id: id.into(),
            version: None,
            system: false,
        }
    }

    fn phone() -> Vec<AppInfo> {
        vec![
            app("Basil", "com.example.basil"),
            app("Basil Kitchen", "com.example.kitchen"),
            app("com.example.basil", "com.example.pretends"),
            app("Mail", "com.example.mail"),
            app("\u{200e}Parsley", "com.example.parsley"),
            app("地图", "com.example.map"),
            app("地铁图", "com.example.metro"),
        ]
    }

    fn picked(wanted: &str) -> Option<String> {
        let all = phone();
        let app = pick(&all, wanted).unwrap();
        app.map(|app| app.id.clone())
    }

    fn near_to(wanted: &str) -> Vec<String> {
        names(near(&phone(), wanted))
    }

    fn names(apps: Vec<&AppInfo>) -> Vec<String> {
        apps.into_iter().map(|app| app.name.clone()).collect()
    }

    #[test]
    fn only_the_whole_name_or_the_id_counts() {
        assert_eq!(picked("Basil").unwrap(), "com.example.basil");
        assert_eq!(picked("com.example.mail").unwrap(), "com.example.mail");
        for other in ["basil", "Basi", "Basil K", "com.example", "", " ", "地"] {
            assert_eq!(picked(other), None, "{other:?}");
        }
    }

    #[test]
    fn a_name_that_looks_like_the_id_of_another_app_does_not_deceive() {
        assert_eq!(picked("com.example.basil").unwrap(), "com.example.basil");
    }

    #[test]
    fn what_nobody_sees_in_a_name_does_not_matter() {
        assert_eq!(picked("Parsley").unwrap(), "com.example.parsley");
        assert_eq!(picked("Basil ").unwrap(), "com.example.basil");
        for name in ["Basil\u{a0}Kitchen", "Basil  Kitchen"] {
            assert_eq!(picked(name).unwrap(), "com.example.kitchen");
        }
        assert_eq!(picked("BasilKitchen"), None);
    }

    #[test]
    fn names_that_look_the_same_are_told_apart_by_their_ids() {
        let all = [
            app("App Store", "com.example.store"),
            app("App\u{a0}Store", "com.example.pretends"),
        ];
        assert_eq!(pick(&all, "App Store").unwrap_err().code, "AMBIGUOUS");
    }

    #[test]
    fn candidates_come_close_and_the_closest_comes_first() {
        assert_eq!(near_to("Mial")[..], ["Mail"]);
        assert_eq!(near_to("kitchen")[..], ["Basil Kitchen"]);
        assert_eq!(near_to("地图集")[..], ["地图", "地铁图"]);
        assert_eq!(near_to("com.example.maill")[0], "Mail");
        assert!(near_to("Zebra 9").is_empty());
        assert!(near_to("").is_empty());
    }

    #[test]
    fn what_differs_only_in_its_letters_comes_before_what_contains_it() {
        let list = "Airmail Email Fastmail Gmail Hotmail Mail Mailbox Zebra";
        let mut all: Vec<AppInfo> = list
            .split(' ')
            .map(|name| app(name, &format!("com.example.{}", name.len())))
            .collect();
        let found = names(near(&all, "mail"));
        assert_eq!(found[..3], ["Mail", "Email", "Gmail"], "{found:?}");
        assert_eq!(found.len(), NEAR);
        // A name says more than an id.
        all.insert(0, app("Post", "com.example.mail"));
        assert!(!names(near(&all, "mail")).contains(&"Post".into()));
        assert_eq!(names(near(&all, "COM.example.mail"))[0], "Post");
    }

    #[test]
    fn the_phone_keeps_what_it_needs() {
        for id in NEEDED {
            assert!(refuse_needed(id, "Name").is_err(), "{id}");
        }
        for id in [
            "com.example.basil",
            "com.android.settings",
            "com.apple.mobilesafari",
        ] {
            assert!(refuse_needed(id, "Name").is_ok(), "{id}");
        }
    }
}
