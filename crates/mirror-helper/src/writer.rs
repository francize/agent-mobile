//! The only place that writes stdout.

use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tracing::warn;

use crate::protocol::Event;

/// The task ends when all senders are gone or the pipe breaks. After a broken pipe
/// `Sender::closed` resolves, which is how the app learns that nobody listens.
pub fn spawn(
    out: impl AsyncWrite + Unpin + Send + 'static,
) -> (mpsc::UnboundedSender<Event>, JoinHandle<()>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let task = tokio::spawn(async move {
        if let Err(error) = write_all(rx, out).await {
            warn!("stdout: {error}");
        }
    });
    (tx, task)
}

async fn write_all(
    mut events: mpsc::UnboundedReceiver<Event>,
    mut out: impl AsyncWrite + Unpin,
) -> std::io::Result<()> {
    let mut batch = Vec::new();
    let mut bytes = Vec::new();
    while events.recv_many(&mut batch, 64).await > 0 {
        bytes.clear();
        for event in batch.drain(..) {
            serde_json::to_writer(&mut bytes, &event)?;
            bytes.push(b'\n');
        }
        out.write_all(&bytes).await?;
        out.flush().await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::io::AsyncReadExt;
    use tokio::time::timeout;

    use super::*;

    #[tokio::test]
    async fn one_line_per_event_in_order() {
        let (ours, mut theirs) = tokio::io::duplex(8);
        let (tx, task) = spawn(ours);
        tx.send(Event::Accepted).unwrap();
        tx.send(Event::Keyframe).unwrap();
        drop(tx);
        let mut text = String::new();
        theirs.read_to_string(&mut text).await.unwrap();
        assert_eq!(
            text,
            "{\"t\":\"skydive.accepted\"}\n{\"t\":\"skydive.keyframe\"}\n"
        );
        task.await.unwrap();
    }

    #[tokio::test]
    async fn broken_pipe_closes_the_channel() {
        let (ours, theirs) = tokio::io::duplex(8);
        drop(theirs);
        let (tx, _task) = spawn(ours);
        tx.send(Event::Accepted).unwrap();
        timeout(Duration::from_secs(1), tx.closed()).await.unwrap();
    }
}
