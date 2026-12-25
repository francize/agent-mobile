//! Calls that run beside the queue: installing and removing an app. A person has agreed to each
//! one, so it goes on when the grant ends, and confirming it on the picture of the phone does
//! end the grant.

use std::future::pending;

use tokio::task::{AbortHandle, JoinSet};

use super::{Outcome, unknown_outcome};

/// Dropping it ends them all.
#[derive(Default)]
pub struct Beside {
    open: Vec<Open>,
    tasks: JoinSet<Outcome>,
}

/// Has no answer yet.
#[derive(Debug)]
pub struct Open {
    pub id: u64,
    pub grant: u64,
    task: AbortHandle,
}

impl Beside {
    pub fn start(
        &mut self,
        id: u64,
        grant: u64,
        work: impl Future<Output = Outcome> + Send + 'static,
    ) {
        let task = self.tasks.spawn(work);
        self.open.push(Open { id, grant, task });
    }

    /// The next one that has ended. Cancel safe; pending while there is none.
    pub async fn next(&mut self) -> (Open, Outcome) {
        while let Some(ended) = self.tasks.join_next_with_id().await {
            let (task, outcome) = match ended {
                Ok(ended) => ended,
                Err(error) => (error.id(), Err(unknown_outcome())),
            };
            // One that was cancelled has its answer.
            let place = self.open.iter().position(|one| one.task.id() == task);
            if let Some(place) = place {
                return (self.open.remove(place), outcome);
            }
        }
        pending().await
    }

    pub fn cancel(&mut self, id: u64) -> Option<Open> {
        let place = self.open.iter().position(|one| one.id == id)?;
        let cancelled = self.open.remove(place);
        cancelled.task.abort();
        Some(cancelled)
    }

    pub fn cancel_all(&mut self) -> Vec<Open> {
        self.tasks.abort_all();
        std::mem::take(&mut self.open)
    }
}
