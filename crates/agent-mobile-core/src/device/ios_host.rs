//! iOS host-stack selection.
//!
//! A configured loopback Runner is the deterministic test/development path.
//! The production `idevice` implementation lives behind the same trait.

use super::{
    ios::{query_runner_metrics, validate_ws_endpoint},
    DeviceError, DeviceInfo, IosAttachment, IosDoctorReport, IosHostStack, IosScreenMetrics,
    IosSigningConfig, IosTransportBackend, Platform,
};
use idevice::provider::{IdeviceProvider, RsdProvider, UsbmuxdProvider};
use idevice::services::amfi::AmfiClient;
use idevice::services::core_device_proxy::CoreDeviceProxy;
use idevice::services::dvt::xctest::listener::XCUITestListener;
use idevice::services::dvt::xctest::{TestConfig, XCUITestService};
use idevice::services::installation_proxy::InstallationProxyClient;
use idevice::services::lockdown::LockdownClient;
use idevice::services::misagent::MisagentClient;
use idevice::services::rsd::RsdHandshake;
use idevice::usbmuxd::{UsbmuxdAddr, UsbmuxdConnection};
use idevice::IdeviceService;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use tokio::runtime::Runtime;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::ios_runner::configured_runner_bundle_ids;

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

struct RunnerSession {
    attachment: IosAttachment,
    tasks: RunnerTasks,
}

struct RunnerTasks {
    runner: JoinHandle<()>,
    bridge: JoinHandle<()>,
    bridge_shutdown: Option<oneshot::Sender<()>>,
    device_lease: std::fs::File,
}

impl RunnerTasks {
    fn is_finished(&self) -> bool {
        self.runner.is_finished() || self.bridge.is_finished()
    }

    async fn shutdown(mut self) {
        self.runner.abort();
        if let Some(shutdown) = self.bridge_shutdown.take() {
            let _ = shutdown.send(());
        }
        let _ = self.runner.await;
        let _ = self.bridge.await;
        // The bridge joins every forwarded connection before it exits, so the
        // cross-process lease cannot be released while an old socket survives.
        drop(self.device_lease);
    }
}

/// Production host stack. All `idevice` futures are owned by a private Tokio
/// runtime so the public Device surface remains synchronous.
pub struct IdeviceHostStack {
    runtime: Option<Runtime>,
    session_start: Mutex<()>,
    sessions: Mutex<HashMap<String, RunnerSession>>,
}

impl std::fmt::Debug for IdeviceHostStack {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("IdeviceHostStack")
            .field("sessions", &self.sessions.lock().keys().collect::<Vec<_>>())
            .finish()
    }
}

