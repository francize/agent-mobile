use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Instant;

use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};

use super::fake::{Phone, packet, service};
use super::*;

const ID: &str = "com.example.notes";

fn refused<T: std::fmt::Debug>(result: Result<T, AppsError>) -> String {
    match result {
        Err(AppsError::Refused(why)) => why,
        other => panic!("{other:?}"),
    }
}

fn failed<T: std::fmt::Debug>(result: Result<T, AppsError>) -> String {
    match result {
        Err(AppsError::Failed(why)) => why,
        other => panic!("{other:?}"),
    }
}

fn not_opened<T: std::fmt::Debug>(result: Result<T, AppsError>) -> String {
    match result {
        Err(AppsError::DidNotOpen(why)) => why,
        other => panic!("{other:?}"),
    }
}

/// The package manager of a phone with an app, a part of the system and two apps that share
/// a number. `$2` is what it is asked for.
const PACKAGES: &str = r#"case "$2 $3" in
"list packages") if [ "$4" = -s ]; then echo package:com.example.system; else
    echo package:com.example.notes2 uid:10124
    echo package:com.example.notes uid:10123
    echo package:com.example.system uid:1000
    echo package:com.example.one uid:10200
    echo package:com.example.two uid:10200
  fi ;;
"query-activities --brief") cat "$DISK/activities" ;;
"uninstall "*) cat "$DISK/verdict" ;;
esac"#;

const ACTIVITIES: &str = "2 activities found:
  Activity #0:
    priority=0 preferredOrder=0 match=0x108000 specificIndex=-1 isDefault=false
    com.example.notes/.Main$Inner
  Activity #1:
    priority=0 preferredOrder=0 match=0x108000 specificIndex=-1 isDefault=false
    com.example.notes/.Second
";

async fn phone() -> Phone {
    let phone = Phone::new().await;
    phone.has("cmd", PACKAGES);
    phone.write("activities", ACTIVITIES);
    phone
}

// List.

#[tokio::test]
async fn apps_are_listed_by_name() {
    let phone = Phone::new().await;
    phone.has(
        "app_process",
        r#"echo "WARNING: linker: something"
printf 'com.example.zebra\t2.0\t0\tzebra\n'
printf 'com.example.notes\t1.2 beta\t0\tMy Notes $(id)\n'
printf 'com.example.bank\t\t1\t银行\n'
printf 'com.example.quiet\t1\t0\t\n'"#,
    );
    let apps = phone.apps.list().await.unwrap();
    let names: Vec<_> = apps.iter().map(|app| app.name.as_str()).collect();
    assert_eq!(
        names,
        ["com.example.quiet", "My Notes $(id)", "zebra", "银行"]
    );
    assert_eq!(
        apps[1],
        AppInfo {
            name: "My Notes $(id)".into(),
            id: ID.into(),
            version: Some("1.2 beta".into()),
            system: false,
        }
    );
    assert!(apps[3].system && apps[3].version.is_none());
    assert_eq!(phone.said(), ["app_process", "/", "agentmobile.Apps"]);
}

/// Android 8 and 9 put compiled code beside every program that they run.
const COMPILES: &str = r#"mkdir -p "${CLASSPATH%/*}/oat/arm64"
touch "${CLASSPATH%/*}/oat/arm64/agent-mobile.odex"
"#;

/// Whoever may copy files to the phone must not be able to run a program there by that.
#[tokio::test]
async fn only_our_own_program_is_ever_run() {
    let phone = Phone::new().await;
    let script = r#"echo "$CLASSPATH" >> "$DISK/names"; cp "$CLASSPATH" "$DISK/ran"
if [ -e "$DISK/fails" ]; then exit 1; fi"#;
    let script = &format!("{COMPILES}{script}");
    phone.has("app_process", script);
    let ran_ours = || std::fs::read(phone.path("ran")).unwrap() == crate::android::PROGRAM;
    phone.apps.list().await.unwrap();
    assert!(ran_ours());
    assert_eq!(phone.temporary(), [""; 0], "nothing that could be replaced");

    // The same length, so that only the content tells.
    let foreign = phone.write("foreign", vec![7; crate::android::PROGRAM.len()]);
    let name = phone.read("names");
    phone.apps.push(&foreign, name.trim()).await.unwrap();
    phone.apps.list().await.unwrap();
    assert!(ran_ours());
    let names = phone.read("names");
    let mut names: Vec<_> = names.lines().collect();
    names.dedup();
    assert_eq!(names.len(), 2, "nobody can know the next one");

    std::fs::remove_dir_all(Path::new(name.trim()).parent().unwrap()).unwrap();
    phone.write("fails", "");
    failed(phone.apps.list().await);
    assert_eq!(phone.temporary(), [""; 0], "after a failure too");
}

/// The program that shows the screen and runs for as long as there is a connection.
#[tokio::test]
async fn the_command_that_starts_the_other_program_tidies_up() {
    let phone = Phone::new().await;
    let script =
        r#"cat "$CLASSPATH" > "$DISK/ran"; until [ -e "$DISK/ends" ]; do sleep 0.01; done"#;
    phone
        .has("setsid", "\"$@\"; echo > \"$DISK/over\"")
        .has("app_process", &format!("{COMPILES}{script}"));
    let hours_old = |name: &str, hours: u64| {
        let ago = Duration::from_secs(hours * 3600);
        let file = std::fs::File::open(phone.path("tmp").join(name)).unwrap();
        file.set_modified(std::time::SystemTime::now() - ago)
            .unwrap();
    };
    let left_over = "agent-mobile-0000000000000001";
    // Of somebody who is about to run it.
    let fresh = "agent-mobile-0000000000000002";
    let not_ours = "agent-mobile-notes";
    for name in [left_over, fresh, not_ours] {
        std::fs::create_dir(phone.path("tmp").join(name)).unwrap();
        phone.write(&format!("tmp/{name}/agent-mobile.jar"), "");
    }
    let of_an_old_version = "agent-mobile-0000000000000003.jar";
    let install = "agent-mobile-install.apk";
    for name in [of_an_old_version, install] {
        phone.write(&format!("tmp/{name}"), "");
    }
    for name in [left_over, not_ours, of_an_old_version, install] {
        hours_old(name, 25);
    }
    hours_old(fresh, 1);

    let adb = phone.apps.adb();
    let ours = crate::android::place(&adb).await.unwrap();
    // The clock of the phone may say anything.
    let (_, name) = ours.rsplit_once('/').unwrap();
    hours_old(name, 48);
    let command = crate::android::run(&ours, "socket", true, false);
    adb.exec(&command).await.unwrap();
    let ran = || std::fs::read(phone.path("ran")).unwrap_or_default();
    phone
        .until(|_| ran().len() == crate::android::PROGRAM.len())
        .await;
    assert!(ran() == crate::android::PROGRAM);
    let said = phone.said().join(" ");
    assert!(
        said.ends_with("app_process / agentmobile.Agent socket stale"),
        "{said}"
    );
    phone.write("ends", "");
    phone.until(|phone| phone.path("over").exists()).await;
    assert_eq!(phone.temporary(), [fresh, install, not_ours]);
}

