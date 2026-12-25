//! Opening an app until it shows itself.

use std::time::Duration;

use tokio::time::{Instant, sleep};

use super::quote::{package, quote};
use super::{AndroidApps, Installed, trouble, words};
use crate::apps::AppsError;

const FROM_AN_ICON: &str = "-a android.intent.action.MAIN -c android.intent.category.LAUNCHER";
/// A new task, or the one that is there already, as the launcher does it.
const AS_THE_LAUNCHER: &str = "-f 0x10200000";

/// A phone that is not new may need seconds for a large app.
const APPEARS: Duration = Duration::from_secs(6);
const LOOK_EVERY: Duration = Duration::from_millis(250);
/// The phone writes the record of a crash after the app is gone.
const RECORDED: Duration = Duration::from_millis(500);

/// System windows that cover whatever app is open.
const CURTAINS: [&str; 2] = ["NotificationShade", "StatusBar"];
/// The name of a process follows. It stays for minutes, so it may be about another app.
const CRASH_DIALOG: &str = "Application Error: ";

impl AndroidApps {
    pub(super) async fn launch(&self, id: &str) -> Result<(), AppsError> {
        let app = package(id)?;
        let found = self
            .ask(&format!(
                "cmd package list packages {app}; \
                 cmd package query-activities --brief {FROM_AN_ICON} {app}; \
                 dumpsys window | grep 'mCurrentFocus='"
            ))
            .await?;
        Installed::find(&found, id)?;
        let activity = activity(&found, id).ok_or_else(|| {
            AppsError::Refused("this app has no icon, so there is nothing to open".into())
        })?;
        let before = owner(front_window(&found));
        let began = Instant::now();
        let start = format!(
            "am start {FROM_AN_ICON} {AS_THE_LAUNCHER} -n {}",
            quote(activity)?
        );
        if let Some(why) = trouble(&self.ask(&start).await?) {
            return Err(AppsError::Refused(why));
        }
        let look = self.wait_until_open(id, &app, before).await?;
        if look.front || look.is_behind_a_new_one(before) {
            return Ok(());
        }
        let why = self.why_not(id, began, &look).await?;
        Err(AppsError::DidNotOpen(why))
    }

    /// The last look: at the app in front, at one that came with it, or at what is there instead.
    async fn wait_until_open(&self, id: &str, app: &str, before: &str) -> Result<Look, AppsError> {
        let end = Instant::now() + APPEARS;
        let mut lived = false;
        loop {
            let mut look = self.look(id, app).await?;
            look.gone = lived && !look.alive;
            lived |= look.alive;
            let opened = look.front || look.is_behind_a_new_one(before);
            if opened || look.gone || look.crashed || Instant::now() >= end {
                return Ok(look);
            }
            sleep(LOOK_EVERY).await;
        }
    }

    async fn look(&self, id: &str, app: &str) -> Result<Look, AppsError> {
        let said = self
            .ask(&format!(
                "dumpsys window | grep -E 'mCurrentFocus=|mFocusedApp='; \
                 dumpsys activity activities | grep 'ActivityRecord{{'; \
                 {}",
                processes(app)
            ))
            .await?;
        Ok(Look::at(&said, id))
    }

    async fn why_not(&self, id: &str, began: Instant, look: &Look) -> Result<String, AppsError> {
        sleep(RECORDED).await;
        // The phone looks at its clock a little later than we do.
        let since = began.elapsed() + RECORDED;
        if let Some(reason) = self.crashed_within(id, since).await? {
            return Ok(format!("the app crashed at once: {reason}"));
        }
        if look.crashed {
            return Ok("the app crashed at once".into());
        }
        if look.gone {
            return Ok("the app closed itself at once".into());
        }
        let instead = instead(&look.window);
        Ok(format!("the app was started, but {instead} is in front"))
    }
}

fn instead(window: &str) -> String {
    if window.is_empty() {
        return "nothing".into();
    }
    if CURTAINS.contains(&window) {
        return "the lock screen or the notification shade".into();
    }
    match window.strip_prefix(CRASH_DIALOG) {
        Some(process) => format!("the crash dialog of {}", words(process)),
        None => words(owner(window)),
    }
}

/// `    com.example.notes/.Main`, the first one.
fn activity<'a>(found: &'a str, id: &str) -> Option<&'a str> {
    found.lines().map(str::trim).find(|line| {
        line.strip_prefix(id)
            .is_some_and(|rest| rest.starts_with('/'))
    })
}

/// Lines of a number and a name. Also has those of other apps with a similar name.
pub(super) fn processes(app: &str) -> String {
    format!("ps -A -o PID,NAME | grep -F {app}")
}

/// The processes of this app among them.
pub(super) fn pids<'a>(said: &'a str, id: &'a str) -> impl Iterator<Item = u32> + 'a {
    said.lines().filter_map(move |line| {
        let (pid, name) = line.trim().split_once(' ')?;
        is_of(name.trim(), id).then(|| pid.parse().ok())?
    })
}

/// `com.example.notes` and `com.example.notes:sync`.
pub(super) fn is_of(process: &str, id: &str) -> bool {
    process
        .strip_prefix(id)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(':'))
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Look {
    front: bool,
    alive: bool,
    gone: bool,
    crashed: bool,
    /// The one that gets the keys. Empty when there is none.
    window: String,
}

