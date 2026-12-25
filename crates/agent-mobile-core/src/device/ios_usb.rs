//! A real iPhone on USB, as a session of the Runner needs it.

use super::ios_host::{
    developer_mode_is_off, effective_runner_profile_expiry, ios_transport_backend, product_version,
    provisioning_profile_info, runner_ids_from_env, runner_port,
};
use super::ios_session::{
    LeftFront, OwnTask, PhoneStream, RunnerError, RunnerPhone, RunnerProcesses,
};
use super::IosTransportBackend;
use crate::ios_runner::{runner_bundle_ids, RunnerBundleIds, DEFAULT_RUNNER_BUNDLE_PREFIX};
use async_trait::async_trait;
use idevice::core_device::AppServiceClient;
use idevice::core_device_proxy::CoreDeviceProxy;
use idevice::dvt::device_info::DeviceInfoClient;
use idevice::dvt::notifications::NotificationsClient;
use idevice::dvt::process_control::ProcessControlClient;
use idevice::dvt::remote_server::RemoteServerClient;
use idevice::dvt::xctest::listener::XCUITestListener;
use idevice::dvt::xctest::{TestConfig, XCUITestService};
use idevice::installation_proxy::InstallationProxyClient;
use idevice::misagent::MisagentClient;
use idevice::provider::{IdeviceProvider, RsdProvider, UsbmuxdProvider};
use idevice::rsd::RsdHandshake;
use idevice::tcp::handle::AdapterHandle;
use idevice::usbmuxd::{UsbmuxdAddr, UsbmuxdConnection};
use idevice::{IdeviceError, IdeviceService, ReadWrite, RsdService};
use parking_lot::Mutex;
use plist::{Dictionary, Value};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tokio::sync::oneshot;
use tokio::time::timeout;

/// Xcode names them after the targets, whatever the bundle ids are.
pub(super) const RUNNER_EXECUTABLE: &str = "AgentMobileRunnerUITests-Runner";
/// Of the app that the Runner is started for.
pub(super) const TARGET_EXECUTABLE: &str = "AgentMobileRunner";
const SIGKILL: u32 = 9;
/// The notice that an app left the front may come a little later than the Runner.
const LATE_NOTICE: Duration = Duration::from_millis(500);

type Apps = AppServiceClient<Box<dyn ReadWrite>>;
type Instruments = RemoteServerClient<Box<dyn ReadWrite>>;

pub(super) struct UsbPhone {
    serial: String,
    /// What `check` found, because there can be several.
    runner: Mutex<Option<RunnerBundleIds>>,
}

impl UsbPhone {
    pub fn new(serial: &str) -> Self {
        Self {
            serial: serial.to_owned(),
            runner: Mutex::default(),
        }
    }

    /// Looked up each time, because the phone gets another number whenever it is plugged in.
    async fn provider(&self) -> Result<UsbmuxdProvider, RunnerError> {
        let find = async {
            let mut mux = UsbmuxdConnection::default().await?;
            let device = mux.get_device(&self.serial).await?;
            let provider = device.to_provider(UsbmuxdAddr::default(), "agent-mobile");
            provider.get_pairing_file().await?;
            Ok::<_, IdeviceError>(provider)
        };
        find.await.map_err(|_| RunnerError::NotConnected)
    }

    async fn backend(provider: &UsbmuxdProvider) -> Result<IosTransportBackend, RunnerError> {
        Ok(ios_transport_backend(&product_version(provider).await?))
    }
}

#[async_trait]
impl RunnerPhone for UsbPhone {
    async fn check(&self) -> Result<IosTransportBackend, RunnerError> {
        let provider = self.provider().await?;
        let backend = Self::backend(&provider).await?;
        if developer_mode_is_off(&provider).await {
            let how = "Developer Mode is disabled; enable it in Settings > Privacy & Security";
            return Err(RunnerError::DoesNotStart(how.into()));
        }
        let runner = InstalledRunner::find(&provider).await?;
        if runner.version < super::RUNNER_VERSION {
            return Err(RunnerError::TooOld {
                found: runner.version,
            });
        }
        if let Some(day) = runner.signature_ended {
            let why = format!("its signature ended on {day}; build and install it again");
            return Err(RunnerError::DoesNotStart(why));
        }
        *self.runner.lock() = Some(runner.ids);
        Ok(backend)
    }