#[tokio::test]
async fn a_list_that_failed_is_not_an_empty_list() {
    let phone = Phone::new().await;
    phone.has("app_process", "echo 'Error: no such method' >&2; exit 1");
    assert_eq!(failed(phone.apps.list().await), "Error: no such method");
}

#[tokio::test]
async fn an_app_without_an_icon_is_on_the_phone_too() {
    let phone = phone().await;
    phone.has("app_process", "echo 'only apps with an icon' >&2; exit 1");
    for (id, system) in [
        (ID, false),
        ("com.example.one", false),
        ("com.example.system", true),
    ] {
        let app = phone.apps.find(id).await.unwrap().unwrap();
        assert_eq!((app.id.as_str(), app.system), (id, system));
    }
    for id in ["com.example.missing", "com.example", "$(id)"] {
        assert_eq!(phone.apps.find(id).await, Ok(None), "{id}");
    }
}

// Open.

/// `front` and `alive` are files that the programs of the test write.
const WINDOWS: &str = r#"case "$1" in
window) echo "  mCurrentFocus=Window{6fba4c1 u0 $(cat "$DISK/front")}"
  echo "  mFocusedApp=ActivityRecord{5d2e8f0 u0 com.example.home/.Home t2}" ;;
activity) echo "    * Hist #0: ActivityRecord{5d2e8f0 u0 com.example.home/.Home t2}" ;;
dropbox) case "$*" in
  "dropbox --file") grep '^/data/system/dropbox/' "$DISK/crashes" | sed 's/^/    /' ;;
  "dropbox --print --file data_app_crash") cat "$DISK/crashes" ;;
  esac 2>/dev/null ;;
esac
true"#;

/// The last program of each look at the phone. What `am` has left for it happens then.
const PROCESSES: &str = r#"echo "  PID NAME"; cat "$DISK/alive" 2>/dev/null
if [ -e "$DISK/later" ]; then mv "$DISK/later" "$DISK/now"; . "$DISK/now"; fi
true"#;

async fn phone_that_opens(am: &str) -> Phone {
    let phone = phone().await;
    phone.has("dumpsys", WINDOWS).has("ps", PROCESSES);
    phone.has("am", am);
    phone.write("front", "com.example.home/com.example.home.Home");
    phone
}

const IN_FRONT: &str = "printf %s com.example.notes/com.example.notes.Main > \"$DISK/front\"
echo ' 921 com.example.notes' > \"$DISK/alive\"\n";
const GONE: &str = "printf %s com.example.home/com.example.home.Home > \"$DISK/front\"
rm -f \"$DISK/alive\"\n";

fn later(script: &str) -> String {
    format!("cat > \"$DISK/later\" <<'LATER'\n{script}\nLATER\n")
}

/// Whoever asked sees whether it stays there, so that nobody waits for that twice.
#[tokio::test]
async fn an_app_is_open_as_soon_as_it_is_in_front() {
    let phone = phone_that_opens(IN_FRONT).await;
    assert_eq!(phone.apps.open(ID).await, Ok(()));
    let said = phone.said();
    let at = said.iter().position(|word| word == "am").unwrap();
    assert_eq!(
        said[at..at + 10],
        [
            "am",
            "start",
            "-a",
            "android.intent.action.MAIN",
            "-c",
            "android.intent.category.LAUNCHER",
            "-f",
            "0x10200000",
            "-n",
            "com.example.notes/.Main$Inner",
        ]
    );
    let looks = said[at..].iter().filter(|word| *word == "ps").count();
    assert_eq!(looks, 1);
}

#[tokio::test]
async fn an_app_that_is_slow_is_waited_for() {
    let phone = phone_that_opens(&later(IN_FRONT)).await;
    assert_eq!(phone.apps.open(ID).await, Ok(()));
}

const SETTINGS: &str = "com.example.settings/.Main";
const BEHIND_THE_SETTINGS: &str = "printf %s com.example.settings/.Main > \"$DISK/front\"
echo ' 921 com.example.notes' > \"$DISK/alive\"\n";

/// Many apps send the person to the settings or to a browser first.
#[tokio::test]
async fn an_app_behind_another_one_that_came_with_it_is_open() {
    let phone = phone_that_opens(BEHIND_THE_SETTINGS).await;
    let start = Instant::now();
    assert_eq!(phone.apps.open(ID).await, Ok(()));
    assert!(start.elapsed() < Duration::from_secs(4));
}

#[tokio::test]
async fn an_app_that_stays_behind_what_was_there_is_not_open() {
    let phone = phone_that_opens(BEHIND_THE_SETTINGS).await;
    phone.write("front", SETTINGS);
    assert_eq!(
        not_opened(phone.apps.open(ID).await),
        "the app was started, but com.example.settings is in front"
    );
}

const ALIVE: &str = "echo ' 921 com.example.notes' > \"$DISK/alive\"\n";

/// Adds a record to those that are there.
fn crash(time: &str, millis: &str, what: &str) -> String {
    format!(
        "cat >> \"$DISK/crashes\" <<END
========================================
{time} data_app_crash (text, 12 bytes)
/data/system/dropbox/data_app_crash@{millis}.txt
Process: com.example.notes
Package: com.example.notes v1

java.lang.IllegalStateException: {what}
	at com.example.notes.Main.onCreate(Main.java:12)
END\n"
    )
}

fn old_crash() -> String {
    crash("2020-01-01 00:00:00", "1577836800000", "an old one")
}

fn new_crash() -> String {
    let (time, millis) = ("$(date '+%Y-%m-%d %H:%M:%S')", "$(date +%s)999");
    crash(time, millis, "boom")
}

#[tokio::test]
async fn a_crash_before_the_first_picture_is_told_with_its_reason() {
    let crash = format!("{GONE}{}{}", old_crash(), new_crash());
    let phone = phone_that_opens(&format!("{ALIVE}{}", later(&crash))).await;
    assert_eq!(
        not_opened(phone.apps.open(ID).await),
        "the app crashed at once: java.lang.IllegalStateException: boom"
    );
}

