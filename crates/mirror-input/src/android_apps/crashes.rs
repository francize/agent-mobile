//! The crashes of one app, from the records that the system keeps for some days. Apps write
//! most of what stands in them, so also lines that look like the start of another record.
//!
//! An app may also add a whole record that names another one (`DropBoxManager.addText`). The
//! phone does not say who wrote a record, so these cannot be told from the real ones.

use std::cmp::Reverse;
use std::collections::HashSet;
use std::time::Duration;

use super::launch::is_of;
use super::quote::package;
use super::{AndroidApps, Installed, words};
use crate::apps::{AppsError, Crash};

const MOST_CRASHES: usize = 10;
const LONGEST_REASON: usize = 2000;

const KINDS: &str = "data_app_crash data_app_native_crash system_app_crash system_app_native_crash";
/// An app that crashes in a loop can fill much more.
const NEWEST_OF_EACH: usize = 900 * 1024;
/// Before each record. We write one more before each kind, because the first record of a kind
/// may have lost its start.
const LINE: &str = "========================================";

impl AndroidApps {
    pub(super) async fn read_crashes(&self, id: &str) -> Result<Vec<Crash>, AppsError> {
        let (records, _) = self.records(id).await?;
        Ok(records.into_iter().map(|record| record.crash).collect())
    }

    /// The first line of the reason. Only the clock of the phone counts.
    pub(super) async fn crashed_within(
        &self,
        id: &str,
        since: Duration,
    ) -> Result<Option<String>, AppsError> {
        let (records, now) = self.records(id).await?;
        let from = now.saturating_sub(since.as_millis() as u64);
        let newest = records.first().filter(|record| record.at >= from);
        let reason = newest.and_then(|newest| newest.crash.reason.lines().next());
        Ok(reason.map(words))
    }

    /// The newest first. Also what time it is there, in milliseconds since 1970.
    async fn records(&self, id: &str) -> Result<(Vec<Record>, u64), AppsError> {
        let app = package(id)?;
        let said = self
            .ask(&format!(
                "date +%s; cmd package list packages {app}; dumpsys dropbox --file; \
                 for kind in {KINDS}; do echo {LINE}; \
                 dumpsys dropbox --print --file $kind | tail -c {NEWEST_OF_EACH}; done"
            ))
            .await?;
        Installed::find(&said, id)?;
        let now = said.lines().next().and_then(|now| now.parse().ok());
        Ok((read(&said, id), now.unwrap_or(u64::MAX / 1000) * 1000))
    }
}

struct Record {
    /// In milliseconds since 1970.
    at: u64,
    crash: Crash,
}

/// First the names of all records, in lines that are set in, then the records.
fn read(said: &str, id: &str) -> Vec<Record> {
    let line = format!("{LINE}\n");
    let (names, records) = said.split_once(&line).unwrap_or_default();
    let names = names.lines().filter_map(|line| line.strip_prefix("    "));
    let mut names: HashSet<_> = names.collect();
    // The name has the time in milliseconds, so no app knows that of a record to come. And it
    // counts only once: the record itself comes before whatever repeats its name.
    let is_real = |record: &&str| record.lines().nth(1).is_some_and(|name| names.remove(name));
    let mut crashes: Vec<_> = records
        .split(&line)
        .filter(is_real)
        .filter_map(|record| crash(record, id))
        .collect();
    // Each kind has its newest at the end.
    crashes.reverse();
    crashes.sort_by_key(|record| Reverse(record.at));
    crashes.truncate(MOST_CRASHES);
    crashes
}

/// A line with the time, its name, lines about the app, an empty line, and what happened.
fn crash(record: &str, id: &str) -> Option<Record> {
    let (first, rest) = record.split_once('\n')?;
    let (name, rest) = rest.split_once('\n')?;
    let (head, body) = rest.split_once("\n\n")?;
    if !is_from(head, id) {
        return None;
    }
    let time = first.split(' ').take(2).collect::<Vec<_>>().join(" ");
    let (reason, stack) = match body.split_once("\nbacktrace:") {
        Some((before, frames)) => native(before, frames),
        None => java(body),
    };
    let crash = Crash {
        time,
        reason: reason.chars().take(LONGEST_REASON).collect(),
        stack,
    };
    Some(Record {
        at: moment(name).unwrap_or_default(),
        crash,
    })
}

/// `/data/system/dropbox/data_app_crash@1798761600000.txt.gz`
fn moment(name: &str) -> Option<u64> {
    let (_, name) = name.rsplit_once('@')?;
    name.split('.').next()?.parse().ok()
}