impl IdeviceHostStack {
    pub fn new() -> Result<Self, DeviceError> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("agent-mobile-ios-host")
            .build()
            .map_err(|error| DeviceError::msg(format!("create iOS host runtime: {error}")))?;
        Ok(Self {
            runtime: Some(runtime),
            session_start: Mutex::new(()),
            sessions: Mutex::new(HashMap::new()),
        })
    }

    fn runtime(&self) -> &Runtime {
        self.runtime
            .as_ref()
            .expect("iOS host runtime is unavailable during shutdown")
    }

    fn stop_runner_session(&self, session: RunnerSession) {
        self.stop_runner_tasks(session.tasks);
    }

    fn start_runner_session(&self, serial: &str) -> Result<IosAttachment, DeviceError> {
        let device_lease = acquire_runner_session_lease(serial)?;
        let serial_owned = serial.to_string();
        let bundle_id = runner_bundle_id()?;
        let target_bundle_id = runner_target_bundle_id()?;
        let runner_port = runner_port()?;
        let auth_token = uuid::Uuid::new_v4().to_string();
        let runner_auth_token = auth_token.clone();
        let (provider, config, version, listener) = self.runtime().block_on(async {
            let provider = paired_provider(&serial_owned).await?;
            let version = product_version(&*provider).await?;
            require_developer_mode(&*provider).await?;
            let mut installation = InstallationProxyClient::connect(&*provider)
                .await
                .map_err(idevice_error)?;
            let mut config = TestConfig::from_installation_proxy(
                &mut installation,
                &bundle_id,
                Some(&target_bundle_id),
            )
            .await
            .map_err(idevice_error)?;
            let mut runner_env = config.runner_env.take().unwrap_or_default();
            runner_env.insert(
                "AGENT_MOBILE_RUNNER_PORT".into(),
                plist::Value::String(runner_port.to_string()),
            );
            runner_env.insert(
                "AGENT_MOBILE_RUNNER_TOKEN".into(),
                plist::Value::String(runner_auth_token),
            );
            config.runner_env = Some(runner_env);
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .map_err(|error| DeviceError::msg(format!("bind iOS Runner forward: {error}")))?;
            Ok::<_, DeviceError>((provider, config, version, listener))
        })?;
        let local_port = listener
            .local_addr()
            .map_err(|error| DeviceError::msg(format!("read iOS forward address: {error}")))?
            .port();
        let endpoint = format!("ws://127.0.0.1:{local_port}");

        let bridge_provider = provider.clone();
        let bridge_serial = serial_owned.clone();
        let (bridge_shutdown, mut bridge_shutdown_rx) = oneshot::channel();
        let bridge = self.runtime().spawn(async move {
            let mut forwards = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    _ = &mut bridge_shutdown_rx => break,
                    accepted = listener.accept() => {
                        let (mut local, _) = match accepted {
                            Ok(value) => value,
                            Err(error) => {
                                tracing::warn!(%error, serial = %bridge_serial, "iOS Runner forward stopped");
                                break;
                            }
                        };
                        let provider = bridge_provider.clone();
                        let serial = bridge_serial.clone();
                        forwards.spawn(async move {
                            let result = async {
                                let device = provider.connect(runner_port).await?;
                                let mut remote = device
                                    .get_socket()
                                    .ok_or(idevice::IdeviceError::NoEstablishedConnection)?;
                                tokio::io::copy_bidirectional(&mut local, &mut remote).await?;
                                Ok::<(), idevice::IdeviceError>(())
                            }
                            .await;
                            if let Err(error) = result {
                                tracing::debug!(%error, %serial, "iOS Runner forwarded connection closed");
                            }
                        });
                    }
                    _ = forwards.join_next(), if !forwards.is_empty() => {
                        // Reap completed forwards while accepting new clients.
                    }
                }
            }
            forwards.abort_all();
            while forwards.join_next().await.is_some() {}
        });

        let runner_provider: Arc<dyn IdeviceProvider> = provider;
        let runner_serial = serial_owned.clone();
        let runner = self.runtime().spawn(async move {
            let service = XCUITestService::new(runner_provider);
            let mut listener = HostXCTestListener;
            if let Err(error) = service.run(config, &mut listener, None).await {
                tracing::warn!(%error, serial = %runner_serial, "iOS XCTest Runner exited");
            }
        });

        let mut metrics_error = None;
        let readiness_deadline = Instant::now() + Duration::from_secs(15);
        let metrics = loop {
            match query_runner_metrics(&endpoint, Some(&auth_token)) {
                Ok(metrics) => break Some(metrics),
                Err(error) => {
                    metrics_error = Some(error);
                    let now = Instant::now();
                    if now >= readiness_deadline {
                        break None;
                    }
                    std::thread::sleep(Duration::from_millis(250).min(readiness_deadline - now));
                }
            }
        };
        let tasks = RunnerTasks {
            runner,
            bridge,
            bridge_shutdown: Some(bridge_shutdown),
            device_lease,
        };
        let Some(metrics) = metrics else {
            let error = metrics_error
                .unwrap_or_else(|| DeviceError::msg("iOS Runner did not become ready"));
            self.stop_runner_tasks(tasks);
            return Err(error);
        };
        let attachment = IosAttachment {
            endpoint,
            metrics,
            backend: ios_transport_backend(&version),
            auth_token: Some(auth_token),
        };
        self.sessions.lock().insert(
            serial_owned,
            RunnerSession {
                attachment: attachment.clone(),
                tasks,
            },
        );
        Ok(attachment)
    }

    fn stop_runner_tasks(&self, tasks: RunnerTasks) {
        let runtime_handle = self.runtime().handle().clone();
        let shutdown = std::thread::spawn(move || runtime_handle.block_on(tasks.shutdown()));
        if shutdown.join().is_err() {
            tracing::error!("iOS Runner task shutdown thread panicked");
        }
    }
}

