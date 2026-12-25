//! Installer files, and what the phone does with them.

use std::collections::BTreeSet;
use std::fs::Metadata;
use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use idevice::IdeviceService;
use idevice::installation_proxy::InstallationProxyClient;
use idevice::provider::UsbmuxdProvider;
use idevice::utils::installation::install_package;
use plist::{Dictionary, Value};
use tokio::fs::{self, File};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tokio::time::timeout;

use super::catalog::Installed;
use super::{CAME_WITH_PHONE, LIMIT, catalog, refused};
use crate::apps::{AppsError, Package};

const INFO: &str = "Info.plist";
/// Every signed app has it.
const SIGNATURE: &str = "_CodeSignature/CodeResources";
/// The one of macOS reads zip files.
#[cfg(not(windows))]
const TAR: &str = "/usr/bin/tar";
/// The same program. Windows has it since 2018.
#[cfg(windows)]
const TAR: &str = r"C:\Windows\System32\tar.exe";
/// More than either of the two files ever has.
const MAX_FILE: u64 = 16 << 20;

const NO_FILE: &str = "there is no such file";
const NOT_IN_TIME: &str = "AgentMobile did not get to read this file in time. macOS may be asking \
    the person whether AgentMobile may open files in that folder. Try again once that is answered.";
const NOT_FOR_IPHONE: &str =
    "this is not a package for an iPhone, which takes a signed .ipa or .app";
const UNREADABLE: &str = "the package has no readable Info.plist";
const NOT_ONE_APP: &str = "the package does not hold exactly one app. An .ipa has one folder in \
    Payload, whose name ends in .app.";
const UNSIGNED: &str = "the package is not signed. Sign it for this phone first, for example by \
    building it for a device with a development team. AgentMobile does not sign apps.";
const FOR_SIMULATOR: &str = "the package is built for the simulator. Build it for a device \
    (-sdk iphoneos) and sign it.";

/// Replaces an installed app of the same id. Gives the phone's own reason if it refuses.
pub(super) async fn install(phone: &UsbmuxdProvider, file: &Path) -> Result<(), AppsError> {
    let (file, _) = existing(file).await?;
    Ok(install_package(phone, file, None).await?)
}

pub(super) async fn uninstall(phone: &UsbmuxdProvider, app: &Installed) -> Result<(), AppsError> {
    if app.info.system {
        return Err(refused(CAME_WITH_PHONE));
    }
    let mut proxy = InstallationProxyClient::connect(phone).await?;
    Ok(proxy.uninstall(app.info.id.as_str(), None).await?)
}

/// Refuses what no iPhone would take, before a person is asked about it.
pub(super) async fn inspect(file: &Path) -> Result<Package, AppsError> {
    let package = timeout(LIMIT, read(file)).await;
    package.unwrap_or_else(|_| Err(refused(NOT_IN_TIME)))
}

async fn read(file: &Path) -> Result<Package, AppsError> {
    let (file, kind) = existing(file).await?;
    let ending = file.extension().and_then(|ending| ending.to_str());
    let (info, signed) = match ending.map(str::to_ascii_lowercase).as_deref() {
        Some("app") if kind.is_dir() => (
            content(&file.join(INFO)).await,
            !content(&file.join(SIGNATURE)).await.is_empty(),
        ),
        Some("ipa") if kind.is_file() => {
            has_one_app(&names_in(&file).await)?;
            (
                unpacked(&file, INFO).await,
                !unpacked(&file, SIGNATURE).await.is_empty(),
            )
        }
        _ => return Err(refused(NOT_FOR_IPHONE)),
    };
    let info: Dictionary = plist::from_bytes(&info).map_err(|_| refused(UNREADABLE))?;
    judge(&info, signed)
}

/// With links followed and as an absolute path, so that it cannot pass for an option.
async fn existing(file: &Path) -> Result<(PathBuf, Metadata), AppsError> {
    let path = fs::canonicalize(file).await.map_err(unreadable)?;
    let kind = fs::metadata(&path).await.map_err(unreadable)?;
    // Opening a pipe waits for somebody at its other end.
    if !kind.is_file() && !kind.is_dir() {
        return Err(refused(NOT_FOR_IPHONE));
    }
    // macOS may keep us out of folders such as Downloads.
    // Windows opens only files like this, not folders.
    match kind.is_dir() {
        true => drop(fs::read_dir(&path).await.map_err(unreadable)?),
        false => drop(File::open(&path).await.map_err(unreadable)?),
    }
    Ok((path, kind))
}