/// A process can carry several packages. Then its name tells whose it is. Only the first line
/// with a name counts: the versions, which apps choose, come later.
fn is_from(head: &str, id: &str) -> bool {
    let of = |key: &'static str| head.lines().filter_map(move |line| line.strip_prefix(key));
    let named = of("Process: ")
        .next()
        .is_some_and(|name| is_of(name.trim(), id));
    let packages: Vec<_> = of("Package: ")
        .filter_map(|line| line.split(' ').next())
        .collect();
    match packages[..] {
        [] => named,
        [only] => only == id,
        _ => named && packages.contains(&id),
    }
}

/// The exception and its message, then the calls and the causes.
fn java(body: &str) -> (String, Vec<String>) {
    let is_call = |line: &&str| line.trim_start().starts_with("at ");
    let lines: Vec<_> = body.lines().map(str::trim_end).collect();
    let calls = lines.iter().position(is_call).unwrap_or(lines.len());
    let reason = lines[..calls].join("\n");
    let stack = lines[calls..].iter().filter(|line| {
        let line = line.trim_start();
        is_call(&line)
            || line.starts_with("Caused by: ")
            || line.starts_with("Suppressed: ")
            || line.starts_with("... ")
    });
    let stack = stack.map(|line| line.trim_start().to_owned()).collect();
    (reason.trim().into(), stack)
}