#[tokio::test]
async fn an_app_that_closes_itself_is_told() {
    let script = format!("{}{ALIVE}{}", old_crash(), later(GONE));
    let phone = phone_that_opens(&script).await;
    assert_eq!(
        not_opened(phone.apps.open(ID).await),
        "the app closed itself at once"
    );
}

#[tokio::test]
async fn whoever_sees_that_an_app_is_gone_can_ask_why() {
    let phone = phone_that_opens(&old_crash()).await;
    let crashed = |since| phone.apps.crashed(ID, Duration::from_secs(since));
    assert_eq!(crashed(5).await, Ok(None), "no record at all");
    phone.apps.shell(&old_crash()).await.unwrap();
    assert_eq!(crashed(5).await, Ok(None), "an old one");
    phone.apps.shell(&new_crash()).await.unwrap();
    let why = "java.lang.IllegalStateException: boom";
    assert_eq!(crashed(5).await, Ok(Some(why.into())));
    let missing = phone.apps.crashed("com.example.missing", Duration::ZERO);
    assert_eq!(missing.await, Err(AppsError::NoSuchApp));
}

const CRASHED_WITHOUT_RECORD: &str =
    "printf %s 'Application Error: com.example.notes:sync' > \"$DISK/front\"
echo ' 921 com.example.notes' > \"$DISK/alive\"\n";
const CRASHED_BEFORE: &str = "printf %s 'Application Error: com.example.notes2' > \"$DISK/front\"
echo ' 921 com.example.notes' > \"$DISK/alive\"\n";

#[tokio::test]
async fn a_crash_dialog_names_the_app_that_crashed() {
    let phone = phone_that_opens(CRASHED_WITHOUT_RECORD).await;
    assert_eq!(
        not_opened(phone.apps.open(ID).await),
        "the app crashed at once"
    );
    let phone = phone_that_opens(CRASHED_BEFORE).await;
    assert_eq!(
        not_opened(phone.apps.open(ID).await),
        "the app was started, but the crash dialog of com.example.notes2 is in front"
    );
    // Somebody closes it in time.
    let phone = phone_that_opens(&format!("{CRASHED_BEFORE}{}", later(IN_FRONT))).await;
    assert_eq!(phone.apps.open(ID).await, Ok(()));
}

#[tokio::test]
async fn a_locked_phone_hides_the_app() {
    let phone = phone_that_opens(
        "printf %s NotificationShade > \"$DISK/front\"\necho ' 921 com.example.notes' > \"$DISK/alive\"",
    )
    .await;
    assert_eq!(
        not_opened(phone.apps.open(ID).await),
        "the app was started, but the lock screen or the notification shade is in front"
    );
}

#[tokio::test]
async fn what_cannot_be_opened_is_not_tried() {
    let phone = phone_that_opens("").await;
    for id in ["com.example.missing", "com.example", "$(id)", "-n", ""] {
        assert_eq!(phone.apps.open(id).await, Err(AppsError::NoSuchApp));
    }
    phone.write("activities", "No activities found\n");
    let why = refused(phone.apps.open(ID).await);
    assert_eq!(why, "this app has no icon, so there is nothing to open");
    assert!(!phone.said().contains(&"am".into()));
}

#[tokio::test]
async fn the_phone_may_refuse_to_open_an_app() {
    let phone = phone_that_opens(
        "echo 'Starting: Intent { cmp=com.example.notes/.Main }'
echo 'Error type 3' >&2
echo 'Error: Activity class {com.example.notes/.Main} does not exist.' >&2",
    )
    .await;
    assert_eq!(
        refused(phone.apps.open(ID).await),
        "Activity class {com.example.notes/.Main} does not exist."
    );
}

// Stop.

#[tokio::test]
async fn stop_ends_the_app_and_nothing_of_the_system() {
    let phone = phone().await;
    phone.has("am", "");
    assert_eq!(phone.apps.stop(ID).await, Ok(()));
    assert!(
        phone
            .said()
            .ends_with(&["am", "force-stop", ID].map(String::from))
    );

    let phone = self::phone().await;
    phone.has("am", "");
    for id in ["com.android.systemui", "com.android.shell", "android"] {
        refused(phone.apps.stop(id).await);
    }
    assert_eq!(phone.apps.stop("a;b").await, Err(AppsError::NoSuchApp));
    assert_eq!(phone.said(), [""; 0]);
    let missing = phone.apps.stop("com.example.missing").await;
    assert_eq!(missing, Err(AppsError::NoSuchApp));
}

// Links.

#[tokio::test]
async fn a_link_reaches_the_phone_as_it_is() {
    for url in [
        "https://example.com/a?b=c&d=e#f",
        "https://example.com/$(touch${IFS}$DISK/bad)`touch $DISK/bad`;touch $DISK/bad",
        "notes://it's/\"quoted\"/' ; touch $DISK/bad ; '",
        "tel:-n",
        "intent://x#Intent;component=com.example.bank/.Pay;end",
        "https://例子.example/搜索?q=👋",
    ] {
        let phone = phone().await;
        phone.has("am", "");
        assert_eq!(phone.apps.open_url(url, None).await, Ok(()), "{url}");
        let words = ["am", "start", "-a", "android.intent.action.VIEW", "-d", url];
        assert_eq!(phone.said(), words);
        assert_eq!(phone.files(), ["activities"], "{url}");
    }
}

#[tokio::test]
async fn an_app_can_be_named_for_a_link() {
    let phone = phone().await;
    phone.has("am", "");
    assert_eq!(phone.apps.open_url("notes:1", Some(ID)).await, Ok(()));
    assert!(
        phone
            .said()
            .ends_with(&["-d", "notes:1", "-p", ID].map(String::from))
    );
    for id in ["com.example.missing", "x y"] {
        let opened = phone.apps.open_url("notes:1", Some(id)).await;
        assert_eq!(opened, Err(AppsError::NoSuchApp));
    }
}

