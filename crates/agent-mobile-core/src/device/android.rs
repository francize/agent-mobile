//! Android Device implementation over plain ADB (`input`, `screencap`, `uiautomator`).

use super::traits::{
    ControlNode, Device, DeviceError, ForegroundScope, InputEvent, Platform, Screenshot,
};
use crate::adb::AdbClient;
use parking_lot::Mutex;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

pub struct AndroidDevice {
    serial: String,
    adb: AdbClient,
    stream_on: AtomicBool,
    screenshot_seq: AtomicU64,
    /// Cached last control tree for ref resolution.
    last_tree: Mutex<Option<ControlNode>>,
}

/// Keyguard evidence from `dumpsys window policy`. Legacy builds print
/// `mShowingLockscreen`; Android 10+ prints only the `KeyguardServiceDelegate`
/// block. Either positive unlock proof is accepted; any lock signal wins, and
/// missing evidence fails closed.
fn parse_lock_state(policy: &str) -> bool {
    let has = |wanted: &str| policy.split_whitespace().any(|field| field == wanted);
    let lock_signal = [
        "mShowingLockscreen=true",
        "mDreamingLockscreen=true",
        "showing=true",
        "mIsShowing=true",
        "mInputRestricted=true",
        "isStatusBarKeyguard=true",
    ]
    .iter()
    .any(|field| has(field));
    let legacy_unlocked = has("mShowingLockscreen=false");
    let delegate_unlocked = policy.contains("KeyguardServiceDelegate")
        && has("showing=false")
        && has("mInputRestricted=false");
    lock_signal || !(legacy_unlocked || delegate_unlocked)
}

/// `focus_dump` is the scoped `dumpsys window windows` (legacy) or
/// `dumpsys window displays` (Android 10+) section; never the full dump, whose
/// historical LAST ANR section repeats an old focus line.
fn parse_foreground_scope(focus_dump: &str, policy: &str) -> Result<ForegroundScope, DeviceError> {
    if focus_dump.contains("WINDOW MANAGER LAST ANR") {
        return Err(DeviceError::msg("native foreground focus is ambiguous"));
    }
    let mut focuses = focus_dump
        .lines()
        .map(str::trim_start)
        .filter(|line| line.starts_with("mCurrentFocus="))
        // Secondary/virtual displays report a null focus alongside the live one.
        .filter(|line| !line.starts_with("mCurrentFocus=null"));
    let focus = focuses
        .next()
        .ok_or_else(|| DeviceError::msg("native foreground focus is unavailable"))?;
    if focuses.next().is_some() {
        return Err(DeviceError::msg("native foreground focus is ambiguous"));
    }
    let component = focus
        .split_whitespace()
        .find(|part| part.contains('/'))
        .ok_or_else(|| DeviceError::msg("native foreground component is unavailable"))?
        .trim_end_matches('}');
    let (package, activity) = component
        .split_once('/')
        .ok_or_else(|| DeviceError::msg("invalid native foreground component"))?;
    if !package.contains('.')
        || !package
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_')
    {
        return Err(DeviceError::msg("invalid native foreground package"));
    }
    Ok(ForegroundScope {
        package: package.into(),
        activity: activity.into(),
        locked: parse_lock_state(policy),
    })
}

pub(crate) fn android_keycode(key: &str) -> Result<i32, String> {
    match key.to_ascii_lowercase().as_str() {
        "back" | "keycode_back" => Ok(4),
        "home" | "keycode_home" => Ok(3),
        "enter" | "keycode_enter" => Ok(66),
        "menu" | "keycode_menu" => Ok(82),
        "app_switch" | "recents" | "keycode_app_switch" => Ok(187),
        other => other
            .parse::<i32>()
            .ok()
            .filter(|code| *code > 0)
            .ok_or_else(|| format!("unknown Android key: {key}")),
    }
}

impl AndroidDevice {
    pub fn new(serial: impl Into<String>) -> Self {
        Self {
            serial: serial.into(),
            adb: AdbClient::default(),
            stream_on: AtomicBool::new(false),
            screenshot_seq: AtomicU64::new(1),
            last_tree: Mutex::new(None),
        }
    }

