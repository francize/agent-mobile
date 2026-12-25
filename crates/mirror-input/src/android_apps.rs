//! The apps and files of an Android phone, through commands that every phone has. Only the
//! names of the apps need our own program: no command knows them.

mod apk;
mod crashes;
mod files;
#[cfg_attr(windows, path = "android_apps/folder_windows.rs")]
mod folder;
mod install;
mod launch;
mod logs;
mod quote;

use std::io::ErrorKind;
use std::path::Path;
use std::time::Duration;

use agent_mobile_core::adb::{DEFAULT_ADB_HOST, DEFAULT_ADB_PORT};
use futures_util::FutureExt;
use tokio::time::timeout;

use crate::adb::Adb;
use crate::android::{JAR, failure, place};
use crate::apps::*;
use crate::types::Unavailable;
use quote::{package, quote};

/// For everything that does not say otherwise.
const LIMIT: Duration = Duration::from_secs(10);
const SHELL_LIMIT: Duration = Duration::from_secs(30);
/// For large files, and for a person who has to confirm something on the phone.
const PATIENCE: Duration = Duration::from_secs(600);

/// What the agent gets of the output of its command.
const SHELL_KEEPS: usize = 64 * 1024;
/// Enough for the words of any command of ours.
const KEEP: usize = 4 * 1024 * 1024;

/// Without them there is no screen, no phone, or no adb.
const ALWAYS_ON: [&str; 3] = ["android", "com.android.systemui", "com.android.shell"];

/// Runs `sh -c` on the phone, in a process group of its own, which is what `-m` is for. The
/// group is killed when the command ends, and when we hang up. adb alone does neither, so
/// something in the background could go on for ever. Only what the command moves into another
/// group or session gets away.
const TIED_TO_US: &str = "trap 'kill -KILL -$! -$$' HUP
set -m
sh -c COMMAND </dev/null &
set +m
wait $!
code=$?
kill -KILL -$! 2>/dev/null
exit $code";

/// One phone that the adb server lists. Asks nothing before the first call.
pub struct AndroidApps {
    serial: String,
    port: u16,
}

impl AndroidApps {
    pub fn new(serial: &str) -> Self {
        Self {
            serial: serial.into(),
            port: DEFAULT_ADB_PORT,
        }
    }

