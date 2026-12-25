//! Which phones are plugged in, and what they are.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use std::time::Duration;

use agent_mobile_core::adb::{
    DEFAULT_ADB_HOST, DEFAULT_ADB_PORT, DeviceLine, encode_host_command, parse_devices_list,
};
use futures_util::StreamExt;
use futures_util::stream::FuturesUnordered;
use idevice::lockdown::LockdownClient;
use idevice::usbmuxd::{Connection, UsbmuxdConnection, UsbmuxdDevice, UsbmuxdListenEvent};
use idevice::{IdeviceError, IdeviceService};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, sleep, sleep_until, timeout};

use crate::adb::Adb;
use crate::pair::{progress, read_trust, set_progress};
use crate::tunnel::{provider, usb_devices};
use crate::types::{
    DeviceSummary, MIN_ANDROID_SDK, MIN_SUPPORTED_IOS, Platform, Support, Trust,
    VERIFIED_ANDROID_SDK,
};

const STEP: Duration = Duration::from_secs(3);
/// Starting the screen capture makes the phone leave USB for about half a second.
/// It stays listed for this long.
const DETACH_GRACE: Duration = Duration::from_millis(1500);
/// Phones that are not trusted or not readable yet are asked again.
const RECHECK: Duration = Duration::from_secs(3);
const ANDROID_POLL: Duration = Duration::from_secs(4);
const FIRST_BACKOFF: Duration = Duration::from_millis(500);
const LAST_BACKOFF: Duration = Duration::from_secs(8);

pub struct DeviceWatcher;

impl DeviceWatcher {
    /// iPhones over USB with hot-plug, plus what a running adb server lists. Starts empty,
    /// then the full list on every change. Ends when every receiver is gone.
    pub fn spawn() -> watch::Receiver<Vec<DeviceSummary>> {
        let (list, receiver) = watch::channel(Vec::new());
        // The usbmuxd event stream is not `Send`, so it gets a thread of its own.
        let started = std::thread::Builder::new()
            .name("device-watch".into())
            .spawn(move || {
                match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime.block_on(watch_devices(list)),
                    Err(error) => tracing::error!(%error, "device discovery cannot run"),
                }
            });
        if let Err(error) = started {
            tracing::error!(%error, "device discovery cannot start");
        }
        receiver
    }

    /// One demo phone of this kind, no hardware.
    pub fn simulated(platform: Platform) -> watch::Receiver<Vec<DeviceSummary>> {
        type List = LazyLock<watch::Sender<Vec<DeviceSummary>>>;
        static IPHONE: List = LazyLock::new(|| watch::Sender::new(vec![demo_phone()]));
        static ANDROID: List = LazyLock::new(|| watch::Sender::new(vec![demo_android()]));
        let mut receiver = match platform {
            Platform::Ios => IPHONE.subscribe(),
            Platform::Android => ANDROID.subscribe(),
        };
        receiver.mark_changed();
        receiver
    }
}

fn demo_phone() -> DeviceSummary {
    DeviceSummary {
        id: "demo-iphone".into(),
        platform: Platform::Ios,
        name: "Demo iPhone".into(),
        model: "iPhone 14 Plus".into(),
        product_type: "iPhone14,8".into(),
        os_version: "27.3".into(),
        support: Support::Supported,
        trust: Trust::Trusted,
    }
}

/// The tests of the app know it by the same id.
fn demo_android() -> DeviceSummary {
    DeviceSummary {
        id: "DROID-0001".into(),
        platform: Platform::Android,
        name: "Demo Android".into(),
        model: "Example Phone".into(),
        product_type: String::new(),
        os_version: "13".into(),
        support: Support::Supported,
        trust: Trust::Trusted,
    }
}

async fn watch_devices(list: watch::Sender<Vec<DeviceSummary>>) {
    let (changes, inbox) = mpsc::unbounded_channel();
    tokio::select! {
        () = list.closed() => {}
        () = follow_usb(&changes, || listen(&changes)) => {}
        () = poll_android(&changes) => {}
        () = merge(inbox, &list, describe) => {}
    }
}

#[derive(Debug)]
enum Change {
    Attached(UsbmuxdDevice),
    Detached(u32),
    /// usbmuxd itself went away.
    UsbLost,
    Android(Vec<DeviceSummary>),
}

