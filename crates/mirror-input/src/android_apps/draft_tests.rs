use super::super::apk;
use super::super::fake::Phone;
use super::*;

/// Like `cmd` of a phone. `install-commit` runs `commit`, and only then the app is there.
fn cmd(commit: &str) -> String {
    format!(
        r#"case "$1 $2" in
"package path") if [ -e "$DISK/app" ]; then echo "package:$DISK/app"; fi ;;
"package install-create") echo "Success: created install session [7]" ;;
"package install-write") head -c "$4" > "$DISK/new"; echo "Success: streamed $4 bytes" ;;
"package install-commit") {commit} ;;
"package install-abandon") echo Success ;;
"package uninstall") if [ -e "$DISK/app" ]; then rm "$DISK/app"; echo Success
  else echo "Failure [DELETE_FAILED_INTERNAL_ERROR]"; fi ;;
"companiondevice list") echo "Max ID: 6"; echo "Association ID | Package Name | Mac Address"
  echo "2 | com.example.watch | 02:41:4d:44:52:46"
  if [ -e "$DISK/pair" ]; then echo "6 | com.android.shell | 02:41:4d:44:52:46"; fi ;;
"companiondevice associate") echo "$3 $4 $5 $6 $7" >> "$DISK/pair" ;;
"companiondevice disassociate") rm -f "$DISK/pair" ;;
esac"#
    )
}

const AGREES: &str = r#"mv "$DISK/new" "$DISK/app"; echo Success"#;
const REFUSES: &str = r#"echo "Failure [INSTALL_FAILED_ABORTED: User rejected permissions]""#;

async fn phone(sdk: &str, user: &str, wechat: &str, commit: &str) -> Phone {
    let phone = Phone::new().await;
    phone
        .has("getprop", &format!("echo {sdk}"))
        .has("am", &format!("echo {user}"))
        .has("dumpsys", &format!("echo '    versionCode=1'\n{wechat}"))
        .has("sha256sum", "exec shasum -a 256 \"$@\"")
        .has("cmd", &cmd(commit));
    phone
}

const KNOWN_WECHAT: &str = "echo '    versionName=8.0.79'; echo '    versionName=8.0.1'";

async fn good_phone() -> Phone {
    phone("36", "0", KNOWN_WECHAT, AGREES).await
}

fn pin(phone: &Phone) -> String {
    phone.read("tmp/agentmobile-draft.sha256")
}

async fn check(phone: &Phone) -> KeyboardState {
    phone.apps.keyboard(KeyboardAction::Check).await.unwrap()
}

fn times(phone: &Phone, word: &str) -> usize {
    phone.said().iter().filter(|said| *said == word).count()
}

#[test]
fn the_file_that_comes_along_is_our_keyboard() {
    assert_eq!(apk::read(std::io::Cursor::new(APK)).unwrap().id, ID);
}

#[tokio::test]
async fn a_look_changes_nothing() {
    let phone = good_phone().await;
    assert_eq!(check(&phone).await, KeyboardState::Missing);
    assert_eq!(phone.files(), [""; 0]);
    assert_eq!(phone.temporary(), [""; 0]);
}

#[tokio::test]
async fn it_is_only_offered_where_it_works() {
    for (sdk, user, wechat) in [
        ("35", "0", KNOWN_WECHAT),
        ("", "0", KNOWN_WECHAT),
        ("36", "10", KNOWN_WECHAT),
        ("36", "0", "echo '    versionName=8.0.80'"),
        ("36", "0", "echo 'Unable to find package: com.tencent.mm'"),
    ] {
        let phone = phone(sdk, user, wechat, AGREES).await;
        assert_eq!(check(&phone).await, KeyboardState::Unsupported);
        let installed = phone.apps.keyboard(KeyboardAction::Install).await;
        assert_eq!(installed, Ok(KeyboardState::Unsupported));
        assert_eq!(phone.files(), [""; 0], "{sdk} {user} {wechat}");
    }
    let newer = phone("37", "0", KNOWN_WECHAT, AGREES).await;
    assert_eq!(check(&newer).await, KeyboardState::Missing);
}

