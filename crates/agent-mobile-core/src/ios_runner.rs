//! Build orchestration for the owned XCTest Runner.

use anyhow::{anyhow, Context};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const DEFAULT_RUNNER_PROJECT: &str = "ios/AgentMobileRunner/AgentMobileRunner.xcodeproj";
pub const DEFAULT_RUNNER_SCHEME: &str = "AgentMobileRunnerUITests";
pub const DEFAULT_DERIVED_DATA: &str = "target/ios-runner";
pub const DEFAULT_RUNNER_BUNDLE_PREFIX: &str = "com.francize.agent-mobile";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunnerBundleIds {
    pub target_app: String,
    pub test_bundle: String,
    pub runner_app: String,
}

#[derive(Debug, Clone, Default)]
pub struct RunnerBuildOptions {
    pub project: Option<PathBuf>,
    pub scheme: Option<String>,
    pub derived_data: Option<PathBuf>,
    pub team_id: Option<String>,
    pub signing_identity: Option<String>,
    pub provisioning_profile: Option<PathBuf>,
    pub p12_path: Option<PathBuf>,
    pub p12_password_env: Option<String>,
    pub dry_run: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunnerSigningMode {
    Automatic,
    Manual,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunnerBuildPlan {
    pub command: Vec<String>,
    pub project: String,
    pub scheme: String,
    pub derived_data: String,
    pub bundle_ids: RunnerBundleIds,
    pub signing: Value,
}

pub(crate) fn runner_bundle_ids(prefix: &str) -> anyhow::Result<RunnerBundleIds> {
    let valid_segments = prefix.split('.').collect::<Vec<_>>();
    if prefix.trim() != prefix
        || valid_segments.len() < 2
        || valid_segments.iter().any(|segment| {
            segment.is_empty()
                || !segment
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
    {
        return Err(anyhow!(
            "iOS bundle ID prefix must be a reverse-DNS identifier without wildcards"
        ));
    }
    let ids = RunnerBundleIds {
        target_app: format!("{prefix}.runner"),
        test_bundle: format!("{prefix}.runner.tests"),
        runner_app: format!("{prefix}.runner.tests.xctrunner"),
    };
    if ids.runner_app.len() > 255 {
        return Err(anyhow!("iOS bundle IDs must not exceed 255 characters"));
    }
    Ok(ids)
}

pub(crate) fn configured_runner_bundle_ids() -> anyhow::Result<RunnerBundleIds> {
    let prefix = std::env::var("AGENT_MOBILE_IOS_BUNDLE_ID_PREFIX")
        .unwrap_or_else(|_| DEFAULT_RUNNER_BUNDLE_PREFIX.to_string());
    runner_bundle_ids(&prefix)
}

pub fn runner_build_plan(options: &RunnerBuildOptions) -> anyhow::Result<RunnerBuildPlan> {
    let project = options
        .project
        .clone()
        .unwrap_or_else(|| PathBuf::from(DEFAULT_RUNNER_PROJECT));
    let scheme = options
        .scheme
        .clone()
        .unwrap_or_else(|| DEFAULT_RUNNER_SCHEME.into());
    let derived_data = options
        .derived_data
        .clone()
        .unwrap_or_else(|| PathBuf::from(DEFAULT_DERIVED_DATA));
    let bundle_ids = configured_runner_bundle_ids()?;
    let manual = options.provisioning_profile.is_some()
        || options.p12_path.is_some()
        || options.signing_identity.is_some();
    if manual && (options.provisioning_profile.is_none() || options.p12_path.is_none()) {
        return Err(anyhow!(
            "manual signing requires both --p12 and --provisioning-profile"
        ));
    }
    if manual && options.signing_identity.is_none() {
        return Err(anyhow!("manual signing requires --signing-identity"));
    }

    let mut command = vec![
        "xcodebuild".into(),
        "-project".into(),
        project.display().to_string(),
        "-scheme".into(),
        scheme.clone(),
        "-destination".into(),
        "generic/platform=iOS".into(),
        "-derivedDataPath".into(),
        derived_data.display().to_string(),
        format!(
            "AGENT_MOBILE_RUNNER_HOST_BUNDLE_ID={}",
            bundle_ids.target_app
        ),
        format!(
            "AGENT_MOBILE_RUNNER_TEST_BUNDLE_ID={}",
            bundle_ids.test_bundle
        ),
    ];
    let signing = if manual {
        command.push("CODE_SIGN_STYLE=Manual".into());
        if let Some(team_id) = &options.team_id {
            command.push(format!("DEVELOPMENT_TEAM={team_id}"));
        }
        if let Some(identity) = &options.signing_identity {
            command.push(format!("CODE_SIGN_IDENTITY={identity}"));
        }
        json!({
            "mode": RunnerSigningMode::Manual,
            "team_id": options.team_id,
            "identity": options.signing_identity,
            "p12": options.p12_path,
            "provisioning_profile": options.provisioning_profile,
            "p12_password_env": options.p12_password_env,
        })
    } else {
        command.push("CODE_SIGN_STYLE=Automatic".into());
        if let Some(team_id) = &options.team_id {
            command.push(format!("DEVELOPMENT_TEAM={team_id}"));
        }
        command.push("-allowProvisioningUpdates".into());
        json!({
            "mode": RunnerSigningMode::Automatic,
            "team_id": options.team_id,
        })
    };
    command.push("build-for-testing".into());
    Ok(RunnerBuildPlan {
        command,
        project: project.display().to_string(),
        scheme,
        derived_data: derived_data.display().to_string(),
        bundle_ids,
        signing,
    })
}

pub fn build_runner(options: &RunnerBuildOptions) -> anyhow::Result<Value> {
    let plan = runner_build_plan(options)?;
    if options.dry_run {
        return serde_json::to_value(plan).context("serialize iOS Runner build plan");
    }
    let project = Path::new(&plan.project);
    if !project.exists() {
        return Err(anyhow!(
            "iOS Runner project not found at {}; run from the agent-mobile repository root or pass --project",
            project.display()
        ));
    }

    let manual_context = if options.p12_path.is_some() {
        Some(ManualSigningContext::prepare(options, &plan.bundle_ids)?)
    } else {
        None
    };
    let mut command = plan.command.clone();
    if let Some(context) = &manual_context {
        command.insert(
            command.len() - 1,
            format!("PROVISIONING_PROFILE={}", context.profile_uuid),
        );
        command.insert(
            command.len() - 1,
            format!(
                "OTHER_CODE_SIGN_FLAGS=--keychain {}",
                context.keychain.display()
            ),
        );
        command.insert(
            command.len() - 1,
            format!("CODE_SIGN_KEYCHAIN={}", context.keychain.display()),
        );
    }
    let status = Command::new(&command[0])
        .args(&command[1..])
        .status()
        .context("run xcodebuild; install full Xcode and select it with xcode-select")?;
    drop(manual_context);
    if !status.success() {
        return Err(anyhow!("xcodebuild failed with status {status}"));
    }
    let runner_path = find_runner(Path::new(&plan.derived_data)).ok_or_else(|| {
        anyhow!(
            "xcodebuild succeeded but no .xctrunner was found under {}",
            plan.derived_data
        )
    })?;
    let target_app_path = runner_target_app_path(&runner_path).ok_or_else(|| {
        anyhow!(
            "xcodebuild produced {} but the sibling target host app was not found",
            runner_path.display()
        )
    })?;
    Ok(json!({
        "command": command,
        "project": plan.project,
        "scheme": plan.scheme,
        "derived_data": plan.derived_data,
        "bundle_ids": plan.bundle_ids,
        "signing": plan.signing,
        "runner_path": runner_path,
        "target_app_path": target_app_path,
    }))
}

struct ManualSigningContext {
    root: PathBuf,
    keychain: PathBuf,
    keychain_password: String,
    installed_profile_path: Option<PathBuf>,
    profile_uuid: String,
    _profile_lease: Option<std::fs::File>,
}

impl ManualSigningContext {
    fn prepare(options: &RunnerBuildOptions, bundle_ids: &RunnerBundleIds) -> anyhow::Result<Self> {
        let p12 = options
            .p12_path
            .as_ref()
            .context("manual signing requires --p12")?;
        let profile = options
            .provisioning_profile
            .as_ref()
            .context("manual signing requires --provisioning-profile")?;
        let password_env = options
            .p12_password_env
            .as_deref()
            .unwrap_or("AGENT_MOBILE_P12_PASSWORD");
        let p12_password = std::env::var(password_env)
            .with_context(|| format!("manual signing requires {password_env}"))?;
        let temp = tempfile::tempdir().context("create signing temp directory")?;
        // Persist the directory until Drop; the explicit paths are removed there.
        let root = temp.keep();
        let keychain = root.join("agent-mobile.keychain-db");
        let keychain_password = uuid::Uuid::new_v4().to_string();
        // Construct the cleanup guard before the first external command. Every
        // subsequent `?` path then removes partial keychain/profile state.
        let mut context = Self {
            root,
            keychain,
            keychain_password,
            installed_profile_path: None,
            profile_uuid: String::new(),
            _profile_lease: None,
        };
        run_security(&[
            "create-keychain",
            "-p",
            &context.keychain_password,
            context
                .keychain
                .to_str()
                .context("keychain path is not UTF-8")?,
        ])?;
        run_security(&[
            "unlock-keychain",
            "-p",
            &context.keychain_password,
            context
                .keychain
                .to_str()
                .context("keychain path is not UTF-8")?,
        ])?;
        run_security(&[
            "set-keychain-settings",
            "-lut",
            "21600",
            context
                .keychain
                .to_str()
                .context("keychain path is not UTF-8")?,
        ])?;
        run_security(&[
            "import",
            p12.to_str().context("p12 path is not UTF-8")?,
            "-k",
            context
                .keychain
                .to_str()
                .context("keychain path is not UTF-8")?,
            "-P",
            &p12_password,
            "-T",
            "/usr/bin/codesign",
        ])?;
        run_security(&[
            "set-key-partition-list",
            "-S",
            "apple-tool:,apple:,codesign:",
            "-s",
            "-k",
            &context.keychain_password,
            context
                .keychain
                .to_str()
                .context("keychain path is not UTF-8")?,
        ])?;

        let decoded = Command::new("security")
            .args(["cms", "-D", "-i"])
            .arg(profile)
            .output()
            .context("decode provisioning profile")?;
        if !decoded.status.success() {
            return Err(anyhow!(
                "security cms could not decode provisioning profile"
            ));
        }
        let plist: plist::Value =
            plist::from_bytes(&decoded.stdout).context("parse decoded provisioning profile")?;
        let profile_uuid = plist
            .as_dictionary()
            .and_then(|value| value.get("UUID"))
            .and_then(plist::Value::as_string)
            .map(str::to_string)
            .ok_or_else(|| anyhow!("provisioning profile has no UUID"))?;
        let application_identifier = plist
            .as_dictionary()
            .and_then(|value| value.get("Entitlements"))
            .and_then(plist::Value::as_dictionary)
            .and_then(|value| value.get("application-identifier"))
            .and_then(plist::Value::as_string)
            .ok_or_else(|| anyhow!("provisioning profile has no application-identifier"))?;
        if !manual_profile_covers_runner_products(application_identifier, bundle_ids) {
            return Err(anyhow!(
                "manual provisioning profile must be a wildcard covering the Runner host, test bundle, and .xctrunner bundle"
            ));
        }
        let profiles_dir = dirs::home_dir()
            .ok_or_else(|| anyhow!("home directory is unavailable"))?
            .join("Library/MobileDevice/Provisioning Profiles");
        // The system profile filename is shared by UUID across every build
        // process. Hold an OS-backed lease until cleanup so one build cannot
        // remove a profile while another xcodebuild still uses it.
        context._profile_lease = Some(acquire_profile_lease(&profile_uuid)?);
        std::fs::create_dir_all(&profiles_dir)?;
        let profile_path = profiles_dir.join(format!("{profile_uuid}.mobileprovision"));
        context.installed_profile_path = install_profile_if_missing(profile, &profile_path)?;
        context.profile_uuid = profile_uuid;
        Ok(context)
    }
}

fn acquire_profile_lease(profile_uuid: &str) -> anyhow::Result<std::fs::File> {
    use fs2::FileExt;

    let lock_dir = std::env::temp_dir().join("agent-mobile-ios-profile-leases");
    std::fs::create_dir_all(&lock_dir).context("create provisioning profile lease directory")?;
    let digest = hex::encode(profile_uuid.as_bytes());
    let lock_path = lock_dir.join(format!("{digest}.lock"));
    let lease = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .with_context(|| format!("open provisioning profile lease {}", lock_path.display()))?;
    lease
        .lock_exclusive()
        .with_context(|| format!("lock provisioning profile lease {}", lock_path.display()))?;
    Ok(lease)
}

impl Drop for ManualSigningContext {
    fn drop(&mut self) {
        let _ = Command::new("security")
            .args(["delete-keychain"])
            .arg(&self.keychain)
            .status();
        if let Some(profile_path) = &self.installed_profile_path {
            let _ = std::fs::remove_file(profile_path);
        }
        let _ = std::fs::remove_dir(&self.root);
        self.keychain_password.clear();
    }
}

fn run_security(args: &[&str]) -> anyhow::Result<()> {
    let status = Command::new("security")
        .args(args)
        .status()
        .context("run macOS security tool")?;
    if status.success() {
        Ok(())
    } else {
        Err(anyhow!("security command failed with status {status}"))
    }
}

/// Install a profile without ever replacing a user's existing file. The
/// returned path is ownership evidence: only a file created by this invocation
/// is eligible for cleanup by `ManualSigningContext::drop`.
fn install_profile_if_missing(
    source: &Path,
    destination: &Path,
) -> anyhow::Result<Option<PathBuf>> {
    use std::io::Write;

    let contents = std::fs::read(source).context("read provisioning profile")?;
    let mut destination_file = match std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(destination)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => return Ok(None),
        Err(error) => return Err(error).context("create temporary provisioning profile"),
    };
    if let Err(error) = destination_file.write_all(&contents) {
        drop(destination_file);
        let _ = std::fs::remove_file(destination);
        return Err(error).context("write temporary provisioning profile");
    }
    Ok(Some(destination.to_path_buf()))
}

fn manual_profile_covers_runner_products(
    application_identifier: &str,
    bundle_ids: &RunnerBundleIds,
) -> bool {
    [
        &bundle_ids.target_app,
        &bundle_ids.test_bundle,
        &bundle_ids.runner_app,
    ]
    .into_iter()
    .all(|bundle_id| profile_pattern_covers_bundle(application_identifier, bundle_id))
}

fn profile_pattern_covers_bundle(application_identifier: &str, bundle_id: &str) -> bool {
    let pattern = application_identifier
        .split_once('.')
        .map(|(_, pattern)| pattern)
        .unwrap_or(application_identifier);
    if pattern == bundle_id || pattern == "*" {
        return true;
    }
    pattern.strip_suffix(".*").is_some_and(|prefix| {
        bundle_id
            .strip_prefix(prefix)
            .is_some_and(|suffix| suffix.starts_with('.'))
    })
}

fn find_runner(root: &Path) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    collect_runners(root, &mut candidates);
    candidates.into_iter().max_by(|left, right| {
        runner_is_device_product(left)
            .cmp(&runner_is_device_product(right))
            .then_with(|| runner_modified(left).cmp(&runner_modified(right)))
            .then_with(|| left.cmp(right))
    })
}

fn collect_runners(root: &Path, candidates: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.file_type().is_symlink() {
            continue;
        }
        let is_runner_app = path
            .file_name()
            .and_then(|value| value.to_str())
            .is_some_and(|name| name.ends_with("-Runner.app"));
        if is_runner_app || path.extension().and_then(|value| value.to_str()) == Some("xctrunner") {
            candidates.push(path);
            continue;
        }
        if metadata.is_dir() {
            collect_runners(&path, candidates);
        }
    }
}

fn runner_is_device_product(path: &Path) -> bool {
    path.components().any(|component| {
        component
            .as_os_str()
            .to_string_lossy()
            .ends_with("-iphoneos")
    })
}

fn runner_modified(path: &Path) -> std::time::SystemTime {
    std::fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
}

pub(crate) fn runner_target_app_path(runner_path: &Path) -> Option<PathBuf> {
    let parent = runner_path.parent()?;
    let default = parent.join("AgentMobileRunner.app");
    if default.is_dir() {
        return Some(default);
    }
    let name = runner_path.file_name()?.to_str()?;
    let stem = name.strip_suffix("UITests-Runner.app")?;
    let derived = parent.join(format!("{stem}.app"));
    derived.is_dir().then_some(derived)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_xcode_ui_test_runner_application() {
        let root = tempfile::tempdir().unwrap();
        let products = root.path().join("Build/Products/Debug-iphoneos");
        std::fs::create_dir_all(&products).unwrap();
        let runner = products.join("AgentMobileRunnerUITests-Runner.app");
        std::fs::create_dir(&runner).unwrap();
        assert_eq!(find_runner(root.path()), Some(runner));
    }

    #[test]
    fn device_runner_is_preferred_over_stale_simulator_product() {
        let root = tempfile::tempdir().unwrap();
        let simulator = root
            .path()
            .join("Build/Products/Debug-iphonesimulator/AgentMobileRunnerUITests-Runner.app");
        let device = root
            .path()
            .join("Build/Products/Debug-iphoneos/AgentMobileRunnerUITests-Runner.app");
        std::fs::create_dir_all(&simulator).unwrap();
        std::fs::create_dir_all(&device).unwrap();

        assert_eq!(find_runner(root.path()), Some(device));
    }

    #[test]
    fn manual_signing_requires_identity_p12_and_profile_as_one_set() {
        let error = runner_build_plan(&RunnerBuildOptions {
            signing_identity: Some("Apple Development: Example".into()),
            ..RunnerBuildOptions::default()
        })
        .unwrap_err();

        assert!(error
            .to_string()
            .contains("both --p12 and --provisioning-profile"));
    }

    #[test]
    fn one_manual_profile_must_cover_host_and_xctrunner_products() {
        let bundle_ids = runner_bundle_ids(DEFAULT_RUNNER_BUNDLE_PREFIX).unwrap();
        assert!(manual_profile_covers_runner_products(
            "TEAM123.com.francize.agent-mobile.*",
            &bundle_ids,
        ));
        assert!(!manual_profile_covers_runner_products(
            "TEAM123.com.francize.agent-mobile.runner.*",
            &bundle_ids,
        ));
        assert!(!manual_profile_covers_runner_products(
            "TEAM123.com.francize.agent-mobile.runner.tests.xctrunner",
            &bundle_ids,
        ));
    }

    #[test]
    fn locates_target_host_app_next_to_xctrunner() {
        let root = tempfile::tempdir().unwrap();
        let products = root.path().join("Build/Products/Debug-iphoneos");
        let runner = products.join("AgentMobileRunnerUITests-Runner.app");
        let target = products.join("AgentMobileRunner.app");
        std::fs::create_dir_all(&runner).unwrap();
        std::fs::create_dir_all(&target).unwrap();

        assert_eq!(runner_target_app_path(&runner), Some(target));
    }

    #[test]
    fn existing_profile_is_never_overwritten_or_scheduled_for_cleanup() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source.mobileprovision");
        let destination = root.path().join("installed.mobileprovision");
        std::fs::write(&source, b"new profile").unwrap();
        std::fs::write(&destination, b"user profile").unwrap();

        let installed = install_profile_if_missing(&source, &destination).unwrap();

        assert_eq!(installed, None);
        assert_eq!(std::fs::read(&destination).unwrap(), b"user profile");
    }

