//! The keyboard that writes into WeChat on the virtual screen: our own small app from
//! `android/draft`. `DraftDevice.java` uses it only while all of these hold: it is the build
//! whose digest `PIN` names, the shell is paired with `PAIRED`, and WeChat is the known version.
//! It never becomes the keyboard of the phone.

use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

use super::{AndroidApps, LIMIT, PATIENCE, install, limited};
use crate::apps::AppsError;
use crate::types::{KeyboardAction, KeyboardState, SetupError};

const APK: &[u8] = include_bytes!("../../../../android/draft.apk");
const ID: &str = "run.agentmobile.draft";
const PIN: &str = "/data/local/tmp/agentmobile-draft.sha256";
/// No real device. An association needs an address, and this one is ours.
const PAIRED: &str = "02:41:4D:44:52:46";
const WECHAT: &str = "8.0.79";
const OLDEST_SDK: u32 = 36;

/// One at a time: a check during an installation would find half of it.
static BUSY: Mutex<()> = Mutex::const_new(());

/// What the phone says about it.
#[derive(Default)]
struct Look {
    sdk: u32,
    user: String,
    wechat: String,
    /// The digest of every file that the installed one has.
    files: Vec<String>,
    pin: String,
    is_paired: bool,
}

impl Look {
    fn read(said: &str) -> Self {
        let mut look = Self::default();
        for line in said.lines().map(str::trim) {
            let (key, value) = line.split_once(' ').unwrap_or((line, ""));
            match key {
                "sdk" => look.sdk = value.parse().unwrap_or_default(),
                "user" => look.user = value.into(),
                "wechat" => look.wechat = value.into(),
                "file" => look.files.push(value.into()),
                "pin" => look.pin = value.into(),
                _ => look.is_paired |= is_our_pair(line),
            }
        }
        look
    }

    fn state(&self) -> KeyboardState {
        let ours = digest();
        if self.files == [ours.as_str()] && self.pin == ours && self.is_paired {
            KeyboardState::Ready
        } else if self.sdk >= OLDEST_SDK && self.user == "0" && self.wechat == WECHAT {
            KeyboardState::Missing
        } else {
            KeyboardState::Unsupported
        }
    }
}

/// `6 | com.android.shell | 02:41:4d:44:52:46`
fn is_our_pair(line: &str) -> bool {
    let parts: Vec<_> = line.split('|').map(str::trim).collect();
    matches!(parts[..], [_, "com.android.shell", address] if address.eq_ignore_ascii_case(PAIRED))
}

fn digest() -> String {
    format!("{:x}", Sha256::digest(APK))
}

impl AndroidApps {
    /// `Install` and `Remove` only from an explicit click. The phone may ask its person as well.
    pub async fn keyboard(&self, action: KeyboardAction) -> Result<KeyboardState, SetupError> {
        let _one = BUSY.lock().await;
        let state = match action {
            KeyboardAction::Check => limited(LIMIT, self.look_for_draft())
                .await
                .map(|l| l.state()),
            KeyboardAction::Install => limited(PATIENCE, self.install_draft()).await,
            KeyboardAction::Remove => limited(LIMIT, self.remove_draft()).await,
        };
        state.map_err(|error| {
            tracing::warn!("keyboard {action:?}: {error}");
            match error {
                AppsError::NotConnected => SetupError::DeviceGone,
                _ => SetupError::Other,
            }
        })
    }

    async fn look_for_draft(&self) -> Result<Look, AppsError> {
        let command = format!(
            "echo \"sdk $(getprop ro.build.version.sdk)\"
echo \"user $(am get-current-user)\"
echo \"wechat $(dumpsys package com.tencent.mm | sed -n 's/^ *versionName=//p' | sed -n 1p)\"
for file in $(cmd package path {ID} | sed -n 's/^package://p'); do
echo \"file $(sha256sum \"$file\" | cut -d ' ' -f 1)\"
done
echo \"pin $(cat {PIN} 2>/dev/null)\"
cmd companiondevice list 0"
        );
        Ok(Look::read(&self.ask(&command).await?))
    }

    async fn install_draft(&self) -> Result<KeyboardState, AppsError> {
        let before = self.look_for_draft().await?;
        match before.state() {
            KeyboardState::Missing => {}
            state => return Ok(state),
        }
        // Every build has a key of its own, so Android does not take one for an update of another.
        if !before.files.is_empty() && before.files != [digest()] {
            install::verdict(&self.ask(&format!("cmd package uninstall {ID}")).await?)?;
        }
        if before.files != [digest()] {
            self.install_from(APK, APK.len() as u64).await?;
        }
        let pin = digest();
        let mut trust = format!("umask 077; echo {pin} > {PIN}");
        if !before.is_paired {
            trust += &format!(
                "; cmd companiondevice associate 0 com.android.shell {PAIRED} \
                 android.app.role.COMPANION_DEVICE_APP_STREAMING true"
            );
        }
        let said = self.ask(&trust).await?;
        match self.look_for_draft().await?.state() {
            KeyboardState::Ready => Ok(KeyboardState::Ready),
            _ => Err(AppsError::Failed(super::words(&said))),
        }
    }

    async fn remove_draft(&self) -> Result<KeyboardState, AppsError> {
        let command = format!(
            "rm -f {PIN}; cmd companiondevice disassociate 0 com.android.shell {PAIRED}; \
             cmd package uninstall {ID}"
        );
        let said = self.ask(&command).await?;
        let after = self.look_for_draft().await?;
        if after.files.is_empty() && !after.is_paired && after.pin.is_empty() {
            Ok(after.state())
        } else {
            Err(AppsError::Failed(super::words(&said)))
        }
    }
}

#[cfg(test)]
#[path = "draft_tests.rs"]
mod tests;
