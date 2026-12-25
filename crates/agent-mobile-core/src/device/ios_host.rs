//! iOS host-stack selection.
//!
//! A configured loopback Runner is the deterministic test/development path.
//! The production `idevice` implementation lives behind the same trait.

use super::{
    ios::{query_runner_metrics, validate_ws_endpoint},
    DeviceError, DeviceInfo, IosAttachment, IosDoctorReport, IosHostStack, IosScreenMetrics,
    IosSigningConfig, IosTransportBackend, Platform,
};
use idevice::provider::{IdeviceProvider, UsbmuxdProvider};
use idevice::services::amfi::AmfiClient;
use idevice::services::installation_proxy::InstallationProxyClient;
use idevice::services::lockdown::LockdownClient;
use idevice::services::misagent::MisagentClient;
use idevice::usbmuxd::{UsbmuxdAddr, UsbmuxdConnection};
use idevice::IdeviceService;
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tokio::runtime::Runtime;
use tokio::sync::Notify;

use super::ios_session::{
    check, end_processes, NotStarted, RunnerError, RunnerPhone, RunnerSession,
};
use super::ios_usb::{open_tunnel, UsbPhone, RUNNER_EXECUTABLE, TARGET_EXECUTABLE};
use crate::ios_runner::{configured_runner_bundle_ids, RunnerBundleIds};

#[derive(Debug, Clone)]
pub struct ConfiguredIosHostStack {
    serial: String,
    attachment: IosAttachment,
    mock_host: bool,
}

impl ConfiguredIosHostStack {
    pub fn from_env() -> Result<Option<Self>, DeviceError> {
        let Some(endpoint) = std::env::var("AGENT_MOBILE_IOS_RUNNER_ENDPOINT").ok() else {
            return Ok(None);
        };
        validate_ws_endpoint(&endpoint)?;
        let serial = std::env::var("AGENT_MOBILE_IOS_SERIAL")
            .unwrap_or_else(|_| "ios-configured-001".into());
        let width_pixels = env_u32("AGENT_MOBILE_IOS_SCREEN_WIDTH", 1179)?;
        let height_pixels = env_u32("AGENT_MOBILE_IOS_SCREEN_HEIGHT", 2556)?;
        let scale = env_f64("AGENT_MOBILE_IOS_SCREEN_SCALE", 3.0)?;
        let mock_host = env_truthy("AGENT_MOBILE_IOS_MOCK_HOST");
        let auth_token = std::env::var("AGENT_MOBILE_IOS_RUNNER_TOKEN")
            .ok()
            .filter(|value| !value.is_empty());
        Ok(Some(Self {
            serial,
            attachment: IosAttachment {
                endpoint,
                metrics: IosScreenMetrics {
                    width_pixels,
                    height_pixels,
                    scale,
                },
                backend: IosTransportBackend::LocalMock,
                auth_token,
            },
            mock_host,
        }))
    }

    pub fn serial(&self) -> &str {
        &self.serial
    }
}

impl IosHostStack for ConfiguredIosHostStack {
    fn attach(&self, serial: &str) -> Result<IosAttachment, DeviceError> {
        if serial != self.serial {
            return Err(DeviceError::NotFound(serial.into()));
        }
        Ok(self.attachment.clone())
    }

    fn list_devices(&self) -> Result<Vec<DeviceInfo>, DeviceError> {
        Ok(vec![DeviceInfo {
            serial: self.serial.clone(),
            state: "device".into(),
            platform: Platform::Ios,
            model: Some("Configured iOS Runner".into()),
        }])
    }

    fn install_app(&self, serial: &str, _path: &str) -> Result<(), DeviceError> {
        self.attach(serial)?;
        if self.mock_host {
            Ok(())
        } else {
            Err(DeviceError::Unsupported(
                "application install through an externally managed iOS Runner endpoint".into(),
            ))
        }
    }

    fn uninstall_app(&self, serial: &str, _bundle_id: &str) -> Result<(), DeviceError> {
        self.attach(serial)?;
        if self.mock_host {
            Ok(())
        } else {
            Err(DeviceError::Unsupported(
                "application uninstall through an externally managed iOS Runner endpoint".into(),
            ))
        }
    }

    fn doctor(&self, serial: &str) -> Result<IosDoctorReport, DeviceError> {
        self.attach(serial)?;
        Ok(IosDoctorReport {
            serial: serial.into(),
            paired: true,
            developer_mode: Some(true),
            runner_installed: Some(true),
            backend: Some(IosTransportBackend::LocalMock),
            notes: vec!["using AGENT_MOBILE_IOS_RUNNER_ENDPOINT".into()],
            ..IosDoctorReport::default()
        })
    }
}