    fn adb(&self) -> Adb<'_> {
        Adb {
            server: (DEFAULT_ADB_HOST, self.port),
            serial: &self.serial,
        }
    }

    /// What our own commands say. Their exit codes are not worth much.
    async fn ask(&self, command: &str) -> Result<String, AppsError> {
        let said = self.adb().run(command, KEEP).await.map_err(from_adb)?;
        Ok(said.text)
    }

    async fn apps(&self) -> Result<Vec<AppInfo>, AppsError> {
        let folder = place(&self.adb()).await.map_err(from_adb)?;
        let command = format!(
            "CLASSPATH={folder}/{JAR} app_process / agentmobile.Apps; code=$?; \
             rm -rf {folder}; exit $code"
        );
        let said = self.adb().run(&command, KEEP).await.map_err(from_adb)?;
        if said.code != 0 {
            return Err(AppsError::Failed(words(&said.text)));
        }
        let mut apps: Vec<_> = said.text.lines().filter_map(app).collect();
        apps.sort_by_cached_key(|app| (app.name.to_lowercase(), app.id.clone()));
        Ok(apps)
    }

    async fn force_stop(&self, id: &str) -> Result<(), AppsError> {
        let app = package(id)?;
        if ALWAYS_ON.contains(&id) {
            let why = "this belongs to the system and has to keep running";
            return Err(AppsError::Refused(why.into()));
        }
        let said = self
            .ask(&format!(
                "cmd package list packages {app}; am force-stop {app}"
            ))
            .await?;
        Installed::find(&said, id)?;
        trouble(&said).map_or(Ok(()), |why| Err(AppsError::Refused(why)))
    }

    async fn view(&self, url: &str, app: Option<&str>) -> Result<(), AppsError> {
        if !is_link(url) {
            let why = "this is not a link: it has to start with a scheme, like https:";
            return Err(AppsError::Refused(why.into()));
        }
        let mut command = String::new();
        let mut only = String::new();
        if let Some(id) = app {
            let app = package(id)?;
            command = format!("cmd package list packages {app}; ");
            only = format!(" -p {app}");
        }
        // As the value of -d it is never read as a whole intent, whatever its scheme.
        let link = quote(url)?;
        command += &format!("am start -a android.intent.action.VIEW -d {link}{only}");
        let said = self.ask(&command).await?;
        if let Some(id) = app {
            Installed::find(&said, id)?;
        }
        match trouble(&said) {
            None => Ok(()),
            Some(why) if why.contains("unable to resolve") => Err(AppsError::Refused(
                match app {
                    Some(_) => "this app does not open this link",
                    None => "no app on the phone opens this link",
                }
                .into(),
            )),
            Some(why) => Err(AppsError::Refused(why)),
        }
    }

    async fn remove(&self, id: &str) -> Result<(), AppsError> {
        if self.installed(id).await?.system {
            let why = "this app came with the phone and cannot be uninstalled";
            return Err(AppsError::Refused(why.into()));
        }
        let app = package(id)?;
        let said = self.ask(&format!("cmd package uninstall {app}")).await?;
        install::verdict(&said)
    }

    /// Without its name, which would take our own program.
    async fn known(&self, id: &str) -> Result<Option<AppInfo>, AppsError> {
        match self.installed(id).await {
            Ok(Installed { system, .. }) => Ok(Some(AppInfo {
                name: id.into(),
                id: id.into(),
                version: None,
                system,
            })),
            Err(AppsError::NoSuchApp) => Ok(None),
            Err(error) => Err(error),
        }
    }

    async fn installed(&self, id: &str) -> Result<Installed, AppsError> {
        let app = package(id)?;
        let said = self
            .ask(&format!(
                "cmd package list packages -U; echo; cmd package list packages -s {app}"
            ))
            .await?;
        Installed::find(&said, id)
    }

    async fn obey(&self, command: &str) -> Result<ShellResult, AppsError> {
        // The space keeps a dash at the start from being an option of `sh`.
        let command = quote(&format!(" {command}"))?;
        let command = TIED_TO_US.replace("COMMAND", &command);
        let said = self
            .adb()
            .run(&command, SHELL_KEEPS)
            .await
            .map_err(from_adb)?;
        Ok(ShellResult {
            code: said.code.into(),
            output: said.text,
            complete: said.complete,
        })
    }
}

impl Apps for AndroidApps {
    fn list(&self) -> Done<'_, Vec<AppInfo>> {
        limited(LIMIT, self.apps())
    }

    fn find<'a>(&'a self, id: &'a str) -> Done<'a, Option<AppInfo>> {
        limited(LIMIT, self.known(id))
    }

    fn open<'a>(&'a self, id: &'a str) -> Done<'a, ()> {
        limited(LIMIT, self.launch(id))
    }

    fn stop<'a>(&'a self, id: &'a str) -> Done<'a, ()> {
        limited(LIMIT, self.force_stop(id))
    }

    fn open_url<'a>(&'a self, url: &'a str, app: Option<&'a str>) -> Done<'a, ()> {
        limited(LIMIT, self.view(url, app))
    }

    fn inspect<'a>(&'a self, file: &'a Path) -> Done<'a, Package> {
        limited(LIMIT, install::inspect(file))
    }

    fn install<'a>(&'a self, file: &'a Path) -> Done<'a, ()> {
        limited(PATIENCE, self.install_file(file))
    }

    fn uninstall<'a>(&'a self, id: &'a str) -> Done<'a, ()> {
        limited(LIMIT, self.remove(id))
    }

    fn logs<'a>(&'a self, id: &'a str, since: Duration) -> Done<'a, Logs> {
        limited(LIMIT, self.read_logs(id, since))
    }

    fn crashes<'a>(&'a self, id: &'a str) -> Done<'a, Vec<Crash>> {
        limited(LIMIT, self.read_crashes(id))
    }

    fn crashed<'a>(&'a self, id: &'a str, since: Duration) -> Done<'a, Option<String>> {
        limited(LIMIT, self.crashed_within(id, since))
    }

    fn push<'a>(&'a self, from: &'a Path, to: &'a str) -> Done<'a, bool> {
        limited(PATIENCE, self.push_file(from, to))
    }

    fn pull<'a>(&'a self, from: &'a str, to: &'a Path) -> Done<'a, ()> {
        limited(PATIENCE, self.pull_file(from, to))
    }

    fn shell<'a>(&'a self, command: &'a str) -> Done<'a, ShellResult> {
        limited(SHELL_LIMIT, self.obey(command))
    }
}

