//! Reads and types on an iPhone through its Runner. The tunnel for mirroring cannot carry this: it ends whenever the
//! capture starts, and the connection that keeps the Runner alive is private to idevice.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use agent_mobile_core::device::{
    IdeviceHostStack, IosHostStack, RunnerCaller, RunnerClient, RunnerError, RunnerField,
    RunnerRefusal, RunnerTyped,
};
use futures_util::future::BoxFuture;
use tokio::time::timeout;

use crate::iphone_calm::Calm;
use crate::iphone_tree::{self, Reading};
use crate::tree::{Eyes, EyesError, Mark, NodeKey, Seen, Tree, Typed};

/// Seven seconds were measured after plugging in, and an old Runner is ended and the start repeated.
const OPEN_LIMIT: Duration = Duration::from_secs(40);
/// Requests have their own limits. This one also covers a restart in the middle.
const CALL_LIMIT: Duration = Duration::from_secs(30);
/// The same for a long text.
const TYPE_LIMIT: Duration = Duration::from_secs(50);
const CLOSE_LIMIT: Duration = Duration::from_secs(15);
/// An agent acts on what it read last, or shortly before.
const REMEMBERED: usize = 16;

pub struct IphoneEyes {
    runner: Arc<RunnerClient>,
    readings: AtomicU64,
    /// Of the last readings.
    fields: Mutex<VecDeque<(u64, HashMap<u32, RunnerField>)>>,
    calm: Calm,
}

/// Somebody waits for an answer as long as this lives.
struct Waiting(Arc<RunnerCaller>);

impl Drop for Waiting {
    fn drop(&mut self) {
        self.0.hang_up();
    }
}

impl IphoneEyes {
    /// Starts nothing. Never asks the phone to trust this Mac: without that it is not connected.
    pub fn new(udid: &str) -> Result<Self, EyesError> {
        let host = IdeviceHostStack::without_pairing().map_err(RunnerError::from)?;
        Ok(Self::with_host(Arc::new(host), udid))
    }

    fn with_host(host: Arc<dyn IosHostStack>, udid: &str) -> Self {
        Self {
            runner: Arc::new(RunnerClient::new(host, udid)),
            readings: AtomicU64::new(0),
            fields: Mutex::default(),
            calm: Calm::default(),
        }
    }

    /// When the caller goes away, or the time is over, nothing is sent any more.
    async fn ask<T: Send + 'static>(
        &self,
        limit: Duration,
        work: impl FnOnce(&RunnerClient, &RunnerCaller) -> Result<T, RunnerError> + Send + 'static,
    ) -> Result<T, EyesError> {
        let caller = Arc::new(RunnerCaller::default());
        let waiting = Waiting(caller.clone());
        let runner = self.runner.clone();
        let done = tokio::task::spawn_blocking(move || work(&runner, &caller));
        match timeout(limit, done).await {
            Ok(Ok(done)) => Ok(done?),
            Ok(Err(error)) => Err(EyesError::Failed(error.to_string())),
            Err(_) if waiting.0.hang_up() => Err(EyesError::Unknown),
            Err(_) => Err(EyesError::NotResponding),
        }
    }

    async fn look(&self) -> Result<Reading, EyesError> {
        let screen = self.ask(CALL_LIMIT, RunnerClient::screen).await?;
        let reading = self.readings.fetch_add(1, Ordering::Relaxed) + 1;
        let reading = iphone_tree::read(&screen, reading).ok_or(EyesError::NotResponding)?;
        self.calm.shows(&reading.tree);
        Ok(reading)
    }

    /// Only what somebody gets to see can be asked for later.
    fn remember(&self, Reading { tree, fields }: Reading) -> Tree {
        if let Some(first) = tree.nodes.first() {
            let mut readings = self.fields.lock().unwrap_or_else(PoisonError::into_inner);
            readings.push_back((first.key.reading, fields));
            let too_many = readings.len().saturating_sub(REMEMBERED);
            readings.drain(..too_many);
        }
        tree
    }

    fn remembered(&self, key: NodeKey) -> Result<RunnerField, EyesError> {
        let readings = self.fields.lock().unwrap_or_else(PoisonError::into_inner);
        let mut readings = readings.iter();
        let reading = readings.find(|(reading, _)| *reading == key.reading);
        let field = reading.and_then(|(_, fields)| fields.get(&key.index));
        field.cloned().ok_or(EyesError::Gone)
    }

    async fn enter(
        &self,
        text: &str,
        clear: bool,
        field: RunnerField,
    ) -> Result<RunnerTyped, EyesError> {
        let text = text.to_owned();
        let enter = move |runner: &RunnerClient, caller: &RunnerCaller| {
            runner.enter(caller, &text, clear, Some(&field))
        };
        self.calm.is_about_to_change();
        self.ask(TYPE_LIMIT, enter).await?.map_err(refused)
    }
}