    #[test]
    fn newly_installed_profile_is_marked_for_cleanup() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source.mobileprovision");
        let destination = root.path().join("installed.mobileprovision");
        std::fs::write(&source, b"profile").unwrap();

        let installed = install_profile_if_missing(&source, &destination).unwrap();

        assert_eq!(installed.as_deref(), Some(destination.as_path()));
        assert_eq!(std::fs::read(&destination).unwrap(), b"profile");
    }

    #[test]
    fn custom_bundle_prefix_drives_every_signed_runner_product() {
        let ids = runner_bundle_ids("com.example.agent-mobile").unwrap();

        assert_eq!(ids.target_app, "com.example.agent-mobile.runner");
        assert_eq!(ids.test_bundle, "com.example.agent-mobile.runner.tests");
        assert_eq!(
            ids.runner_app,
            "com.example.agent-mobile.runner.tests.xctrunner"
        );
    }

    #[test]
    fn bundle_prefix_rejects_wildcards_and_empty_segments() {
        assert!(runner_bundle_ids("com.example.*").is_err());
        assert!(runner_bundle_ids("com..example").is_err());
    }

    #[test]
    fn provisioning_profile_lease_serializes_the_same_uuid() {
        let profile_uuid = uuid::Uuid::new_v4().to_string();
        let first = acquire_profile_lease(&profile_uuid).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let contender_uuid = profile_uuid.clone();
        let contender = std::thread::spawn(move || {
            tx.send(acquire_profile_lease(&contender_uuid)).unwrap();
        });

        assert!(matches!(
            rx.recv_timeout(std::time::Duration::from_millis(100)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ));
        drop(first);
        let second = rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("profile lease contender did not resume")
            .unwrap();
        drop(second);
        contender.join().unwrap();
    }
}