pub fn configured_ios_host() -> Result<Option<Arc<dyn IosHostStack>>, DeviceError> {
    Ok(ConfiguredIosHostStack::from_env()?.map(|host| Arc::new(host) as Arc<dyn IosHostStack>))
}

const DEFAULT_RUNNER_PORT: u16 = 8100;

type Phones = Box<dyn Fn(&str) -> Arc<dyn RunnerPhone> + Send + Sync>;

/// Production host stack. All `idevice` futures are owned by a private Tokio
/// runtime so the public Device surface remains synchronous.
pub struct IdeviceHostStack {
    runtime: Option<Runtime>,
    phones: Phones,
    may_pair: bool,
    leases: PathBuf,
    session_start: Mutex<()>,
    /// Every `attach` that is on its way, and how to call it off.
    starting: Mutex<Vec<(String, Arc<Notify>)>>,
    /// The lease is held until the process on the phone is gone.
    sessions: Mutex<HashMap<String, (RunnerSession, std::fs::File)>>,
    /// Phones where a stop or a start may have left a Runner.
    left: Mutex<HashSet<String>>,
}

impl std::fmt::Debug for IdeviceHostStack {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("IdeviceHostStack")
            .field("sessions", &self.sessions.lock().len())
            .finish()
    }
}

impl IdeviceHostStack {
    /// For the command line: shows the Trust dialog on a phone that does not know this Mac yet.
    pub fn new() -> Result<Self, DeviceError> {
        let mut host = Self::without_pairing()?;
        host.may_pair = true;
        Ok(host)
    }

    /// For a program that asks for trust itself, when the person wants it.
    pub fn without_pairing() -> Result<Self, DeviceError> {
        Self::with_phones(
            |serial| Arc::new(UsbPhone::new(serial)),
            runner_session_lease_root()?,
        )
    }

    /// `leases`: the folder that keeps two programs from using the same phone.
    pub fn with_phones(
        phones: impl Fn(&str) -> Arc<dyn RunnerPhone> + Send + Sync + 'static,
        leases: PathBuf,
    ) -> Result<Self, DeviceError> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("agent-mobile-ios-host")
            .build()
            .map_err(|error| DeviceError::msg(format!("create iOS host runtime: {error}")))?;
        Ok(Self {
            runtime: Some(runtime),
            phones: Box::new(phones),
            may_pair: false,
            leases,
            session_start: Mutex::new(()),
            starting: Mutex::default(),
            sessions: Mutex::default(),
            left: Mutex::default(),
        })
    }

    fn runtime(&self) -> &Runtime {
        self.runtime
            .as_ref()
            .expect("iOS host runtime is unavailable during shutdown")
    }

    fn attach_unless(
        &self,
        called_off: &Notify,
        serial: &str,
    ) -> Result<IosAttachment, DeviceError> {
        // Video and command paths may attach concurrently on first use. Keep
        // lifecycle ownership singular so a losing startup cannot leak a
        // second XCTest session and port-forward task.
        let _start_guard = self.session_start.lock();
        let live = self
            .sessions
            .lock()
            .get(serial)
            .filter(|(session, _)| !session.is_finished())
            .map(|(session, _)| session.attachment.clone());
        if let Some(attachment) = live {
            match self.refresh(serial, attachment) {
                Ok(attachment) => return Ok(attachment),
                Err(error) => {
                    tracing::warn!(%error, "iOS Runner health check failed; recycling session");
                }
            }
        }
        // The start ends whatever is left on the phone, and says so if it cannot.
        if let Err(error) = self.end_session(serial) {
            tracing::warn!(%error, "the last iOS Runner did not end");
        }
        self.start_runner_session(called_off, serial)
    }

    /// Rotation can change both the XCTest coordinate space and the encoder
    /// dimensions while the long-lived session stays healthy.
    fn refresh(
        &self,
        serial: &str,
        mut attachment: IosAttachment,
    ) -> Result<IosAttachment, DeviceError> {
        attachment.metrics =
            query_runner_metrics(&attachment.endpoint, attachment.auth_token.as_deref())?;
        if let Some((session, _)) = self.sessions.lock().get_mut(serial) {
            session.attachment.metrics = attachment.metrics;
        }
        Ok(attachment)
    }

    fn start_runner_session(
        &self,
        called_off: &Notify,
        serial: &str,
    ) -> Result<IosAttachment, DeviceError> {
        let lease = acquire_runner_session_lease_at(&self.leases, serial)?;
        if self.may_pair {
            self.runtime().block_on(paired_provider(serial))?;
        }
        let phone = (self.phones)(serial);
        let started = self
            .runtime()
            .block_on(RunnerSession::start(phone, called_off));
        let session = started.map_err(|NotStarted { why, left }| {
            if left {
                self.left.lock().insert(serial.to_owned());
            }
            why
        })?;
        self.left.lock().remove(serial);
        let attachment = session.attachment.clone();
        self.sessions
            .lock()
            .insert(serial.to_owned(), (session, lease));
        Ok(attachment)
    }

    fn end_session(&self, serial: &str) -> Result<(), RunnerError> {
        let session = self.sessions.lock().remove(serial);
        let is_clean = match session {
            Some((session, _lease)) => self.runtime().block_on(session.stop()).map(|()| true),
            None if self.left.lock().contains(serial) => {
                let phone = (self.phones)(serial);
                let end = end_what_is_left(&self.leases, serial, &*phone);
                self.runtime().block_on(end)
            }
            None => return Ok(()),
        };
        if is_clean == Ok(true) {
            self.left.lock().remove(serial);
        } else {
            self.left.lock().insert(serial.to_owned());
        }
        is_clean.map(drop)
    }
}