fn limited<'a, T: Send + 'a>(
    limit: Duration,
    work: impl Future<Output = Result<T, AppsError>> + Send + 'a,
) -> Done<'a, T> {
    async move {
        timeout(limit, work)
            .await
            .unwrap_or(Err(AppsError::Timeout))
    }
    .boxed()
}

fn from_adb(error: std::io::Error) -> AppsError {
    match error.kind() {
        ErrorKind::TimedOut => return AppsError::Timeout,
        ErrorKind::PermissionDenied => return AppsError::Refused(error.to_string()),
        ErrorKind::UnexpectedEof
        | ErrorKind::BrokenPipe
        | ErrorKind::ConnectionReset
        | ErrorKind::ConnectionAborted => return AppsError::NotConnected,
        _ => {}
    }
    let failure = failure(&error);
    match failure.reason {
        Unavailable::DeviceGone | Unavailable::Untrusted => AppsError::NotConnected,
        _ => AppsError::Failed(failure.detail),
    }
}

/// What the package manager knows about one app.
#[derive(Debug, Default, PartialEq, Eq)]
struct Installed {
    /// Empty unless it was asked for. An app has one per user of the phone.
    uids: Vec<u32>,
    /// Other apps run under the same number.
    shared: bool,
    system: bool,
}

impl Installed {
    /// In a list of packages. After an empty line, those that came with the phone.
    fn find(said: &str, id: &str) -> Result<Self, AppsError> {
        let mut parts = said.splitn(2, "\n\n");
        let all: Vec<_> = parts.next().into_iter().flat_map(packages).collect();
        let system = parts.next().into_iter().flat_map(packages);
        let (_, uids) = all
            .iter()
            .find(|(name, _)| *name == id)
            .ok_or(AppsError::NoSuchApp)?;
        let same = |other: &&(&str, Vec<u32>)| other.1.iter().any(|uid| uids.contains(uid));
        Ok(Self {
            uids: uids.clone(),
            shared: all.iter().filter(same).count() > 1,
            system: system.into_iter().any(|(name, _)| name == id),
        })
    }
}

/// `package:com.example.notes uid:10123,1010123`
fn packages(said: &str) -> impl Iterator<Item = (&str, Vec<u32>)> {
    said.lines().filter_map(|line| {
        let mut words = line.strip_prefix("package:")?.split_whitespace();
        let name = words.next()?;
        let uids = words.next().and_then(|word| word.strip_prefix("uid:"));
        let uids = uids.unwrap_or_default().split(',');
        Some((name, uids.filter_map(|uid| uid.parse().ok()).collect()))
    })
}

/// A line of our program on the phone.
fn app(line: &str) -> Option<AppInfo> {
    let mut parts = line.splitn(4, '\t');
    let id = parts.next()?;
    let version = parts.next()?;
    let system = parts.next()? == "1";
    let name = parts.next()?;
    Some(AppInfo {
        name: if name.is_empty() { id } else { name }.into(),
        id: id.into(),
        version: (!version.is_empty()).then(|| version.into()),
        system,
    })
}

/// The complaint in the words of `am`, if there is one. It repeats what it was asked to do
/// first, and that line may say anything.
fn trouble(said: &str) -> Option<String> {
    let line = said.lines().find(|line| {
        !line.starts_with("Starting: ")
            && (line.starts_with("Error: ") || line.contains("xception: "))
    })?;
    Some(words(line.strip_prefix("Error: ").unwrap_or(line)))
}

/// Few enough to be read.
fn words(said: &str) -> String {
    const MOST: usize = 500;
    let said = said.trim();
    match said.char_indices().nth(MOST) {
        Some((end, _)) => format!("{}…", &said[..end]),
        None if said.is_empty() => "the phone gave no reason".into(),
        None => said.into(),
    }
}

// Its phone runs on the shell of this computer.
#[cfg(all(test, unix))]
mod fake;
#[cfg(all(test, unix))]
mod pty;
#[cfg(all(test, unix))]
mod tests;
