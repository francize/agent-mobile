//! One sign-in in progress. Dropping it cancels.

use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::backend::Backend;

pub enum Update {
    /// The user has to open this page.
    Waiting(String),
    Done,
    Failed(String),
}

pub struct Login {
    pub url: Option<String>,
    updates: mpsc::UnboundedReceiver<Update>,
    task: JoinHandle<()>,
}

impl Login {
    pub fn start(backend: Backend) -> Self {
        let (tx, updates) = mpsc::unbounded_channel();
        let task = tokio::spawn(async move {
            let opened = |url| drop(tx.send(Update::Waiting(url)));
            let last = match backend.login(opened).await {
                Ok(()) => Update::Done,
                Err(error) => Update::Failed(error.to_string()),
            };
            let _ = tx.send(last);
        });
        Self {
            url: None,
            updates,
            task,
        }
    }

    pub async fn next(&mut self) -> Update {
        self.updates
            .recv()
            .await
            .unwrap_or_else(|| Update::Failed("sign-in stopped".into()))
    }
}

impl Drop for Login {
    fn drop(&mut self) {
        self.task.abort();
    }
}
