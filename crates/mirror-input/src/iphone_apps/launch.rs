//! Opening and stopping, through the app service of CoreDevice. One tunnel per question: it
//! takes about 60 ms, and the one for touches can go away at any time.

use std::time::Duration;

use idevice::ReadWrite;
use idevice::core_device::{AppServiceClient, CoreDeviceServiceClient, ProcessToken};
use idevice::provider::{RsdProvider, UsbmuxdProvider};
use idevice::tcp::handle::AdapterHandle;
use plist::{Dictionary, Value};
use tokio::time::sleep;
use tracing::Dispatch;
use tracing::instrument::WithSubscriber;

use super::catalog::Installed;
use crate::apps::AppsError;
use crate::tunnel::{attach, open_tunnel};

const APP_SERVICE: &str = "com.apple.coredevice.appservice";
const LAUNCH: &str = "com.apple.coredevice.feature.launchapplication";
const SIGKILL: u32 = 9;
const GONE_CHECKS: u32 = 10;
const GONE_PAUSE: Duration = Duration::from_millis(200);

/// Also brings an app to the front that runs already. Returns its process.
/// The library has no field for a link, so the request is made here.
pub(super) async fn launch(
    phone: &UsbmuxdProvider,
    id: &str,
    url: Option<&str>,
) -> Result<Option<u32>, AppsError> {
    let (mut adapter, services) = open_tunnel(phone).await?;
    let service = services.services.get(APP_SERVICE);
    let port = service.ok_or(idevice::IdeviceError::ServiceNotFound)?.port;
    let stream = adapter.connect_to_service_port(port).await?;
    ask_to_launch(stream, id, url).await
}

async fn ask_to_launch(
    stream: impl ReadWrite,
    id: &str,
    url: Option<&str>,
) -> Result<Option<u32>, AppsError> {
    let mut client = CoreDeviceServiceClient::new(stream).await?;
    let answer = client.invoke_with_plist(LAUNCH, launch_request(id, url));
    // The library logs everything the phone says when it refuses, which may repeat the link.
    let answer = answer.with_subscriber(Dispatch::none()).await?;
    Ok(started_process(&answer))
}

/// Nothing to do if it does not run. Returns once it is gone.
pub(super) async fn stop(phone: &UsbmuxdProvider, app: &Installed) -> Result<(), AppsError> {
    let (mut service, _tunnel) = connect(phone).await?;
    end(&mut service, app).await
}

pub(super) async fn pid_of(
    phone: &UsbmuxdProvider,
    app: &Installed,
) -> Result<Option<u32>, AppsError> {
    let (mut service, _tunnel) = connect(phone).await?;
    running(&mut service, app).await
}

type Service = AppServiceClient<Box<dyn ReadWrite>>;

/// The service only answers while the tunnel is kept.
async fn connect(phone: &UsbmuxdProvider) -> Result<(Service, AdapterHandle), AppsError> {
    let (mut tunnel, mut services) = open_tunnel(phone).await?;
    let service = attach(&mut tunnel, &mut services).await?;
    Ok((service, tunnel))
}

async fn running(service: &mut Service, app: &Installed) -> Result<Option<u32>, AppsError> {
    Ok(find_process(&service.list_processes().await?, app))
}

async fn end(service: &mut Service, app: &Installed) -> Result<(), AppsError> {
    let Some(pid) = running(service, app).await? else {
        return Ok(());
    };
    service.send_signal(pid, SIGKILL).await?;
    for _ in 0..GONE_CHECKS {
        sleep(GONE_PAUSE).await;
        if running(service, app).await? != Some(pid) {
            return Ok(());
        }
    }
    Err(AppsError::Failed("the app is still running".into()))
}

fn launch_request(id: &str, url: Option<&str>) -> Dictionary {
    let mut no_options = Vec::new();
    // Writing to memory cannot fail.
    let _ = plist::to_writer_xml(&mut no_options, &Dictionary::new());
    let mut options = dictionary([
        ("arguments", Value::Array(Vec::new())),
        ("environmentVariables", Dictionary::new().into()),
        ("platformSpecificOptions", Value::Data(no_options)),
        ("standardIOUsesPseudoterminals", true.into()),
        ("startStopped", false.into()),
        ("terminateExisting", false.into()),
        ("user", dictionary([("active", true.into())]).into()),
    ]);
    if let Some(url) = url {
        let url = dictionary([("relative", url.into())]);
        options.insert("payloadURL".into(), url.into());
    }
    let id = dictionary([("_0", id.into())]);
    dictionary([
        (
            "applicationSpecifier",
            dictionary([("bundleIdentifier", id.into())]).into(),
        ),
        ("options", options.into()),
        ("standardIOIdentifiers", Dictionary::new().into()),
    ])
}

fn dictionary<const N: usize>(entries: [(&str, Value); N]) -> Dictionary {
    let entries = entries.into_iter();
    entries
        .map(|(key, value)| (key.to_owned(), value))
        .collect()
}

fn started_process(answer: &Value) -> Option<u32> {
    let token = answer.as_dictionary()?.get("processToken")?;
    let pid = token.as_dictionary()?.get("processIdentifier")?;
    let signed = pid.as_signed_integer();
    signed
        .and_then(|pid| u32::try_from(pid).ok())
        .or_else(|| u32::try_from(pid.as_unsigned_integer()?).ok())
}

fn find_process(processes: &[ProcessToken], app: &Installed) -> Option<u32> {
    if app.path.is_empty() || app.executable.is_empty() {
        return None;
    }
    let wanted = format!("{}/{}", app.path.trim_end_matches('/'), app.executable);
    let wanted = place(&wanted);
    let mut processes = processes.iter();
    let found = processes.find(|process| {
        let program = process.executable_url.as_ref();
        program.is_some_and(|url| place(&decoded(&url.relative)) == wanted)
    });
    found.map(|process| process.pid)
}

/// The part of a program's path that every service writes the same way. An app that somebody
/// installed has a folder of its own, so two that share a name stay apart. Those of the phone
/// have several paths, but only one each with the same name.
fn place(path: &str) -> String {
    if let Some((_, own)) = path.split_once("/Bundle/Application/") {
        return own.to_owned();
    }
    let mut parts = path.rsplitn(3, '/');
    let program = parts.next().unwrap_or_default();
    let folder = parts.next().unwrap_or_default();
    format!("{folder}/{program}")
}

/// `%20` and the like.
fn decoded(url: &str) -> String {
    let mut bytes = Vec::with_capacity(url.len());
    let mut rest = url.as_bytes();
    while let [first, tail @ ..] = rest {
        let code = match (first, tail) {
            (b'%', [high, low, ..]) => hex(*high).zip(hex(*low)),
            _ => None,
        };
        match code {
            Some((high, low)) => {
                bytes.push(high << 4 | low);
                rest = &tail[2..];
            }
            None => {
                bytes.push(*first);
                rest = tail;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn hex(digit: u8) -> Option<u8> {
    let value = char::from(digit).to_digit(16)?;
    u8::try_from(value).ok()
}

#[cfg(test)]
#[path = "launch_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "app_service_tests.rs"]
mod app_service_tests;
