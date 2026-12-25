//! When the screen of an iPhone stands still after an action. No event tells, so it is read again and again. The
//! simulated iPhone goes by the same rule.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::time::{Instant, sleep, timeout_at};

use crate::iphone_tree::Reading;
use crate::tree::{EyesError, Mark, Node, Tree};

const SETTLE_LIMIT: Duration = Duration::from_secs(2);
/// For as long as only the screen from before the action is known. When the action crashes the app, iOS holds up the
/// next reading for 3 s, and that one fails.
const FIRST_EFFECT_LIMIT: Duration = Duration::from_secs(5);
/// How long the first effect of an action may take, as on an Android phone.
const NO_CHANGE: Duration = Duration::from_millis(800);
const LOOK_AGAIN: Duration = Duration::from_millis(50);

type Looked = Result<Reading, EyesError>;

#[derive(Default)]
pub(crate) struct Calm(Mutex<Seen>);

#[derive(Default)]
struct Seen {
    /// The last reading. `None`: something was done since.
    last: Option<Tree>,
    /// What the screen showed at the last mark.
    marked: Option<(Mark, Tree)>,
    marks: u64,
}

impl Calm {
    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn shows(&self, tree: &Tree) {
        self.seen().last = Some(tree.clone());
    }

    /// Not by a finger: after a tap everybody looks at the screen.
    pub fn is_about_to_change(&self) {
        self.seen().last = None;
    }

    /// Reads the screen only when nobody knows what is on it.
    pub async fn mark<F: Future<Output = Looked>>(&self, look: impl Fn() -> F) -> Mark {
        let last = self.seen().last.clone();
        let shown = match last {
            Some(last) => Some(last),
            None => look().await.ok().map(|reading| reading.tree),
        };
        let mut seen = self.seen();
        seen.marks += 1;
        let mark = Mark(seen.marks);
        seen.marked = shown.map(|tree| (mark, tree));
        mark
    }

    /// Two readings in a row that are the same, or the last one when the time is over. As long as it may be what was
    /// there before the action, its effect may still come.
    pub async fn settled<F: Future<Output = Looked>>(
        &self,
        since: Mark,
        look: impl Fn() -> F,
    ) -> Looked {
        let begun = Instant::now();
        let marked = self.seen().marked.clone();
        let before = marked.filter(|(mark, _)| *mark == since);
        let before = before.map(|(_, tree)| tree);
        let mut last = first_look(begun + FIRST_EFFECT_LIMIT, &look).await?;
        let mut ticking = Ticking::default();
        let mut in_a_row = true;
        loop {
            sleep(LOOK_AGAIN).await;
            let is_too_early = last.is_too_early(begun, before.as_ref());
            let deadline = match is_too_early {
                true => last.time_for_another().max(begun + FIRST_EFFECT_LIMIT),
                false => begun + SETTLE_LIMIT,
            };
            let next = match timeout_at(deadline, Look::with(&look)).await {
                Err(_) if is_too_early => return Err(EyesError::NotResponding),
                Err(_) => return Ok(last.reading),
                Ok(Err(error)) if passes(&error) => {
                    in_a_row = false;
                    continue;
                }
                Ok(next) => next?,
            };
            if !in_a_row {
                ticking = Ticking::default();
            } else if ticking.is_all_that_changed(&last.reading.tree, &next.reading.tree)
                && !next.is_too_early(begun, before.as_ref())
            {
                return Ok(next.reading);
            }
            in_a_row = true;
            last = next;
        }
    }
}

struct Look {
    reading: Reading,
    /// What is read is the screen as it was then.
    begun: Instant,
    took: Duration,
}

impl Look {
    async fn with<F: Future<Output = Looked>>(look: &impl Fn() -> F) -> Result<Self, EyesError> {
        let begun = Instant::now();
        let reading = look().await?;
        Ok(Self {
            reading,
            begun,
            took: begun.elapsed(),
        })
    }

    /// Whether the effect may still come: this began soon after the action, and nothing or only texts are different
    /// from `before`. A clock or moving dots do that by themselves.
    fn is_too_early(&self, acted: Instant, before: Option<&Tree>) -> bool {
        let may_be_unchanged = |before| changed_texts(before, &self.reading.tree).is_some();
        self.begun < acted + NO_CHANGE && before.is_none_or(may_be_unchanged)
    }

    /// A long page is slow each time.
    fn time_for_another(&self) -> Instant {
        self.begun + self.took * 3
    }
}

/// The first screen that can be read. One that takes longer is still better than an error.
async fn first_look<F: Future<Output = Looked>>(
    deadline: Instant,
    look: &impl Fn() -> F,
) -> Result<Look, EyesError> {
    loop {
        match Look::with(look).await {
            Err(error) if passes(&error) && Instant::now() < deadline => {}
            looked => return looked,
        }
        sleep(LOOK_AGAIN).await;
    }
}

/// An app that comes or goes has no size, and XCTest may fail to read it.
fn passes(error: &EyesError) -> bool {
    matches!(error, EyesError::NotResponding | EyesError::Failed(_))
}

/// Tells a screen that only ticks, like a stopwatch, from one that still changes.
#[derive(Default)]
struct Ticking {
    /// The nodes whose text changed in every pair of readings since the screen last changed in another way.
    /// `None`: no pair yet.
    nodes: Option<Vec<usize>>,
}

impl Ticking {
    fn is_all_that_changed(&mut self, last: &Tree, next: &Tree) -> bool {
        let Some(changed) = changed_texts(last, next) else {
            self.nodes = None;
            return false;
        };
        if changed.is_empty() {
            return true;
        }
        // One pair cannot tell a text that ticks from one that has just appeared.
        let Some(before) = self.nodes.take() else {
            self.nodes = Some(changed);
            return false;
        };
        let only_ticks = changed.iter().all(|node| before.contains(node));
        self.nodes = Some(
            before
                .into_iter()
                .filter(|node| changed.contains(node))
                .collect(),
        );
        only_ticks
    }
}

/// The nodes that say something else, or `None` when more than texts changed.
fn changed_texts(last: &Tree, next: &Tree) -> Option<Vec<usize>> {
    if (last.nodes.len(), &last.app, last.landscape)
        != (next.nodes.len(), &next.app, next.landscape)
    {
        return None;
    }
    let mut changed = Vec::new();
    for (index, (was, is)) in last.nodes.iter().zip(&next.nodes).enumerate() {
        let mut same = Node {
            key: is.key,
            ..was.clone()
        };
        if (&was.label, &was.value) != (&is.label, &is.value) {
            changed.push(index);
            // A text that ticks also gets a little wider or narrower.
            same = Node {
                label: is.label.clone(),
                value: is.value.clone(),
                area: is.area,
                ..same
            };
        }
        if same != *is {
            return None;
        }
    }
    Some(changed)
}
