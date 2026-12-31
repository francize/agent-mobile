//! Installing an app from a file on this Mac.

use std::path::Path;

use tokio::io::AsyncRead;
use tokio::time::timeout;

use super::files::{open, refused};
use super::{AndroidApps, LIMIT, apk, from_adb, words};
use crate::apps::{AppsError, Package};

/// Reads the app, then waits for the phone, which may ask a person. When we hang up, the end
/// of our input makes the phone take its question back, as long as nobody has answered it.
/// Without the first line, the hang-up signal would end all of this before that.
const WRITE_AND_COMMIT: &str = "trap '' HUP
if cmd package install-write -S SIZE SESSION base.apk -; then
exec 3<&0 </dev/null
(read -r gone <&3; cmd package install-abandon SESSION) >/dev/null 2>&1 &
exec 3<&-
cmd package install-commit SESSION
exec >/dev/null 2>&1
kill -KILL $!
else
cmd package install-abandon SESSION >/dev/null 2>&1
fi";

/// Also takes apps that are marked as tests, which is how Android Studio builds them.
const OPTIONS: &str = "-r -t";

impl AndroidApps {
    pub(super) async fn install_file(&self, path: &Path) -> Result<(), AppsError> {
        let (file, about) = open(path).await?;
        self.install_from(file, about.len()).await
    }

    pub(super) async fn install_from(
        &self,
        app: impl AsyncRead + Unpin,
        size: u64,
    ) -> Result<(), AppsError> {
        let create = format!("cmd package install-create {OPTIONS} -S {size}");
        let created = timeout(LIMIT, self.ask(&create))
            .await
            .unwrap_or(Err(AppsError::Timeout))?;
        let session = session(&created);
        let session = session.ok_or_else(|| AppsError::Refused(words(&told(&created))))?;
        let command = WRITE_AND_COMMIT
            .replace("SIZE", &size.to_string())
            .replace("SESSION", &session.to_string());
        let said = self.adb().feed(&command, app, size).await;
        verdict(&said.map_err(from_adb)?)
    }
}

pub(super) async fn inspect(path: &Path) -> Result<Package, AppsError> {
    let (file, _) = open(path).await?;
    let file = file.into_std().await;
    tokio::task::spawn_blocking(move || apk::read(file))
        .await
        .unwrap_or(None)
        .ok_or_else(|| refused("this file is not an Android app (.apk), or a damaged one"))
}

/// Only the last step says nothing but `Success`. When there is neither that nor a complaint,
/// the connection ended before the answer, and nobody knows what the phone did.
pub(super) fn verdict(said: &str) -> Result<(), AppsError> {
    if said.lines().any(|line| line.trim() == "Success") {
        return Ok(());
    }
    Err(match told(said) {
        why if why.trim().is_empty() => AppsError::NotConnected,
        why => AppsError::Refused(words(&why)),
    })
}

/// `Success: created install session [1234567]`
fn session(said: &str) -> Option<u32> {
    let (_, rest) = said.split_once("created install session [")?;
    rest.split_once(']')?.0.parse().ok()
}

/// `Failure [INSTALL_FAILED_NO_MATCHING_ABIS: Failed to extract native libraries]`
fn told(said: &str) -> String {
    let failure = said
        .lines()
        .find_map(|line| line.trim().strip_prefix("Failure ["));
    if let Some(why) = failure {
        return why.strip_suffix(']').unwrap_or(why).into();
    }
    let told = said.lines().filter(|line| !line.starts_with("Success: "));
    told.take(3).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_phone_says_whether_it_worked() {
        assert_eq!(verdict("Success: streamed 12 bytes\nSuccess\n"), Ok(()));
        for (said, why) in [
            (
                "Success: streamed 12 bytes\nFailure [INSTALL_PARSE_FAILED_NO_CERTIFICATES: no signature [v2]]\n",
                "INSTALL_PARSE_FAILED_NO_CERTIFICATES: no signature [v2]",
            ),
            (
                "Failure [DELETE_FAILED_DEVICE_POLICY_MANAGER]\n",
                "DELETE_FAILED_DEVICE_POLICY_MANAGER",
            ),
            (
                "Error: failed to write; No space left\n",
                "Error: failed to write; No space left",
            ),
        ] {
            assert_eq!(verdict(said), Err(AppsError::Refused(why.into())));
        }
        // It stopped before the last step had an answer.
        for said in ["Success: streamed 12 bytes\n", "", "\n"] {
            assert_eq!(verdict(said), Err(AppsError::NotConnected));
        }
    }

    #[test]
    fn a_session_has_a_number() {
        assert_eq!(
            session("Success: created install session [1234567]\n"),
            Some(1_234_567)
        );
        assert_eq!(session("Success: created install session [1; id]\n"), None);
        assert_eq!(
            session("Failure [INSTALL_FAILED_INSUFFICIENT_STORAGE]\n"),
            None
        );
    }
}