    pub fn with_adb(serial: impl Into<String>, adb: AdbClient) -> Self {
        Self {
            serial: serial.into(),
            adb,
            stream_on: AtomicBool::new(false),
            screenshot_seq: AtomicU64::new(1),
            last_tree: Mutex::new(None),
        }
    }

    fn screenshot_via_screencap(&self, path: &str) -> Result<Screenshot, DeviceError> {
        let sequence = self.screenshot_seq.fetch_add(1, Ordering::SeqCst);
        let remote = format!(
            "/sdcard/.agent-mobile-shot-{}-{sequence}.png",
            std::process::id()
        );
        self.shell(&format!("screencap -p {remote}"))?;
        let pull_result = self
            .adb
            .pull(&self.serial, &remote, Path::new(path))
            .map_err(|e| DeviceError::msg(e.to_string()));
        let _ = self.shell(&format!("rm -f {remote}"));
        pull_result?;
        let (width, height) = std::fs::read(path)
            .ok()
            .and_then(|b| super::png::image_dimensions(&b).ok())
            .unwrap_or((0, 0));
        Ok(Screenshot {
            path: path.into(),
            width,
            height,
        })
    }
}

impl Device for AndroidDevice {
    fn platform(&self) -> Platform {
        Platform::Android
    }

    fn serial(&self) -> &str {
        &self.serial
    }

    fn tap(&self, x: i32, y: i32) -> Result<(), DeviceError> {
        self.shell(&format!("input tap {x} {y}"))?;
        Ok(())
    }

    fn long_click(&self, x: i32, y: i32, duration_ms: u64) -> Result<(), DeviceError> {
        self.shell(&format!("input swipe {x} {y} {x} {y} {duration_ms}"))?;
        Ok(())
    }

    fn swipe(
        &self,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        duration_ms: u64,
    ) -> Result<(), DeviceError> {
        self.shell(&format!("input swipe {x1} {y1} {x2} {y2} {duration_ms}"))?;
        Ok(())
    }

    fn drag(
        &self,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        duration_ms: u64,
    ) -> Result<(), DeviceError> {
        self.shell(&format!("input swipe {x1} {y1} {x2} {y2} {duration_ms}"))?;
        Ok(())
    }

    fn send_text(&self, text: &str) -> Result<(), DeviceError> {
        // `adb shell input text` goes through KeyCharacterMap and is ASCII-only.
        if !text.is_ascii() {
            return Err(DeviceError::Unsupported(
                "non-ASCII text over adb input".into(),
            ));
        }
        let escaped = text
            .replace('\\', "\\\\")
            .replace('\'', "'\\''")
            .replace(' ', "%s");
        self.shell(&format!("input text '{escaped}'"))?;
        Ok(())
    }

    fn send_key(&self, key: &str) -> Result<(), DeviceError> {
        let code = android_keycode(key).map_err(DeviceError::msg)?;
        self.shell(&format!("input keyevent {code}"))?;
        Ok(())
    }

    fn screenshot(&self, path: &str) -> Result<Screenshot, DeviceError> {
        self.screenshot_via_screencap(path)
    }

    fn get_control_tree(&self) -> Result<ControlNode, DeviceError> {
        let _ = self.shell("uiautomator dump /sdcard/window_dump.xml");
        let xml = self
            .shell("cat /sdcard/window_dump.xml 2>/dev/null")
            .unwrap_or_default();
        if !xml.contains("<node") {
            return Err(DeviceError::msg("uiautomator returned no tree"));
        }
        let node = super::ui_xml::parse_uiautomator_xml(&xml)
            .map_err(|error| DeviceError::msg(format!("uiautomator parse failed: {error}")))?;
        *self.last_tree.lock() = Some(node.clone());
        Ok(node)
    }

    fn start_app(&self, package: &str) -> Result<(), DeviceError> {
        self.shell(&format!(
            "monkey -p {package} -c android.intent.category.LAUNCHER 1"
        ))?;
        Ok(())
    }

    fn foreground_scope(&self) -> Result<Option<ForegroundScope>, DeviceError> {
        // The full dump may contain a historical LAST ANR focus before the live
        // windows. Read focus and lock policy from their scoped sections only.
        // Legacy builds print the focus under `windows`; Android 10+ moved it
        // into the per-display section.
        let mut focus = self.shell("dumpsys window windows")?;
        if !focus.contains("mCurrentFocus=") {
            focus = self.shell("dumpsys window displays")?;
        }
        let policy = self.shell("dumpsys window policy")?;
        Ok(Some(parse_foreground_scope(&focus, &policy)?))
    }

