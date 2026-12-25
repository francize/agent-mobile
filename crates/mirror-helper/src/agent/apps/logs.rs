//! The log and the crash reports of one app, short enough to read. Nothing of them is logged
//! here.

use std::time::Duration;

use mirror_input::{Apps, Crash, LogLine, Logs};
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::typing::secret::Secrets;
use super::super::words::{self, cut, quoted};
use super::super::{Done, Outcome, tools};
use super::{counted, pick};
use crate::protocol::CallError;

/// Unless the agent says how far to go back. A few steps on the phone take that long.
const RECENT: u64 = 300;
const DAY: u64 = 24 * 60 * 60;

/// Of one answer of `read_logs`.
const LINES: usize = 200;
const LETTERS: usize = 16_000;
const LONGEST: usize = 1000;

/// Of one answer of `crash_logs`.
const REPORTS: usize = 5;
const CALLS: usize = 15;
/// Under every "Caused by", which an Android phone writes below the calls that led there.
const CALLS_OF_A_CAUSE: usize = 5;

#[derive(Deserialize)]
pub struct Reading {
    app: String,
    /// `parse` reads it.
    #[serde(skip)]
    since_s: Option<u64>,
}

impl Reading {
    pub fn parse(args: Value) -> Result<Self, CallError> {
        let since_s = tools::whole(&args, "since_s")?;
        Ok(Self {
            since_s,
            ..tools::read(args)?
        })
    }
}

#[derive(Deserialize)]
pub struct Crashed {
    app: String,
}

pub async fn read(
    Reading { app, since_s }: Reading,
    apps: &dyn Apps,
    secrets: &Secrets,
) -> Outcome {
    let app = pick::find(apps, &app).await?;
    let seconds = since_s.unwrap_or(RECENT).clamp(1, DAY);
    let logs = apps.logs(&app.id, Duration::from_secs(seconds)).await;
    let mut logs = logs.map_err(|why| words::asked(&why))?;
    secrets.clear(logs.lines.iter_mut().map(|line| &mut line.text));
    let logs = newest(logs);
    let text = log(&quoted(&app.name), seconds, &logs, apps.logs_note());
    let ok = json!(logs);
    Ok(Done { ok, text })
}

pub async fn crashes(Crashed { app }: Crashed, apps: &dyn Apps, secrets: &Secrets) -> Outcome {
    let app = pick::find(apps, &app).await?;
    let crashes = apps.crashes(&app.id).await;
    let mut crashes = crashes.map_err(|why| words::asked(&why))?;
    for crash in &mut crashes {
        secrets.clear(crash.stack.iter_mut().chain([&mut crash.reason]));
    }
    Ok(Done {
        text: reports(&quoted(&app.name), &crashes),
        ok: json!(crashes),
    })
}

/// As many of the newest lines as fit.
fn newest(logs: Logs) -> Logs {
    let Logs { lines, complete } = logs;
    let mut room = LETTERS;
    let fits = |line: &&LogLine| {
        let length = row(line).chars().count();
        room.checked_sub(length)
            .inspect(|left| room = *left)
            .is_some()
    };
    let kept = lines.iter().rev().take(LINES).take_while(fits).count();
    let left_out = lines.len() - kept;
    Logs {
        lines: lines.into_iter().skip(left_out).collect(),
        complete: complete && left_out == 0,
    }
}

fn log(called: &str, seconds: u64, logs: &Logs, note: Option<&str>) -> String {
    let time = format!("the last {seconds} s");
    let mut text = vec![match logs.lines.len() {
        0 => format!("{called} wrote nothing to its log in {time}."),
        count => format!(
            "The log of {called} in {time}, {}, the newest last.",
            counted(count, "line")
        ),
    }];
    if !logs.complete {
        text[0] += " Older lines are missing.";
    }
    text.extend(note.map(Into::into));
    text.extend(logs.lines.iter().map(row));
    text.join("\n")
}

fn row(line: &LogLine) -> String {
    let LogLine { time, level, text } = line;
    let text = cut(text.trim_end(), LONGEST).replace('\n', "\n  ");
    format!("{time} {level} {text}")
}