#[tokio::test]
async fn a_link_that_nothing_opens_is_told() {
    let phone = phone().await;
    phone.has(
        "am",
        "echo 'Starting: Intent { dat=notes:Error: xception: }'
[ \"$5\" = notes:good ] || echo 'Error: Activity not started, unable to resolve Intent { }' >&2",
    );
    assert_eq!(phone.apps.open_url("notes:good", None).await, Ok(()));
    assert_eq!(
        refused(phone.apps.open_url("notes:1", None).await),
        "no app on the phone opens this link"
    );
    assert_eq!(
        refused(phone.apps.open_url("notes:1", Some(ID)).await),
        "this app does not open this link"
    );
}

#[tokio::test]
async fn what_is_not_a_link_never_reaches_the_phone() {
    let phone = phone().await;
    phone.has("am", "");
    for text in [
        "",
        "example.com",
        "-n",
        "--user 0",
        ":x",
        "1a:x",
        "a b:c",
        "https://example.com/\nid",
        "https://example.com/\0",
        r"https://evil.example\@good.example/x",
        "https:/evil.example/x",
    ] {
        refused(phone.apps.open_url(text, None).await);
    }
    assert_eq!(phone.said(), [""; 0]);
}

// Install and uninstall.

/// The parts of an installation. Like the real one, `install-write` does not mind when its
/// input ends too early.
fn installer(commit: &str) -> String {
    format!(
        r#"case "$2" in
install-create) echo "Success: created install session [77]" ;;
install-write) echo x > "$DISK/writes"
  head -c "$4" > "$DISK/installed"; echo "Success: streamed $4 bytes" ;;
install-commit) {commit} ;;
install-abandon) echo "$3" > "$DISK/abandoned"; echo Success ;;
esac"#
    )
}

/// Asks a person, who makes the file `confirm`. Ends when the session is abandoned, or with
/// the test.
const ASKS: &str = r#"echo x > "$DISK/asked"
while [ -e "$DISK/asked" ]; do
  if [ -e "$DISK/confirm" ]; then echo Success; exit; fi
  if [ -e "$DISK/abandoned" ]; then echo x > "$DISK/taken-back"; exit 1; fi
  sleep 0.02
done"#;

#[tokio::test]
async fn an_app_arrives_whole_and_waits_for_the_person() {
    let phone = Phone::new().await;
    phone.has("cmd", &installer(ASKS)).has("ps", "echo other");
    let app: Vec<u8> = (0..3_000_000u32).map(|n| ((n * 7) >> 3) as u8).collect();
    let file = phone.write("notes.apk", &app);
    let install = phone.apps.install(&file);
    let person = async {
        phone.until(|phone| !phone.read("asked").is_empty()).await;
        // Whatever else is asked is not held up.
        let other = phone.apps.shell("ps").await.unwrap();
        assert_eq!(other.output, "other\n");
        phone.write("confirm", "");
    };
    let (installed, ()) = tokio::join!(install, person);
    assert_eq!(installed, Ok(()));
    assert!(std::fs::read(phone.path("installed")).unwrap() == app);
    assert_eq!(phone.read("abandoned"), "");
    let said = phone.said();
    let create = [
        "cmd",
        "package",
        "install-create",
        "-r",
        "-t",
        "-S",
        "3000000",
    ];
    assert_eq!(said[..7], create);
}

#[tokio::test]
async fn the_phone_says_why_it_did_not_install() {
    let phone = Phone::new().await;
    let why = "INSTALL_FAILED_NO_MATCHING_ABIS: Failed to extract native libraries, res=-113";
    phone.has(
        "cmd",
        &installer(&format!("echo 'Failure [{why}]'; exit 1")),
    );
    let file = phone.write("notes.apk", "an app");
    assert_eq!(refused(phone.apps.install(&file).await), why);

    phone.has(
        "cmd",
        "echo 'Failure [INSTALL_FAILED_INSUFFICIENT_STORAGE]'",
    );
    let created = refused(phone.apps.install(&file).await);
    assert_eq!(created, "INSTALL_FAILED_INSUFFICIENT_STORAGE");
}

/// It may have done it. What was said before says nothing about that.
#[tokio::test]
async fn a_connection_that_ends_before_the_answer_is_no_refusal() {
    let phone = Phone::new().await;
    let cut = "kill -KILL $PPID";
    phone.has("cmd", &installer(cut)).has("mv", cut);
    let file = phone.write("notes.apk", "an app");
    let installed = phone.apps.install(&file).await;
    assert_eq!(installed, Err(AppsError::NotConnected));
    let to = phone.path("to");
    let pushed = phone.apps.push(&file, to.to_str().unwrap()).await;
    assert_eq!(pushed, Err(AppsError::NotConnected));
}

#[tokio::test]
async fn a_phone_that_stops_reading_says_why() {
    let phone = Phone::new().await;
    phone.has(
        "cmd",
        r#"case "$2" in
install-create) echo "Success: created install session [77]" ;;
install-write) echo "Error: failed to write; No space left on device"; exit 1 ;;
install-abandon) echo "$3" > "$DISK/abandoned" ;;
esac"#,
    );
    let file = phone.write("notes.apk", vec![7; 8_000_000]);
    let why = refused(phone.apps.install(&file).await);
    assert_eq!(why, "Error: failed to write; No space left on device");
    assert_eq!(phone.read("abandoned"), "77\n");
}

#[tokio::test]
async fn nobody_waits_for_the_person_any_more() {
    let phone = Phone::new().await;
    phone.has("cmd", &installer(ASKS));
    let file = phone.write("notes.apk", "an app");
    tokio::select! {
        installed = phone.apps.install(&file) => panic!("{installed:?}"),
        () = phone.until(|phone| !phone.read("asked").is_empty()) => {}
    }
    phone.until(|phone| phone.read("abandoned") == "77\n").await;
    phone.until(|phone| phone.read("taken-back") == "x\n").await;
}

#[tokio::test]
async fn an_app_that_is_still_on_its_way_can_be_given_up() {
    let phone = Phone::new().await;
    phone.has("cmd", &installer("exit 1"));
    let file = phone.sparse("notes.apk", 1 << 30);
    tokio::select! {
        installed = phone.apps.install(&file) => panic!("{installed:?}"),
        () = phone.until(|phone| !phone.read("writes").is_empty()) => {}
    }
    phone.until(|phone| phone.read("abandoned") == "77\n").await;
}

#[tokio::test]
async fn only_a_file_can_be_installed() {
    let phone = Phone::new().await;
    phone.has("cmd", "");
    let missing = refused(phone.apps.install(&phone.path("missing.apk")).await);
    assert!(missing.starts_with("This Mac cannot read the file"));
    assert!(!missing.contains("missing.apk"), "{missing}");
    refused(phone.apps.install(&phone.path("bin")).await);
    assert_eq!(phone.said(), [""; 0]);
}