impl Eyes for IphoneEyes {
    fn check(&self) -> Seen<'_, ()> {
        Box::pin(self.ask(CALL_LIMIT, |runner, _| runner.check()))
    }

    fn open(&self) -> Seen<'_, ()> {
        Box::pin(async {
            match self.ask(OPEN_LIMIT, RunnerClient::open).await {
                Err(EyesError::NotResponding) => {
                    self.close().await;
                    Err(EyesError::RunnerFailed("it did not start in time".into()))
                }
                opened => opened,
            }
        })
    }

    fn read(&self) -> Seen<'_, Tree> {
        Box::pin(async { Ok(self.remember(self.look().await?)) })
    }

    fn mark(&self) -> Seen<'_, Mark> {
        Box::pin(async { Ok(self.calm.mark(|| self.look()).await) })
    }

    fn settled(&self, since: Mark) -> Seen<'_, Tree> {
        Box::pin(async move {
            let settled = self.calm.settled(since, || self.look()).await?;
            Ok(self.remember(settled))
        })
    }

    fn set_text<'a>(&'a self, field: NodeKey, text: &'a str) -> Seen<'a, Typed> {
        Box::pin(async move {
            let field = self.remembered(field)?;
            let typed = self.enter(text, true, field).await?;
            Ok(match typed.after {
                Some(after) if after == text && typed.boxes => Typed::InBoxes,
                Some(after) if after == text => Typed::Same,
                Some(after) => Typed::Differs(after),
                None => Typed::Unknown,
            })
        })
    }

    fn type_text<'a>(&'a self, field: NodeKey, text: &'a str) -> Seen<'a, Typed> {
        Box::pin(async move {
            let field = self.remembered(field)?;
            let typed = self.enter(text, false, field).await?;
            Ok(match (typed.before, typed.after) {
                (_, Some(after)) if after == text && typed.boxes => Typed::InBoxes,
                (Some(before), Some(after)) if is_inserted(text, &before, &after) => Typed::Same,
                (_, Some(after)) => Typed::Differs(after),
                (_, None) => Typed::Unknown,
            })
        })
    }

    fn submit(&self, field: Option<NodeKey>) -> Seen<'_, ()> {
        Box::pin(async move {
            let field = field.map(|field| self.remembered(field)).transpose()?;
            let submit = move |runner: &RunnerClient, caller: &RunnerCaller| {
                runner.submit(caller, field.as_ref())
            };
            self.calm.is_about_to_change();
            self.ask(CALL_LIMIT, submit).await?.map_err(refused)
        })
    }

    fn turn(&self, landscape: bool) -> Seen<'_, bool> {
        Box::pin(async move {
            self.calm.is_about_to_change();
            let turn =
                move |runner: &RunnerClient, caller: &RunnerCaller| runner.turn(caller, landscape);
            self.ask(CALL_LIMIT, turn).await
        })
    }

    /// A Runner that is not asked disturbs nobody, and starting it again takes seconds.
    fn rest(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {
            if let Err(error) = self.ask(CLOSE_LIMIT, |runner, _| runner.close()).await {
                tracing::warn!(%error, "the Runner may be left on the iPhone");
            }
        })
    }
}

fn refused(why: RunnerRefusal) -> EyesError {
    match why {
        RunnerRefusal::Focus => {
            EyesError::FieldRefused("the field does not have the keyboard: tap it first")
        }
        RunnerRefusal::Gone => EyesError::Gone,
        RunnerRefusal::Disabled => EyesError::FieldRefused("the field is disabled"),
        RunnerRefusal::Line => EyesError::FieldRefused(
            "the field takes one line, and the text has a line break or a tab",
        ),
        RunnerRefusal::Unreadable => {
            EyesError::FieldRefused("the screen could not be read just then")
        }
        RunnerRefusal::Full => EyesError::NotEmptied,
    }
}

impl From<RunnerError> for EyesError {
    fn from(error: RunnerError) -> Self {
        match error {
            RunnerError::NotInstalled => Self::RunnerRequired,
            RunnerError::TooOld { .. } => Self::RunnerOutdated,
            RunnerError::DoesNotStart(why) => Self::RunnerFailed(why),
            RunnerError::StillRunning => Self::RunnerFailed(error.to_string()),
            RunnerError::InUse => Self::Busy,
            RunnerError::NotConnected => Self::NotConnected,
            RunnerError::Slow => Self::NotResponding,
            RunnerError::Unknown => Self::Unknown,
            RunnerError::Failed(why) => Self::Failed(why),
        }
    }
}

fn is_inserted(text: &str, before: &str, after: &str) -> bool {
    after.len() == before.len() + text.len()
        && (0..=before.len())
            .filter(|at| before.is_char_boundary(*at))
            .any(|at| {
                let (left, right) = before.split_at(at);
                let rest = after
                    .strip_prefix(left)
                    .and_then(|rest| rest.strip_prefix(text));
                rest == Some(right)
            })
}

#[cfg(test)]
#[path = "iphone_eyes_tests.rs"]
mod tests;
