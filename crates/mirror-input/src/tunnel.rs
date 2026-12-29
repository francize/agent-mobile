//! USB to a CoreDevice tunnel to the HID clients, and why that did not work out.

use std::pin::Pin;
use std::time::Duration;

use futures_util::future::BoxFuture;
use idevice::core_device::{
    ButtonState, DigitizerTarget, GENERAL_PASTEBOARD, IndigoHidClient, PasteboardServiceClient,
    TOUCHSCREEN_STATE_CONTACT, TOUCHSCREEN_STATE_RELEASE, UniversalHidServiceClient,
};
use idevice::core_device_proxy::CoreDeviceProxy;
use idevice::lockdown::LockdownClient;
use idevice::mobile_image_mounter::ImageMounter;
use idevice::provider::{IdeviceProvider, RsdProvider, UsbmuxdProvider};
use idevice::rsd::RsdHandshake;
use idevice::springboardservices::{InterfaceOrientation, SpringBoardServicesClient};
use idevice::tcp::handle::AdapterHandle;
use idevice::usbmuxd::errors::UsbmuxdError;
use idevice::usbmuxd::{Connection, UsbmuxdAddr, UsbmuxdConnection, UsbmuxdDevice};
use idevice::{IdeviceError, IdeviceService, ReadWrite, RsdService};
use tokio::time::{Instant, sleep, timeout};

use crate::direct_mux::Provider;
use crate::finger::{Finger, FingerEvent};
use crate::lease::{Lease, LeaseError};
use crate::orientation::{self, Orientation, PanelPoint};
use crate::owner::{Aim, Phone};
use crate::types::Unavailable;

/// Starting the screen capture drops the phone from USB for about half a second and
/// kills every open channel, so early failures are expected.
const BRING_UP_WINDOW: Duration = Duration::from_secs(20);
const RETRY_PAUSE: Duration = Duration::from_millis(500);
pub(crate) const SHORT: Duration = Duration::from_secs(3);
pub(crate) const LONG: Duration = Duration::from_secs(10);
const LINK_CHECK: Duration = Duration::from_secs(1);

const BUTTON_PAGE: u64 = 0x0C;
/// All of them come with the developer disk image, build 27 and later.
pub(crate) const TOUCH_SERVICES: [&str; 3] = [
    "com.apple.coredevice.hid.universalhidservice",
    "com.apple.coredevice.hid.indigo",
    "com.apple.coredevice.pasteboardservice",
];

pub(crate) type Stream = Box<dyn ReadWrite>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failure {
    pub reason: Unavailable,
    /// Never contains the UDID.
    pub detail: String,
    /// Worth another try within the bring-up window.
    pub transient: bool,
}

impl Failure {
    fn lasting(reason: Unavailable, detail: impl Into<String>) -> Self {
        Self {
            reason,
            detail: detail.into(),
            transient: false,
        }
    }

    fn transient(reason: Unavailable, detail: impl Into<String>) -> Self {
        Self {
            reason,
            detail: detail.into(),
            transient: true,
        }
    }

    pub fn at(stage: &str, error: &IdeviceError) -> Self {
        use Unavailable::*;
        let detail = format!("{stage}: {error}");
        match error {
            IdeviceError::DeviceNotFound | IdeviceError::Usbmuxd(UsbmuxdError::BadDevice) => {
                Self::transient(DeviceGone, detail)
            }
            IdeviceError::InvalidHostID
            | IdeviceError::PairingDialogResponsePending
            | IdeviceError::UserDeniedPairing => Self::lasting(Untrusted, detail),
            IdeviceError::PasswordProtected | IdeviceError::DeviceLocked => {
                Self::lasting(Locked, detail)
            }
            IdeviceError::DeveloperModeNotEnabled => Self::lasting(DeveloperModeOff, detail),
            IdeviceError::ImageNotMounted => Self::lasting(DdiMissing, detail),
            _ => Self::transient(Error, detail),
        }
    }
}

impl From<LeaseError> for Failure {
    fn from(error: LeaseError) -> Self {
        match error {
            LeaseError::Busy => {
                Self::lasting(Unavailable::Busy, "another process controls this phone")
            }
            LeaseError::Io(error) => {
                Self::lasting(Unavailable::Error, format!("lock file: {error}"))
            }
        }
    }
}

/// Live HID clients of one phone.
pub(crate) struct Tunnel {
    link: Link,
    finger: Finger,
    /// Last, so the lock outlives the connection.
    _lease: Lease,
}