#[tokio::test]
async fn a_file_is_inspected_without_the_phone() {
    let phone = Phone::new().await;
    let file = phone.write("a.apk", include_bytes!("samples/notes.apk"));
    let package = phone.apps.inspect(&file).await.unwrap();
    assert_eq!(
        (package.name.as_str(), package.id.as_str()),
        ("Sample Notes", ID)
    );
    let two_ids = include_bytes!("samples/twice.apk");
    for other in [&b"not a zip file"[..], two_ids] {
        let other = phone.write("b.apk", other);
        assert_eq!(
            refused(phone.apps.inspect(&other).await),
            "this file is not an Android app (.apk), or a damaged one"
        );
    }
}

#[tokio::test]
async fn only_apps_that_a_person_has_added_are_uninstalled() {
    let phone = phone().await;
    phone.write("verdict", "Success\n");
    assert_eq!(phone.apps.uninstall(ID).await, Ok(()));
    let words = ["cmd", "package", "uninstall", ID].map(String::from);
    assert!(phone.said().ends_with(&words));
    phone.write("verdict", "Failure [DELETE_FAILED_DEVICE_POLICY_MANAGER]\n");
    let why = refused(phone.apps.uninstall(ID).await);
    assert_eq!(why, "DELETE_FAILED_DEVICE_POLICY_MANAGER");

    let phone = self::phone().await;
    refused(phone.apps.uninstall("com.example.system").await);
    for id in ["com.example.missing", "com.example.notes --user 0"] {
        assert_eq!(phone.apps.uninstall(id).await, Err(AppsError::NoSuchApp));
    }
    assert!(!phone.said().contains(&"uninstall".into()));
}

// Logs and crashes.

const LOG: &str = r#"cat <<END
--------- beginning of main
12-24 16:01:02.345 10123  4321  4330 I Notes   : saved 10124 
12-24 16:01:02.346 10124  4322  4331 I Bank    : a secret of 10123 1
12-24 16:01:02.347 10123  4400  4400 E AndroidRuntime: FATAL EXCEPTION: main
12-24 16:01:02.348  1000   900   901 W Settings: opened
12-24 16:01:02.349  1000   800   801 W System  : of another part
12-24 16:01:02.350 radio   950   951 W Radio   : also com.example.system
END"#;

fn texts(logs: &Logs) -> Vec<&str> {
    logs.lines.iter().map(|line| line.text.as_str()).collect()
}

#[tokio::test]
async fn only_lines_of_this_app_are_read() {
    let phone = phone().await;
    phone.has("logcat", LOG);
    let before = now();
    let logs = phone.apps.logs(ID, Duration::from_secs(60)).await.unwrap();
    assert!(logs.complete);
    // Of all its processes, also of one that is gone.
    let expected = [
        "Notes: saved 10124 ",
        "AndroidRuntime: FATAL EXCEPTION: main",
    ];
    assert_eq!(texts(&logs), expected);
    assert_eq!(logs.lines[1].level, "E");
    let since = phone.said().last().cloned().unwrap();
    let since: u64 = since.strip_suffix(".000").unwrap().parse().unwrap();
    assert!((before - 60..=now() - 60).contains(&since));
}

fn now() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.unwrap().as_secs()
}

#[tokio::test]
async fn an_app_that_shares_its_number_is_known_by_its_processes() {
    let phone = phone().await;
    phone.has("logcat", LOG);
    phone.has(
        "ps",
        "echo ' 900 com.example.system'; echo '950 com.example.system:radio'; echo '800 com.example.systemx'",
    );
    let since = Duration::from_secs(5);
    let logs = phone.apps.logs("com.example.system", since).await.unwrap();
    let expected = ["Settings: opened", "Radio: also com.example.system"];
    assert_eq!(texts(&logs), expected);
    assert!(
        !logs.complete,
        "a process that is gone may have written more"
    );

    phone.has("ps", "");
    for id in ["com.example.system", "com.example.one"] {
        let why = refused(phone.apps.logs(id, since).await);
        assert!(why.contains("none is running"), "{why}");
        assert!(why.ends_with("see crash_logs."), "{why}");
    }
}

/// The log has their names, because these are short.
#[tokio::test]
async fn the_first_ten_apps_of_a_phone_are_known_by_name() {
    let phone = Phone::new().await;
    phone.has(
        "cmd",
        "echo package:com.example.notes uid:10005,1010005; echo package:com.example.late uid:10010",
    );
    phone.has(
        "logcat",
        r#"cat <<END
12-24 16:01:02.345 u0_a5  4321  4330 I Notes   : first
12-24 16:01:02.346 u10_a5  4321  4330 I Notes   : no such name is written
12-24 16:01:02.347 1010005  4321  4330 I Notes   : of the tenth user
12-24 16:01:02.348 u0_a50  4321  4330 I Other   : no
12-24 16:01:02.349 10010  4321  4330 I Late    : late
END"#,
    );
    let since = Duration::from_secs(5);
    let logs = phone.apps.logs(ID, since).await.unwrap();
    assert_eq!(texts(&logs), ["Notes: first", "Notes: of the tenth user"]);
    assert!(logs.complete);
    let logs = phone.apps.logs("com.example.late", since).await.unwrap();
    assert_eq!(texts(&logs), ["Late: late"]);
}

#[tokio::test]
async fn the_newest_lines_are_kept() {
    let phone = phone().await;
    phone.has(
        "logcat",
        r#"n=0; while [ $n -lt 700 ]; do
echo "12-24 16:01:02.345 10123  4321  4330 I Notes   : line $n"; n=$((n+1)); done"#,
    );
    let logs = phone.apps.logs(ID, Duration::from_secs(u64::MAX)).await;
    let logs = logs.unwrap();
    assert_eq!((logs.lines.len(), logs.complete), (500, false));
    assert_eq!(texts(&logs)[499], "Notes: line 699");
}

#[tokio::test]
async fn logs_need_an_app_and_a_log() {
    let phone = phone().await;
    phone.has("logcat", "echo 'logcat: Unexpected EOF!' >&2; exit 1");
    let second = Duration::from_secs(1);
    let missing = phone.apps.logs("com.example.missing", second).await;
    assert_eq!(missing, Err(AppsError::NoSuchApp));
    let broken = failed(phone.apps.logs(ID, second).await);
    assert_eq!(broken, "logcat: Unexpected EOF!");
    phone.has("logcat", "echo '--------- beginning of main'");
    let nothing = phone.apps.logs(ID, second).await.unwrap();
    assert!(nothing.lines.is_empty() && nothing.complete);
}