#[tokio::test]
async fn one_click_installs_pins_and_pairs() {
    let phone = good_phone().await;
    let installed = phone.apps.keyboard(KeyboardAction::Install).await;
    assert_eq!(installed, Ok(KeyboardState::Ready));
    assert_eq!(std::fs::read(phone.path("app")).unwrap(), APK);
    assert_eq!(pin(&phone), format!("{}\n", digest()));
    let pair = "0 com.android.shell 02:41:4D:44:52:46 \
                android.app.role.COMPANION_DEVICE_APP_STREAMING true\n";
    assert_eq!(phone.read("pair"), pair);
    assert_eq!(check(&phone).await, KeyboardState::Ready);

    // A second click has nothing left to do.
    let again = phone.apps.keyboard(KeyboardAction::Install).await;
    assert_eq!(again, Ok(KeyboardState::Ready));
    assert_eq!(times(&phone, "install-create"), 1);
    assert_eq!(times(&phone, "associate"), 1);
    assert_eq!(times(&phone, "uninstall"), 0);
}

#[tokio::test]
async fn it_never_becomes_the_keyboard_of_the_phone() {
    let phone = good_phone().await;
    phone.has("ime", "").has("settings", "");
    phone.apps.keyboard(KeyboardAction::Install).await.unwrap();
    phone.apps.keyboard(KeyboardAction::Remove).await.unwrap();
    assert_eq!(times(&phone, "ime") + times(&phone, "settings"), 0);
}

#[tokio::test]
async fn another_build_is_replaced_and_the_pair_is_kept() {
    let phone = good_phone().await;
    phone.write("app", "an older build");
    phone.write("pair", "");
    phone.write("tmp/agentmobile-draft.sha256", "of the older build\n");
    assert_eq!(check(&phone).await, KeyboardState::Missing);
    let installed = phone.apps.keyboard(KeyboardAction::Install).await;
    assert_eq!(installed, Ok(KeyboardState::Ready));
    assert_eq!(times(&phone, "uninstall"), 1);
    assert_eq!(times(&phone, "associate"), 0);
    assert_eq!(std::fs::read(phone.path("app")).unwrap(), APK);
}

#[tokio::test]
async fn what_is_half_there_is_completed_without_asking_the_phone_again() {
    for lost in ["pair", "tmp/agentmobile-draft.sha256"] {
        let phone = good_phone().await;
        phone.apps.keyboard(KeyboardAction::Install).await.unwrap();
        std::fs::remove_file(phone.path(lost)).unwrap();
        assert_eq!(check(&phone).await, KeyboardState::Missing, "{lost}");
        let installed = phone.apps.keyboard(KeyboardAction::Install).await;
        assert_eq!(installed, Ok(KeyboardState::Ready), "{lost}");
        assert_eq!(times(&phone, "install-create"), 1, "{lost}");
    }
}

#[tokio::test]
async fn a_no_on_the_phone_leaves_nothing_behind() {
    let phone = phone("36", "0", KNOWN_WECHAT, REFUSES).await;
    let installed = phone.apps.keyboard(KeyboardAction::Install).await;
    assert_eq!(installed, Err(SetupError::Other));
    assert_eq!(pin(&phone), "");
    assert_eq!(phone.read("pair"), "");
    assert_eq!(check(&phone).await, KeyboardState::Missing);
}

#[tokio::test]
async fn a_phone_that_cannot_pair_is_an_error() {
    let phone = good_phone().await;
    phone.has(
        "cmd",
        &cmd(AGREES).replace(
            "echo \"$3 $4 $5 $6 $7\" >> \"$DISK/pair\"",
            "echo no such role",
        ),
    );
    let installed = phone.apps.keyboard(KeyboardAction::Install).await;
    assert_eq!(installed, Err(SetupError::Other));
}

#[tokio::test]
async fn removing_takes_all_of_it_away() {
    let phone = good_phone().await;
    phone.apps.keyboard(KeyboardAction::Install).await.unwrap();
    std::fs::remove_file(phone.path("new")).unwrap_or_default();
    let removed = phone.apps.keyboard(KeyboardAction::Remove).await;
    assert_eq!(removed, Ok(KeyboardState::Missing));
    assert_eq!(phone.files(), [""; 0]);
    assert_eq!(phone.temporary(), [""; 0]);

    // Nothing is left to remove, which is what was asked for.
    let again = phone.apps.keyboard(KeyboardAction::Remove).await;
    assert_eq!(again, Ok(KeyboardState::Missing));
}

#[tokio::test]
async fn it_can_still_be_removed_after_an_update_of_wechat() {
    let phone = good_phone().await;
    phone.apps.keyboard(KeyboardAction::Install).await.unwrap();
    phone.has("dumpsys", "echo '    versionName=8.0.99'");
    assert_eq!(check(&phone).await, KeyboardState::Ready);
    let removed = phone.apps.keyboard(KeyboardAction::Remove).await;
    assert_eq!(removed, Ok(KeyboardState::Unsupported));
}
