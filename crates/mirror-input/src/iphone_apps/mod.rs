//! The apps of an iPhone.
//!
//! Listing, installing, removing and crash reports use services that only need a trusted phone.
//! Opening, stopping and logs also need Developer Mode and the developer disk image, as
//! touching does.

mod catalog;
mod crashes;
mod errors;
#[cfg_attr(windows, path = "ipa_windows.rs")]
mod ipa;
mod launch;
mod package;
mod recorder;
mod trace;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use agent_mobile_core::device::is_runner_app;
use futures_util::future::ready;
use idevice::provider::UsbmuxdProvider;
use tokio::time::{Instant, sleep, timeout};

use crate::apps::{AppInfo, Apps, AppsError, Crash, Done, Logs, Package, ShellResult};
use crate::tunnel::{find_usb_device, provider};
use catalog::Installed;
use recorder::Recorder;
use trace::TraceRelay;

/// Everything but an installation ends by then.
const LIMIT: Duration = Duration::from_secs(10);
/// How long the first question about an app waits for lines to come in.
const FIRST_LINES: Duration = Duration::from_secs(3);
const CONNECT: Duration = Duration::from_secs(5);
/// Leaves time to answer with the crash reports that were read by then.
const READ_REPORTS: Duration = Duration::from_secs(9);

const LOGS_NOTE: &str = "An iPhone hands out log lines only while they are written. These are \
    the ones since shortly after open_app, so the first moments of a fresh start may be missing, \
    or since the first read_logs if the app was opened by hand. Older ones cannot be read. What \
    the libraries of iOS wrote is left out. print writes nothing here, and iOS shows <private> \
    for what the app did not mark as public.";
const NOT_RUNNING: &str = "The app is not running and nothing was recorded, because an iPhone \
    hands out log lines only while they are written. Open it with open_app, repeat what went \
    wrong, then call read_logs again. If the app ended by itself, crash_logs may say why.";
const WHICH_APP: &str = "An iPhone has to be told which app opens a link. Call open_url again \
    with `app`, for example Safari for a web page.";
const NEEDS_RUNNER: &str = "This is the Runner of AgentMobile, which reads the screen of this \
    phone. It can be neither stopped nor removed from here.";
const CAME_WITH_PHONE: &str = "This app came with the phone and cannot be removed.";

pub struct IphoneApps {
    udid: String,
    recorder: Arc<Recorder>,
}

impl IphoneApps {
    /// Does not connect yet, and never asks the person to trust this Mac. Every call finds the
    /// phone anew, because starting the screen capture drops it from USB for a moment.
    pub fn new(udid: String) -> Self {
        let recorder = Arc::default();
        Self { udid, recorder }
    }

    async fn phone(&self) -> Result<UsbmuxdProvider, AppsError> {
        Ok(provider(&find_usb_device(&self.udid).await?))
    }

    async fn launch(&self, id: &str, url: Option<&str>) -> Result<(), AppsError> {
        let phone = self.phone().await?;
        match launch::launch(&phone, id, url).await {
            Ok(pid) => {
                self.record_from_now(phone, id, pid);
                Ok(())
            }
            // An app that is not there is refused too, but the phone is not clear about it.
            Err(AppsError::Refused(why)) => {
                catalog::find(&phone, id).await?;
                Err(AppsError::Refused(why))
            }
            Err(error) => Err(error),
        }
    }

    async fn end(&self, id: &str) -> Result<(), AppsError> {
        let phone = self.phone().await?;
        let app = no_runner(catalog::find(&phone, id).await?)?;
        launch::stop(&phone, &app).await
    }

    async fn put(&self, file: &Path) -> Result<(), AppsError> {
        let phone = self.phone().await?;
        // Without Developer Mode it cannot be ended from here, and the person has to do it.
        let _ = limited(end_old(&phone, file)).await;
        package::install(&phone, file).await
    }

    async fn remove(&self, id: &str) -> Result<(), AppsError> {
        let phone = self.phone().await?;
        let app = no_runner(catalog::find(&phone, id).await?)?;
        package::uninstall(&phone, &app).await
    }

    async fn read_logs(&self, id: &str, since: Duration) -> Result<Logs, AppsError> {
        let phone = self.phone().await?;
        let app = catalog::find(&phone, id).await?;
        if let Some(pid) = launch::pid_of(&phone, &app).await?
            && !self.recorder.follows(id, pid)
        {
            let relay = TraceRelay::start(&phone, pid).await?;
            self.recorder.record(id, pid, relay);
            sleep(FIRST_LINES).await;
        }
        let logs = self.recorder.recent(id, since);
        logs.ok_or_else(|| refused(NOT_RUNNING))
    }