pub(crate) async fn connect(udid: &str) -> Result<Tunnel, Failure> {
    let lease = Lease::acquire(udid)?;
    let link = with_retries(|| Link::open(udid)).await?;
    Ok(Tunnel {
        link,
        finger: Finger::default(),
        _lease: lease,
    })
}

pub(crate) async fn direct(udid: &str, provider: Provider) -> Result<Tunnel, Failure> {
    let lease = Lease::acquire(udid)?;
    let link = Link::from_provider(provider).await?;
    Ok(Tunnel {
        link,
        finger: Finger::default(),
        _lease: lease,
    })
}

async fn with_retries<T, F>(mut attempt: impl FnMut() -> F) -> Result<T, Failure>
where
    F: Future<Output = Result<T, Failure>>,
{
    let deadline = Instant::now() + BRING_UP_WINDOW;
    loop {
        match attempt().await {
            Err(failure) if failure.transient && Instant::now() + RETRY_PAUSE < deadline => {
                tracing::debug!(detail = failure.detail, "tunnel attempt failed");
                sleep(RETRY_PAUSE).await;
            }
            outcome => return outcome,
        }
    }
}

struct Link {
    touch: UniversalHidServiceClient<Stream>,
    keys: IndigoHidClient<Stream>,
    clipboard: PasteboardServiceClient<Stream>,
    provider: Provider,
    adapter: AdapterHandle,
}

impl Link {
    async fn open(udid: &str) -> Result<Self, Failure> {
        let device = stage("usbmuxd", SHORT, find_usb_device(udid)).await?;
        Self::from_provider(Provider::Apple(provider(&device))).await
    }

    async fn from_provider(provider: Provider) -> Result<Self, Failure> {
        check_trust(&provider).await?;
        let (mut adapter, mut services) = open_tunnel(&provider).await?;
        if !has_touch_services(&services) {
            return Err(explain_missing_services(&provider).await);
        }
        Ok(Self {
            touch: stage("touch", LONG, attach(&mut adapter, &mut services)).await?,
            keys: stage("keyboard", LONG, attach(&mut adapter, &mut services)).await?,
            clipboard: stage("clipboard", LONG, attach(&mut adapter, &mut services)).await?,
            provider,
            adapter,
        })
    }

    async fn send(&mut self, event: FingerEvent, stamp: u64) -> Result<(), String> {
        let sent = match event {
            FingerEvent::Touch { contact, point } => {
                let state = match contact {
                    true => TOUCHSCREEN_STATE_CONTACT,
                    false => TOUCHSCREEN_STATE_RELEASE,
                };
                let (x, y) = point;
                self.touch.send_touchscreen(state, x, y, Some(stamp)).await
            }
            FingerEvent::Edge { phase, edge, point } => {
                let screen = DigitizerTarget::MainScreen;
                self.keys
                    .send_digitizer(point, None, phase, edge, screen)
                    .await
            }
        };
        sent.map_err(text)
    }
}

pub(crate) async fn stage<T>(
    name: &str,
    limit: Duration,
    work: impl Future<Output = Result<T, IdeviceError>>,
) -> Result<T, Failure> {
    match timeout(limit, work).await {
        Ok(result) => result.map_err(|error| Failure::at(name, &error)),
        Err(_) => Err(Failure::transient(
            Unavailable::Error,
            format!("{name}: timed out"),
        )),
    }
}

/// The boxed future works around "implementation of `RsdService` is not general enough"
/// when the caller is spawned.
pub(crate) fn attach<'a, T>(
    adapter: &'a mut AdapterHandle,
    services: &'a mut RsdHandshake,
) -> Pin<Box<dyn Future<Output = Result<T, IdeviceError>> + Send + 'a>>
where
    T: RsdService + Send + 'a,
{
    Box::pin(services.connect(adapter))
}

pub(crate) async fn usb_devices() -> Result<Vec<UsbmuxdDevice>, IdeviceError> {
    let mut devices = UsbmuxdConnection::default().await?.get_devices().await?;
    devices.retain(|device| device.connection_type == Connection::Usb);
    Ok(devices)
}

pub(crate) async fn find_usb_device(udid: &str) -> Result<UsbmuxdDevice, IdeviceError> {
    let found = usb_devices()
        .await?
        .into_iter()
        .find(|device| device.udid == udid);
    found.ok_or(IdeviceError::DeviceNotFound)
}

pub(crate) fn provider(device: &UsbmuxdDevice) -> UsbmuxdProvider {
    device.to_provider(UsbmuxdAddr::default(), "agent-mobile")
}