/// `false`: another start has the phone by now, and ends first what it finds there.
async fn end_what_is_left(
    leases: &Path,
    serial: &str,
    phone: &dyn RunnerPhone,
) -> Result<bool, RunnerError> {
    let _lease = match acquire_runner_session_lease_at(leases, serial) {
        Err(DeviceError::Runner(RunnerError::InUse)) => return Ok(false),
        lease => lease?,
    };
    end_processes(phone, Duration::ZERO).await.map(|()| true)
}

fn runner_session_lease_root() -> Result<PathBuf, DeviceError> {
    dirs::home_dir()
        .map(|home| home.join(".agent-mobile").join("ios-session-leases"))
        .ok_or_else(|| DeviceError::msg("home directory is unavailable for iOS session lease"))
}

fn acquire_runner_session_lease_at(
    root: &Path,
    serial: &str,
) -> Result<std::fs::File, DeviceError> {
    use fs2::FileExt;

    std::fs::create_dir_all(root).map_err(|error| {
        DeviceError::msg(format!("create iOS session lease directory: {error}"))
    })?;
    let path = root.join(format!("{}.lock", hex::encode(serial.as_bytes())));
    let lease = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)
        .map_err(|error| DeviceError::msg(format!("open iOS session lease: {error}")))?;
    lease.try_lock_exclusive().map_err(|error| {
        if error.kind() == std::io::ErrorKind::WouldBlock {
            RunnerError::InUse.into()
        } else {
            DeviceError::msg(format!("lock iOS session lease: {error}"))
        }
    })?;
    Ok(lease)
}

impl Drop for IdeviceHostStack {
    fn drop(&mut self) {
        let sessions = self
            .sessions
            .get_mut()
            .drain()
            .map(|(_, session)| session)
            .collect::<Vec<_>>();
        let left = self.left.get_mut().drain();
        let left = left
            .map(|serial| ((self.phones)(&serial), serial))
            .collect::<Vec<_>>();
        let leases = std::mem::take(&mut self.leases);
        if let Some(runtime) = self.runtime.take() {
            // Runtime::block_on and Runtime::drop both panic when nested in the
            // daemon runtime. A plain thread can wait until every Runner has
            // ended on its phone.
            let shutdown = std::thread::spawn(move || {
                runtime.block_on(async {
                    for (session, _lease) in sessions {
                        if let Err(error) = session.stop().await {
                            tracing::warn!(%error, "an iOS Runner is left on the phone");
                        }
                    }
                    for (phone, serial) in left {
                        if let Err(error) = end_what_is_left(&leases, &serial, &*phone).await {
                            tracing::warn!(%error, "an iOS Runner is still left on the phone");
                        }
                    }
                });
                runtime.shutdown_timeout(Duration::from_secs(1));
            });
            if shutdown.join().is_err() {
                tracing::error!("iOS host runtime shutdown thread panicked");
            }
        }
    }
}

