//! What one app has written to the log.

use std::time::Duration;

use super::launch::{pids, processes};
use super::quote::package;
use super::{AndroidApps, Installed, words};
use crate::apps::{AppsError, LogLine, Logs};

const MOST_LINES: usize = 500;
const MOST_BYTES: usize = 64 * 1024;
/// The phone keeps far less. This only has to be a number that its shell can subtract.
const LONGEST: u64 = 30 * 24 * 3600;
/// Below it are the numbers that belong to parts of the system.
const FIRST_APP_UID: u32 = 10_000;
/// Every user of a phone has as many numbers.
const PER_USER: u32 = 100_000;
const NOTHING_RUNS: &str = "This app shares its number with other parts of the system, so only \
    lines of its running processes can be told apart, and none is running. Open it and repeat \
    what went wrong, or see crash_logs.";

impl AndroidApps {
    pub(super) async fn read_logs(&self, id: &str, since: Duration) -> Result<Logs, AppsError> {
        let app = package(id)?;
        let installed = self.installed(id).await?;
        let alone = whose_alone(&installed);
        let writer = if alone {
            any(installed.uids.iter().map(|uid| in_the_log(*uid)))
        } else {
            // Everything of the system would come with it. So only what runs now is known.
            let said = self.ask(&processes(&app)).await?;
            let pids: Vec<_> = pids(&said, id).map(|pid| pid.to_string()).collect();
            if pids.is_empty() {
                return Err(AppsError::Refused(NOTHING_RUNS.into()));
            }
            format!("[^ ]+ +{}", any(pids))
        };
        let seconds = since.as_secs().min(LONGEST);
        let said = self
            .ask(&format!(
                "logcat -v threadtime -v uid -t $(($(date +%s)-{seconds})).000 | \
                 grep -E '^[0-9-]+ [0-9:.]+ +{writer} ' | tail -n {}",
                MOST_LINES + 1
            ))
            .await?;
        let mut logs = read(&said);
        // A process that is gone may have written more.
        logs.complete &= alone;
        if logs.lines.is_empty() && !said.trim().is_empty() {
            return Err(AppsError::Failed(words(&said)));
        }
        Ok(logs)
    }
}

fn whose_alone(installed: &Installed) -> bool {
    let of_an_app = |uid: &u32| uid % PER_USER >= FIRST_APP_UID;
    !installed.shared && !installed.uids.is_empty() && installed.uids.iter().all(of_an_app)
}

/// How `logcat` writes the number of an app. Names of up to five letters stand in its place.
fn in_the_log(uid: u32) -> String {
    let (user, app) = (uid / PER_USER, uid % PER_USER);
    match app.checked_sub(FIRST_APP_UID) {
        Some(app) if user < 10 && app < 10 => format!("{uid}|u{user}_a{app}"),
        _ => uid.to_string(),
    }
}

fn any(words: impl IntoIterator<Item = String>) -> String {
    let words: Vec<_> = words.into_iter().collect();
    format!("({})", words.join("|"))
}

/// The newest lines that fit.
fn read(said: &str) -> Logs {
    let lines: Vec<_> = said.lines().filter_map(line).collect();
    let mut bytes = 0;
    let fits = lines
        .iter()
        .rev()
        .take(MOST_LINES)
        .take_while(|line| {
            bytes += line.time.len() + line.level.len() + line.text.len() + 3;
            bytes <= MOST_BYTES
        })
        .count();
    Logs {
        complete: fits == lines.len(),
        lines: lines[lines.len() - fits..].to_vec(),
    }
}

/// `12-24 16:01:02.345 10123  4321  4330 E AndroidRuntime: FATAL EXCEPTION: main`
fn line(line: &str) -> Option<LogLine> {
    let mut rest = line;
    let mut word = || {
        let (word, tail) = rest.trim_start().split_once(' ')?;
        rest = tail;
        Some(word)
    };
    let (date, time) = (word()?, word()?);
    let (_uid, _pid, _tid) = (word()?, word()?, word()?);
    let level = word()?;
    let (tag, text) = rest.split_once(": ").or(rest.split_once(':'))?;
    Some(LogLine {
        time: format!("{date} {time}"),
        level: level.into(),
        text: format!("{}: {text}", tag.trim()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn many(count: usize, text: &str) -> String {
        (0..count)
            .map(|n| format!("12-24 16:01:02.345 10123  4321  4330 D Notes   : {n} {text}\n"))
            .collect()
    }

    #[test]
    fn a_line_has_a_time_a_level_and_a_tag() {
        let logs = read(
            "--------- beginning of main\n\
             12-24 16:01:02.345 10123  4321  4330 E AndroidRuntime: at a.B.c(B.java:3): x\n\
             12-24 16:01:02.346 10123  4321  4330 I Notes   : \n",
        );
        assert!(logs.complete);
        assert_eq!(
            logs.lines,
            [
                LogLine {
                    time: "12-24 16:01:02.345".into(),
                    level: "E".into(),
                    text: "AndroidRuntime: at a.B.c(B.java:3): x".into(),
                },
                LogLine {
                    time: "12-24 16:01:02.346".into(),
                    level: "I".into(),
                    text: "Notes: ".into(),
                },
            ]
        );
    }

    #[test]
    fn the_newest_lines_are_kept_and_the_cut_is_told() {
        let all = read(&many(500, "ok"));
        assert_eq!((all.lines.len(), all.complete), (500, true));
        let cut = read(&many(501, "ok"));
        assert_eq!((cut.lines.len(), cut.complete), (500, false));
        assert_eq!(cut.lines[0].text, "Notes: 1 ok");
        assert_eq!(cut.lines[499].text, "Notes: 500 ok");

        let long = read(&many(400, &"x".repeat(1000)));
        assert!(!long.complete);
        assert!(
            long.lines[long.lines.len() - 1]
                .text
                .starts_with("Notes: 399 ")
        );
        let bytes: usize = long.lines.iter().map(|line| line.text.len()).sum();
        assert!(bytes <= MOST_BYTES && bytes > MOST_BYTES - 2000, "{bytes}");
    }

    #[test]
    fn a_number_that_others_use_too_does_not_tell_the_app() {
        let app = |uids: &[u32], shared| Installed {
            uids: uids.into(),
            shared,
            system: false,
        };
        assert!(whose_alone(&app(&[10_123], false)));
        assert!(whose_alone(&app(&[10_123, 1_010_123], false)));
        assert!(!whose_alone(&app(&[10_123], true)));
        assert!(!whose_alone(&app(&[1_000], false)));
        assert!(!whose_alone(&app(&[1_001_000], false)));
        assert!(!whose_alone(&app(&[], false)));
    }
}