impl Look {
    /// For example behind the settings, a browser or a question, which it opened itself.
    fn is_behind_a_new_one(&self, before: &str) -> bool {
        let is_app = !self.window.is_empty()
            && !CURTAINS.contains(&self.window.as_str())
            && !self.window.starts_with(CRASH_DIALOG);
        self.alive && is_app && owner(&self.window) != before
    }

    fn at(said: &str, id: &str) -> Self {
        let window = front_window(said);
        Self {
            front: in_front(said, window, id),
            alive: pids(said, id).next().is_some(),
            gone: false,
            crashed: window
                .strip_prefix(CRASH_DIALOG)
                .is_some_and(|process| is_of(process, id)),
            window: window.into(),
        }
    }
}

fn front_window(said: &str) -> &str {
    said.lines().find_map(focus).unwrap_or_default()
}

/// `  mCurrentFocus=Window{6fba4c1 u0 com.example.notes/com.example.notes.Main}`
fn focus(line: &str) -> Option<&str> {
    let window = line.trim().strip_prefix("mCurrentFocus=Window{")?;
    window.strip_suffix('}')?.splitn(3, ' ').nth(2)
}

/// Its own window has the keys, or one that belongs to it: a popup, or a question of the
/// system that waits in the same task, for example for a permission.
fn in_front(said: &str, window: &str, id: &str) -> bool {
    if window.is_empty() || CURTAINS.contains(&window) || window.starts_with(CRASH_DIALOG) {
        return false;
    }
    if owner(window) == id {
        return true;
    }
    let focused = said
        .lines()
        .filter(|line| line.trim().starts_with("mFocusedApp="))
        .find_map(Record::first);
    focused.is_some_and(|focused| {
        said.lines()
            .filter_map(Record::first)
            .any(|other| other.task == focused.task && owner(other.component) == id)
    })
}

fn owner(component: &str) -> &str {
    component.split('/').next().unwrap_or_default()
}

/// `ActivityRecord{5d2e8f0 u0 com.example.notes/.Main t41}`
struct Record<'a> {
    component: &'a str,
    task: &'a str,
}

impl<'a> Record<'a> {
    fn first(line: &'a str) -> Option<Self> {
        let (_, record) = line.split_once("ActivityRecord{")?;
        let mut words = record.split([' ', '}']);
        Some(Self {
            component: words.nth(2)?,
            task: words.next()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "com.example.notes";

    #[test]
    fn its_window_is_in_front() {
        let look = Look::at(
            "  mCurrentFocus=null\n\
             \x20 mCurrentFocus=Window{6fba4c1 u0 com.example.notes/com.example.notes.Main}\n\
             \x20 mFocusedApp=ActivityRecord{5d2e8f0 u0 com.example.notes/.Main t41}\n\
             \x20921 com.example.notes:sync\n",
            ID,
        );
        assert!(look.front && look.alive);
    }

    #[test]
    fn a_question_or_a_popup_in_its_task_does_not_hide_it() {
        for (window, focused) in [
            (
                "com.android.permissioncontroller/com.android.permissioncontroller.Grant",
                "com.android.permissioncontroller/.Grant",
            ),
            ("PopupWindow:4be1d02", "com.example.notes/.Main"),
        ] {
            let said = format!(
                "  mCurrentFocus=Window{{6fba4c1 u0 {window}}}\n\
                 \x20 mFocusedApp=ActivityRecord{{5d2e8f0 u0 {focused} t41}}\n\
                 \x20   * Hist #1: ActivityRecord{{5d2e8f0 u0 {focused} t41}}\n\
                 \x20   * Hist #0: ActivityRecord{{77aa001 u0 com.example.notes/.Main t41}}\n"
            );
            assert!(Look::at(&said, ID).front, "{window}");
        }
    }

    #[test]
    fn android_8_names_the_focused_app_in_another_way() {
        let look = Look::at(
            "  mCurrentFocus=Window{6fba4c1 u0 PopupWindow:4be1d02}\n  mFocusedApp=AppWindowToken\
             {1 token=Token{2 ActivityRecord{3 u0 com.example.notes/.Main t41}}}\n",
            ID,
        );
        assert!(look.front);
    }

    #[test]
    fn another_window_hides_it() {
        let history = "    * Hist #0: ActivityRecord{77aa001 u0 com.example.notes/.Main t41}\n";
        for (window, focused) in [
            (
                "com.example.home/com.example.home.Home",
                "com.example.home/.Home t2",
            ),
            ("com.example.notes2/.Main", "com.example.notes2/.Main t42"),
            ("NotificationShade", "com.example.notes/.Main t41"),
            ("StatusBar", "com.example.notes/.Main t41"),
            (
                "Application Error: com.example.notes",
                "com.example.notes/.Main t41",
            ),
        ] {
            let said = format!(
                "  mCurrentFocus=Window{{6fba4c1 u0 {window}}}\n\
                 \x20 mFocusedApp=ActivityRecord{{5d2e8f0 u0 {focused}}}\n{history}"
            );
            let look = Look::at(&said, ID);
            assert!(!look.front, "{window}");
            assert_eq!(look.window, window);
        }
        let nothing = Look::at(&format!("  mCurrentFocus=null\n{history}"), ID);
        assert_eq!(nothing, Look::default());
    }

    #[test]
    fn processes_of_other_apps_do_not_count() {
        let said = "  12 com.example.notes\n 34 com.example.notes:sync\n\
                    56 com.example.notes2\n78 com.example.note\nx com.example.notes\n";
        assert_eq!(pids(said, ID).collect::<Vec<_>>(), [12, 34]);
    }
}