impl IosHostStack for IdeviceHostStack {
    fn attach(&self, serial: &str) -> Result<IosAttachment, DeviceError> {
        let called_off = Arc::new(Notify::new());
        self.starting
            .lock()
            .push((serial.to_owned(), called_off.clone()));
        let attached = self.attach_unless(&called_off, serial);
        self.starting
            .lock()
            .retain(|(_, other)| !Arc::ptr_eq(other, &called_off));
        attached
    }

    fn check_runner(&self, serial: &str) -> Result<(), DeviceError> {
        let phone = (self.phones)(serial);
        self.runtime().block_on(check(&*phone))?;
        Ok(())
    }

    fn stop_runner(&self, serial: &str) -> Result<(), DeviceError> {
        let mut is_starting = false;
        for (_, called_off) in self.starting.lock().iter().filter(|(of, _)| of == serial) {
            called_off.notify_one();
            is_starting = true;
        }
        // Without its Runner, a health check that is on its way ends at once.
        let ended = self.end_session(serial);
        if !is_starting {
            return Ok(ended?);
        }
        // The start gives up and cleans up. What it could not end is tried once more.
        let _gave_up = self.session_start.lock();
        Ok(self.end_session(serial)?)
    }

    fn list_devices(&self) -> Result<Vec<DeviceInfo>, DeviceError> {
        self.runtime().block_on(async {
            let mut mux = UsbmuxdConnection::default().await.map_err(idevice_error)?;
            let devices = mux.get_devices().await.map_err(idevice_error)?;
            Ok(devices
                .into_iter()
                .map(|device| DeviceInfo {
                    serial: device.udid,
                    state: "device".into(),
                    platform: Platform::Ios,
                    model: None,
                })
                .collect())
        })
    }

    fn install_app(&self, serial: &str, path: &str) -> Result<(), DeviceError> {
        self.runtime().block_on(async {
            let provider = paired_provider(serial).await?;
            idevice::utils::installation::install_package(&*provider, path, None)
                .await
                .map_err(idevice_error)
        })
    }

    fn uninstall_app(&self, serial: &str, bundle_id: &str) -> Result<(), DeviceError> {
        self.runtime().block_on(async {
            let provider = paired_provider(serial).await?;
            let mut installation = InstallationProxyClient::connect(&*provider)
                .await
                .map_err(idevice_error)?;
            installation
                .uninstall(bundle_id, None)
                .await
                .map_err(idevice_error)
        })
    }

    fn install_runner(
        &self,
        serial: &str,
        runner_path: &str,
        _signing: &IosSigningConfig,
    ) -> Result<(), DeviceError> {
        let target_app = runner_target_app_for_install(Path::new(runner_path))?;
        self.install_app(serial, target_app.to_string_lossy().as_ref())?;
        self.install_app(serial, runner_path)
    }

    fn doctor(&self, serial: &str) -> Result<IosDoctorReport, DeviceError> {
        self.runtime().block_on(doctor_device(serial))
    }
}

pub fn default_ios_host() -> Result<Arc<dyn IosHostStack>, DeviceError> {
    if let Some(configured) = configured_ios_host()? {
        return Ok(configured);
    }
    Ok(Arc::new(IdeviceHostStack::new()?))
}

pub fn ios_transport_backend(product_version: &str) -> IosTransportBackend {
    let major = product_version
        .split('.')
        .next()
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(16);
    if major >= 17 {
        IosTransportBackend::UserspaceTunnel
    } else {
        IosTransportBackend::ClassicLockdown
    }
}

async fn paired_provider(serial: &str) -> Result<Arc<UsbmuxdProvider>, DeviceError> {
    let mut mux = UsbmuxdConnection::default().await.map_err(idevice_error)?;
    let device = mux.get_device(serial).await.map_err(|error| match error {
        idevice::IdeviceError::DeviceNotFound => DeviceError::NotFound(serial.into()),
        other => idevice_error(other),
    })?;
    let provider = device.to_provider(UsbmuxdAddr::default(), "agent-mobile");
    if provider.get_pairing_file().await.is_err() {
        super::ios_pairing::pair(serial)
            .await
            .map_err(idevice_error)?;
    }
    Ok(Arc::new(provider))
}

pub(super) async fn product_version(provider: &dyn IdeviceProvider) -> Result<String, DeviceError> {
    let mut lockdown = LockdownClient::connect(provider)
        .await
        .map_err(idevice_error)?;
    lockdown
        .start_session(&provider.get_pairing_file().await.map_err(idevice_error)?)
        .await
        .map_err(idevice_error)?;
    lockdown
        .get_value(Some("ProductVersion"), None)
        .await
        .map_err(idevice_error)?
        .as_string()
        .map(str::to_string)
        .ok_or_else(|| DeviceError::msg("iOS device has no ProductVersion"))
}