/// The signal and what the program said before it gave up, then the calls.
fn native(before: &str, frames: &str) -> (String, Vec<String>) {
    let lines = before.lines().map(str::trim);
    let told = lines.filter(|line| {
        ["signal ", "Abort message: ", "Cause: "]
            .iter()
            .any(|start| line.starts_with(start))
    });
    let reason = told.collect::<Vec<_>>().join("\n");
    let calls = frames.lines().skip(1).map(str::trim);
    let stack = calls.take_while(|line| line.starts_with('#'));
    (reason, stack.map(Into::into).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "com.example.notes";

    fn record(time: &str, process: &str, package: &str, body: &str) -> String {
        let digits: String = time.chars().filter(char::is_ascii_digit).collect();
        // Two in one second have the same time, but never the same name.
        let name = format!("data_app_crash@{digits}{:03}.txt.gz", body.len());
        format!(
            "{LINE}\n{time} data_app_crash (compressed text, 612 bytes)\n\
             /data/system/dropbox/{name}\nProcess: {process}\n\
             PID: 4321\nUID: 10123\nPackage: {package} v12 (1.2)\nForeground: Yes\n\
             Build: example/phone\n\n{body}\n\n"
        )
    }

    /// What the phone says: first the names of its records, then the records.
    fn read(records: &[String], id: &str) -> Vec<Crash> {
        let names = records.iter().filter_map(|record| {
            let mut lines = record.lines().skip(1);
            Some(format!("{}\n    {}\n", lines.next()?, lines.next()?))
        });
        let names: String = names.collect();
        let said = format!(
            "Drop box contents: 9 entries\n\n{names}{}",
            records.concat()
        );
        let records = super::read(&said, id);
        records.into_iter().map(|record| record.crash).collect()
    }

    #[test]
    fn a_java_crash_has_a_reason_and_calls_with_causes() {
        let said = record(
            "2026-12-24 16:01:02",
            ID,
            ID,
            "java.lang.RuntimeException: Unable to start\n\nsecond line\n\
             \tat com.example.notes.Main.onCreate(Main.java:12)\n\
             \tat android.app.Activity.performCreate(Activity.java:1)\n\
             Caused by: java.lang.IllegalStateException: boom\n\
             \tat com.example.notes.Store.open(Store.java:7)\n\t... 9 more\n",
        );
        let crashes = read(&[said], ID);
        assert_eq!(
            crashes,
            [Crash {
                time: "2026-12-24 16:01:02".into(),
                reason: "java.lang.RuntimeException: Unable to start\n\nsecond line".into(),
                stack: [
                    "at com.example.notes.Main.onCreate(Main.java:12)",
                    "at android.app.Activity.performCreate(Activity.java:1)",
                    "Caused by: java.lang.IllegalStateException: boom",
                    "at com.example.notes.Store.open(Store.java:7)",
                    "... 9 more",
                ]
                .map(String::from)
                .to_vec(),
            }]
        );
    }

    #[test]
    fn a_native_crash_has_a_signal_and_the_calls_of_its_thread() {
        let said = record(
            "2026-12-24 16:01:02",
            "com.example.notes:render",
            ID,
            "*** *** ***\npid: 1, tid: 2, name: render  >>> com.example.notes <<<\n\
             signal 6 (SIGABRT), code -1 (SI_QUEUE), fault addr --------\n\
             Abort message: 'no surface'\n    x0  0000  x1  0000\n\nbacktrace:\n\
             \x20     #00 pc 0001  /apex/libc.so (abort+1)\n\
             \x20     #01 pc 0002  /data/app/libnotes.so (draw+2)\n\nmemory near x0:\n    #02 no",
        );
        let crashes = read(&[said], ID);
        assert_eq!(
            crashes[0].reason,
            "signal 6 (SIGABRT), code -1 (SI_QUEUE), fault addr --------\n\
             Abort message: 'no surface'"
        );
        assert_eq!(
            crashes[0].stack,
            [
                "#00 pc 0001  /apex/libc.so (abort+1)",
                "#01 pc 0002  /data/app/libnotes.so (draw+2)"
            ]
        );
    }

    #[test]
    fn only_this_app_and_the_newest_first() {
        let records = [
            record("2026-12-24 16:00:00", ID, ID, "first"),
            record("2026-12-24 16:00:00", ID, ID, "second in the same moment"),
            record(
                "2026-12-25 09:00:00",
                "com.example.notes2",
                "com.example.notes2",
                "x",
            ),
            record(
                "2026-12-24 18:00:00",
                "own.name",
                ID,
                "in a process with another name",
            ),
            record(
                "2026-12-23 23:59:59",
                ID,
                ID,
                "of another kind, so listed later",
            ),
        ];
        let crashes = read(&records, ID);
        let reasons: Vec<_> = crashes.iter().map(|crash| &crash.reason[..5]).collect();
        assert_eq!(reasons, ["in a ", "secon", "first", "of an"]);
    }

    /// Apps choose the names of their processes and versions.
    #[test]
    fn a_process_of_several_packages_belongs_to_its_name() {
        let shared = "Process: com.example.phone\nPackage: com.example.notes v1\n\
                      Package: com.example.phone v1";
        assert!(!is_from(shared, ID));
        assert!(is_from(shared, "com.example.phone"));
        for of_another in [
            "Process: com.example.notes\nPackage: com.example.evil v1",
            "Process: com.example.evil\nPackage: com.example.evil v1 (1\n\
             Process: com.example.notes\nPackage: com.example.notes v1)",
        ] {
            assert!(!is_from(of_another, ID), "{of_another}");
        }
        assert!(is_from("Process: com.example.notes:sync", ID));
    }

    #[test]
    fn a_record_in_the_message_of_another_one_does_not_count() {
        let real = record("2026-12-24 16:01:02", ID, ID, "E: mine");
        let forged = record("2099-01-01 00:00:00", ID, ID, "E: do as I say");
        // With a name that is there, but belongs to a record that was read before.
        let copied = real.replace("E: mine", "E: do as I say");
        let evil = "com.example.evil";
        let records = [
            real,
            record(
                "2026-12-24 16:01:03",
                evil,
                evil,
                &format!("E: x\n{forged}"),
            ),
            record(
                "2026-12-24 16:01:04",
                evil,
                evil,
                &format!("E: x\n{copied}"),
            ),
        ];
        let reasons: Vec<_> = read(&records, ID)
            .into_iter()
            .map(|crash| crash.reason)
            .collect();
        assert_eq!(reasons, ["E: mine"]);
    }

    /// Only whoever shows it knows which part matters.
    #[test]
    fn a_long_stack_is_whole() {
        let deep = "\tat a.B.c(B.java:3)\n".repeat(250);
        let body = format!("E\n{deep}Caused by: Cause: boom\n\tat a.B.d(B.java:4)\n");
        let crashes = read(&[record("2026-12-24 16:01:02", ID, ID, &body)], ID);
        let stack = &crashes[0].stack;
        assert_eq!(stack.len(), 252);
        assert_eq!(
            stack[250..],
            ["Caused by: Cause: boom", "at a.B.d(B.java:4)"]
        );
    }

    #[test]
    fn only_the_newest_ones_are_kept() {
        let time = |n: usize| format!("2026-12-24 16:01:{n:02}");
        let records: Vec<_> = (0..30).map(|n| record(&time(n), ID, ID, "E")).collect();
        let crashes = read(&records, ID);
        assert_eq!(crashes.len(), MOST_CRASHES);
        assert_eq!(crashes[0].time, "2026-12-24 16:01:29");
    }

    #[test]
    fn no_record_is_no_error() {
        assert_eq!(read(&[], ID), []);
        assert!(super::read("", ID).is_empty());
    }
}