    async fn processes(&self) -> Result<Box<dyn RunnerProcesses>, RunnerError> {
        let provider = self.provider().await?;
        let open = async {
            if Self::backend(&provider).await? == IosTransportBackend::ClassicLockdown {
                let instruments = Instruments::connect(&provider).await.map_err(said)?;
                return Ok(Box::new(instruments) as Box<dyn RunnerProcesses>);
            }
            let (tunnel, stream) = open_service::<Apps>(&provider).await.map_err(said)?;
            let apps = Apps::new(stream).await.map_err(said)?;
            Ok(Box::new(AppProcesses {
                apps,
                _tunnel: tunnel,
            }) as Box<dyn RunnerProcesses>)
        };
        open.await
    }

    async fn watch_front(&self) -> Option<LeftFront> {
        let provider = self.provider().await.ok()?;
        let (tunnel, instruments) = match Self::backend(&provider).await.ok()? {
            IosTransportBackend::ClassicLockdown => {
                (None, Instruments::connect(&provider).await.ok()?)
            }
            _ => {
                let (tunnel, stream) = open_service::<Instruments>(&provider).await.ok()?;
                (Some(tunnel), Instruments::new(stream))
            }
        };
        let (listening, listens) = oneshot::channel();
        let (left, front) = oneshot::channel();
        let watch = OwnTask::new(async move {
            let _tunnel = tunnel;
            if let Some(pid) = first_to_leave(instruments, listening).await {
                let _ = left.send(pid);
            }
        });
        listens.await.ok()?;
        Some(Box::pin(async move {
            let _watch = watch;
            timeout(LATE_NOTICE, front).await.ok()?.ok()
        }))
    }

    async fn run(&self, token: &str) -> RunnerError {
        match self.run_test(token).await {
            Ok(()) => RunnerError::DoesNotStart("it ended by itself".into()),
            Err(error) => error,
        }
    }

    async fn connect(&self) -> std::io::Result<Box<dyn PhoneStream>> {
        let provider = self.provider().await.map_err(std::io::Error::other)?;
        let port = runner_port().map_err(std::io::Error::other)?;
        let device = provider
            .connect(port)
            .await
            .map_err(std::io::Error::other)?;
        let socket = device
            .get_socket()
            .ok_or(std::io::ErrorKind::NotConnected)?;
        Ok(Box::new(socket))
    }
}

impl UsbPhone {
    async fn run_test(&self, token: &str) -> Result<(), RunnerError> {
        let provider = self.provider().await?;
        let found = self.runner.lock().clone();
        let runner = found.ok_or(RunnerError::NotInstalled)?;
        let target_bundle_id = runner.target_app;
        let mut installation = InstallationProxyClient::connect(&provider)
            .await
            .map_err(said)?;
        let mut config = TestConfig::from_installation_proxy(
            &mut installation,
            &runner.runner_app,
            Some(&target_bundle_id),
        )
        .await
        .map_err(said)?;
        let mut runner_env = config.runner_env.take().unwrap_or_default();
        runner_env.insert(
            "AGENT_MOBILE_RUNNER_PORT".into(),
            runner_port()?.to_string().into(),
        );
        runner_env.insert("AGENT_MOBILE_RUNNER_TOKEN".into(), token.into());
        config.runner_env = Some(runner_env);
        let ended = XCUITestService::new(Arc::new(provider))
            .run(config, &mut Listener, None)
            .await;
        ended.map_err(|error| RunnerError::DoesNotStart(plain_reason(&error.to_string())))
    }
}

struct Listener;
impl XCUITestListener for Listener {}

