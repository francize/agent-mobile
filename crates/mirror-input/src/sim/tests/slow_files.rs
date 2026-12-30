//! Files that let everybody wait. Only Unix has paths for the ends of a pipe.

use std::io::{Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::PathBuf;
use std::sync::mpsc;

use super::*;
use crate::apps::AppsError;

/// A file of this Mac may be slow. Fingers must not wait for it.
#[tokio::test]
async fn a_slow_file_holds_nobody_up() {
    let there = "/sdcard/Download/a.bin";
    let rig = Rig::android().await;
    rig.tap("Demo").await;

    let from = SlowFile::to_read();
    let (apps, path) = (rig.apps.clone(), from.path());
    let push = tokio::spawn(async move { apps.push(&path, there).await });
    rig.tap("Count").await;
    assert!(rig.shows("Count: 1").await && !push.is_finished());
    from.finish();
    assert_eq!(push.await.unwrap(), Ok(false));

    let to = SlowFile::to_write();
    let (apps, path) = (rig.apps.clone(), to.path());
    let pull = tokio::spawn(async move { apps.pull(there, &path).await });
    rig.tap("Count").await;
    assert!(rig.shows("Count: 2").await && !pull.is_finished());
    to.finish();
    assert_eq!(pull.await.unwrap(), Ok(()));
}

#[tokio::test(start_paused = true)]
async fn nobody_waits_for_a_file_forever() {
    let rig = Rig::android().await;
    let from = SlowFile::to_read();
    let path = from.path();
    let push = rig.apps.push(&path, "/sdcard/a.bin");
    let (pushed, ()) = tokio::join!(push, tokio::time::advance(Duration::from_secs(10)));
    assert_eq!(pushed, Err(AppsError::Timeout));
    from.finish();
}

/// More than a pipe holds.
static CONTENT: [u8; 1 << 20] = [7; 1 << 20];

/// One end of a pipe. The other side comes with `finish`, or after a while, so that a failing
/// test ends too.
struct SlowFile {
    end: OwnedFd,
    release: mpsc::Sender<()>,
    other: std::thread::JoinHandle<()>,
}

impl SlowFile {
    fn to_read() -> Self {
        let (end, mut other) = std::io::pipe().unwrap();
        Self::new(end.into(), move || other.write_all(&CONTENT).unwrap())
    }

    fn to_write() -> Self {
        let (mut other, end) = std::io::pipe().unwrap();
        Self::new(end.into(), move || {
            let mut content = vec![0; CONTENT.len()];
            other.read_exact(&mut content).unwrap();
            assert!(content == CONTENT);
        })
    }

    fn new(end: OwnedFd, other_side: impl FnOnce() + Send + 'static) -> Self {
        let (release, released) = mpsc::channel();
        let other = std::thread::spawn(move || {
            let _ = released.recv_timeout(Duration::from_secs(5));
            other_side();
        });
        Self {
            end,
            release,
            other,
        }
    }

    fn path(&self) -> PathBuf {
        format!("/dev/fd/{}", self.end.as_raw_fd()).into()
    }

    fn finish(self) {
        self.release.send(()).unwrap();
        self.other.join().unwrap();
    }
}
