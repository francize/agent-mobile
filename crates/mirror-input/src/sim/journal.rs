//! Logs and crash reports of the apps on the simulated phone.

use std::collections::VecDeque;
use std::time::Duration;

use tokio::time::Instant;

use crate::apps::{Crash, LogLine, Logs};

const MAX_LINES: usize = 200;

struct Line {
    app: String,
    at: Instant,
    line: LogLine,
}

pub(super) struct Journal {
    born: Instant,
    lines: VecDeque<Line>,
    /// When the youngest line was written that had to go.
    lost: Option<Instant>,
    /// With the app and the time, oldest first.
    crashes: Vec<(String, Instant, Crash)>,
}

impl Journal {
    pub fn new(born: Instant) -> Self {
        Self {
            born,
            lines: VecDeque::new(),
            lost: None,
            crashes: Vec::new(),
        }
    }

    pub fn log(&mut self, app: &str, at: Instant, level: &str, text: &str) {
        let line = LogLine {
            time: self.time(at),
            level: level.into(),
            text: text.into(),
        };
        let app = app.into();
        self.lines.push_back(Line { app, at, line });
        if self.lines.len() > MAX_LINES {
            self.lost = self.lines.pop_front().map(|line| line.at);
        }
    }

    pub fn crash(&mut self, app: &str, at: Instant) {
        let reason = "IllegalState: the basket is empty";
        self.log(app, at, "E", reason);
        self.log(app, at, "E", "the app has ended");
        let crash = Crash {
            time: self.time(at),
            reason: reason.into(),
            stack: ["Basket.checkout:42", "BasketPage.pay:17", "main"]
                .map(String::from)
                .to_vec(),
        };
        self.crashes.push((app.into(), at, crash));
    }

    pub fn logs(&self, app: &str, since: Duration, now: Instant) -> Logs {
        let recent = |at: Instant| now - at <= since;
        let lines = self.lines.iter();
        Logs {
            lines: lines
                .filter(|line| line.app == app && recent(line.at))
                .map(|line| line.line.clone())
                .collect(),
            complete: !self.lost.is_some_and(recent),
        }
    }

    pub fn crashes(&self, app: &str) -> Vec<Crash> {
        let own = self.crashes.iter().rev().filter(|(of, ..)| of == app);
        own.map(|(.., crash)| crash.clone()).collect()
    }

    pub fn crashed(&self, app: &str, since: Duration, now: Instant) -> Option<String> {
        let mut newest = self.crashes.iter().rev().filter(|(of, ..)| of == app);
        let (_, at, crash) = newest.next()?;
        (now - *at <= since).then(|| crash.reason.clone())
    }

    pub fn forget(&mut self, app: &str) {
        self.lines.retain(|line| line.app != app);
        self.crashes.retain(|(of, ..)| of != app);
    }

    /// Since the phone was switched on.
    fn time(&self, at: Instant) -> String {
        let millis = (at - self.born).as_millis();
        let (seconds, millis) = (millis / 1000, millis % 1000);
        let (minutes, seconds) = (seconds / 60, seconds % 60);
        format!(
            "{:02}:{:02}:{seconds:02}.{millis:03}",
            minutes / 60,
            minutes % 60
        )
    }
}
