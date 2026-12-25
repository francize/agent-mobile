//! Opening and stopping apps, and opening links.

use std::time::Duration;

use mirror_input::{AppInfo, Eyes, EyesError, FrontApp, Mark, Tree, is_link};
use serde::Deserialize;
use tokio::time::{Instant, sleep};

use super::super::change::Change;
use super::super::look::{self, Before};
use super::super::{Done, Kit, Outcome, error, invalid, words};
use super::{pick, sent};
use crate::protocol::CallError;

/// How long an app may take to come to the front.
const APPEARS: Duration = Duration::from_secs(4);
/// How long it has to be there to count.
const STAYS: Duration = Duration::from_millis(700);
const LOOK_AGAIN: Duration = Duration::from_millis(200);
/// The phone looks at its clock only after our question has reached it.
const ON_ITS_WAY: Duration = Duration::from_secs(1);
/// Of an Android phone. Says in a window of its own that an app crashed or does not answer.
const SYSTEM: &str = "android";

#[derive(Deserialize)]
pub struct Link {
    url: String,
    app: Option<String>,
}

impl Link {
    /// No error repeats the link either.
    pub fn check(&self, android: bool) -> Result<(), CallError> {
        if !is_link(&self.url) {
            return Err(invalid(
                "This is not a link that everybody reads in the same way, so nothing was opened. \
                 It has to be on one line and to start with its scheme. A web link starts with \
                 https:// and the name of the site, without a backslash.",
            ));
        }
        match android || self.app.is_some() {
            true => Ok(()),
            false => Err(invalid(
                "An iPhone has to be told which app opens a link, so nothing was opened. Call \
                 open_url again with `app`, for example Safari for a web page.",
            )),
        }
    }
}

pub async fn open(name: &str, kit: &Kit) -> Outcome {
    let app = pick::find(kit.apps.as_ref(), name).await?;
    let before = look::before(kit, &[]).await?;
    let began = Instant::now();
    let opened = kit.apps.open(&app.id).await;
    opened.map_err(|why| words::apps(&why))?;
    let called = words::quoted(&app.name);
    if is_front(&before.tree, &app.id) {
        let done = format!("{called} was in front already");
        return look::after(kit, before, &done, None).await;
    }
    come_to_front(kit, before, &app, &format!("Opened {called}"), began).await
}

pub async fn stop(name: &str, kit: &Kit) -> Outcome {
    let app = pick::find_to_end(kit.apps.as_ref(), name).await?;
    let before = look::before(kit, &[]).await?;
    let stopped = kit.apps.stop(&app.id).await;
    stopped.map_err(|why| words::apps(&why))?;
    let mut done = format!("Stopped {}", words::quoted(&app.name));
    if before.mark.is_some() && !is_front(&before.tree, &app.id) {
        done += ", which was not in front";
    }
    look::after(kit, before, &done, None).await
}

/// No answer repeats the link: it can be private, and the agent knows it.
pub async fn open_url(link: Link, kit: &Kit) -> Outcome {
    link.check(kit.hands.is_android())?;
    let Link { url, app } = link;
    let app = match app {
        Some(name) => Some(pick::find(kit.apps.as_ref(), &name).await?),
        None => None,
    };
    let before = look::before(kit, &[]).await?;
    let id = app.as_ref().map(|app| app.id.as_str());
    let began = Instant::now();
    let opened = kit.apps.open_url(&url, id).await;
    opened.map_err(|why| sent(&why))?;
    let done = match &app {
        Some(app) => format!("Opened the link with {}", words::quoted(&app.name)),
        None => "Opened the link".into(),
    };
    match app.filter(|app| !is_front(&before.tree, &app.id)) {
        Some(app) => come_to_front(kit, before, &app, &done, began).await,
        None => show_link(kit, before, &done).await,
    }
}

/// Answers once the app is in front, and says so when it is not. `began`: before it was opened.
async fn come_to_front(
    kit: &Kit,
    before: Before,
    app: &AppInfo,
    done: &str,
    began: Instant,
) -> Outcome {
    let called = words::quoted(&app.name);
    let arrival = wait(kit.eyes.as_ref(), &before, &app.id).await;
    let crash = why_crashed(kit, app, &arrival, began).await;
    let (trouble, now) = match arrival {
        Arrival::InFront(now) if before.mark.is_some() => return Ok(told(&before, &now, done)),
        Arrival::InFront(_) => return Ok(is_there(&called, done)),
        Arrival::Covered(now) => {
            let other = now.app.as_ref().map_or("another app".into(), called_front);
            let done = format!("{done}, but {other} is in front of {called}");
            return Ok(told(&before, &now, &done));
        }
        Arrival::Unknown if crash.is_some() => {
            return Err(not_there(done, &format!("{called} did not stay"), crash));
        }
        Arrival::Unknown if before.mark.is_some() => return Err(words::unknown(done, None)),
        Arrival::Unknown => return look::after(kit, before, done, None).await,
        Arrival::Warned => {
            let trouble = format!(
                "a message of the system is in front of {called}, often because it crashed or \
                 does not answer. Call observe to read it"
            );
            return Err(not_there(done, &trouble, crash));
        }
        Arrival::Closed(now) => ("was in front only for a moment".into(), now),
        Arrival::Missing(now) => {
            let time = APPEARS.as_secs();
            (format!("did not come to the front within {time} s"), now)
        }
    };
    let instead = now.app.as_ref().map(called_front);
    let instead = instead.unwrap_or("the home screen or the lock screen".into());
    let trouble = format!("{called} {trouble}, and {instead} is there now");
    Err(not_there(done, &trouble, crash))
}