/// Older supported iOS versions do not expose this query. XCTest launch
/// remains the authoritative check there.
pub(super) async fn developer_mode_is_off(provider: &dyn IdeviceProvider) -> bool {
    let Ok(mut amfi) = AmfiClient::connect(provider).await else {
        return false;
    };
    matches!(amfi.get_developer_mode_status().await, Ok(false))
}

async fn doctor_device(serial: &str) -> Result<IosDoctorReport, DeviceError> {
    let mut report = IosDoctorReport {
        serial: serial.into(),
        ..IosDoctorReport::default()
    };
    let mut mux = UsbmuxdConnection::default().await.map_err(idevice_error)?;
    let device = mux.get_device(serial).await.map_err(idevice_error)?;
    let provider = device.to_provider(UsbmuxdAddr::default(), "agent-mobile-doctor");
    if provider.get_pairing_file().await.is_err() {
        report
            .notes
            .push("device is not paired; run `agent-mobile ios runner launch` and accept Trust This Computer".into());
        return Ok(report);
    }
    report.paired = true;
    let provider = Arc::new(provider);
    let version = product_version(&*provider).await?;
    report.product_version = Some(version.clone());
    let backend = ios_transport_backend(&version);
    report.backend = Some(backend);
    if backend == IosTransportBackend::UserspaceTunnel {
        match probe_userspace_tunnel(&*provider).await {
            Ok(()) => report.tunnel_available = Some(true),
            Err(error) => {
                report.tunnel_available = Some(false);
                report.notes.push(format!(
                    "iOS 17+ userspace tunnel unavailable: {error}; reconnect and unlock the device, confirm pairing and Developer Mode, then rerun `agent-mobile ios doctor`"
                ));
            }
        }
    }
    match AmfiClient::connect(&*provider).await {
        Ok(mut amfi) => match amfi.get_developer_mode_status().await {
            Ok(enabled) => report.developer_mode = Some(enabled),
            Err(error) => report
                .notes
                .push(format!("Developer Mode status unavailable: {error}")),
        },
        Err(error) => report
            .notes
            .push(format!("AMFI service unavailable: {error}")),
    }
    let bundle_id = runner_bundle_id()?;
    let target_bundle_id = runner_target_bundle_id()?;
    match InstallationProxyClient::connect(&*provider).await {
        Ok(mut installation) => match installation
            .get_apps(
                None,
                Some(vec![bundle_id.clone(), target_bundle_id.clone()]),
            )
            .await
        {
            Ok(apps) => {
                let runner_installed = apps.contains_key(&bundle_id);
                let target_installed = apps.contains_key(&target_bundle_id);
                report.runner_installed = Some(runner_installed && target_installed);
                if runner_installed && !target_installed {
                    report.notes.push(
                        "Runner target host app is missing; reinstall with `ios runner install`"
                            .into(),
                    );
                }
            }
            Err(error) => report
                .notes
                .push(format!("Runner install status unavailable: {error}")),
        },
        Err(error) => report
            .notes
            .push(format!("installation proxy unavailable: {error}")),
    }
    match MisagentClient::connect(&*provider).await {
        Ok(mut misagent) => match misagent.copy_all().await {
            Ok(profiles) => {
                let profile_infos = profiles
                    .iter()
                    .filter_map(|profile| provisioning_profile_info(profile))
                    .collect::<Vec<_>>();
                let matching_profile = effective_runner_profile_expiry(
                    &profile_infos,
                    &[&bundle_id, &target_bundle_id],
                );
                if let Some((expiry, expiry_time)) = matching_profile {
                    report.profile_expires_at = Some(expiry);
                    if let Some(warning) = profile_expiry_warning(expiry_time, SystemTime::now()) {
                        report.notes.push(warning);
                    }
                }
                if report.runner_installed == Some(true) && report.profile_expires_at.is_none() {
                    report.notes.push(
                        "Runner profile expiration was not found; rebuild/reinstall if launch fails"
                            .into(),
                    );
                }
            }
            Err(error) => report
                .notes
                .push(format!("provisioning profiles unavailable: {error}")),
        },
        Err(error) => report.notes.push(format!("misagent unavailable: {error}")),
    }
    Ok(report)
}