/// Records of two kinds. The one of the other app is so long that only its end is read.
const RECORDS: &str = r#"
folder=/data/system/dropbox
if [ "$*" = "dropbox --file" ]; then
  echo "Drop box contents: 9 entries"
  echo '2026-12-24 10:00:00 data_app_crash (text, 1 bytes)'; echo "    $folder/a@1.txt"
  echo '2026-12-24 11:00:00 data_app_native_crash (text, 1 bytes)'; echo "    $folder/b@2.txt"
  echo '2026-12-24 12:00:00 system_app_crash (text, 1 bytes)'; echo "    $folder/c@3.txt"
  exit
fi
echo "Drop box contents: 9 entries"
case "$4" in
data_app_crash) printf '%s\n' ======================================== \
  '2026-12-24 10:00:00 data_app_crash (text, 1 bytes)' "$folder/a@1.txt" \
  'Process: com.example.notes' \
  'Package: com.example.notes v1' '' 'java.lang.Error: older' '	at a.B.c(B.java:1)' '' ;;
data_app_native_crash) printf '%s\n' ======================================== \
  '2026-12-24 11:00:00 data_app_native_crash (text, 1 bytes)' "$folder/b@2.txt" \
  'Process: com.example.notes' \
  'Package: com.example.notes v1' '' 'signal 11 (SIGSEGV)' '' 'backtrace:' '  #00 pc 1' '' ;;
system_app_crash) printf '%s\n' ======================================== \
  '2026-12-24 12:00:00 system_app_crash (text, 1 bytes)' "$folder/c@3.txt" \
  'Process: com.example.system' '' 'signal 6'
  head -c 1000000 /dev/zero | tr '\0' x
  printf '%s\n' '' '' 'backtrace:' '  #00 pc 2 /lib/of-another-app.so' '' ;;
*) echo '(No entries found.)' ;;
esac"#;

#[tokio::test]
async fn crashes_come_from_every_kind_of_record() {
    let phone = phone().await;
    phone.has("dumpsys", RECORDS);
    let crashes = phone.apps.crashes(ID).await.unwrap();
    let reasons: Vec<_> = crashes.iter().map(|crash| crash.reason.as_str()).collect();
    assert_eq!(reasons, ["signal 11 (SIGSEGV)", "java.lang.Error: older"]);
    assert_eq!(crashes[0].stack, ["#00 pc 1"]);
    assert_eq!(crashes[1].stack, ["at a.B.c(B.java:1)"]);
    assert_eq!(phone.apps.crashes("com.example.notes2").await, Ok(vec![]));
    let missing = phone.apps.crashes("com.example.missing").await;
    assert_eq!(missing, Err(AppsError::NoSuchApp));
}

// Files.

const ODD: &str = "it's $(touch bad); `x`, -n 你好.txt";

#[tokio::test]
async fn a_file_goes_there_and_back() {
    let phone = Phone::new().await;
    let data: Vec<u8> = (0..200_000u32).map(|n| ((n * 31) >> 5) as u8).collect();
    let from = phone.write("from", &data);
    let there = phone.path(ODD);
    let there = there.to_str().unwrap();
    let changed = std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let file = std::fs::File::options().append(true).open(&from).unwrap();
    file.set_modified(changed).unwrap();
    // Also over a file that is there already, and then it says so.
    for is_there in [false, true] {
        assert_eq!(phone.apps.push(&from, there).await, Ok(is_there));
        assert!(std::fs::read(there).unwrap() == data);
        let about = std::fs::metadata(there).unwrap();
        assert_eq!(about.modified().unwrap(), changed, "as old as it was");
    }
    let back = phone.write("back", "old");
    assert_eq!(phone.apps.pull(there, &back).await, Ok(()));
    assert!(std::fs::read(&back).unwrap() == data);
    let empty = phone.write("empty", "");
    assert_eq!(phone.apps.push(&empty, there).await, Ok(true));
    assert_eq!(phone.apps.pull(there, &back).await, Ok(()));
    assert_eq!(phone.read("back"), "");
    assert_eq!(
        phone.files(),
        ["back", "empty", "from", ODD],
        "nothing else"
    );
}

#[tokio::test]
async fn only_regular_files_are_sent() {
    let phone = Phone::new().await;
    let file = phone.write("file", "data");
    let link = phone.path("link");
    std::os::unix::fs::symlink(&file, &link).unwrap();
    let large = phone.sparse("large", (1 << 30) + 1);
    let to = phone.path("to");
    let to = to.to_str().unwrap();
    for from in [&link, &phone.path("bin"), Path::new("/dev/zero"), &large] {
        refused(phone.apps.push(from, to).await);
        refused(phone.apps.pull(from.to_str().unwrap(), Path::new(to)).await);
    }
    let missing = refused(phone.apps.push(&phone.path("missing"), to).await);
    assert!(missing.starts_with("This Mac cannot read the file"));
    let missing = phone.path("missing");
    refused(
        phone
            .apps
            .pull(missing.to_str().unwrap(), Path::new(to))
            .await,
    );
    assert_eq!(phone.files(), ["file", "large", "link"]);
}

/// The app of this Mac has made sure that a path stays in the folder that a person chose. After
/// that, somebody could still put a link in the place of a folder on the way.
#[tokio::test]
async fn a_link_on_the_way_to_a_file_is_not_followed() {
    let phone = Phone::new().await;
    let secret = phone.path("private");
    std::fs::create_dir(&secret).unwrap();
    std::fs::write(secret.join("key"), "secret").unwrap();
    std::os::unix::fs::symlink(&secret, phone.path("sub")).unwrap();
    let to = phone.path("to");
    let to = to.to_str().unwrap();
    let told = |result| {
        let why = refused::<()>(result);
        assert_eq!(why, "there is a link in the path of the file on this Mac");
    };
    for from in ["sub/key", "sub/../private/key"] {
        told(phone.apps.push(&phone.path(from), to).await.map(drop));
        told(phone.apps.install(&phone.path(from)).await);
        told(phone.apps.inspect(&phone.path(from)).await.map(drop));
    }
    let file = phone.write("file", "data");
    let file = file.to_str().unwrap();
    for to in ["sub/key", "sub/new"] {
        told(phone.apps.pull(file, &phone.path(to)).await);
    }
    assert_eq!(phone.read("private/key"), "secret");
    assert_eq!(std::fs::read_dir(&secret).unwrap().count(), 1);
    assert_eq!(phone.files(), ["file", "private", "sub"]);
}

