//! Keeps the last lines of a few apps in memory, because the phone does not. Nothing is written
//! to disk, and it all goes away with the `Recorder`.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::trace::TraceRelay;
use crate::apps::{LogLine, Logs};

const MAX_APPS: usize = 4;
const MAX_LINES: usize = 2000;

#[derive(Default)]
pub(super) struct Recorder(Mutex<VecDeque<Recording>>);

struct Recording {
    id: String,
    pid: u32,
    shelf: Arc<Mutex<Shelf>>,
    task: JoinHandle<()>,
}

impl Recording {
    fn follows(&self, pid: u32) -> bool {
        self.pid == pid && !self.task.is_finished()
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Recorder {
    /// Whether the lines of this very process arrive.
    pub fn follows(&self, id: &str, pid: u32) -> bool {
        let recordings = lock(&self.0);
        let found = recordings.iter().find(|recording| recording.id == id);
        found.is_some_and(|recording| recording.follows(pid))
    }

    /// Adds to what earlier processes of this app wrote. Somebody else may have been faster: then the lines of this
    /// process already arrive, and would be there twice.
    pub fn record(&self, id: &str, pid: u32, relay: TraceRelay) {
        let mut recordings = lock(&self.0);
        let old = recordings.iter().position(|recording| recording.id == id);
        if old.is_some_and(|at| recordings[at].follows(pid)) {
            return;
        }
        let old = old.and_then(|at| recordings.remove(at));
        let shelf = old.map(|old| old.shelf.clone()).unwrap_or_default();
        lock(&shelf).whole_since = Some(Instant::now());
        recordings.push_back(Recording {
            id: id.to_owned(),
            pid,
            shelf: shelf.clone(),
            task: tokio::spawn(fill(shelf, relay)),
        });
        if recordings.len() > MAX_APPS {
            recordings.pop_front();
        }
    }

    /// `None` if nothing of this app was ever recorded.
    pub fn recent(&self, id: &str, since: Duration) -> Option<Logs> {
        let recordings = lock(&self.0);
        let found = recordings.iter().find(|recording| recording.id == id)?;
        let logs = lock(&found.shelf).recent(since, Instant::now());
        Some(logs)
    }
}

async fn fill(shelf: Arc<Mutex<Shelf>>, mut relay: TraceRelay) {
    while let Ok(line) = relay.next().await {
        if let Some(line) = line {
            lock(&shelf).put(line, Instant::now());
        }
    }
    lock(&shelf).whole_since = None;
}

#[derive(Default)]
struct Shelf {
    /// With the time they got here. The clock of the phone may be wrong.
    lines: VecDeque<(Instant, LogLine)>,
    /// No line is missing from then until now. `None`: they do not arrive any more.
    whole_since: Option<Instant>,
}

impl Shelf {
    fn put(&mut self, line: LogLine, at: Instant) {
        self.lines.push_back((at, line));
        if self.lines.len() > MAX_LINES {
            let lost = self.lines.pop_front().map(|(at, _)| at);
            self.whole_since = self.whole_since.max(lost);
        }
    }

    fn recent(&self, since: Duration, now: Instant) -> Logs {
        let age = |at: Instant| now.saturating_duration_since(at);
        let lines = self.lines.iter().filter(|(at, _)| age(*at) <= since);
        Logs {
            lines: lines.map(|(_, line)| line.clone()).collect(),
            complete: self.whole_since.is_some_and(|start| age(start) > since),
        }
    }
}

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
#[path = "recorder_tests.rs"]
mod tests;