pub(super) fn effective_runner_profile_expiry(
    profiles: &[(String, String, SystemTime)],
    bundle_ids: &[&str],
) -> Option<(String, SystemTime)> {
    // Several stale profiles may remain installed. For each signed product,
    // select its newest usable profile, then report the earlier of those two
    // effective expirations because either app expiring breaks XCTest launch.
    bundle_ids
        .iter()
        .map(|bundle_id| {
            profiles
                .iter()
                .filter(|(application_id, _, _)| {
                    profile_application_matches_bundle(application_id, bundle_id)
                })
                .max_by(|left, right| left.2.cmp(&right.2))
                .map(|(_, expiry, expiry_time)| (expiry.clone(), *expiry_time))
        })
        .collect::<Option<Vec<_>>>()?
        .into_iter()
        .min_by(|left, right| left.1.cmp(&right.1))
}

async fn probe_userspace_tunnel(provider: &dyn IdeviceProvider) -> Result<(), DeviceError> {
    const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
    let (_tunnel, handshake) = tokio::time::timeout(PROBE_TIMEOUT, open_tunnel(provider))
        .await
        .map_err(|_| DeviceError::msg("CoreDevice tunnel handshake timed out"))?
        .map_err(idevice_error)?;
    if handshake.services.is_empty() {
        return Err(DeviceError::msg(
            "RSD handshake did not advertise any device services",
        ));
    }
    Ok(())
}

pub(super) fn provisioning_profile_info(profile: &[u8]) -> Option<(String, String, SystemTime)> {
    let start = profile.windows(6).position(|window| window == b"<plist")?;
    let end_start = profile
        .windows(8)
        .rposition(|window| window == b"</plist>")?;
    let end = end_start + 8;
    let value = plist::Value::from_reader_xml(&profile[start..end]).ok()?;
    let dictionary = value.as_dictionary()?;
    let application_id = dictionary
        .get("Entitlements")?
        .as_dictionary()?
        .get("application-identifier")?
        .as_string()?
        .to_string();
    let expiry = dictionary.get("ExpirationDate")?.as_date()?;
    Some((application_id, expiry.to_xml_format(), expiry.into()))
}

fn profile_expiry_warning(expiry: SystemTime, now: SystemTime) -> Option<String> {
    const WARNING_WINDOW: Duration = Duration::from_secs(7 * 86_400);
    let action = "rerun `agent-mobile ios runner build`, then `agent-mobile ios runner install` with the newly built Runner";
    match expiry.duration_since(now) {
        Err(_) => Some(format!("Runner provisioning profile expired; {action}")),
        Ok(remaining) if remaining.is_zero() => {
            Some(format!("Runner provisioning profile expired; {action}"))
        }
        Ok(remaining) if remaining > WARNING_WINDOW => None,
        Ok(remaining) if remaining < Duration::from_secs(86_400) => Some(format!(
            "Runner provisioning profile expires in less than 24 hours; {action}"
        )),
        Ok(remaining) => {
            let days = remaining.as_secs().saturating_add(86_399) / 86_400;
            Some(format!(
                "Runner provisioning profile expires in {days} days; {action}"
            ))
        }
    }
}

fn profile_application_matches_bundle(application_id: &str, bundle_id: &str) -> bool {
    let pattern = application_id
        .split_once('.')
        .map(|(_, pattern)| pattern)
        .unwrap_or(application_id);
    if pattern == bundle_id || pattern == "*" {
        return true;
    }
    pattern.strip_suffix(".*").is_some_and(|prefix| {
        bundle_id
            .strip_prefix(prefix)
            .is_some_and(|suffix| suffix.starts_with('.'))
    })
}

/// `None`: nobody said which Runner it is.
pub(super) fn runner_ids_from_env() -> Result<Option<RunnerBundleIds>, DeviceError> {
    let names = [
        "AGENT_MOBILE_IOS_BUNDLE_ID_PREFIX",
        "AGENT_MOBILE_IOS_RUNNER_BUNDLE_ID",
        "AGENT_MOBILE_IOS_RUNNER_TARGET_BUNDLE_ID",
    ];
    if names.iter().all(|name| std::env::var_os(name).is_none()) {
        return Ok(None);
    }
    let ids =
        configured_runner_bundle_ids().map_err(|error| DeviceError::msg(error.to_string()))?;
    Ok(Some(RunnerBundleIds {
        runner_app: runner_bundle_id()?,
        target_app: runner_target_bundle_id()?,
        ..ids
    }))
}