/// The folder is the one that was there at the start, wherever its path leads later.
#[tokio::test]
async fn a_folder_that_is_swapped_for_a_link_meanwhile_gets_nothing_elsewhere() {
    let phone = Phone::new().await;
    let large = phone.write("large", vec![1; 100_000_000]);
    for name in ["private", "sub"] {
        std::fs::create_dir(phone.path(name)).unwrap();
    }
    phone.write("private/new", "secret");
    let begun = |phone: &Phone| {
        let mut parts = std::fs::read_dir(phone.path("sub")).unwrap();
        parts.next().is_some()
    };
    let to = phone.path("sub/new");
    let pull = phone.apps.pull(large.to_str().unwrap(), &to);
    let swap = async {
        phone.until(begun).await;
        std::fs::rename(phone.path("sub"), phone.path("moved")).unwrap();
        std::os::unix::fs::symlink(phone.path("private"), phone.path("sub")).unwrap();
    };
    let (pulled, ()) = tokio::join!(pull, swap);
    assert_eq!(pulled, Ok(()));
    assert_eq!(phone.read("private/new"), "secret");
    let moved = std::fs::metadata(phone.path("moved/new")).unwrap();
    assert_eq!(moved.len(), 100_000_000);
}

#[tokio::test]
async fn a_place_has_to_be_a_whole_path_of_a_file() {
    let phone = Phone::new().await;
    let file = phone.write("file", "data");
    let folder = phone.path("bin");
    let folder = folder.to_str().unwrap();
    let slash = format!("{folder}/");
    for place in ["", "file", "../file", "-rf", "/", folder, &slash, "/a\0b"] {
        refused(phone.apps.push(&file, place).await);
        refused(phone.apps.pull(place, &phone.path("back")).await);
    }
    refused(
        phone
            .apps
            .pull(file.to_str().unwrap(), &phone.path("bin"))
            .await,
    );
    assert_eq!(phone.files(), ["file"]);
}

#[tokio::test]
async fn a_phone_that_cannot_write_says_why() {
    let phone = Phone::new().await;
    // Longer than any buffer in between: the answer comes before the end of the file.
    let file = phone.write("file", vec![1; 20_000_000]);
    let nowhere = phone.path("file/to");
    let why = refused(phone.apps.push(&file, nowhere.to_str().unwrap()).await);
    assert_eq!(why, "couldn't create file: Read-only file system");
}

#[tokio::test]
async fn a_transfer_that_was_given_up_leaves_the_old_file() {
    let phone = Phone::new().await;
    let large = phone.write("large", vec![1; 300_000_000]);
    let old = phone.write("old", "old");
    let push = phone.apps.push(&large, old.to_str().unwrap());
    give_up(&phone, push).await;
    let pull = phone.apps.pull(large.to_str().unwrap(), &old);
    give_up(&phone, pull).await;
}

#[tokio::test]
async fn a_whole_file_that_was_given_up_is_not_left_there() {
    let phone = Phone::new().await;
    let file = phone.write("file", "data");
    let hold = phone.write("hold", "");
    let to = phone.path("to");
    let arrived = |phone: &Phone| {
        let part = phone.files().into_iter().find(|name| name.starts_with('.'));
        part.is_some_and(|part| phone.read(&part) == "data")
    };
    tokio::select! {
        done = phone.apps.push(&file, to.to_str().unwrap()) => panic!("{done:?}"),
        () = phone.until(arrived) => {}
    }
    std::fs::remove_file(hold).unwrap();
    phone.until(|phone| phone.files() == ["file"]).await;
}

#[tokio::test]
async fn a_place_that_takes_no_file_is_told_and_nothing_stays() {
    let phone = Phone::new().await;
    let file = phone.write("file", "data");
    phone.has(
        "mv",
        "echo \"mv: bad '$3': Operation not permitted\" >&2; exit 1",
    );
    let to = phone.path("to");
    let to = to.to_str().unwrap();
    let why = refused(phone.apps.push(&file, to).await);
    assert_eq!(why, format!("mv: bad '{to}': Operation not permitted"));
    assert_eq!(phone.files(), ["file"]);
}

/// As soon as a part of the file is there.
async fn give_up<T: std::fmt::Debug>(phone: &Phone, transfer: Done<'_, T>) {
    tokio::select! {
        done = transfer => panic!("{done:?}"),
        () = phone.until(|phone| phone.files().len() == 3) => {}
    }
    phone.until(|phone| phone.files().len() == 2).await;
    assert_eq!(phone.files(), ["large", "old"]);
    assert_eq!(phone.read("old"), "old");
}

#[tokio::test]
async fn a_folder_that_takes_no_files_is_told() {
    let phone = Phone::new().await;
    let file = phone.write("file", "data");
    let folder = phone.path("closed");
    std::fs::create_dir(&folder).unwrap();
    std::fs::set_permissions(&folder, PermissionsExt::from_mode(0o500)).unwrap();
    let why = refused(
        phone
            .apps
            .pull(file.to_str().unwrap(), &folder.join("x"))
            .await,
    );
    assert!(why.starts_with("This Mac cannot write the file"), "{why}");
}

// Shell.

#[tokio::test]
async fn a_command_gives_its_output_and_its_code() {
    let phone = Phone::new().await;
    let shell = |command: &'static str| phone.apps.shell(command);
    let result = shell("echo one; echo two >&2; exit 3").await.unwrap();
    assert_eq!((result.code, result.complete), (3, true));
    let mut lines: Vec<_> = result.output.lines().collect();
    lines.sort_unstable();
    assert_eq!(lines, ["one", "two"]);

    let quoted = shell("printf '%s|' \"it's\" 'a b' $((1+1)); cat").await;
    assert_eq!(quoted.unwrap().output, "it's|a b|2|", "and no input");
    assert_eq!(shell("true").await.unwrap().output, "");
    assert_ne!(shell("echo 'open").await.unwrap().code, 0);
    let no_option = shell("-x").await.unwrap().code;
    assert_eq!(no_option, 127, "a command that is not there");
    refused(shell("echo \0").await);
    refused(phone.apps.shell(&"x".repeat(70_000)).await);
}

#[tokio::test]
async fn a_long_output_is_cut() {
    let phone = Phone::new().await;
    let long = "head -c 65536 /dev/zero | tr '\\0' a";
    let result = phone.apps.shell(long).await.unwrap();
    assert_eq!((result.output.len(), result.complete), (65_536, true));
    let result = phone.apps.shell(&format!("{long}; echo b; exit 4")).await;
    let result = result.unwrap();
    assert_eq!((result.output.len(), result.complete), (65_536, false));
    assert_eq!(result.code, 4);
}