/// Turns changes into lists. `describe` asks one phone who it is.
async fn merge<F>(
    mut inbox: mpsc::UnboundedReceiver<Change>,
    list: &watch::Sender<Vec<DeviceSummary>>,
    describe: impl Fn(UsbmuxdDevice) -> F,
) where
    F: Future<Output = DeviceSummary>,
{
    let mut registry = Registry::default();
    let mut pairing = progress();
    let mut asking = FuturesUnordered::new();
    let mut recheck = tokio::time::interval(RECHECK);
    let ask = |device: UsbmuxdDevice| {
        let id = device.device_id;
        let answer = describe(device);
        async move { (id, answer.await) }
    };
    loop {
        let expiry = registry.next_expiry();
        tokio::select! {
            change = inbox.recv() => match change {
                Some(change) => asking.extend(registry.apply(change, Instant::now()).map(&ask)),
                None => return,
            },
            Some((id, summary)) = asking.next() => registry.described(id, summary),
            _ = recheck.tick() => asking.extend(registry.unsettled().into_iter().map(&ask)),
            Ok(()) = pairing.changed() => {
                asking.extend(registry.unsettled().into_iter().map(&ask));
            }
            () = sleep_until(expiry.unwrap_or_else(Instant::now)), if expiry.is_some() => {
                registry.expire(Instant::now());
            }
        }
        let next = registry.list(&pairing.borrow_and_update());
        list.send_if_modified(|current| {
            let changed = *current != next;
            *current = next;
            changed
        });
    }
}

#[derive(Debug)]
struct Plugged {
    device: UsbmuxdDevice,
    /// `None` until the phone answered once. Such a phone is not listed.
    summary: Option<DeviceSummary>,
    asking: bool,
    gone_at: Option<Instant>,
}

impl Plugged {
    fn is_settled(&self) -> bool {
        let settled = |s: &DeviceSummary| s.trust == Trust::Trusted && !s.os_version.is_empty();
        self.summary.as_ref().is_some_and(settled)
    }
}

/// In the order of plugging in.
#[derive(Debug, Default)]
struct Registry {
    phones: Vec<Plugged>,
    android: Vec<DeviceSummary>,
}

impl Registry {
    /// Returns the phone to ask, if there is one.
    fn apply(&mut self, change: Change, now: Instant) -> Option<UsbmuxdDevice> {
        match change {
            Change::Attached(device) => return self.attach(device),
            Change::Detached(id) => {
                let gone = self.phones.iter_mut().filter(|p| p.device.device_id == id);
                gone.for_each(|phone| phone.gone_at = Some(now + DETACH_GRACE));
            }
            Change::UsbLost => {
                let present = self.phones.iter_mut().filter(|p| p.gone_at.is_none());
                present.for_each(|phone| phone.gone_at = Some(now + DETACH_GRACE));
            }
            Change::Android(devices) => self.android = devices,
        }
        None
    }

    /// A phone that comes back keeps its place and what is known about it.
    fn attach(&mut self, device: UsbmuxdDevice) -> Option<UsbmuxdDevice> {
        if device.connection_type != Connection::Usb {
            return None;
        }
        let known = self
            .phones
            .iter_mut()
            .find(|p| p.device.udid == device.udid);
        match known {
            Some(phone) if phone.device.device_id == device.device_id => {
                phone.gone_at = None;
                return None;
            }
            Some(phone) => {
                phone.device = device.clone();
                phone.gone_at = None;
                phone.asking = true;
            }
            None => self.phones.push(Plugged {
                device: device.clone(),
                summary: None,
                asking: true,
                gone_at: None,
            }),
        }
        Some(device)
    }

    /// `id` guards against an answer that was asked before the phone came back.
    fn described(&mut self, id: u32, new: DeviceSummary) {
        let Some(phone) = self.phones.iter_mut().find(|p| p.device.device_id == id) else {
            return;
        };
        phone.asking = false;
        if new.trust == Trust::Trusted {
            set_progress(&phone.device.udid, None);
        }
        match &mut phone.summary {
            Some(old) if new.os_version.is_empty() => {
                // The phone was unreachable. Keep what is known.
                if new.trust != Trust::Unknown {
                    old.trust = new.trust;
                }
            }
            summary => *summary = Some(new),
        }
    }

    /// Phones to ask again.
    fn unsettled(&mut self) -> Vec<UsbmuxdDevice> {
        let due = |p: &&mut Plugged| !p.asking && p.gone_at.is_none() && !p.is_settled();
        self.phones
            .iter_mut()
            .filter(due)
            .map(|phone| {
                phone.asking = true;
                phone.device.clone()
            })
            .collect()
    }

    fn next_expiry(&self) -> Option<Instant> {
        self.phones.iter().filter_map(|phone| phone.gone_at).min()
    }

    fn expire(&mut self, now: Instant) {
        self.phones.retain(|phone| {
            let gone = phone.gone_at.is_some_and(|at| at <= now);
            if gone {
                set_progress(&phone.device.udid, None);
            }
            !gone
        });
    }