    /// So that what the app writes while the agent uses it can be read afterwards.
    fn record_from_now(&self, phone: UsbmuxdProvider, id: &str, pid: Option<u32>) {
        let Some(pid) = pid.filter(|pid| !self.recorder.follows(id, *pid)) else {
            return;
        };
        let (recorder, id) = (self.recorder.clone(), id.to_owned());
        tokio::spawn(async move {
            // If this fails, `read_logs` tries again and says why.
            if let Ok(Ok(relay)) = timeout(CONNECT, TraceRelay::start(&phone, pid)).await {
                recorder.record(&id, pid, relay);
            }
        });
    }
}

/// iOS goes on waiting with an app that is to be replaced until the old one has ended.
async fn end_old(phone: &UsbmuxdProvider, file: &Path) -> Result<(), AppsError> {
    let package = package::inspect(file).await?;
    let old = catalog::find(phone, &package.id).await?;
    launch::stop(phone, &old).await
}

fn no_runner(app: Installed) -> Result<Installed, AppsError> {
    match is_runner_app(&app.info.id, &app.executable) {
        true => Err(refused(NEEDS_RUNNER)),
        false => Ok(app),
    }
}

async fn limited<T>(work: impl Future<Output = Result<T, AppsError>>) -> Result<T, AppsError> {
    timeout(LIMIT, work)
        .await
        .unwrap_or(Err(AppsError::Timeout))
}

fn refused(why: &str) -> AppsError {
    AppsError::Refused(why.into())
}

fn no<'a, T: Send + 'a>(error: AppsError) -> Done<'a, T> {
    Box::pin(ready(Err(error)))
}

impl Apps for IphoneApps {
    fn list(&self) -> Done<'_, Vec<AppInfo>> {
        Box::pin(limited(async { catalog::list(&self.phone().await?).await }))
    }

    fn find<'a>(&'a self, id: &'a str) -> Done<'a, Option<AppInfo>> {
        Box::pin(limited(async move {
            catalog::look_up(&self.phone().await?, id).await
        }))
    }

    fn open<'a>(&'a self, id: &'a str) -> Done<'a, ()> {
        Box::pin(limited(self.launch(id, None)))
    }

    fn stop<'a>(&'a self, id: &'a str) -> Done<'a, ()> {
        Box::pin(limited(self.end(id)))
    }

    fn open_url<'a>(&'a self, url: &'a str, app: Option<&'a str>) -> Done<'a, ()> {
        match app {
            Some(id) => Box::pin(limited(self.launch(id, Some(url)))),
            None => no(refused(WHICH_APP)),
        }
    }

    fn inspect<'a>(&'a self, file: &'a Path) -> Done<'a, Package> {
        Box::pin(package::inspect(file))
    }

    fn install<'a>(&'a self, file: &'a Path) -> Done<'a, ()> {
        Box::pin(self.put(file))
    }

    fn uninstall<'a>(&'a self, id: &'a str) -> Done<'a, ()> {
        Box::pin(limited(self.remove(id)))
    }

    fn logs<'a>(&'a self, id: &'a str, since: Duration) -> Done<'a, Logs> {
        Box::pin(limited(self.read_logs(id, since)))
    }

    fn logs_note(&self) -> Option<&'static str> {
        Some(LOGS_NOTE)
    }

    fn crashes<'a>(&'a self, id: &'a str) -> Done<'a, Vec<Crash>> {
        Box::pin(limited(async move {
            let until = Instant::now() + READ_REPORTS;
            let phone = self.phone().await?;
            let app = catalog::find(&phone, id).await?;
            crashes::read(&phone, &app, until).await
        }))
    }

    fn push<'a>(&'a self, _: &'a Path, _: &'a str) -> Done<'a, bool> {
        no(AppsError::Unsupported)
    }

    fn pull<'a>(&'a self, _: &'a str, _: &'a Path) -> Done<'a, ()> {
        no(AppsError::Unsupported)
    }

    fn shell<'a>(&'a self, _: &'a str) -> Done<'a, ShellResult> {
        no(AppsError::Unsupported)
    }
}

#[cfg(test)]
mod tests;