fn runner_bundle_id() -> Result<String, DeviceError> {
    if let Ok(bundle_id) = std::env::var("AGENT_MOBILE_IOS_RUNNER_BUNDLE_ID") {
        return Ok(bundle_id);
    }
    configured_runner_bundle_ids()
        .map(|ids| ids.runner_app)
        .map_err(|error| DeviceError::msg(error.to_string()))
}

fn runner_target_bundle_id() -> Result<String, DeviceError> {
    if let Ok(bundle_id) = std::env::var("AGENT_MOBILE_IOS_RUNNER_TARGET_BUNDLE_ID") {
        return Ok(bundle_id);
    }
    configured_runner_bundle_ids()
        .map(|ids| ids.target_app)
        .map_err(|error| DeviceError::msg(error.to_string()))
}

/// The Runner or the app it is started for. Everybody signs them with a prefix of their own, and some put a suffix
/// behind, so the name that Xcode gave them counts too. Neither the name nor the ending alone does: other projects have
/// a "runner".
pub fn is_runner_app(bundle_id: &str, name: &str) -> bool {
    let known = [runner_bundle_id(), runner_target_bundle_id()];
    let is_known = known.into_iter().flatten().any(|runner| {
        bundle_id
            .strip_prefix(&runner)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    });
    let is_named = [RUNNER_EXECUTABLE, TARGET_EXECUTABLE].contains(&name);
    is_known || is_named && bundle_id.split('.').any(|part| part == "runner")
}

fn runner_target_app_for_install(runner_path: &Path) -> Result<PathBuf, DeviceError> {
    if let Some(path) = std::env::var_os("AGENT_MOBILE_IOS_RUNNER_TARGET_APP") {
        let path = PathBuf::from(path);
        if path.is_dir() {
            return Ok(path);
        }
        return Err(DeviceError::msg(format!(
            "AGENT_MOBILE_IOS_RUNNER_TARGET_APP is not an app directory: {}",
            path.display()
        )));
    }
    crate::ios_runner::runner_target_app_path(runner_path).ok_or_else(|| {
        DeviceError::msg(format!(
            "target host app not found next to {}; pass the Xcode-built *-Runner.app with its sibling app or set AGENT_MOBILE_IOS_RUNNER_TARGET_APP",
            runner_path.display()
        ))
    })
}

pub(super) fn runner_port() -> Result<u16, DeviceError> {
    match std::env::var("AGENT_MOBILE_IOS_RUNNER_PORT") {
        Ok(value) => value
            .parse()
            .map_err(|_| DeviceError::msg("AGENT_MOBILE_IOS_RUNNER_PORT must be a u16")),
        Err(_) => Ok(DEFAULT_RUNNER_PORT),
    }
}

fn idevice_error(error: idevice::IdeviceError) -> DeviceError {
    DeviceError::msg(format!("iOS host stack: {error}"))
}

fn env_u32(name: &str, default: u32) -> Result<u32, DeviceError> {
    match std::env::var(name) {
        Ok(value) => value
            .parse()
            .map_err(|_| DeviceError::msg(format!("{name} must be an unsigned integer"))),
        Err(_) => Ok(default),
    }
}

fn env_f64(name: &str, default: f64) -> Result<f64, DeviceError> {
    match std::env::var(name) {
        Ok(value) => value
            .parse()
            .map_err(|_| DeviceError::msg(format!("{name} must be a number"))),
        Err(_) => Ok(default),
    }
}