    fn list(&self, pairing: &HashMap<String, Trust>) -> Vec<DeviceSummary> {
        let phones = self.phones.iter().filter_map(|phone| {
            let mut summary = phone.summary.clone()?;
            if let Some(trust) = pairing.get(&summary.id)
                && summary.trust != Trust::Trusted
            {
                summary.trust = *trust;
            }
            Some(summary)
        });
        let mut seen = HashSet::new();
        phones
            .chain(self.android.iter().cloned())
            .filter(|d| seen.insert(d.id.clone()))
            .collect()
    }
}

// iOS

/// Listens again whenever the connection ends. Runs until the receiver is gone.
async fn follow_usb<F>(changes: &mpsc::UnboundedSender<Change>, mut listen: impl FnMut() -> F)
where
    F: Future<Output = Result<(), IdeviceError>>,
{
    let mut backoff = FIRST_BACKOFF;
    loop {
        let started = Instant::now();
        if let Err(error) = listen().await {
            tracing::debug!(%error, "usbmuxd connection ended");
        }
        if changes.send(Change::UsbLost).is_err() {
            return;
        }
        if started.elapsed() > LAST_BACKOFF {
            backoff = FIRST_BACKOFF;
        }
        sleep(backoff).await;
        backoff = (backoff * 2).min(LAST_BACKOFF);
    }
}

async fn listen(changes: &mpsc::UnboundedSender<Change>) -> Result<(), IdeviceError> {
    let mut mux = limited(UsbmuxdConnection::default()).await?;
    let mut events = limited(mux.listen()).await?;
    // Listening first means a phone plugged in now cannot slip between the two.
    // The registry ignores the duplicates.
    for device in limited(usb_devices()).await? {
        let _ = changes.send(Change::Attached(device));
    }
    while let Some(event) = events.next().await {
        let change = match event? {
            UsbmuxdListenEvent::Connected(device) => Change::Attached(device),
            UsbmuxdListenEvent::Disconnected(id) => Change::Detached(id),
        };
        let _ = changes.send(change);
    }
    Ok(())
}

async fn limited<T>(
    work: impl Future<Output = Result<T, IdeviceError>>,
) -> Result<T, IdeviceError> {
    timeout(STEP, work)
        .await
        .unwrap_or(Err(IdeviceError::Timeout))
}

/// Read only. Unreadable values stay empty and are asked for again later.
pub(crate) async fn describe(device: UsbmuxdDevice) -> DeviceSummary {
    let provider = provider(&device);
    let mut name = None;
    let mut product_type = None;
    let mut os_version = None;
    if let Ok(mut lockdown) = limited(LockdownClient::connect(&provider)).await {
        name = read_value(&mut lockdown, "DeviceName").await;
        product_type = read_value(&mut lockdown, "ProductType").await;
        os_version = read_value(&mut lockdown, "ProductVersion").await;
    }
    let trust = read_trust(&provider, &device.udid).await;
    let product_type = product_type.unwrap_or_default();
    let os_version = os_version.unwrap_or_default();
    DeviceSummary {
        id: device.udid,
        platform: Platform::Ios,
        name: name.unwrap_or_else(|| "iPhone".into()),
        model: marketing_name(&product_type)
            .unwrap_or(&product_type)
            .to_owned(),
        support: support_for(&os_version),
        product_type,
        os_version,
        trust,
    }
}

async fn read_value(lockdown: &mut LockdownClient, key: &str) -> Option<String> {
    let value = limited(lockdown.get_value(Some(key), None)).await.ok()?;
    value.as_string().map(str::to_owned)
}

fn support_for(os_version: &str) -> Support {
    let major = os_version
        .split('.')
        .next()
        .and_then(|major| major.parse::<u32>().ok());
    match major {
        Some(major) if major >= MIN_SUPPORTED_IOS => Support::Supported,
        _ => Support::Unverified,
    }
}

fn marketing_name(product_type: &str) -> Option<&'static str> {
    Some(match product_type {
        "iPhone13,1" => "iPhone 12 mini",
        "iPhone13,2" => "iPhone 12",
        "iPhone13,3" => "iPhone 12 Pro",
        "iPhone13,4" => "iPhone 12 Pro Max",
        "iPhone14,2" => "iPhone 13 Pro",
        "iPhone14,3" => "iPhone 13 Pro Max",
        "iPhone14,4" => "iPhone 13 mini",
        "iPhone14,5" => "iPhone 13",
        "iPhone14,6" => "iPhone SE (3rd generation)",
        "iPhone14,7" => "iPhone 14",
        "iPhone14,8" => "iPhone 14 Plus",
        "iPhone15,2" => "iPhone 14 Pro",
        "iPhone15,3" => "iPhone 14 Pro Max",
        "iPhone15,4" => "iPhone 15",
        "iPhone15,5" => "iPhone 15 Plus",
        "iPhone16,1" => "iPhone 15 Pro",
        "iPhone16,2" => "iPhone 15 Pro Max",
        "iPhone17,1" => "iPhone 16 Pro",
        "iPhone17,2" => "iPhone 16 Pro Max",
        "iPhone17,3" => "iPhone 16",
        "iPhone17,4" => "iPhone 16 Plus",
        "iPhone17,5" => "iPhone 16e",
        "iPhone18,1" => "iPhone 17 Pro",
        "iPhone18,2" => "iPhone 17 Pro Max",
        "iPhone18,3" => "iPhone 17",
        "iPhone18,4" => "iPhone Air",
        _ => return None,
    })
}

