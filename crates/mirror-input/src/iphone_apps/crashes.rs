//! Crash reports. The phone keeps them as files that are named after the process.

use std::time::Duration;

use agent_mobile_core::device::ios_crash::{CrashReport, is_cut_off, parse_crash_report};
use idevice::afc::errors::AfcError;
use idevice::crashreportcopymobile::{CrashReportCopyMobileClient, flush_reports};
use idevice::provider::UsbmuxdProvider;
use idevice::{IdeviceError, IdeviceService};
use tokio::time::{Instant, timeout, timeout_at};

use super::catalog::Installed;
use crate::apps::{AppsError, Crash};

const MAX_REPORTS: usize = 10;
const COLLECT: Duration = Duration::from_secs(3);
/// `-2026-01-02-030405`, and sometimes more digits behind a dot.
const STAMP: &str = "-0000-00-00-000000";
const NO_TIME: &str = "There was no time to read all crash reports with the process name of this \
    app, which other apps may share. None of those read is of this app, so it is not known \
    whether it crashed.";
const CUT_OFF: &str = "the crash report ends in the middle, as if the iPhone were still writing it";

/// Stops reading at `until`.
pub(super) async fn read(
    phone: &UsbmuxdProvider,
    app: &Installed,
    until: Instant,
) -> Result<Vec<Crash>, AppsError> {
    // A fresh report is not among the files yet. Older ones can be read without this.
    if !matches!(timeout(COLLECT, flush_reports(phone)).await, Ok(Ok(()))) {
        tracing::debug!("the phone did not collect its crash reports");
    }
    let mut files = CrashReportCopyMobileClient::connect(phone).await?;
    let names = newest_first(files.ls(None).await?, &app.executable);
    of_app(&app.info.id, names, &mut files, until).await
}

trait Reports {
    /// Empty if it is not there any more.
    fn report(&mut self, name: &str) -> impl Future<Output = Result<Vec<u8>, AppsError>> + Send;
}

impl Reports for CrashReportCopyMobileClient {
    async fn report(&mut self, name: &str) -> Result<Vec<u8>, AppsError> {
        match self.pull(name).await {
            // The phone cleans up at any time.
            Err(IdeviceError::Afc(AfcError::ObjectNotFound)) => Ok(Vec::new()),
            report => Ok(report?),
        }
    }
}

/// Only the content of a report says whose it is, so those of namesakes are read too.
async fn of_app(
    id: &str,
    names: Vec<String>,
    files: &mut impl Reports,
    until: Instant,
) -> Result<Vec<Crash>, AppsError> {
    let mut crashes = Vec::new();
    // Newer than all of `crashes`.
    let mut unread = None;
    for name in names {
        let report = timeout_at(until, files.report(&name)).await;
        let is_late = report.is_err();
        let report = report.unwrap_or_else(|_| Err(AppsError::Failed(NO_TIME.into())));
        match report.and_then(|report| whole(id, &report)) {
            Ok(report) => crashes.extend(crash_of(id, &report)),
            Err(error) if crashes.is_empty() => {
                unread.get_or_insert((name, error));
            }
            Err(_) => {}
        }
        if is_late || crashes.len() == MAX_REPORTS {
            break;
        }
    }
    match unread {
        // An empty list says that the app did not crash.
        Some((_, error)) if crashes.is_empty() => return Err(error),
        Some((name, error)) => crashes.insert(0, not_read(name, &error)),
        None => {}
    }
    Ok(crashes)
}

fn whole(id: &str, report: &[u8]) -> Result<String, AppsError> {
    let report = String::from_utf8_lossy(report).into_owned();
    // An empty one is not there any more.
    match !report.is_empty() && is_cut_off(&report, id) {
        true => Err(AppsError::Failed(CUT_OFF.into())),
        false => Ok(report),
    }
}

/// Otherwise an older crash would be taken for the last one.
fn not_read(name: String, error: &AppsError) -> Crash {
    Crash {
        // It is in the name.
        time: name,
        reason: format!(
            "This report could not be read ({error}). It may be the last crash of this app, or \
             of another app with the same process name. Try again in a moment."
        ),
        stack: Vec::new(),
    }
}

/// Another app may have a process of the same name.
fn crash_of(id: &str, report: &str) -> Option<Crash> {
    let CrashReport {
        bundle_id,
        time,
        reason,
        stack,
    } = parse_crash_report(report)?;
    (bundle_id == id).then_some(Crash {
        time,
        reason,
        stack,
    })
}

fn newest_first(names: Vec<String>, process: &str) -> Vec<String> {
    let mut names: Vec<(String, String)> = names
        .into_iter()
        .filter_map(|name| Some((written_at(&name, process)?.to_owned(), name)))
        .collect();
    names.sort_by(|a, b| b.cmp(a));
    names.into_iter().map(|(_, name)| name).collect()
}

/// The part of the name with the time, if this is a report about that process.
fn written_at<'a>(name: &'a str, process: &str) -> Option<&'a str> {
    let rest = name.strip_prefix(process)?;
    let stamp = rest.get(..STAMP.len())?;
    let fits = stamp.bytes().zip(STAMP.bytes()).all(|(is, should)| {
        if should == b'0' {
            is.is_ascii_digit()
        } else {
            is == should
        }
    });
    (fits && !process.is_empty() && rest.contains(".ips")).then_some(rest)
}

#[cfg(test)]
#[path = "crashes_tests.rs"]
mod tests;