/// Asked only where a crash can be the reason for what is seen, or where nothing is seen. An
/// iPhone does not know.
async fn why_crashed(
    kit: &Kit,
    app: &AppInfo,
    arrival: &Arrival,
    began: Instant,
) -> Option<String> {
    match arrival {
        _ if !kit.hands.is_android() => return None,
        Arrival::InFront(_) | Arrival::Covered(_) => return None,
        Arrival::Unknown => sleep(STAYS).await,
        Arrival::Warned | Arrival::Closed(_) | Arrival::Missing(_) => {}
    }
    let since = began.elapsed() + ON_ITS_WAY;
    let why = kit.apps.crashed(&app.id, since).await;
    why.ok().flatten()
}

fn not_there(done: &str, trouble: &str, crash: Option<String>) -> CallError {
    let why = match crash {
        Some(why) => format!("It crashed: {why}. crash_logs says where."),
        None => "If it crashed, crash_logs says why.".into(),
    };
    error(
        "TIMEOUT",
        format!("{done}, but {trouble}. {why} Look at the screen before you try again."),
    )
}

#[derive(Debug, PartialEq)]
enum Arrival {
    InFront(Tree),
    /// By an app that was not in front before, such as a question for a permission.
    Covered(Tree),
    /// The same by the system itself.
    Warned,
    /// It was in front for a moment.
    Closed(Tree),
    Missing(Tree),
    /// The screen could not be read.
    Unknown,
}

#[derive(Clone, Copy, PartialEq)]
enum Front {
    TheApp,
    /// Neither the app nor what was there before.
    Another,
    /// The home screen, or what was there before. Also another app, when nobody knows what was.
    Nothing,
}

/// Whatever is in front counts only once it stays there: one page makes way for the next, and
/// many apps that crash do it right after their first picture.
async fn wait(eyes: &dyn Eyes, before: &Before, id: &str) -> Arrival {
    let mark = before.mark.unwrap_or_default();
    let end = Instant::now() + APPEARS;
    let mut last = (Front::Nothing, Instant::now());
    let mut came = false;
    loop {
        let seen = eyes.settled(mark).await;
        let now = Instant::now();
        let late = now >= end;
        match seen {
            Ok(tree) => {
                let front = front(&tree, before, id);
                if front != last.0 {
                    last = (front, now);
                }
                came |= front == Front::TheApp;
                let stays = now - last.1 >= STAYS;
                match front {
                    Front::TheApp if stays => return Arrival::InFront(tree),
                    Front::Another if stays || late => return covered(tree),
                    Front::Nothing if came && (stays || late) => return Arrival::Closed(tree),
                    Front::Nothing if late => return Arrival::Missing(tree),
                    _ => {}
                }
            }
            Err(why) if late || is_lasting(&why) => return Arrival::Unknown,
            Err(_) => {}
        }
        sleep(LOOK_AGAIN).await;
    }
}

/// It will be the same for as long as anybody waits here.
fn is_lasting(why: &EyesError) -> bool {
    matches!(why, EyesError::Busy | EyesError::Unsupported)
}

fn front(tree: &Tree, before: &Before, id: &str) -> Front {
    match &tree.app {
        Some(app) if app.id == id => Front::TheApp,
        Some(app) if before.mark.is_some() && !is_front(&before.tree, &app.id) => Front::Another,
        _ => Front::Nothing,
    }
}

fn covered(tree: Tree) -> Arrival {
    match is_front(&tree, SYSTEM) {
        true => Arrival::Warned,
        false => Arrival::Covered(tree),
    }
}

/// An app that has to start shows nothing for a while. An agent that hears of no change sends
/// the link again, and a link may act at once.
async fn show_link(kit: &Kit, before: Before, done: &str) -> Outcome {
    let shown = match before.mark {
        Some(mark) => wait_for_change(kit.eyes.as_ref(), &before, mark, done).await,
        None => look::after(kit, before, done, None).await,
    };
    let mut shown = shown?;
    if shown.ok["changed"] == false {
        shown.text += " An app may still be starting. Look at the screen before you open the link \
                       again.";
    }
    Ok(shown)
}

async fn wait_for_change(eyes: &dyn Eyes, before: &Before, mark: Mark, done: &str) -> Outcome {
    let end = Instant::now() + APPEARS;
    loop {
        let seen = eyes.settled(mark).await;
        let late = Instant::now() >= end;
        match seen {
            Ok(now) => {
                let told = told(before, &now, done);
                if late || told.ok["changed"] == true {
                    return Ok(told);
                }
            }
            Err(why) if late || is_lasting(&why) => return Err(words::unknown(done, None)),
            Err(_) => {}
        }
        sleep(LOOK_AGAIN).await;
    }
}

fn is_front(tree: &Tree, id: &str) -> bool {
    tree.app.as_ref().is_some_and(|app| app.id == id)
}

fn called_front(app: &FrontApp) -> String {
    words::quoted(if app.name.is_empty() {
        &app.id
    } else {
        &app.name
    })
}

fn told(before: &Before, now: &Tree, done: &str) -> Done {
    say(done, &before.against(now))
}

/// All that is known when the screen could not be read before.
fn is_there(called: &str, done: &str) -> Done {
    let change = Change {
        changed: true,
        what: vec![format!("{called} is in front now")],
        ..Change::default()
    };
    say(done, &change)
}

fn say(done: &str, change: &Change) -> Done {
    Done {
        ok: change.result(None),
        text: words::acted(done, None, change),
    }
}

#[cfg(test)]
#[path = "launch_tests.rs"]
mod tests;