fn reports(called: &str, crashes: &[Crash]) -> String {
    if crashes.is_empty() {
        return format!("{called} has no crash report on this phone.");
    }
    let count = counted(crashes.len(), "crash report");
    let mut text = format!("{called} has {count}, the newest first.");
    let older = crashes.len().saturating_sub(REPORTS);
    if older > 0 {
        text += &format!(" The oldest {older} are left out.");
    }
    for crash in crashes.iter().take(REPORTS) {
        let reason = cut(crash.reason.trim(), LONGEST);
        text += &format!("\n\n{} {reason}", crash.time);
        for call in top(&crash.stack) {
            text += &format!("\n  {call}");
        }
    }
    text
}

fn top(stack: &[String]) -> Vec<String> {
    let mut lines = Vec::new();
    let (mut room, mut hidden) = (CALLS, 0);
    for call in stack {
        if call.starts_with("Caused by: ") {
            room = room.max(1 + CALLS_OF_A_CAUSE);
        }
        if room == 0 {
            hidden += 1;
            continue;
        }
        room -= 1;
        lines.extend(more(std::mem::take(&mut hidden)));
        lines.push(cut(call, LONGEST));
    }
    lines.extend(more(hidden));
    lines
}

fn more(hidden: usize) -> Option<String> {
    (hidden > 0).then(|| format!("({} left out)", counted(hidden, "call")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> LogLine {
        LogLine {
            time: "10:00:01.250".into(),
            level: "I".into(),
            text: text.into(),
        }
    }

    fn logs(lines: impl IntoIterator<Item = String>) -> Logs {
        Logs {
            lines: lines.into_iter().map(|text| line(&text)).collect(),
            complete: true,
        }
    }

    #[test]
    fn of_many_lines_the_newest_stay() {
        let all = newest(logs((1..=LINES + 5).map(|n| format!("line {n}"))));
        assert_eq!(all.lines.len(), LINES);
        assert_eq!(all.lines[0].text, "line 6");
        let text = log("“Basil”", 60, &all, None);
        assert!(text.contains("200 lines") && text.contains("Older lines are missing."));
        let few = newest(logs(["one".into()]));
        let text = log("“Basil”", 60, &few, None);
        assert_eq!(
            text,
            "The log of “Basil” in the last 60 s, 1 line, the newest last.\n10:00:01.250 I one"
        );
    }

    #[test]
    fn long_lines_leave_room_for_fewer() {
        let all = newest(logs((0..100).map(|n| format!("{n} {}", "文".repeat(5000)))));
        assert!(!all.complete);
        let text = log("“Basil”", 60, &all, None);
        assert!(text.chars().count() <= LETTERS + 200, "{}", text.len());
        assert!(text.contains(" I 99 文"), "the newest one is there");
        assert!(all.lines.len() >= 10);
    }

    #[test]
    fn what_the_phone_left_out_and_its_note_are_told() {
        let cut = Logs {
            lines: Vec::new(),
            complete: false,
        };
        let text = log("“Basil”", 60, &cut, Some("Only since open_app."));
        let expected = "“Basil” wrote nothing to its log in the last 60 s. Older lines are \
                        missing.\nOnly since open_app.";
        assert_eq!(text, expected);
    }

    fn crash(time: &str, stack: Vec<String>) -> Crash {
        Crash {
            time: time.into(),
            reason: "IllegalState: the basket is empty\n".into(),
            stack,
        }
    }

    #[test]
    fn a_report_has_the_top_of_the_stack_and_of_every_cause() {
        let mut stack: Vec<String> = (1..=40).map(|n| format!("at a.B.call{n}")).collect();
        stack[30] = "Caused by: Missing: no basket".into();
        let text = reports("“Shop”", &[crash("10:00", stack)]);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[2], "10:00 IllegalState: the basket is empty");
        assert_eq!(lines[3], "  at a.B.call1");
        assert_eq!(lines[17], "  at a.B.call15");
        assert_eq!(lines[18], "  (15 calls left out)");
        assert_eq!(lines[19], "  Caused by: Missing: no basket");
        assert_eq!(lines[24], "  at a.B.call36");
        assert_eq!(lines[25..], ["  (4 calls left out)"]);
    }

    #[test]
    fn only_the_newest_reports_are_shown() {
        let crashes: Vec<Crash> = (0..8).map(|n| crash(&format!("t{n}"), vec![])).collect();
        let text = reports("“Shop”", &crashes);
        assert!(text.starts_with("“Shop” has 8 crash reports, the newest first. The oldest 3"));
        assert!(text.contains("t4 ") && !text.contains("t5 "));
    }
}