// Android

/// Runs until the receiver is gone.
async fn poll_android(changes: &mpsc::UnboundedSender<Change>) {
    let server = (DEFAULT_ADB_HOST, DEFAULT_ADB_PORT);
    let mut known = HashMap::new();
    loop {
        let listing = timeout(STEP, list_android(server));
        let mut devices = listing.await.ok().and_then(Result::ok).unwrap_or_default();
        known.retain(|serial, _| devices.iter().any(|device| device.id == *serial));
        for device in &mut devices {
            describe_android(server, device, &mut known).await;
        }
        if changes.send(Change::Android(devices)).is_err() {
            return;
        }
        sleep(ANDROID_POLL).await;
    }
}

/// Speaks to the server directly: `AdbClient` would start one that is not running.
async fn list_android(server: (&str, u16)) -> std::io::Result<Vec<DeviceSummary>> {
    let mut stream = TcpStream::connect(server).await?;
    stream.write_all(&encode_host_command("devices-l")).await?;
    let mut header = [0u8; 8];
    stream.read_exact(&mut header).await?;
    let length = std::str::from_utf8(&header[4..])
        .ok()
        .filter(|_| header.starts_with(b"OKAY"))
        .and_then(|digits| u64::from_str_radix(digits, 16).ok())
        .ok_or(std::io::ErrorKind::InvalidData)?;
    let mut body = String::new();
    stream.take(length).read_to_string(&mut body).await?;
    Ok(parse_devices_list(&body)
        .iter()
        .map(android_summary)
        .collect())
}

/// What only the phone itself knows. It is asked once per connection.
async fn describe_android(
    server: (&str, u16),
    device: &mut DeviceSummary,
    known: &mut HashMap<String, AndroidFacts>,
) {
    if device.trust != Trust::Trusted {
        // It has to allow debugging first, and then it says what it is.
        return;
    }
    if !known.contains_key(&device.id) {
        let adb = Adb {
            server,
            serial: &device.id,
        };
        let answer = timeout(STEP, adb.exec(ANDROID_FACTS)).await;
        let facts = answer.ok().and_then(Result::ok);
        let Some(facts) = facts.and_then(|answer| AndroidFacts::parse(&answer)) else {
            // Not ready yet. The next look asks again.
            device.trust = Trust::Unknown;
            return;
        };
        known.insert(device.id.clone(), facts);
    }
    let facts = &known[&device.id];
    device.os_version = facts.release.clone();
    device.support = facts.support();
    if let Some(name) = &facts.name {
        device.name = name.clone();
    }
}

const ANDROID_FACTS: &str = "getprop ro.build.version.release; getprop ro.build.version.sdk; \
                             settings get global device_name";

struct AndroidFacts {
    release: String,
    sdk: u32,
    /// As its owner calls it.
    name: Option<String>,
}

impl AndroidFacts {
    fn parse(answer: &str) -> Option<Self> {
        let mut lines = answer.lines().map(str::trim);
        Some(Self {
            release: lines.next()?.into(),
            sdk: lines.next()?.parse().ok()?,
            name: lines
                .next()
                .filter(|name| !name.is_empty() && *name != "null")
                .map(str::to_owned),
        })
    }

    fn support(&self) -> Support {
        match self.sdk {
            ..MIN_ANDROID_SDK => Support::Planned,
            VERIFIED_ANDROID_SDK => Support::Supported,
            _ => Support::Unverified,
        }
    }
}

fn android_summary(line: &DeviceLine) -> DeviceSummary {
    let extra = |key: &str| {
        let mut words = line.extras.split_whitespace();
        words
            .find_map(|word| word.strip_prefix(key))
            .map(str::to_owned)
    };
    let model = extra("model:")
        .map(|m| m.replace('_', " "))
        .unwrap_or_else(|| "Android".into());
    DeviceSummary {
        id: line.serial.clone(),
        platform: Platform::Android,
        name: model.clone(),
        model,
        product_type: extra("product:").unwrap_or_default(),
        os_version: String::new(),
        support: Support::Unverified,
        trust: match line.state.as_str() {
            "device" => Trust::Trusted,
            "unauthorized" => Trust::Untrusted,
            _ => Trust::Unknown,
        },
    }
}

#[cfg(test)]
#[path = "watch_tests.rs"]
mod tests;