/// Its own, because nothing else can be shared: the one for mirroring ends whenever the capture starts, and the one
/// that carries the test is private to idevice.
pub(super) async fn open_tunnel(
    provider: &dyn IdeviceProvider,
) -> Result<(AdapterHandle, RsdHandshake), IdeviceError> {
    let proxy = CoreDeviceProxy::connect(provider).await?;
    let rsd_port = proxy.tunnel_info().server_rsd_port;
    let mut handle = proxy.create_software_tunnel()?.to_async_handle();
    let rsd_stream = handle.connect_to_service_port(rsd_port).await?;
    let services = RsdHandshake::new(rsd_stream).await?;
    Ok((handle, services))
}

async fn open_service<S: RsdService>(
    provider: &UsbmuxdProvider,
) -> Result<(AdapterHandle, Box<dyn ReadWrite>), IdeviceError> {
    let (mut tunnel, services) = open_tunnel(provider).await?;
    let service = services
        .services
        .get(&*S::rsd_service_name())
        .ok_or(IdeviceError::ServiceNotFound)?;
    let stream = tunnel.connect_to_service_port(service.port).await?;
    Ok((tunnel, stream))
}

/// Of iOS 17 and later.
struct AppProcesses {
    apps: Apps,
    _tunnel: AdapterHandle,
}

#[async_trait]
impl RunnerProcesses for AppProcesses {
    async fn list(&mut self) -> Result<Vec<u32>, RunnerError> {
        let all = self.apps.list_processes().await.map_err(said)?;
        let is_runner = |url: &str| url.rsplit('/').next() == Some(RUNNER_EXECUTABLE);
        let runners = all.iter().filter(|process| {
            process
                .executable_url
                .as_ref()
                .is_some_and(|url| is_runner(&url.relative))
        });
        Ok(runners.map(|process| process.pid).collect())
    }

    async fn kill(&mut self, pid: u32) -> Result<(), RunnerError> {
        self.apps
            .send_signal(pid, SIGKILL)
            .await
            .map(drop)
            .map_err(said)
    }
}

/// Of the systems before iOS 17.
#[async_trait]
impl RunnerProcesses for Instruments {
    async fn list(&mut self) -> Result<Vec<u32>, RunnerError> {
        let mut info = DeviceInfoClient::new(self).await.map_err(said)?;
        let all = info.running_processes().await.map_err(said)?;
        let runners = all
            .iter()
            .filter(|process| process.name == RUNNER_EXECUTABLE);
        Ok(runners.map(|process| process.pid).collect())
    }

    async fn kill(&mut self, pid: u32) -> Result<(), RunnerError> {
        let mut control = ProcessControlClient::new(self).await.map_err(said)?;
        control.kill_app(pid.into()).await.map_err(said)
    }
}

/// The app that goes to the background while the Runner comes. On the home screen there is none.
async fn first_to_leave(
    mut instruments: Instruments,
    listening: oneshot::Sender<()>,
) -> Option<u32> {
    let mut notices = NotificationsClient::new(&mut instruments).await.ok()?;
    notices.start_notifications().await.ok()?;
    listening.send(()).ok()?;
    loop {
        let notice = notices.get_notification().await.ok()?;
        let went_back = notice
            .state_description
            .to_lowercase()
            .contains("background");
        // A name, or since iOS 27 the path of the app.
        let is_runner = notice.exec_name.contains(RUNNER_EXECUTABLE);
        if went_back && notice.pid != 0 && !is_runner {
            return Some(notice.pid);
        }
    }
}

struct InstalledRunner {
    ids: RunnerBundleIds,
    version: u32,
    /// The day, if the phone would refuse to start one of the two apps. Unknown counts as good: the start tells.
    signature_ended: Option<String>,
}

/// The app, the day it ends, and the same as a time.
type Profile = (String, String, SystemTime);

impl InstalledRunner {
    async fn find(provider: &UsbmuxdProvider) -> Result<Self, RunnerError> {
        let wanted = runner_ids_from_env()?;
        let mut installation = InstallationProxyClient::connect(provider)
            .await
            .map_err(said)?;
        let attributes = [
            "CFBundleIdentifier",
            "CFBundleExecutable",
            "CFBundleVersion",
        ];
        let mut options = Dictionary::new();
        options.insert("ApplicationType".into(), "User".into());
        options.insert(
            "ReturnAttributes".into(),
            Value::Array(attributes.map(Value::from).to_vec()),
        );
        let apps = installation
            .browse(Some(options.into()))
            .await
            .map_err(said)?;
        let profiles = profiles(provider).await.unwrap_or_default();
        Self::among(&apps, wanted, &profiles, SystemTime::now()).ok_or(RunnerError::NotInstalled)
    }

