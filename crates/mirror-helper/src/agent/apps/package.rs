//! Installing and removing apps. The app of this Mac asks `inspect` what it is about, then a
//! person, and only then for `install` or `uninstall`. docs/protocol.md has the messages.

use std::path::{Path, PathBuf};
use std::time::Duration;

use mirror_input::{AppInfo, Apps, AppsError, Package};
use serde::Deserialize;
use serde_json::json;
use tokio::time::timeout;

use super::super::{Done, Outcome, invalid, words};
use super::{pick, sent};
use crate::protocol::CallError;

/// Large apps take minutes, and the phone may ask a person too.
const PATIENCE: Duration = Duration::from_secs(10 * 60);

/// One of the two.
#[derive(Deserialize)]
pub struct Question {
    /// Of an installer.
    path: Option<PathBuf>,
    /// Of an app that is to be removed.
    name: Option<String>,
}

#[derive(Deserialize)]
pub struct Installer {
    path: PathBuf,
}

#[derive(Deserialize)]
pub struct Installed {
    id: String,
}

/// For the card that a person sees. Changes nothing on the phone.
pub async fn inspect(Question { path, name }: Question, apps: &dyn Apps) -> Outcome {
    let (package, replaces) = match (path, name) {
        (Some(path), None) => {
            let package = read(apps, &path).await?;
            let replaces = is_there(apps, &package).await?;
            (package, replaces)
        }
        (None, Some(name)) => (package_of(removable(apps, &name).await?), false),
        _ => return Err(invalid("inspect_app needs either a path or a name.")),
    };
    let mut ok = json!({"name": package.name, "id": package.id, "replaces": replaces});
    if let Some(version) = package.version {
        ok["version"] = version.into();
    }
    let text = String::new();
    Ok(Done { ok, text })
}

pub async fn install(Installer { path }: Installer, apps: &dyn Apps) -> Outcome {
    let package = read(apps, &path).await?;
    let replaces = is_there(apps, &package).await?;
    let installed = timeout(PATIENCE, apps.install(&path)).await;
    installed
        .unwrap_or(Err(AppsError::Timeout))
        .map_err(|why| sent(&why))?;
    let called = words::quoted(&package.name);
    let version = package.version.map(|version| format!(" {version}"));
    let version = version.unwrap_or_default();
    let place = match replaces {
        true => " in place of the one that was there",
        false => "",
    };
    let text = format!(
        "Installed {called}{version} ({}){place}. open_app opens it.",
        package.id
    );
    Ok(done(&package.name, "installed", text))
}

pub async fn uninstall(Installed { id }: Installed, apps: &dyn Apps) -> Outcome {
    let app = removable(apps, &id).await?;
    // With what the person agreed to, whatever other app has that for its name.
    let removed = apps.uninstall(&id).await;
    removed.map_err(|why| sent(&why))?;
    let called = words::quoted(&app.name);
    let text = format!("Removed {called} ({id}) and its data.");
    Ok(done(&app.name, "removed", text))
}

fn done(name: &str, what: &str, text: String) -> Done {
    let what = format!("{} {what}", words::short(name));
    let ok = json!({"sent": true, "changed": true, "what": [what]});
    Done { ok, text }
}

/// The phone has not been asked yet, so it is not the phone that refuses.
async fn read(apps: &dyn Apps, file: &Path) -> Result<Package, CallError> {
    let package = apps.inspect(file).await.map_err(|why| match why {
        AppsError::Refused(why) => {
            invalid(format!("Nothing was installed. {}", words::sentence(&why)))
        }
        other => words::asked(&other),
    })?;
    pick::refuse_needed(&package.id, &package.name)?;
    Ok(package)
}

async fn is_there(apps: &dyn Apps, package: &Package) -> Result<bool, CallError> {
    let there = apps.find(&package.id).await;
    let there = there.map_err(|why| words::asked(&why))?;
    // The package may have another name.
    if let Some(app) = &there {
        pick::refuse_needed(&app.id, &app.name)?;
    }
    Ok(there.is_some())
}

async fn removable(apps: &dyn Apps, wanted: &str) -> Result<AppInfo, CallError> {
    let app = pick::find_to_remove(apps, wanted).await?;
    match app.system {
        true => Err(invalid(format!(
            "{} came with the phone and cannot be removed.",
            words::quoted(&app.name)
        ))),
        false => Ok(app),
    }
}

fn package_of(app: AppInfo) -> Package {
    Package {
        name: app.name,
        id: app.id,
        version: app.version,
    }
}
