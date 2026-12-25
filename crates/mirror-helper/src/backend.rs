//! What `--simulate` swaps out. The rest of the helper does not know the difference.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use mirror_input::{
    AndroidLink, ControlEvent, ControlSession, DeviceSummary, DeviceWatcher, SetupError,
};
use skydive_session::Peer;
use skydive_session::account::{self, AccountStatus};
use skydive_session::limits::{self, LimitWindow};
use tokio::sync::{mpsc, watch};
use tracing::warn;

/// Time for the user to finish signing in on the web page.
const LOGIN_TIMEOUT: Duration = Duration::from_secs(180);
const DEMO_LOGIN: Duration = Duration::from_secs(1);
const DEMO_INSTALL: Duration = Duration::from_secs(1);

#[derive(Clone)]
pub enum Backend {
    Live {
        auth_file: PathBuf,
    },
    /// No device, no network, no credentials.
    Simulated {
        signed_in: Arc<AtomicBool>,
    },
}

impl Backend {
    pub fn live() -> Self {
        Self::Live {
            auth_file: account::default_auth_file(),
        }
    }

    pub fn simulated() -> Self {
        Self::Simulated {
            signed_in: Arc::new(true.into()),
        }
    }

    pub fn devices(&self) -> watch::Receiver<Vec<DeviceSummary>> {
        match self {
            Self::Live { .. } => DeviceWatcher::spawn(),
            Self::Simulated { .. } => DeviceWatcher::simulated(),
        }
    }

    pub async fn pair(&self, udid: &str) {
        match self {
            Self::Live { .. } => drop(mirror_input::pair(udid).await),
            Self::Simulated { .. } => {}
        }
    }

    pub async fn install_image(
        &self,
        udid: &str,
        dir: &Path,
        replace: bool,
    ) -> Result<(), SetupError> {
        match self {
            Self::Live { .. } => mirror_input::install_image(udid, dir, replace).await,
            Self::Simulated { .. } => {
                tokio::time::sleep(DEMO_INSTALL).await;
                Ok(())
            }
        }
    }

    pub async fn reveal_developer_mode(&self, udid: &str) -> Result<(), SetupError> {
        match self {
            Self::Live { .. } => mirror_input::reveal_developer_mode(udid).await,
            Self::Simulated { .. } => Ok(()),
        }
    }

    pub fn open_control(
        &self,
        udid: String,
        events: mpsc::UnboundedSender<ControlEvent>,
    ) -> ControlSession {
        match self {
            Self::Live { .. } => ControlSession::open(udid, events),
            Self::Simulated { .. } => ControlSession::simulated(events),
        }
    }

    /// The same for an Android phone whose picture is already on its way.
    pub fn open_android_control(
        &self,
        link: AndroidLink,
        events: mpsc::UnboundedSender<ControlEvent>,
    ) -> ControlSession {
        match self {
            Self::Live { .. } => ControlSession::android(link, events),
            Self::Simulated { .. } => ControlSession::simulated(events),
        }
    }

    pub fn peer(&self) -> Peer {
        match self {
            Self::Live { auth_file } => Peer::Cloud {
                auth_file: auth_file.clone(),
            },
            Self::Simulated { .. } => Peer::Loopback,
        }
    }

    pub fn account(&self) -> AccountStatus {
        match self {
            Self::Live { auth_file } => account::status(auth_file),
            Self::Simulated { signed_in } => {
                let signed_in = signed_in.load(Ordering::Relaxed);
                AccountStatus {
                    signed_in,
                    email: signed_in.then(|| "demo@example.com".into()),
                    plan: signed_in.then(|| "pro".into()),
                }
            }
        }
    }

    /// None: could not be read.
    pub async fn limits(&self) -> Option<Vec<LimitWindow>> {
        match self {
            Self::Live { auth_file } => limits::read(auth_file)
                .await
                .inspect_err(|error| warn!("usage limits: {error:#}"))
                .ok(),
            Self::Simulated { .. } => Some(vec![LimitWindow {
                seconds: 7 * 24 * 3600,
                used: 18.0,
                resets_at: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .ok()
                    .map(|now| now.as_secs() as i64 + 3 * 24 * 3600),
            }]),
        }
    }

    /// `opened` gets the page to show. Dropping the future cancels the sign-in.
    pub async fn login(&self, opened: impl FnOnce(String)) -> anyhow::Result<()> {
        match self {
            Self::Live { auth_file } => {
                let pending = account::begin_login().await?;
                opened(pending.url().to_owned());
                pending.complete(auth_file, LOGIN_TIMEOUT).await?;
            }
            Self::Simulated { signed_in } => {
                opened("https://example.com/auth".into());
                tokio::time::sleep(DEMO_LOGIN).await;
                signed_in.store(true, Ordering::Relaxed);
            }
        }
        Ok(())
    }

    pub fn logout(&self) -> anyhow::Result<()> {
        match self {
            Self::Live { auth_file } => account::logout(auth_file),
            Self::Simulated { signed_in } => {
                signed_in.store(false, Ordering::Relaxed);
                Ok(())
            }
        }
    }
}