fn env_truthy(name: &str) -> bool {
    std::env::var(name)
        .map(|value| value == "1" || value.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_classic_and_userspace_backends_by_ios_major_version() {
        assert_eq!(
            ios_transport_backend("16.7.10"),
            IosTransportBackend::ClassicLockdown
        );
        assert_eq!(
            ios_transport_backend("17.0"),
            IosTransportBackend::UserspaceTunnel
        );
        assert_eq!(
            ios_transport_backend("18.5"),
            IosTransportBackend::UserspaceTunnel
        );
    }

    #[test]
    fn the_runner_is_known_with_and_without_a_suffix() {
        let ids = configured_runner_bundle_ids().unwrap();
        let signed_by_somebody = format!("{}.ABCDE12345", ids.runner_app);
        for id in [
            &ids.runner_app,
            &ids.target_app,
            &ids.test_bundle,
            &signed_by_somebody,
        ] {
            assert!(is_runner_app(id, "Runner"), "{id}");
        }
        let other = format!("{}2", ids.target_app);
        for id in ["com.example.basil", "", &other] {
            assert!(!is_runner_app(id, "Runner"), "{id}");
        }
    }

    #[test]
    fn a_runner_is_known_with_any_prefix_but_not_the_one_of_another_project() {
        let ids = crate::ios_runner::runner_bundle_ids("com.example.myname").unwrap();
        let with_team = format!("{}.ABCDE12345", ids.runner_app);
        assert!(is_runner_app(&ids.target_app, "AgentMobileRunner"));
        for id in [&ids.runner_app, &with_team] {
            assert!(is_runner_app(id, "AgentMobileRunnerUITests-Runner"), "{id}");
            assert!(!is_runner_app(id, "RunnerUITests-Runner"), "{id}");
        }
        assert!(!is_runner_app("com.example.marathon", "AgentMobileRunner"));
    }

    #[test]
    fn profile_application_identifier_matches_runner_bundle() {
        let default_runner_bundle_id =
            crate::ios_runner::runner_bundle_ids(crate::ios_runner::DEFAULT_RUNNER_BUNDLE_PREFIX)
                .unwrap()
                .runner_app;
        assert!(profile_application_matches_bundle(
            "TEAM123.com.francize.agent-mobile.runner.tests.xctrunner",
            &default_runner_bundle_id,
        ));
        assert!(profile_application_matches_bundle(
            "TEAM123.*",
            &default_runner_bundle_id,
        ));
        assert!(!profile_application_matches_bundle(
            "TEAM123.com.example.other",
            &default_runner_bundle_id,
        ));
    }

    #[test]
    fn profile_expiry_warning_is_actionable_inside_the_free_account_window() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let warning = profile_expiry_warning(now + Duration::from_secs(2 * 86_400), now)
            .expect("two-day profile warning");

        assert!(warning.contains("2 days"), "{warning}");
        assert!(warning.contains("ios runner build"), "{warning}");
        assert!(warning.contains("ios runner install"), "{warning}");
        assert!(profile_expiry_warning(now + Duration::from_secs(30 * 86_400), now).is_none());
    }

    #[test]
    fn doctor_uses_the_earliest_effective_profile_for_both_runner_products() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let profiles = vec![
            (
                "TEAM.com.example.runner.tests.xctrunner".into(),
                "runner-old".into(),
                now + Duration::from_secs(2 * 86_400),
            ),
            (
                "TEAM.com.example.runner.tests.xctrunner".into(),
                "runner-current".into(),
                now + Duration::from_secs(10 * 86_400),
            ),
            (
                "TEAM.com.example.runner".into(),
                "host-current".into(),
                now + Duration::from_secs(3 * 86_400),
            ),
        ];

        let selected = effective_runner_profile_expiry(
            &profiles,
            &["com.example.runner.tests.xctrunner", "com.example.runner"],
        )
        .unwrap();
        assert_eq!(selected.0, "host-current");
        assert_eq!(selected.1, now + Duration::from_secs(3 * 86_400));
        assert!(effective_runner_profile_expiry(
            &profiles,
            &["com.example.runner.tests.xctrunner", "com.example.missing"]
        )
        .is_none());
    }

    #[test]
    fn expired_profile_warning_does_not_report_positive_time_remaining() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let warning = profile_expiry_warning(now - Duration::from_secs(1), now)
            .expect("expired profile warning");

        assert!(warning.contains("expired"), "{warning}");
    }

    #[test]
    fn production_host_stack_can_drop_inside_daemon_runtime() {
        let daemon_runtime = tokio::runtime::Runtime::new().unwrap();
        daemon_runtime.block_on(async {
            let host = IdeviceHostStack::new().unwrap();
            drop(host);
        });
    }

    #[test]
    fn runner_session_lease_prevents_cross_process_ownership_conflicts() {
        let root = tempfile::tempdir().unwrap();
        let first = acquire_runner_session_lease_at(root.path(), "ios-device-1").unwrap();
        let error = acquire_runner_session_lease_at(root.path(), "ios-device-1").unwrap_err();
        assert!(error.to_string().contains("already owns"), "{error}");

        drop(first);
        acquire_runner_session_lease_at(root.path(), "ios-device-1").unwrap();
    }

    #[test]
    fn runner_session_lease_root_is_independent_of_daemon_state_home() {
        assert_eq!(
            runner_session_lease_root().unwrap(),
            dirs::home_dir()
                .unwrap()
                .join(".agent-mobile")
                .join("ios-session-leases")
        );
    }
}
