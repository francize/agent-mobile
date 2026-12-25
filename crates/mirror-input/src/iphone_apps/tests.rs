//! What is answered before any phone is looked for. The UDID is made up, and none of these
//! gets as far as asking for it.

use futures_util::FutureExt;

use super::*;

const APP: &str = "com.example.basil";

fn apps() -> IphoneApps {
    IphoneApps::new("00000000-0000000000000000".into())
}

/// Without a runtime, so an attempt to connect would panic.
fn answer<T>(work: Done<'_, T>) -> Result<T, AppsError> {
    work.now_or_never().expect("an answer at once")
}

fn why<T: std::fmt::Debug>(result: Result<T, AppsError>) -> String {
    match result {
        Err(AppsError::Refused(why)) => why,
        other => panic!("not refused: {other:?}"),
    }
}

#[test]
fn a_link_needs_an_app_and_the_error_says_so() {
    let why = why(answer(apps().open_url("https://example.com", None)));
    assert!(why.contains("open_url") && why.contains("`app`"), "{why}");
}

/// `stop` and `uninstall` ask this about what they found on the phone.
#[test]
fn the_runner_is_neither_stopped_nor_removed_whoever_signed_it() {
    let installed = |id: &str, executable: &str| {
        let mut entry = plist::Dictionary::new();
        entry.insert("CFBundleIdentifier".into(), id.into());
        entry.insert("CFBundleDisplayName".into(), "Any name".into());
        entry.insert("CFBundleExecutable".into(), executable.into());
        catalog::read_entry(&entry).unwrap()
    };
    for prefix in ["com.francize.agent-mobile", "com.example.myname"] {
        let host = installed(&format!("{prefix}.runner"), "AgentMobileRunner");
        let runner = installed(
            &format!("{prefix}.runner.tests.xctrunner"),
            "AgentMobileRunnerUITests-Runner",
        );
        for app in [host, runner] {
            assert!(why(no_runner(app)).contains("Runner"), "{prefix}");
        }
    }
    let other = installed("com.example.runner.tests.xctrunner", "RunnerUITests-Runner");
    assert_eq!(no_runner(other.clone()), Ok(other));
}

#[test]
fn files_and_the_shell_are_not_for_iphones() {
    let apps = apps();
    let file = Path::new("/nowhere");
    assert_eq!(answer(apps.push(file, "a")), Err(AppsError::Unsupported));
    assert_eq!(answer(apps.pull("a", file)), Err(AppsError::Unsupported));
    assert_eq!(answer(apps.shell("ls")), Err(AppsError::Unsupported));
}

#[test]
fn the_agent_is_told_what_the_log_of_an_iphone_cannot_give() {
    let note = apps().logs_note().unwrap();
    assert!(note.contains("open_app") && note.contains("cannot be read"));
    // Listening only begins once the phone has said which process it started.
    assert!(note.contains("first moments of a fresh start may be missing"));
    assert!(note.contains("libraries of iOS") && note.contains("<private>"));
}

#[tokio::test(start_paused = true)]
async fn nothing_waits_longer_than_ten_seconds() {
    let begun = tokio::time::Instant::now();
    let stuck = limited(std::future::pending::<Result<(), AppsError>>());
    assert_eq!(stuck.await, Err(AppsError::Timeout));
    assert_eq!(begun.elapsed(), Duration::from_secs(10));
}

/// Nothing here is polled, so no device is touched.
#[test]
fn every_call_can_be_spawned() {
    fn check<T>(_: Done<'_, T>) {}
    let apps: &dyn Apps = &apps();
    check(apps.list());
    check(apps.open(APP));
    check(apps.logs(APP, Duration::ZERO));
    check(apps.crashes(APP));
    check(apps.install(Path::new("/nowhere")));
}