    /// Everybody signs with bundle ids of their own, and only the command line tool is told which. Both apps have
    /// to be there, and the one that hosts the test carries the version. An old one of another account may be left.
    fn among(
        apps: &[Value],
        wanted: Option<RunnerBundleIds>,
        profiles: &[Profile],
        now: SystemTime,
    ) -> Option<Self> {
        let text =
            |app: &Value, key: &str| Some(app.as_dictionary()?.get(key)?.as_string()?.to_owned());
        let version_of = |id: &str| {
            let host = apps
                .iter()
                .find(|app| text(app, "CFBundleIdentifier").as_deref() == Some(id))?;
            Some(
                text(host, "CFBundleVersion")
                    .and_then(|version| version.parse().ok())
                    .unwrap_or(1),
            )
        };
        let is_there = |id: &str| version_of(id).is_some();
        let complete = |ids: RunnerBundleIds| {
            let version = version_of(&ids.target_app)?;
            is_there(&ids.runner_app).then(|| Self {
                version,
                signature_ended: signature_ended(profiles, &ids, now),
                ids,
            })
        };
        if let Some(wanted) = wanted {
            return complete(wanted);
        }
        let ours = runner_bundle_ids(DEFAULT_RUNNER_BUNDLE_PREFIX).ok();
        let others = apps
            .iter()
            .filter(|app| text(app, "CFBundleExecutable").as_deref() == Some(RUNNER_EXECUTABLE))
            .filter_map(|app| ids_beside(&text(app, "CFBundleIdentifier")?));
        ours.into_iter()
            .chain(others)
            .filter_map(complete)
            .max_by_key(|runner| (runner.is_good(), runner.version))
    }

    fn is_good(&self) -> bool {
        self.version >= super::RUNNER_VERSION && self.signature_ended.is_none()
    }
}

/// The ids of the Runner that this app belongs to. Tools that sign it again, like Sideloadly, put the team behind the
/// id of each app when the account is a free one.
fn ids_beside(runner_app: &str) -> Option<RunnerBundleIds> {
    const END: &str = ".runner.tests.xctrunner";
    if let Some(prefix) = runner_app.strip_suffix(END) {
        return runner_bundle_ids(prefix).ok();
    }
    let (id, team) = runner_app.rsplit_once('.')?;
    let ids = runner_bundle_ids(id.strip_suffix(END)?).ok()?;
    is_team(team).then(|| RunnerBundleIds {
        target_app: format!("{}.{team}", ids.target_app),
        runner_app: runner_app.to_owned(),
        ..ids
    })
}

fn is_team(text: &str) -> bool {
    text.len() == 10
        && text
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
}

async fn profiles(provider: &UsbmuxdProvider) -> Result<Vec<Profile>, IdeviceError> {
    let all = MisagentClient::connect(provider).await?.copy_all().await?;
    Ok(all
        .iter()
        .filter_map(|profile| provisioning_profile_info(profile))
        .collect())
}

fn signature_ended(profiles: &[Profile], ids: &RunnerBundleIds, now: SystemTime) -> Option<String> {
    let (day, expiry) =
        effective_runner_profile_expiry(profiles, &[&ids.runner_app, &ids.target_app])?;
    (expiry <= now).then(|| day.split('T').next().unwrap_or(&day).to_owned())
}

fn said(error: IdeviceError) -> RunnerError {
    RunnerError::Failed(format!("the iPhone answered: {error}"))
}