fn unreadable(error: Error) -> AppsError {
    match error.kind() {
        ErrorKind::NotFound => refused(NO_FILE),
        _ => AppsError::Refused(format!("AgentMobile cannot read this file: {error}")),
    }
}

/// Empty if there is no such file.
async fn content(file: &Path) -> Vec<u8> {
    let kind = fs::metadata(file).await;
    if !kind.is_ok_and(|kind| kind.is_file()) {
        return Vec::new();
    }
    match File::open(file).await {
        Ok(file) => start_of(file).await,
        Err(_) => Vec::new(),
    }
}

/// Of everything in an `.ipa`, a line for each. Empty if it cannot be read to its end.
async fn names_in(ipa: &Path) -> String {
    let tar = Command::new(TAR)
        .arg("-tf")
        .arg(ipa)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output();
    match tar.await {
        Ok(tar) if tar.status.success() => String::from_utf8_lossy(&tar.stdout).into_owned(),
        _ => String::new(),
    }
}

/// The library that sends the file takes it for whatever its first folder is, for example for the
/// settings of a mobile network in a `.bundle`.
fn has_one_app(names: &str) -> Result<(), AppsError> {
    let inside = names
        .lines()
        .filter_map(|name| name.strip_prefix("Payload/"));
    let folders: BTreeSet<&str> = inside
        .filter_map(|name| match name.split_once('/') {
            Some((folder, _)) => Some(folder),
            // What macOS notes about the folder, as `ditto` packs it. The library takes it for the app too.
            None if name.starts_with("._") && name.ends_with(".app") => None,
            None => Some(name).filter(|name| name.ends_with(".bundle") || name.ends_with(".app")),
        })
        .collect();
    match folders.first() {
        None => Err(refused(UNREADABLE)),
        Some(app) if folders.len() == 1 && app.ends_with(".app") => Ok(()),
        Some(_) => Err(refused(NOT_ONE_APP)),
    }
}

/// One file from the app in an `.ipa`. Empty if it is not there.
async fn unpacked(ipa: &Path, name: &str) -> Vec<u8> {
    let tar = Command::new(TAR)
        .arg("-xOf")
        .arg(ipa)
        // An app for the watch or an extension inside has files of the same name.
        .args(["--exclude", &format!("Payload/*/*/{name}")])
        .arg(format!("Payload/*.app/{name}"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn();
    if let Ok(mut tar) = tar
        && let Some(output) = tar.stdout.take()
    {
        return start_of(output).await;
    }
    Vec::new()
}

async fn start_of(file: impl AsyncRead + Unpin) -> Vec<u8> {
    let mut content = Vec::new();
    let _ = file.take(MAX_FILE).read_to_end(&mut content).await;
    content
}

fn judge(info: &Dictionary, signed: bool) -> Result<Package, AppsError> {
    let id = catalog::text(info, "CFBundleIdentifier").ok_or(refused(UNREADABLE))?;
    let platforms = info.get("CFBundleSupportedPlatforms");
    let platforms = platforms.and_then(Value::as_array).into_iter().flatten();
    let platforms: Vec<&str> = platforms.filter_map(Value::as_string).collect();
    if platforms.contains(&"iPhoneSimulator") {
        return Err(refused(FOR_SIMULATOR));
    }
    if !platforms.is_empty() && !platforms.contains(&"iPhoneOS") {
        let built_for = platforms.join(", ");
        let why = format!("the package is built for {built_for}, not for an iPhone");
        return Err(AppsError::Refused(why));
    }
    if !signed {
        return Err(refused(UNSIGNED));
    }
    Ok(Package {
        name: catalog::name(info).unwrap_or(id).to_owned(),
        id: id.to_owned(),
        version: catalog::version(info),
    })
}

#[cfg(test)]
#[path = "package_tests.rs"]
mod tests;