    fn stop_app(&self, package: &str) -> Result<(), DeviceError> {
        self.shell(&format!("am force-stop {package}"))?;
        Ok(())
    }

    fn install_app(&self, path: &str) -> Result<(), DeviceError> {
        // adb install via shell pm after push, or host install
        let remote = "/data/local/tmp/agent-mobile-install.apk";
        self.adb
            .push(&self.serial, Path::new(path), remote)
            .map_err(|e| DeviceError::msg(e.to_string()))?;
        self.shell(&format!("pm install -r {remote}"))?;
        Ok(())
    }

    fn uninstall_app(&self, package: &str) -> Result<(), DeviceError> {
        self.shell(&format!("pm uninstall {package}"))?;
        Ok(())
    }

    fn shell(&self, command: &str) -> Result<String, DeviceError> {
        self.adb
            .shell(&self.serial, command)
            .map_err(|e| DeviceError::msg(e.to_string()))
    }

    fn push(&self, local: &str, remote: &str) -> Result<(), DeviceError> {
        self.adb
            .push(&self.serial, Path::new(local), remote)
            .map_err(|e| DeviceError::msg(e.to_string()))
    }

    fn pull(&self, remote: &str, local: &str) -> Result<(), DeviceError> {
        self.adb
            .pull(&self.serial, remote, Path::new(local))
            .map_err(|e| DeviceError::msg(e.to_string()))
    }