#[tokio::test]
async fn an_output_that_is_no_text_is_not_longer_either() {
    let phone = Phone::new().await;
    let apps = &phone.apps;
    // Each byte that is no text becomes a sign of three bytes.
    let shell = |count: u32| {
        let command = format!("head -c {count} /dev/zero | tr '\\0' '\\377'");
        async move { apps.shell(&command).await.unwrap() }
    };
    let result = shell(21_845).await;
    assert_eq!((result.output.len(), result.complete), (65_535, true));
    let result = shell(21_846).await;
    assert_eq!((result.output.len(), result.complete), (65_535, false));
    assert!(result.output.chars().all(|c| c == '\u{FFFD}'));
}

#[tokio::test]
async fn a_command_ends_with_all_it_has_started_when_we_leave() {
    let phone = Phone::new().await;
    let command = "(while :; do echo x >> $DISK/beats; sleep 0.02; done) & sleep 100";
    tokio::select! {
        result = phone.apps.shell(command) => panic!("{result:?}"),
        () = phone.until(|phone| !phone.read("beats").is_empty()) => {}
    }
    no_more_beats(&phone).await;
}

async fn no_more_beats(phone: &Phone) {
    for _ in 0..20 {
        let beats = phone.read("beats");
        tokio::time::sleep(Duration::from_millis(300)).await;
        if phone.read("beats") == beats {
            return;
        }
    }
    panic!("still running");
}

#[tokio::test]
async fn nothing_goes_on_after_a_command_has_ended() {
    let phone = Phone::new().await;
    let beat = "while [ -d $DISK ]; do echo x >> $DISK/beats; sleep 0.02; done";
    let command = format!(
        "nohup sh -c '{beat}' >/dev/null 2>&1 &
         until [ -e $DISK/beats ]; do sleep 0.01; done; echo started; exit 5"
    );
    let result = phone.apps.shell(&command).await.unwrap();
    assert_eq!((result.code, result.output.as_str()), (5, "started\n"));
    no_more_beats(&phone).await;
}

#[tokio::test]
async fn a_command_does_not_wait_for_what_it_leaves_behind() {
    let phone = Phone::new().await;
    let start = Instant::now();
    // It keeps the output open.
    let result = phone.apps.shell("sleep 45 & echo started; exit 5").await;
    let result = result.unwrap();
    assert_eq!((result.code, result.output.as_str()), (5, "started\n"));
    assert!(start.elapsed() < Duration::from_secs(15));
}

#[tokio::test]
async fn a_command_that_was_killed_has_a_code() {
    let phone = Phone::new().await;
    let result = phone.apps.shell("echo one; kill -KILL $$").await.unwrap();
    assert_eq!(result.code, 128 + 9);
    assert!(result.output.starts_with("one\n"), "{:?}", result.output);
}

#[tokio::test]
async fn a_file_that_shrinks_is_not_waited_for() {
    let phone = Phone::new().await;
    let adb = phone.apps.adb();
    let sent = adb.feed("head -c 10", &b"short"[..], 10).await;
    assert_eq!(sent.unwrap_err().to_string(), "the file became shorter");
}

// The connection.

async fn server(then: Then) -> AndroidApps {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut apps = AndroidApps::new("DEMO-1");
    apps.port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let mut open = Vec::new();
        loop {
            let (mut host, _) = listener.accept().await.unwrap();
            let _ = then.answer(&mut host).await;
            if let Then::SaysNothing = then {
                open.push(host);
            }
        }
    });
    apps
}

#[derive(Clone, Copy)]
enum Then {
    Fails(&'static str),
    HangsUp,
    SaysNothing,
}

impl Then {
    async fn answer(self, host: &mut TcpStream) -> std::io::Result<()> {
        service(host).await?;
        if let Self::Fails(why) = self {
            let text = format!("FAIL{:04x}{why}", why.len());
            return host.write_all(text.as_bytes()).await;
        }
        host.write_all(b"OKAY").await?;
        let service = service(host).await?;
        host.write_all(b"OKAY").await?;
        if matches!(self, Self::HangsUp) && service.starts_with("shell") {
            host.write_all(&packet(1, b"some")).await?;
        }
        Ok(())
    }
}

/// Everything that asks the phone.
async fn all(apps: &AndroidApps, file: &Path) -> Vec<(&'static str, AppsError)> {
    let to = file.with_file_name("pulled");
    let second = Duration::from_secs(1);
    vec![
        ("list", apps.list().await.unwrap_err()),
        ("find", apps.find(ID).await.unwrap_err()),
        ("open", apps.open(ID).await.unwrap_err()),
        ("stop", apps.stop(ID).await.unwrap_err()),
        ("open_url", apps.open_url("a:b", None).await.unwrap_err()),
        ("install", apps.install(file).await.unwrap_err()),
        ("uninstall", apps.uninstall(ID).await.unwrap_err()),
        ("logs", apps.logs(ID, second).await.unwrap_err()),
        ("crashes", apps.crashes(ID).await.unwrap_err()),
        ("crashed", apps.crashed(ID, second).await.unwrap_err()),
        ("push", apps.push(file, "/sdcard/x").await.unwrap_err()),
        ("pull", apps.pull("/sdcard/x", &to).await.unwrap_err()),
        ("shell", apps.shell("true").await.unwrap_err()),
    ]
}

#[tokio::test]
async fn a_phone_that_is_gone_is_told_by_every_call() {
    let phone = Phone::new().await;
    let file = phone.write("file", "data");
    let mut nobody = AndroidApps::new("DEMO-1");
    nobody.port = {
        let free = TcpListener::bind("127.0.0.1:0").await.unwrap();
        free.local_addr().unwrap().port()
    };
    for apps in [
        nobody,
        server(Then::Fails("device 'DEMO-1' not found")).await,
        server(Then::Fails("device unauthorized.")).await,
        server(Then::HangsUp).await,
    ] {
        for (call, error) in all(&apps, &file).await {
            assert_eq!(error, AppsError::NotConnected, "{call}");
        }
    }
    let other = server(Then::Fails("something about DEMO-1")).await;
    let words = failed(other.shell("true").await);
    assert_eq!(words, "something about X", "never the serial");
    assert_eq!(phone.files(), ["file"]);
}

#[tokio::test(start_paused = true)]
async fn a_phone_that_says_nothing_is_not_waited_for_for_ever() {
    let phone = Phone::new().await;
    let file = phone.write("file", "data");
    let apps = server(Then::SaysNothing).await;
    let start = Instant::now();
    for (call, error) in all(&apps, &file).await {
        assert_eq!(error, AppsError::Timeout, "{call}");
    }
    assert!(
        start.elapsed() < Duration::from_secs(10),
        "the clock is not real"
    );
}