/// iOS explains a refused start in words for programmers.
fn plain_reason(said: &str) -> String {
    const KNOWN: [(&[&str], &str); 3] = [
        (
            &["code signature", "explicitly trusted", "not trusted"],
            "iOS does not accept its signature. Either it has ended, then build and install it again. Or this \
             iPhone does not trust the account yet, then allow it in Settings > General > VPN & Device Management",
        ),
        (&["unlocked", "is locked", "device locked"], "the iPhone is locked; unlock it and try again"),
        (
            &["automation mode", "ui automation"],
            "the iPhone does not allow it; turn on Settings > Developer > Enable UI Automation",
        ),
    ];
    let lower = said.to_lowercase();
    let known = KNOWN
        .iter()
        .find(|(words, _)| words.iter().any(|word| lower.contains(word)));
    known.map_or_else(|| said.to_owned(), |(_, plain)| (*plain).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, executable: &str, version: &str) -> Value {
        let mut app = Dictionary::new();
        app.insert("CFBundleIdentifier".into(), id.into());
        app.insert("CFBundleExecutable".into(), executable.into());
        app.insert("CFBundleVersion".into(), version.into());
        app.into()
    }

    fn signed_by(prefix: &str, version: &str) -> Vec<Value> {
        vec![
            app(&format!("{prefix}.runner"), TARGET_EXECUTABLE, version),
            app(
                &format!("{prefix}.runner.tests.xctrunner"),
                RUNNER_EXECUTABLE,
                "1",
            ),
        ]
    }

    const NOW: Duration = Duration::from_secs(1_000_000);

    fn among(apps: &[Value], wanted: Option<RunnerBundleIds>) -> Option<InstalledRunner> {
        InstalledRunner::among(apps, wanted, &[], SystemTime::UNIX_EPOCH + NOW)
    }

    /// Both apps of one account, with a signature that ends so long after now.
    fn profiles_of(prefix: &str, day: &str, seconds: i64) -> [Profile; 2] {
        let ends = SystemTime::UNIX_EPOCH
            + Duration::from_secs(1_000_000_u64.saturating_add_signed(seconds));
        [".runner", ".runner.tests.xctrunner"].map(|app| {
            (
                format!("TEAM.{prefix}{app}"),
                format!("{day}T10:00:00Z"),
                ends,
            )
        })
    }

    #[test]
    fn a_runner_is_found_under_the_bundle_ids_of_any_account() {
        let mut apps = vec![app("com.example.notes", "Notes", "7")];
        apps.extend(signed_by("org.example.mine", "2"));
        let found = among(&apps, None).unwrap();
        assert_eq!(
            found.ids.runner_app,
            "org.example.mine.runner.tests.xctrunner"
        );
        assert_eq!(found.ids.target_app, "org.example.mine.runner");
        assert_eq!(found.version, 2);
    }

    /// As Sideloadly leaves them with a free account.
    fn signed_again(prefix: &str, team: &str, version: &str) -> Vec<Value> {
        vec![
            app(
                &format!("{prefix}.runner.{team}"),
                TARGET_EXECUTABLE,
                version,
            ),
            app(
                &format!("{prefix}.runner.tests.xctrunner.{team}"),
                RUNNER_EXECUTABLE,
                "1",
            ),
        ]
    }

    #[test]
    fn a_runner_is_found_with_the_team_behind_its_ids() {
        let apps = signed_again("org.example.mine", "ABCDE12345", "3");
        let found = among(&apps, None).unwrap();
        assert_eq!(
            found.ids.runner_app,
            "org.example.mine.runner.tests.xctrunner.ABCDE12345"
        );
        assert_eq!(found.ids.target_app, "org.example.mine.runner.ABCDE12345");
        assert_eq!(found.version, 3);
    }

    #[test]
    fn the_two_apps_of_a_runner_have_the_same_team_behind_their_ids() {
        let plain = signed_by("org.example.mine", "3");
        let again = signed_again("org.example.mine", "ABCDE12345", "3");
        let other = signed_again("org.example.mine", "ZYXWV98765", "3");
        for host in [&plain[0], &other[0]] {
            assert!(among(&[host.clone(), again[1].clone()], None).is_none());
        }
        let no_team = signed_again("org.example.mine", "copy", "3");
        assert!(among(&no_team, None).is_none());
    }

    #[test]
    fn a_signature_with_the_team_behind_the_ids_ends_too() {
        let apps = signed_again("org.example.mine", "ABCDE12345", "3");
        let day = "2026-01-02";
        let ended = SystemTime::UNIX_EPOCH + NOW - Duration::from_secs(1);
        let profiles = [".runner", ".runner.tests.xctrunner"].map(|app| {
            let id = format!("ABCDE12345.org.example.mine{app}.ABCDE12345");
            (id, format!("{day}T10:00:00Z"), ended)
        });
        let now = SystemTime::UNIX_EPOCH + NOW;
        let found = InstalledRunner::among(&apps, None, &profiles, now).unwrap();
        assert_eq!(found.signature_ended.as_deref(), Some(day));
    }

    #[test]
    fn the_version_is_the_one_of_the_app_that_hosts_the_test() {
        let found = among(&signed_by("org.example.mine", "1"), None).unwrap();
        assert_eq!(found.version, 1);
    }

    #[test]
    fn a_runner_that_was_asked_for_is_the_only_one_that_counts() {
        let apps = signed_by("org.example.mine", "2");
        assert!(among(&apps, runner_bundle_ids("org.example.other").ok()).is_none());
        assert!(among(&apps, runner_bundle_ids("org.example.mine").ok()).is_some());
    }

    #[test]
    fn a_runner_that_is_good_enough_counts_more_than_an_old_one_of_another_account() {
        for (old, new) in [
            ("org.example.before", "org.example.mine"),
            (DEFAULT_RUNNER_BUNDLE_PREFIX, "org.example.mine"),
            ("org.example.mine", DEFAULT_RUNNER_BUNDLE_PREFIX),
        ] {
            let needed = super::super::RUNNER_VERSION;
            let mut apps = signed_by(old, &(needed - 1).to_string());
            apps.extend(signed_by(new, &needed.to_string()));
            let found = among(&apps, None).unwrap();
            assert_eq!(found.ids.target_app, format!("{new}.runner"));
            assert_eq!(found.version, needed);
        }
    }

    #[test]
    fn a_signature_that_has_ended_makes_room_for_another_runner() {
        let needed = super::super::RUNNER_VERSION.to_string();
        let mut apps = signed_by("org.example.ended", &needed);
        apps.extend(signed_by("org.example.mine", &needed));
        apps.extend(signed_by("org.example.ended.too", &needed));
        let profiles = [
            profiles_of("org.example.ended", "2026-01-02", -1),
            profiles_of("org.example.mine", "2026-02-03", 60),
            profiles_of("org.example.ended.too", "2026-01-02", 0),
        ]
        .concat();
        let now = SystemTime::UNIX_EPOCH + NOW;
        let found = InstalledRunner::among(&apps, None, &profiles, now).unwrap();
        assert_eq!(found.ids.target_app, "org.example.mine.runner");
        assert_eq!(found.signature_ended, None);

        let alone = &apps[..2];
        let found = InstalledRunner::among(alone, None, &profiles, now).unwrap();
        assert_eq!(found.signature_ended.as_deref(), Some("2026-01-02"));
    }

    #[test]
    fn when_no_runner_is_good_enough_the_newest_one_says_why() {
        let mut apps = signed_by("org.example.new", "2");
        apps.extend(signed_by("org.example.old", "1"));
        let profiles = profiles_of("org.example.new", "2026-01-02", -1);
        let now = SystemTime::UNIX_EPOCH + NOW;
        let found = InstalledRunner::among(&apps, None, &profiles, now).unwrap();
        assert_eq!(found.version, 2);
        assert!(found.signature_ended.is_some());
    }

    #[test]
    fn half_a_runner_is_not_installed() {
        for one in signed_by("org.example.mine", "2") {
            assert!(among(&[one], None).is_none());
        }
        assert!(among(&[], None).is_none());
    }

    #[test]
    fn a_refused_start_is_explained_in_plain_words() {
        let refused =
            "Unable to launch org.example because it has an invalid code signature, inadequate \
                       entitlements or its profile has not been explicitly trusted by the user.";
        assert!(plain_reason(refused).contains("VPN & Device Management"));
        let locked = "Unable to launch because the device was not, or could not be, unlocked.";
        assert!(plain_reason(locked).contains("unlock it"));
        assert_eq!(plain_reason("something new"), "something new");
    }
}