fn acquire_runner_session_lease(serial: &str) -> Result<std::fs::File, DeviceError> {
    let root = runner_session_lease_root()?;
    acquire_runner_session_lease_at(&root, serial)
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
            DeviceError::msg(format!(
                "another agent-mobile process already owns iOS device {serial}"
            ))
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
        if let Some(runtime) = self.runtime.take() {
            // Runtime::block_on and Runtime::drop both panic when nested in the
            // daemon runtime. A plain thread can wait for all owned tasks and
            // preserve each device lease until forwarding has fully stopped.
            let shutdown = std::thread::spawn(move || {
                runtime.block_on(async {
                    for session in sessions {
                        session.tasks.shutdown().await;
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
        // Video and command paths may attach concurrently on first use. Keep
        // lifecycle ownership singular so a losing startup cannot leak a
        // second XCTest session and port-forward task.
        let _start_guard = self.session_start.lock();
        let mut sessions = self.sessions.lock();
        let live_attachment = sessions
            .get(serial)
            .filter(|session| !session.tasks.is_finished())
            .map(|session| session.attachment.clone());
        if let Some(mut attachment) = live_attachment {
            drop(sessions);
            // Rotation can change both the XCTest coordinate space and the
            // encoder dimensions while the long-lived session stays healthy.
            match query_runner_metrics(&attachment.endpoint, attachment.auth_token.as_deref()) {
                Ok(metrics) => {
                    attachment.metrics = metrics;
                    if let Some(session) = self.sessions.lock().get_mut(serial) {
                        if session.attachment.endpoint == attachment.endpoint {
                            session.attachment.metrics = attachment.metrics;
                        }
                    }
                    return Ok(attachment);
                }
                Err(health_error) => {
                    tracing::warn!(
                        error = %health_error,
                        %serial,
                        "iOS Runner health check failed; recycling session"
                    );
                    if let Some(stale) = self.sessions.lock().remove(serial) {
                        self.stop_runner_session(stale);
                    }
                    return self.start_runner_session(serial).map_err(|restart_error| {
                        DeviceError::msg(format!(
                            "iOS Runner health check failed ({health_error}); restart failed: {restart_error}"
                        ))
                    });
                }
            }
        }
        if let Some(stale) = sessions.remove(serial) {
            drop(sessions);
            self.stop_runner_session(stale);
        } else {
            drop(sessions);
        }
        self.start_runner_session(serial)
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

struct HostXCTestListener;
impl XCUITestListener for HostXCTestListener {}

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

async fn product_version(provider: &dyn IdeviceProvider) -> Result<String, DeviceError> {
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

async fn require_developer_mode(provider: &dyn IdeviceProvider) -> Result<(), DeviceError> {
    let Ok(mut amfi) = AmfiClient::connect(provider).await else {
        // Older supported iOS versions do not expose this query. XCTest launch
        // remains the authoritative check there.
        return Ok(());
    };
    match amfi.get_developer_mode_status().await {
        Ok(false) => Err(DeviceError::msg(
            "iOS Developer Mode is disabled; enable it in Settings > Privacy & Security",
        )),
        Ok(true) | Err(_) => Ok(()),
    }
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

fn effective_runner_profile_expiry(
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
    let proxy = tokio::time::timeout(PROBE_TIMEOUT, CoreDeviceProxy::connect(provider))
        .await
        .map_err(|_| DeviceError::msg("CoreDevice tunnel handshake timed out"))?
        .map_err(idevice_error)?;
    let rsd_port = proxy.tunnel_info().server_rsd_port;
    let adapter = proxy.create_software_tunnel().map_err(idevice_error)?;
    let mut handle = adapter.to_async_handle();
    let rsd_stream = tokio::time::timeout(PROBE_TIMEOUT, handle.connect_to_service_port(rsd_port))
        .await
        .map_err(|_| DeviceError::msg("RSD service connection timed out"))?
        .map_err(idevice_error)?;
    let handshake = tokio::time::timeout(PROBE_TIMEOUT, RsdHandshake::new(rsd_stream))
        .await
        .map_err(|_| DeviceError::msg("RSD handshake timed out"))?
        .map_err(idevice_error)?;
    if handshake.services.is_empty() {
        return Err(DeviceError::msg(
            "RSD handshake did not advertise any device services",
        ));
    }
    Ok(())
}

fn provisioning_profile_info(profile: &[u8]) -> Option<(String, String, SystemTime)> {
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

fn runner_port() -> Result<u16, DeviceError> {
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

    #[test]
    fn stopping_runner_session_waits_for_forwarded_connections_to_drop() {
        struct SlowDrop(Arc<std::sync::atomic::AtomicBool>);

        impl Drop for SlowDrop {
            fn drop(&mut self) {
                std::thread::sleep(Duration::from_millis(150));
                self.0.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }

        let host = IdeviceHostStack::new().unwrap();
        let cleaned = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (bridge_shutdown, bridge_shutdown_rx) = oneshot::channel();
        let child_cleaned = cleaned.clone();
        let bridge = host.runtime().spawn(async move {
            let mut forwards = tokio::task::JoinSet::new();
            forwards.spawn(async move {
                let _drop = SlowDrop(child_cleaned);
                started_tx.send(()).unwrap();
                std::future::pending::<()>().await;
            });
            let _ = bridge_shutdown_rx.await;
            forwards.abort_all();
            while forwards.join_next().await.is_some() {}
        });
        started_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        let runner = host
            .runtime()
            .spawn(async { std::future::pending::<()>().await });
        let lease_root = tempfile::tempdir().unwrap();
        let device_lease =
            acquire_runner_session_lease_at(lease_root.path(), "ios-device-1").unwrap();
        let session = RunnerSession {
            attachment: IosAttachment {
                endpoint: "ws://127.0.0.1:1".into(),
                metrics: IosScreenMetrics {
                    width_pixels: 1,
                    height_pixels: 1,
                    scale: 1.0,
                },
                backend: IosTransportBackend::LocalMock,
                auth_token: None,
            },
            tasks: RunnerTasks {
                runner,
                bridge,
                bridge_shutdown: Some(bridge_shutdown),
                device_lease,
            },
        };

        host.stop_runner_session(session);

        assert!(
            cleaned.load(std::sync::atomic::Ordering::SeqCst),
            "forwarded connections outlived the released Runner session"
        );
    }

    #[test]
    fn failed_health_check_evicts_the_live_session_before_restart() {
        let host = IdeviceHostStack::new().unwrap();
        let serial = "ios-health-check-nonexistent";
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("ws://{}", listener.local_addr().unwrap());
        drop(listener);
        let (bridge_shutdown, bridge_shutdown_rx) = oneshot::channel();
        let bridge = host.runtime().spawn(async move {
            let _ = bridge_shutdown_rx.await;
        });
        let runner = host
            .runtime()
            .spawn(async { std::future::pending::<()>().await });
        let lease_root = tempfile::tempdir().unwrap();
        let device_lease = acquire_runner_session_lease_at(lease_root.path(), serial).unwrap();
        host.sessions.lock().insert(
            serial.into(),
            RunnerSession {
                attachment: IosAttachment {
                    endpoint,
                    metrics: IosScreenMetrics {
                        width_pixels: 1179,
                        height_pixels: 2556,
                        scale: 3.0,
                    },
                    backend: IosTransportBackend::LocalMock,
                    auth_token: None,
                },
                tasks: RunnerTasks {
                    runner,
                    bridge,
                    bridge_shutdown: Some(bridge_shutdown),
                    device_lease,
                },
            },
        );

        assert!(host.attach(serial).is_err());

        assert!(
            !host.sessions.lock().contains_key(serial),
            "an unreachable nominally running Runner session was retained"
        );
    }
}