/// usbmuxd answers "no such record" with a reply that lacks this field. A record that is
/// there but cannot be parsed fails with other texts and must not pass for a missing one.
pub(crate) fn is_missing_record(error: &IdeviceError) -> bool {
    matches!(error, IdeviceError::UnexpectedResponse(text) if text.contains("PairRecordData"))
}

async fn check_trust(provider: &impl IdeviceProvider) -> Result<(), Failure> {
    let record = match timeout(SHORT, provider.get_pairing_file()).await {
        Ok(Ok(record)) => record,
        Ok(Err(error)) if is_missing_record(&error) => {
            return Err(Failure::lasting(Unavailable::Untrusted, "no pair record"));
        }
        Ok(Err(error)) => return Err(Failure::at("pair record", &error)),
        Err(_) => {
            return Err(Failure::transient(
                Unavailable::Error,
                "pair record: timed out",
            ));
        }
    };
    stage("lockdown", LONG, async {
        LockdownClient::connect(provider)
            .await?
            .start_session(&record)
            .await
    })
    .await?;
    Ok(())
}

pub(crate) async fn open_tunnel(
    provider: &impl IdeviceProvider,
) -> Result<(AdapterHandle, RsdHandshake), Failure> {
    let proxy = match stage("tunnel", LONG, CoreDeviceProxy::connect(provider)).await {
        Ok(proxy) => proxy,
        Err(failure) => return Err(blame_developer_mode(provider, failure).await),
    };
    let port = proxy.tunnel_info().server_rsd_port;
    let adapter = proxy
        .create_software_tunnel()
        .map_err(|e| Failure::at("tunnel", &e))?;
    let mut handle = adapter.to_async_handle();
    let services = stage("service list", LONG, async {
        RsdHandshake::new(handle.connect_to_service_port(port).await?).await
    })
    .await?;
    Ok((handle, services))
}

pub(crate) fn has_touch_services(services: &RsdHandshake) -> bool {
    TOUCH_SERVICES
        .iter()
        .all(|name| services.services.contains_key(*name))
}

async fn blame_developer_mode(provider: &impl IdeviceProvider, failure: Failure) -> Failure {
    if failure.reason != Unavailable::Error {
        return failure;
    }
    match read_mounter(provider).await.developer_mode {
        Some(false) => missing_services(&MounterState {
            developer_mode: Some(false),
            image: None,
        }),
        _ => failure,
    }
}

pub(crate) async fn explain_missing_services(provider: &impl IdeviceProvider) -> Failure {
    missing_services(&read_mounter(provider).await)
}

/// What the image mounter says. `None` where it did not answer.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct MounterState {
    pub developer_mode: Option<bool>,
    pub image: Option<DeveloperImage>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DeveloperImage {
    Absent,
    Mounted { build: Option<String> },
}

fn missing_services(state: &MounterState) -> Failure {
    if state.developer_mode == Some(false) {
        return Failure::lasting(Unavailable::DeveloperModeOff, "Developer Mode is off");
    }
    match &state.image {
        Some(DeveloperImage::Absent) => Failure::lasting(
            Unavailable::DdiMissing,
            "no developer disk image is mounted",
        ),
        Some(DeveloperImage::Mounted { build }) => {
            let build = build.as_deref().unwrap_or("of unknown build");
            let detail = format!("the mounted image {build} has no touch service");
            Failure::lasting(Unavailable::DdiOutdated, detail)
        }
        None => Failure::transient(
            Unavailable::Error,
            "no touch service, and the image mounter did not answer",
        ),
    }
}

pub(crate) async fn connect_mounter(
    provider: &impl IdeviceProvider,
) -> Result<ImageMounter, IdeviceError> {
    let mounter = ImageMounter::connect(provider).await?;
    // The mounter stops answering unless lockdown is queried after it connects.
    let mut lockdown = LockdownClient::connect(provider).await?;
    lockdown.get_value(Some("ProductVersion"), None).await?;
    Ok(mounter)
}

pub(crate) async fn read_mounter(provider: &impl IdeviceProvider) -> MounterState {
    let mut state = MounterState::default();
    let Ok(mut mounter) = stage("image mounter", LONG, connect_mounter(provider)).await else {
        return state;
    };
    if let Ok(Ok(on)) = timeout(SHORT, mounter.query_developer_mode_status()).await {
        state.developer_mode = Some(on);
    }
    if let Ok(Ok(entries)) = timeout(SHORT, mounter.copy_devices()).await {
        state.image = Some(find_image(&entries));
    }
    state
}

