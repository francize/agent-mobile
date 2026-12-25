//! Apps, links, logs and files.

use std::io::{Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::PathBuf;
use std::sync::mpsc;

use tokio::task::JoinHandle;
use tokio::time::{Instant, timeout};

use super::*;
use crate::apps::AppsError;
use crate::tree::EyesError;

const DEMO: &str = "com.example.demo";
const SHOP: &str = "com.example.shop";
const ANY_TIME: Duration = Duration::from_secs(3600);

/// A file that goes away with the value.
struct File(PathBuf);

impl File {
    fn new(name: &str, content: &str) -> Self {
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let count = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!("sim-{}-{count}-{name}", std::process::id());
        let file = Self(std::env::temp_dir().join(name));
        std::fs::write(&file.0, content).unwrap();
        file
    }
}

impl Drop for File {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn refused<T>(answer: &Result<T, AppsError>) -> bool {
    matches!(answer, Err(AppsError::Refused(_)))
}

#[tokio::test(start_paused = true)]
async fn apps_are_listed_opened_and_stopped() {
    let rig = Rig::iphone().await;
    let apps = rig.apps.list().await.unwrap();
    let names = apps.iter().map(|app| (&*app.name, app.system));
    assert!(names.eq([("Demo", false), ("Settings", true), ("Shop", false)]));

    rig.apps.open(DEMO).await.unwrap();
    rig.tap("Count").await;
    rig.apps.open(SHOP).await.unwrap();
    assert_eq!(rig.front().await.as_deref(), Some("Shop"));
    rig.apps.stop(SHOP).await.unwrap();
    assert_eq!(rig.front().await, None);
    rig.apps.open(DEMO).await.unwrap();
    assert!(rig.shows("Count: 1").await, "it was still running");
    rig.apps.stop(DEMO).await.unwrap();
    rig.apps.open(DEMO).await.unwrap();
    assert!(rig.shows("Count: 0").await, "it began again");
    let nobody = Err(AppsError::NoSuchApp);
    assert_eq!(rig.apps.open("com.example.none").await, nobody);
    assert_eq!(rig.apps.stop("com.example.none").await, nobody);
}

#[tokio::test(start_paused = true)]
async fn links_open_in_the_shop() {
    let rig = Rig::android().await;
    rig.apps.open_url("shop://item/3", None).await.unwrap();
    assert!(rig.shows("Link: shop://item/3").await);
    assert!(refused(&rig.apps.open_url("odd://x", None).await));
    let answer = rig.apps.open_url("shop://x", Some(DEMO)).await;
    assert!(refused(&answer));

    let rig = Rig::iphone().await;
    assert!(refused(&rig.apps.open_url("shop://x", None).await));
    let url = "https://shop.example/x";
    rig.apps.open_url(url, Some(SHOP)).await.unwrap();
    assert_eq!(rig.front().await.as_deref(), Some("Shop"));
}

#[tokio::test(start_paused = true)]
async fn a_crash_ends_the_app_and_leaves_a_report() {
    let rig = Rig::android().await;
    assert_eq!(rig.apps.crashes(SHOP).await, Ok(vec![]));
    for _ in 0..2 {
        rig.tap("Shop").await;
        rig.tap("Crash").await;
        assert_eq!(rig.front().await, None);
        sleep(Duration::from_secs(60)).await;
    }
    let crashes = rig.apps.crashes(SHOP).await.unwrap();
    assert_eq!(crashes.len(), 2);
    assert!(crashes[0].time > crashes[1].time, "newest first");
    assert!(crashes[0].reason.contains("basket"));
    assert_eq!(crashes[0].stack.last().unwrap(), "main");
    assert_eq!(rig.apps.crashes(DEMO).await, Ok(vec![]));
    let why = Some("IllegalState: the basket is empty".into());
    assert_eq!(rig.apps.crashed(SHOP, ANY_TIME).await, Ok(why));
    let lately = Duration::from_secs(30);
    assert_eq!(rig.apps.crashed(SHOP, lately).await, Ok(None));

    let logs = rig.apps.logs(SHOP, ANY_TIME).await.unwrap();
    assert!(logs.complete);
    let levels: Vec<_> = logs.lines.iter().map(|line| &*line.level).collect();
    assert_eq!(levels, ["I", "E", "E", "I", "E", "E"]);
    let recent = rig.apps.logs(SHOP, Duration::from_secs(90)).await.unwrap();
    assert_eq!(recent.lines.len(), 3);
    let nobody = rig.apps.crashes("com.example.none").await;
    assert_eq!(nobody, Err(AppsError::NoSuchApp));
}

#[tokio::test(start_paused = true)]
async fn logs_belong_to_one_app_and_say_when_lines_are_missing() {
    let rig = Rig::iphone().await;
    rig.apps.open(DEMO).await.unwrap();
    let count = rig.place("Count").await;
    for _ in 0..250 {
        rig.tap_at(count).await;
    }
    let logs = rig.apps.logs(DEMO, ANY_TIME).await.unwrap();
    assert_eq!((logs.lines.len(), logs.complete), (200, false));
    assert_eq!(logs.lines[199].text, "count is 250");
    let recent = rig.apps.logs(DEMO, millis(500)).await.unwrap();
    assert!(recent.complete && !recent.lines.is_empty());
    let other = rig.apps.logs(SHOP, ANY_TIME).await.unwrap();
    assert!(other.lines.is_empty());
}

#[tokio::test(start_paused = true)]
async fn packages_are_checked_installed_and_removed() {
    let basil = "name=Basil\nid=com.example.basil\nversion=1.2\n";
    for (words, ending, other) in [("", "ipa", "apk"), ("platform=android", "apk", "ipa")] {
        let rig = Rig::new(words).await;
        let good = File::new(&format!("a.{ending}"), basil);
        let package = rig.apps.inspect(&good.0).await.unwrap();
        assert_eq!(
            (&*package.name, &*package.id),
            ("Basil", "com.example.basil")
        );
        assert_eq!(package.version.as_deref(), Some("1.2"));
        assert!(!rig.shows("Basil").await, "looking at it changes nothing");

        rig.apps.install(&good.0).await.unwrap();
        rig.apps.install(&good.0).await.unwrap();
        rig.tap("Basil").await;
        assert!(rig.shows("Version 1.2").await);
        rig.apps.uninstall("com.example.basil").await.unwrap();
        assert_eq!(rig.labels().await, ["Demo", "Settings", "Shop"]);

        let unsigned = File::new(&format!("b.{ending}"), &format!("{basil}signed=no"));
        assert!(rig.apps.inspect(&unsigned.0).await.is_ok());
        assert!(refused(&rig.apps.install(&unsigned.0).await));
        let wrong = File::new(&format!("c.{other}"), basil);
        let odd = File::new(&format!("d.{ending}"), "PK");
        for file in [&wrong.0, &odd.0, &PathBuf::from("/nowhere/a.apk")] {
            assert!(refused(&rig.apps.inspect(file).await), "{file:?}");
            assert!(refused(&rig.apps.install(file).await), "{file:?}");
        }
        assert!(refused(&rig.apps.uninstall("com.example.settings").await));
        let nobody = rig.apps.uninstall("com.example.basil").await;
        assert_eq!(nobody, Err(AppsError::NoSuchApp));
    }
}

#[tokio::test(start_paused = true)]
async fn an_app_can_end_as_soon_as_it_starts() {
    let rig = Rig::iphone().await;
    let file = File::new("a.ipa", "name=Brittle\nid=com.example.brittle\nquits=yes");
    rig.apps.install(&file.0).await.unwrap();
    rig.apps.open("com.example.brittle").await.unwrap();
    assert_eq!(rig.front().await, None);
    let crashes = rig.apps.crashes("com.example.brittle").await.unwrap();
    assert_eq!(crashes.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn the_installer_waits_for_the_person() {
    let file = File::new("a.apk", "name=Basil\nid=com.example.basil");
    for (button, installed) in [("Install", true), ("Cancel", false)] {
        let rig = Rig::new("platform=android,install=ask").await;
        let (apps, path) = (rig.apps.clone(), file.0.clone());
        let install = tokio::spawn(async move { apps.install(&path).await });
        sleep(Duration::from_secs(120)).await;
        assert!(!install.is_finished());
        assert_eq!(rig.labels().await, ["Install Basil?", "Cancel", "Install"]);
        rig.tap(button).await;
        let answer = end(install).await;
        assert_eq!((answer.is_ok(), refused(&answer)), (installed, !installed));
        assert_eq!(rig.shows("Basil").await, installed);
    }

    // Whoever asked has gone.
    let rig = Rig::new("platform=android,install=ask").await;
    let install = timeout(Duration::from_secs(5), rig.apps.install(&file.0));
    assert!(install.await.is_err());
    assert_eq!(rig.labels().await, ["Demo", "Settings", "Shop"]);
}

/// It asks on the phone when this returns.
async fn start_install(rig: &Rig, name: &str) -> JoinHandle<Result<(), AppsError>> {
    let ending = if rig.phone.0.options.android {
        "apk"
    } else {
        "ipa"
    };
    let text = format!("name={name}\nid=com.example.{}", name.to_lowercase());
    let (apps, file) = (rig.apps.clone(), File::new(&format!("x.{ending}"), &text));
    let install = tokio::spawn(async move { apps.install(&file.0).await });
    sleep(millis(100)).await;
    install
}

/// Of an installation that has its answer from the person.
async fn end(install: JoinHandle<Result<(), AppsError>>) -> Result<(), AppsError> {
    let ended = timeout(Duration::from_secs(60), install).await;
    ended.expect("it still waits").unwrap()
}

#[tokio::test(start_paused = true)]
async fn each_installation_waits_for_its_own_answer() {
    let rig = Rig::new("install=ask").await;
    let basil = start_install(&rig, "Basil").await;
    let mint = start_install(&rig, "Mint").await;
    assert_eq!(rig.labels().await, ["Install Basil?", "Cancel", "Install"]);
    rig.tap("Install").await;
    assert_eq!(end(basil).await, Ok(()));
    assert_eq!(rig.labels().await, ["Install Mint?", "Cancel", "Install"]);
    assert!(!mint.is_finished());
    rig.tap("Cancel").await;
    assert!(refused(&end(mint).await));
    let icons = ["Demo", "Settings", "Shop", "Basil"];
    assert_eq!(rig.labels().await, icons);
}

#[tokio::test(start_paused = true)]
async fn a_question_leaves_with_the_one_who_asked_it() {
    let rig = Rig::new("install=ask").await;
    let basil = start_install(&rig, "Basil").await;
    let mint = start_install(&rig, "Mint").await;
    let sage = start_install(&rig, "Sage").await;
    // Nobody answers a question that came up under his finger.
    let (x, y) = rig.place("Install").await;
    rig.input.agent_touch(Down, x, y).await.unwrap();
    basil.abort();
    assert!(basil.await.unwrap_err().is_cancelled());
    rig.input.agent_touch(Up, x, y).await.unwrap();
    sage.abort();
    assert!(sage.await.unwrap_err().is_cancelled());
    assert_eq!(rig.labels().await, ["Install Mint?", "Cancel", "Install"]);
    rig.tap("Install").await;
    assert_eq!(end(mint).await, Ok(()));
    assert_eq!(rig.labels().await, ["Demo", "Settings", "Shop", "Mint"]);
}

/// What a person cannot see gets no text and no buttons.
#[tokio::test(start_paused = true)]
async fn a_question_covers_the_app_below() {
    for words in ["install=ask", "platform=android,install=ask"] {
        let rig = Rig::on(words, "Fields").await;
        rig.tap("name").await;
        let install = start_install(&rig, "Basil").await;
        let pasted = rig.input.agent_text("hidden".into()).await;
        assert_eq!(pasted.is_err(), words.contains("android"));
        let submitted = rig.eyes.submit(None).await;
        assert!(matches!(submitted, Err(EyesError::FieldRefused(_))));
        rig.input.agent_key(0x28).await.unwrap();
        rig.tap("Cancel").await;
        assert!(refused(&end(install).await));
        assert_eq!(rig.value("name").await.as_deref(), Some(""));
        assert!(rig.shows("Submits: 0").await);
    }
}

/// The app below may change meanwhile, and another installation may begin.
#[tokio::test(start_paused = true)]
async fn an_answer_counts_whatever_happens_below() {
    let rig = Rig::new("install=ask").await;
    let basil = start_install(&rig, "Basil").await;
    let (x, y) = rig.place("Install").await;
    rig.input.agent_touch(Down, x, y).await.unwrap();
    rig.apps.open(DEMO).await.unwrap();
    let mint = start_install(&rig, "Mint").await;
    rig.input.agent_touch(Up, x, y).await.unwrap();
    assert_eq!(end(basil).await, Ok(()));
    assert!(rig.shows("Install Mint?").await);
    mint.abort();
}

#[tokio::test(start_paused = true)]
async fn back_cancels_an_installation() {
    let rig = Rig::on("platform=android,install=ask", "Fields").await;
    let install = start_install(&rig, "Basil").await;
    rig.press(Button::Back).await;
    assert!(refused(&end(install).await));
    assert!(rig.shows("Fields").await, "the page below stays");
}

#[tokio::test(start_paused = true)]
async fn a_question_and_the_lock_screen_answer_over_a_frozen_app() {
    let rig = Rig::new("platform=android,install=ask").await;
    rig.tap("Shop").await;
    rig.tap("Freeze").await;
    assert!(rig.eyes.read().await.is_err());
    rig.tap_at((0.75, 0.145)).await;
    let install = start_install(&rig, "Basil").await;
    assert!(rig.shows("Install Basil?").await);
    rig.input.agent_button(Button::Lock).await.unwrap();
    assert_eq!(rig.labels().await, ["Locked"]);
    install.abort();
}

/// A file of this Mac may be slow. Fingers must not wait for it.
#[tokio::test]
async fn a_slow_file_holds_nobody_up() {
    let there = "/sdcard/Download/a.bin";
    let rig = Rig::android().await;
    rig.tap("Demo").await;

    let from = SlowFile::to_read();
    let (apps, path) = (rig.apps.clone(), from.path());
    let push = tokio::spawn(async move { apps.push(&path, there).await });
    rig.tap("Count").await;
    assert!(rig.shows("Count: 1").await && !push.is_finished());
    from.finish();
    assert_eq!(push.await.unwrap(), Ok(false));

    let to = SlowFile::to_write();
    let (apps, path) = (rig.apps.clone(), to.path());
    let pull = tokio::spawn(async move { apps.pull(there, &path).await });
    rig.tap("Count").await;
    assert!(rig.shows("Count: 2").await && !pull.is_finished());
    to.finish();
    assert_eq!(pull.await.unwrap(), Ok(()));
}

#[tokio::test(start_paused = true)]
async fn nobody_waits_for_a_file_forever() {
    let rig = Rig::android().await;
    let from = SlowFile::to_read();
    let path = from.path();
    let push = rig.apps.push(&path, "/sdcard/a.bin");
    let (pushed, ()) = tokio::join!(push, tokio::time::advance(Duration::from_secs(10)));
    assert_eq!(pushed, Err(AppsError::Timeout));
    from.finish();
}

/// More than a pipe holds.
static CONTENT: [u8; 1 << 20] = [7; 1 << 20];

/// One end of a pipe. The other side comes with `finish`, or after a while, so that a failing
/// test ends too.
struct SlowFile {
    end: OwnedFd,
    release: mpsc::Sender<()>,
    other: std::thread::JoinHandle<()>,
}

impl SlowFile {
    fn to_read() -> Self {
        let (end, mut other) = std::io::pipe().unwrap();
        Self::new(end.into(), move || other.write_all(&CONTENT).unwrap())
    }

    fn to_write() -> Self {
        let (mut other, end) = std::io::pipe().unwrap();
        Self::new(end.into(), move || {
            let mut content = vec![0; CONTENT.len()];
            other.read_exact(&mut content).unwrap();
            assert!(content == CONTENT);
        })
    }

    fn new(end: OwnedFd, other_side: impl FnOnce() + Send + 'static) -> Self {
        let (release, released) = mpsc::channel();
        let other = std::thread::spawn(move || {
            let _ = released.recv_timeout(Duration::from_secs(5));
            other_side();
        });
        Self {
            end,
            release,
            other,
        }
    }

    fn path(&self) -> PathBuf {
        format!("/dev/fd/{}", self.end.as_raw_fd()).into()
    }

    fn finish(self) {
        self.release.send(()).unwrap();
        self.other.join().unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn files_and_commands_are_for_android() {
    let (from, to) = (File::new("from.txt", "你好"), File::new("to.txt", ""));
    let rig = Rig::android().await;
    let there = "/sdcard/Download/a.txt";
    assert!(refused(&rig.apps.pull(there, &to.0).await));
    rig.apps.push(&from.0, there).await.unwrap();
    rig.apps.pull(there, &to.0).await.unwrap();
    assert_eq!(std::fs::read_to_string(&to.0).unwrap(), "你好");
    let missing = PathBuf::from("/nowhere/a.txt");
    assert!(refused(&rig.apps.push(&missing, there).await));

    let run = |command| rig.apps.shell(command);
    let echo = run("echo hello there").await.unwrap();
    assert_eq!((echo.code, &*echo.output), (0, "hello there\n"));
    assert!(!run("yes").await.unwrap().complete);
    assert_eq!(run("reboot").await.unwrap().code, 127);
    let start = Instant::now();
    assert!(run("sleep 2").await.is_ok());
    assert_eq!(start.elapsed(), Duration::from_secs(2));
    assert_eq!(run("sleep 60").await, Err(AppsError::Timeout));
    assert_eq!(start.elapsed(), Duration::from_secs(12));

    let rig = Rig::iphone().await;
    let no = AppsError::Unsupported;
    assert_eq!(rig.apps.push(&from.0, there).await, Err(no.clone()));
    assert_eq!(rig.apps.pull(there, &to.0).await, Err(no));
    assert!(rig.apps.shell("echo x").await.is_err());
}