    fn stream_start(&self) -> Result<(), DeviceError> {
        self.stream_on.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn stream_stop(&self) -> Result<(), DeviceError> {
        self.stream_on.store(false, Ordering::SeqCst);
        Ok(())
    }

    fn stream_enabled(&self) -> bool {
        self.stream_on.load(Ordering::SeqCst)
    }

    fn inject_event(&self, event: &InputEvent) -> Result<(), DeviceError> {
        match event {
            InputEvent::Tap { point } => self.tap(point.x, point.y),
            InputEvent::LongClick { point, duration_ms } => {
                self.long_click(point.x, point.y, *duration_ms)
            }
            InputEvent::Swipe {
                from,
                to,
                duration_ms,
            } => self.swipe(from.x, from.y, to.x, to.y, *duration_ms),
            InputEvent::Drag {
                from,
                to,
                duration_ms,
            } => self.drag(from.x, from.y, to.x, to.y, *duration_ms),
            InputEvent::Text { text } => self.send_text(text),
            InputEvent::Key { key } => self.send_key(key),
        }
    }
}

/// List devices via ADB.
pub fn list_android_devices() -> Result<Vec<crate::device::DeviceInfo>, DeviceError> {
    let adb = AdbClient::default();
    let lines = adb.devices().map_err(|e| DeviceError::msg(e.to_string()))?;
    Ok(lines
        .into_iter()
        .map(|l| crate::device::DeviceInfo {
            serial: l.serial,
            state: l.state,
            platform: Platform::Android,
            model: None,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foreground_requires_native_focus_and_positive_unlock_evidence() {
        let value = parse_foreground_scope(
            "mCurrentFocus=Window{abc u0 com.android.settings/.HWSettings}",
            "mShowingLockscreen=false mDreamingLockscreen=false",
        )
        .unwrap();
        assert_eq!(value.package, "com.android.settings");
        assert!(!value.locked);
        assert!(parse_foreground_scope("mCurrentFocus=null", "").is_err());
        assert!(
            parse_foreground_scope(
                "mCurrentFocus=Window{a u0 com.android.settings/.Settings}",
                ""
            )
            .unwrap()
            .locked
        );
        assert!(
            parse_foreground_scope(
                "mCurrentFocus=Window{a u0 com.android.settings/.Settings}",
                "mShowingLockscreen=true"
            )
            .unwrap()
            .locked
        );
    }

    #[test]
    fn foreground_rejects_historical_anr_focus_ambiguity() {
        let full_dump = "WINDOW MANAGER LAST ANR\n  mCurrentFocus=Window{old u0 com.android.settings/.HWSettings}\nWINDOW MANAGER WINDOWS\n  mCurrentFocus=Window{live u0 com.android.settings/.Settings$DisplaySettingsActivity}\nmShowingLockscreen=false";
        assert!(parse_foreground_scope(full_dump, "mShowingLockscreen=false").is_err());
    }

    #[test]
    fn foreground_accepts_modern_display_focus_and_keyguard_delegate_unlock() {
        // Android 10+ prints focus per display and no longer prints mShowingLockscreen.
        let displays = "WINDOW MANAGER DISPLAY CONTENTS (dumpsys window displays)\n  Display: mDisplayId=0 rootTasks=3\n  mCurrentFocus=Window{571d351 u0 com.android.settings/com.oplus.settings.feature.homepage.OplusSettingsHomepageActivity}\n  mFocusedApp=ActivityRecord{3d2895d u0 com.android.settings/com.oplus.settings.feature.homepage.OplusSettingsHomepageActivity} t35370}";
        let policy = "WINDOW MANAGER POLICY STATE (dumpsys window policy)\n    mKeyguardOccluded=false\n    KeyguardServiceDelegate\n      showing=false\n      mKeyguardState\n        mIsShowing=false\n        mInputRestricted=false\n    mShowingDream=false mDreamingLockscreen=false";
        let live = parse_foreground_scope(displays, policy).unwrap();
        assert_eq!(live.package, "com.android.settings");
        assert_eq!(
            live.activity,
            "com.oplus.settings.feature.homepage.OplusSettingsHomepageActivity"
        );
        assert!(!live.locked);
        assert!(
            parse_foreground_scope(
                displays,
                "KeyguardServiceDelegate\n showing=true\n mInputRestricted=false"
            )
            .unwrap()
            .locked
        );
        assert!(
            parse_foreground_scope(
                displays,
                "KeyguardServiceDelegate\n showing=false\n mInputRestricted=true"
            )
            .unwrap()
            .locked
        );
        assert!(parse_foreground_scope(displays, "KeyguardServiceDelegate\n showing=false\n mIsShowing=true\n mInputRestricted=false").unwrap().locked);
        // Delegate evidence without the restriction field is not positive unlock proof.
        assert!(
            parse_foreground_scope(displays, "KeyguardServiceDelegate\n showing=false")
                .unwrap()
                .locked
        );
        assert!(
            parse_foreground_scope(displays, "mKeyguardOccluded=false")
                .unwrap()
                .locked
        );
    }

    #[test]
    fn foreground_ignores_null_secondary_focus_but_rejects_two_live_focuses() {
        let policy = "mShowingLockscreen=false";
        let one_live = "  Display: mDisplayId=0\n  mCurrentFocus=Window{a u0 com.android.settings/.Settings}\n  Display: mDisplayId=2\n  mCurrentFocus=null";
        assert_eq!(
            parse_foreground_scope(one_live, policy).unwrap().activity,
            ".Settings"
        );
        let two_live = "  mCurrentFocus=Window{a u0 com.android.settings/.Settings}\n  mCurrentFocus=Window{b u0 com.other.app/.Main}";
        assert!(parse_foreground_scope(two_live, policy).is_err());
        assert!(parse_foreground_scope("  mCurrentFocus=null", policy).is_err());
    }

    #[test]
    fn foreground_uses_live_windows_focus_and_separate_policy_unlock() {
        let windows = "WINDOW MANAGER WINDOWS\n  mCurrentFocus=Window{live u0 com.android.settings/.Settings$DisplaySettingsActivity}\nmShowingLockscreen=false";
        let policy = "WINDOW MANAGER POLICY\nmShowingLockscreen=false mDreamingLockscreen=false\nmCurrentFocus=Window{ignored u0 com.android.settings/.HWSettings}";
        let live = parse_foreground_scope(windows, policy).unwrap();
        assert_eq!(live.activity, ".Settings$DisplaySettingsActivity");
        assert!(!live.locked);
        assert!(parse_foreground_scope(windows, "").unwrap().locked);
        assert!(
            parse_foreground_scope(windows, "mShowingLockscreen=false mShowingLockscreen=true")
                .unwrap()
                .locked
        );
    }
}