pub(crate) fn find_image(entries: &[plist::Value]) -> DeveloperImage {
    let mounted = entries
        .iter()
        .filter_map(plist::Value::as_dictionary)
        .find(|entry| {
            entry.get("MountPath").and_then(plist::Value::as_string) == Some("/System/Developer")
        });
    let Some(entry) = mounted else {
        return DeveloperImage::Absent;
    };
    let build = entry
        .get("PersonalizedImageVersionInfo")
        .and_then(plist::Value::as_dictionary)
        .and_then(|info| info.get("ProductBuildVersion"))
        .and_then(plist::Value::as_string);
    DeveloperImage::Mounted {
        build: build.map(str::to_owned),
    }
}

// The Windows preview uses one worker per run. No device or input data
// crosses this hook, only the phase and the local write result.
type Observer = fn(crate::TouchPhase, Duration, bool);
static HID_OBSERVER: std::sync::OnceLock<Observer> = std::sync::OnceLock::new();
pub fn observe_hid_writes(observer: Observer) {
    let _ = HID_OBSERVER.set(observer);
}

impl Tunnel {
    async fn measured_send(
        &mut self,
        event: FingerEvent,
        stamp: u64,
        phase: crate::TouchPhase,
    ) -> Result<(), String> {
        let Some(report) = HID_OBSERVER.get() else {
            return self.link.send(event, stamp).await;
        };
        let start = Instant::now();
        let result = self.link.send(event, stamp).await;
        report(phase, start.elapsed(), result.is_ok());
        result
    }
}

impl Phone for Tunnel {
    async fn touch(&mut self, contact: bool, point: PanelPoint, stamp: u64) -> Result<(), String> {
        let event = self.finger.next(contact, point);
        self.measured_send(
            event,
            stamp,
            if contact {
                crate::TouchPhase::Move
            } else {
                crate::TouchPhase::Up
            },
        )
        .await
    }

    async fn down(&mut self, point: PanelPoint, stamp: u64, aim: Aim) -> Result<bool, String> {
        let event = self.finger.down(point, aim.home);
        self.measured_send(event, stamp, crate::TouchPhase::Down)
            .await
            .map(|()| true)
    }

    async fn key(&mut self, usage: u16, down: bool) -> Result<(), String> {
        self.link
            .keys
            .send_keyboard(usage.into(), edge(down))
            .await
            .map_err(text)
    }

    async fn button(&mut self, usage: u16, down: bool) -> Result<(), String> {
        self.link
            .keys
            .send_button(BUTTON_PAGE, usage.into(), edge(down))
            .await
            .map_err(text)
    }

    async fn set_clipboard(&mut self, value: &str) -> Result<(), String> {
        self.link
            .clipboard
            .set_text(value, GENERAL_PASTEBOARD)
            .await
            .map_err(text)
    }

    fn landscape(&self) -> BoxFuture<'static, Orientation> {
        let provider = self.link.provider.clone();
        Box::pin(orientation::settle(move || {
            ask_springboard(provider.clone())
        }))
    }

    fn orientation(&self) -> BoxFuture<'static, Option<Orientation>> {
        Box::pin(ask_springboard(self.link.provider.clone()))
    }

    /// HID clients never read, so a dead tunnel would stay unnoticed until the next touch.
    /// Reserving a local port talks to the adapter task only, not to the phone.
    fn lost(&self) -> BoxFuture<'static, ()> {
        let adapter = self.link.adapter.clone();
        Box::pin(async move {
            while adapter.bind_udp(0).await.is_ok() {
                sleep(LINK_CHECK).await;
            }
        })
    }
}

fn edge(down: bool) -> ButtonState {
    if down {
        ButtonState::Down
    } else {
        ButtonState::Up
    }
}

fn text(error: IdeviceError) -> String {
    error.to_string()
}

async fn ask_springboard(provider: Provider) -> Option<Orientation> {
    let answer = timeout(SHORT, async {
        SpringBoardServicesClient::connect(&provider)
            .await?
            .get_interface_orientation()
            .await
    });
    from_springboard(answer.await.ok()?.ok()?)
}

/// `LandscapeRight` has the home indicator end on the right, so the top points left.
fn from_springboard(orientation: InterfaceOrientation) -> Option<Orientation> {
    match orientation {
        InterfaceOrientation::Portrait => Some(Orientation::Up),
        InterfaceOrientation::PortraitUpsideDown => Some(Orientation::Down),
        InterfaceOrientation::LandscapeRight => Some(Orientation::Left),
        InterfaceOrientation::LandscapeLeft => Some(Orientation::Right),
        InterfaceOrientation::Unknown => None,
    }
}

#[cfg(test)]
#[path = "tunnel_tests.rs"]
mod tests;
