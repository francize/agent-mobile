//! What is installed, from the installation proxy. The app service of iOS 17 and later has a
//! list too, but which fields its question needs changes with the iOS version.

use std::collections::HashMap;
use std::time::Duration;

use idevice::installation_proxy::InstallationProxyClient;
use idevice::provider::UsbmuxdProvider;
use idevice::springboardservices::SpringBoardServicesClient;
use idevice::{IdeviceError, IdeviceService};
use plist::{Dictionary, Value};
use tokio::time::timeout;

use crate::apps::{AppInfo, AppsError};

const HOME_SCREEN: Duration = Duration::from_secs(3);
const ID: &str = "CFBundleIdentifier";
/// All that is read below. Without this the phone sends everything it knows.
const WANTED: [&str; 10] = [
    ID,
    "CFBundleDisplayName",
    "CFBundleName",
    "CFBundleShortVersionString",
    "CFBundleVersion",
    "CFBundleExecutable",
    "ApplicationType",
    "SBAppTags",
    "IsAppClip",
    "Path",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Installed {
    pub info: AppInfo,
    /// Its folder on the phone.
    pub path: String,
    /// The program in that folder, which names its process too.
    pub executable: String,
    /// The phone does not show it to people.
    hidden: bool,
}

pub(super) async fn list(phone: &UsbmuxdProvider) -> Result<Vec<AppInfo>, AppsError> {
    let (entries, names) = tokio::join!(browse(phone), names_on_home_screen(phone));
    Ok(with_icon(&entries?, &names))
}

pub(super) async fn find(phone: &UsbmuxdProvider, id: &str) -> Result<Installed, AppsError> {
    let mut proxy = InstallationProxyClient::connect(phone).await?;
    let found = proxy.get_apps(Some("Any"), Some(vec![id.into()])).await?;
    let entry = found.get(id).and_then(Value::as_dictionary);
    entry.and_then(read_entry).ok_or(AppsError::NoSuchApp)
}

/// The same for whoever asks which app that is. It need not have an icon.
pub(super) async fn look_up(
    phone: &UsbmuxdProvider,
    id: &str,
) -> Result<Option<AppInfo>, AppsError> {
    let (found, names) = tokio::join!(find(phone, id), names_on_home_screen(phone));
    if_installed(found, &names)
}

fn if_installed(
    found: Result<Installed, AppsError>,
    names: &HashMap<String, String>,
) -> Result<Option<AppInfo>, AppsError> {
    match found {
        Ok(app) => Ok(Some(translated(app.info, names))),
        Err(AppsError::NoSuchApp) => Ok(None),
        Err(error) => Err(error),
    }
}

async fn browse(phone: &UsbmuxdProvider) -> Result<Vec<Value>, IdeviceError> {
    let mut options = Dictionary::new();
    options.insert("ApplicationType".into(), "Any".into());
    let wanted = WANTED.map(Value::from).to_vec();
    options.insert("ReturnAttributes".into(), wanted.into());
    let mut proxy = InstallationProxyClient::connect(phone).await?;
    proxy.browse(Some(options.into())).await
}

/// The proxy only knows the untranslated names. Without the home screen those have to do.
async fn names_on_home_screen(phone: &UsbmuxdProvider) -> HashMap<String, String> {
    let layout = timeout(HOME_SCREEN, async {
        let mut springboard = SpringBoardServicesClient::connect(phone).await?;
        springboard.get_icon_state(None).await
    });
    match layout.await {
        Ok(Ok(layout)) => names_in(&layout),
        _ => {
            tracing::debug!("the home screen did not answer");
            HashMap::new()
        }
    }
}

/// By app. Pages, folders and stacks of widgets nest.
fn names_in(layout: &Value) -> HashMap<String, String> {
    let mut names = HashMap::new();
    let mut rest = vec![layout];
    while let Some(value) = rest.pop() {
        if let Value::Array(values) = value {
            rest.extend(values);
        }
        let Value::Dictionary(icon) = value else {
            continue;
        };
        rest.extend(icon.values());
        let id = text(icon, "bundleIdentifier").or_else(|| text(icon, "displayIdentifier"));
        if let (Some(id), Some(name)) = (id, text(icon, "displayName")) {
            names.insert(id.to_owned(), name.to_owned());
        }
    }
    names
}

fn with_icon(entries: &[Value], names: &HashMap<String, String>) -> Vec<AppInfo> {
    let entries = entries.iter().filter_map(Value::as_dictionary);
    let mut apps: Vec<AppInfo> = entries
        .filter_map(read_entry)
        .filter(|app| !app.hidden || names.contains_key(&app.info.id))
        .map(|app| translated(app.info, names))
        .collect();
    apps.sort_by_cached_key(|app| (app.name.to_lowercase(), app.id.clone()));
    apps
}

fn translated(app: AppInfo, names: &HashMap<String, String>) -> AppInfo {
    let name = names.get(&app.id).unwrap_or(&app.name).clone();
    AppInfo { name, ..app }
}

pub(super) fn read_entry(entry: &Dictionary) -> Option<Installed> {
    let kind = text(entry, "ApplicationType").unwrap_or("User");
    let own = |key| text(entry, key).map(str::to_owned);
    let is_clip = entry.get("IsAppClip").and_then(Value::as_boolean) == Some(true);
    let known_kind = matches!(kind, "User" | "System");
    Some(Installed {
        info: AppInfo {
            name: name(entry)?.to_owned(),
            id: own(ID)?,
            version: version(entry),
            system: kind != "User",
        },
        path: own("Path").unwrap_or_default(),
        executable: own("CFBundleExecutable").unwrap_or_default(),
        hidden: !known_kind || is_clip || is_tagged_hidden(entry),
    })
}

fn is_tagged_hidden(entry: &Dictionary) -> bool {
    let tags = entry.get("SBAppTags").and_then(Value::as_array);
    let mut tags = tags.into_iter().flatten().filter_map(Value::as_string);
    tags.any(|tag| tag.eq_ignore_ascii_case("hidden"))
}

/// The best name in an `Info.plist` or in what the phone says about an app.
pub(super) fn name(info: &Dictionary) -> Option<&str> {
    let keys = [
        "CFBundleDisplayName",
        "CFBundleName",
        "CFBundleExecutable",
        ID,
    ];
    keys.into_iter().find_map(|key| text(info, key))
}

pub(super) fn version(info: &Dictionary) -> Option<String> {
    let version =
        text(info, "CFBundleShortVersionString").or_else(|| text(info, "CFBundleVersion"));
    version.map(str::to_owned)
}

/// Some names start with a mark for the direction of writing, which nobody can see or type.
pub(super) fn text<'a>(entry: &'a Dictionary, key: &str) -> Option<&'a str> {
    let text = entry.get(key)?.as_string()?;
    let blank = |c: char| c.is_whitespace() || matches!(c, '\u{200e}' | '\u{200f}' | '\u{feff}');
    Some(text.trim_matches(blank)).filter(|text| !text.is_empty())
}

#[cfg(test)]
#[path = "catalog_tests.rs"]
mod tests;
