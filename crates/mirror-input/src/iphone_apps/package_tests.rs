use std::fs;
use std::process::Command as Run;

use idevice::usbmuxd::UsbmuxdAddr;

use super::*;

/// A folder that goes away with the test.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let folder = format!("mirror-input-package-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(folder);
        fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }

    fn write(&self, path: &str, content: &[u8]) -> PathBuf {
        let file = self.0.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, content).unwrap();
        file
    }

    #[cfg(unix)]
    /// Opening it waits for somebody at its other end, who only comes after five seconds.
    fn pipe(&self, path: &str) -> PathBuf {
        let pipe = self.write(path, b"");
        fs::remove_file(&pipe).unwrap();
        let made = Run::new("/usr/bin/mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        let late = pipe.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(5));
            // For both directions, because that does not wait itself.
            let _ = fs::File::options().read(true).write(true).open(late);
        });
        pipe
    }

    /// With everything in `Payload`.
    fn ipa(&self, name: &str) -> PathBuf {
        let ipa = self.0.join(name);
        if cfg!(windows) {
            fs::write(&ipa, zip(&self.0)).unwrap();
            return ipa;
        }
        let zip = Run::new("/usr/bin/zip")
            .args(["-qr", name, "Payload"])
            .current_dir(&self.0)
            .status();
        assert!(zip.unwrap().success());
        ipa
    }
}

/// What is in its `Payload`, not compressed. No program of Windows packs every name.
fn zip(folder: &Path) -> Vec<u8> {
    const UTF8: u16 = 1 << 11;
    let (mut files, mut list, mut count) = (Vec::new(), Vec::new(), 0_u16);
    let mut left = vec![folder.join("Payload")];
    while let Some(path) = left.pop() {
        if path.is_dir() {
            left.extend(
                fs::read_dir(&path)
                    .unwrap()
                    .map(|entry| entry.unwrap().path()),
            );
            continue;
        }
        let content = fs::read(&path).unwrap();
        let name = path.strip_prefix(folder).unwrap().to_str().unwrap();
        let name = name.replace('\\', "/");
        let mut sum = agent_mobile_core::flate2::Crc::new();
        sum.update(&content);
        let size = u32::try_from(content.len()).unwrap();
        // Version, flags, method and time.
        let mut about = [20, UTF8, 0, 0, 0x21].map(u16::to_le_bytes).concat();
        about.extend([sum.sum(), size, size].map(u32::to_le_bytes).concat());
        about.extend([name.len() as u16, 0].map(u16::to_le_bytes).concat());
        let at = u32::try_from(files.len()).unwrap();
        files.extend([b"PK\x03\x04", &about[..], name.as_bytes(), &content].concat());
        let rest = [&[0; 10][..], &at.to_le_bytes(), name.as_bytes()].concat();
        list.extend([b"PK\x01\x02\x14\0", &about[..], &rest].concat());
        count += 1;
    }
    let (size, at) = (list.len() as u32, files.len() as u32);
    files.extend(list);
    files.extend(b"PK\x05\x06\0\0\0\0");
    files.extend([count, count].map(u16::to_le_bytes).concat());
    files.extend([size, at].map(u32::to_le_bytes).concat());
    files.extend([0; 2]);
    files
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn info(id: &str, platform: &str) -> Dictionary {
    let mut info = Dictionary::new();
    info.insert("CFBundleIdentifier".into(), id.into());
    info.insert("CFBundleDisplayName".into(), "罗勒".into());
    info.insert("CFBundleName".into(), "Basil".into());
    info.insert("CFBundleShortVersionString".into(), "1.2".into());
    let platforms = Value::Array(vec![platform.into()]);
    info.insert("CFBundleSupportedPlatforms".into(), platforms);
    info
}

fn binary(info: &Dictionary) -> Vec<u8> {
    let mut bytes = Vec::new();
    plist::to_writer_binary(&mut bytes, info).unwrap();
    bytes
}

fn xml(info: &Dictionary) -> Vec<u8> {
    let mut bytes = Vec::new();
    plist::to_writer_xml(&mut bytes, info).unwrap();
    bytes
}

fn basil() -> Package {
    Package {
        name: "罗勒".into(),
        id: "com.example.basil".into(),
        version: Some("1.2".into()),
    }
}

fn why(result: Result<Package, AppsError>) -> String {
    match result {
        Err(AppsError::Refused(why)) => why,
        other => panic!("not refused: {other:?}"),
    }
}

#[tokio::test]
async fn an_app_folder_says_what_it_is() {
    let scratch = Scratch::new("folder");
    let info = info("com.example.basil", "iPhoneOS");
    scratch.write("My 罗勒.app/Info.plist", &binary(&info));
    scratch.write("My 罗勒.app/_CodeSignature/CodeResources", b"x");
    let app = scratch.0.join("My 罗勒.app");
    assert_eq!(inspect(&app).await, Ok(basil()));
}

#[tokio::test]
async fn an_ipa_says_what_the_outer_app_is() {
    let scratch = Scratch::new("ipa");
    let watch = "Payload/My 罗勒 [1].app/Watch/W.app";
    let app = "Payload/My 罗勒 [1].app";
    let inner = info("com.example.watch", "WatchOS");
    scratch.write(&format!("{watch}/Info.plist"), &binary(&inner));
    scratch.write(&format!("{watch}/_CodeSignature/CodeResources"), b"x");
    let outer = info("com.example.basil", "iPhoneOS");
    scratch.write(&format!("{app}/Info.plist"), &xml(&outer));

    let unsigned = why(inspect(&scratch.ipa("unsigned.ipa")).await);
    assert!(unsigned.contains("not signed"), "{unsigned}");
    scratch.write(&format!("{app}/_CodeSignature/CodeResources"), b"x");
    for name in ["Signed (1).IPA", "罗勒.ipa"] {
        assert_eq!(inspect(&scratch.ipa(name)).await, Ok(basil()), "{name}");
    }
}

#[cfg(target_os = "macos")]
/// As many do on a Mac. It keeps what macOS notes about a folder in a file next to it, `._Basil.app`.
#[tokio::test]
async fn an_ipa_may_be_packed_with_ditto() {
    let scratch = Scratch::new("ditto");
    let info = binary(&info("com.example.basil", "iPhoneOS"));
    scratch.write("Payload/Basil.app/Info.plist", &info);
    scratch.write("Payload/Basil.app/_CodeSignature/CodeResources", b"x");
    let run = |program: &str, words: &[&str]| {
        let mut run = Run::new(program);
        let done = run.args(words).current_dir(&scratch.0).output().unwrap();
        assert!(done.status.success(), "{done:?}");
        String::from_utf8_lossy(&done.stdout).into_owned()
    };
    let note = ["-w", "com.example.note", "x", "Payload/Basil.app"];
    run("/usr/bin/xattr", &note);
    let pack = ["-c", "-k", "--keepParent", "Payload", "basil.ipa"];
    run("/usr/bin/ditto", &pack);
    let names = run(super::super::ipa::TAR, &["-tf", "basil.ipa"]);
    assert!(names.contains("Payload/._Basil.app\n"), "{names}");
    assert_eq!(inspect(&scratch.0.join("basil.ipa")).await, Ok(basil()));
}

/// What is sent goes by the first folder in the file, and a person is asked about the app in it.
#[tokio::test]
async fn an_ipa_with_more_than_one_app_is_refused() {
    let info = binary(&info("com.example.basil", "iPhoneOS"));
    for (name, other) in [
        ("carrier", "X.bundle/Info.plist"),
        ("flat", "X.bundle"),
        ("hidden", "._X.bundle"),
        ("two", "Mint.app/Info.plist"),
        ("folder", "Other/Info.plist"),
    ] {
        let scratch = Scratch::new(name);
        scratch.write("Payload/Basil.app/Info.plist", &info);
        scratch.write("Payload/Basil.app/_CodeSignature/CodeResources", b"x");
        scratch.write("Payload/Basil.app/Assets.bundle/Info.plist", b"x");
        scratch.write("Payload/.DS_Store", b"x");
        assert_eq!(inspect(&scratch.ipa("one.ipa")).await, Ok(basil()));
        scratch.write(&format!("Payload/{other}"), &info);
        let why = why(inspect(&scratch.ipa("more.ipa")).await);
        assert!(why.contains("exactly one app"), "{why}");
    }
}

#[tokio::test]
async fn files_that_are_no_iphone_packages_are_refused() {
    let scratch = Scratch::new("others");
    let missing = why(inspect(&scratch.0.join("gone.ipa")).await);
    assert!(missing.contains("no such file"), "{missing}");

    let apk = scratch.write("basil.apk", b"PK");
    let no_folder = scratch.write("Basil.app", b"text");
    for file in [&apk, &no_folder, &scratch.0] {
        let why = why(inspect(file).await);
        assert!(why.contains("not a package for an iPhone"), "{why}");
    }
    let broken = scratch.write("broken.ipa", b"this is not a zip file");
    let empty = scratch.write("Empty.app/readme", b"");
    for file in [broken.as_path(), empty.parent().unwrap()] {
        let why = why(inspect(file).await);
        assert!(why.contains("Info.plist"), "{why}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_pipe_is_refused_without_waiting_for_its_other_end() {
    use std::time::Instant;
    let scratch = Scratch::new("pipe");
    let begun = Instant::now();
    let whole = why(inspect(&scratch.pipe("basil.ipa")).await);
    assert!(whole.contains("not a package for an iPhone"), "{whole}");
    let inside = scratch.pipe("Basil.app/Info.plist");
    let inside = why(inspect(inside.parent().unwrap()).await);
    assert!(inside.contains("Info.plist"), "{inside}");
    assert!(begun.elapsed() < std::time::Duration::from_secs(4));
}

/// Time only passes while the test has nothing to do, so it is over at the first pause of `tar`.
/// On Windows another thread reads the file, and for that the time waits.
#[cfg(unix)]
#[tokio::test(start_paused = true)]
async fn a_slow_file_is_not_blamed_on_the_phone() {
    let scratch = Scratch::new("slow");
    scratch.write("Payload/Basil.app/Info.plist", &vec![0; 8 << 20]);
    let slow = why(inspect(&scratch.ipa("slow.ipa")).await);
    assert!(slow.contains("in time"), "{slow}");
    assert!(slow.contains("macOS"), "{slow}");
}

#[cfg(unix)]
#[tokio::test]
async fn a_file_that_may_not_be_read_is_not_called_missing() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("closed");
    let file = scratch.write("closed.ipa", b"PK");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
    let why = why(inspect(&file).await);
    assert!(why.contains("cannot read"), "{why}");
}

/// There is no phone behind this provider, so getting as far as connecting is an error too.
#[tokio::test]
async fn only_what_somebody_installed_is_removed() {
    let phone = UsbmuxdProvider {
        // Nobody can listen on port 0.
        addr: UsbmuxdAddr::TcpSocket(([127, 0, 0, 1], 0).into()),
        tag: 0,
        udid: String::new(),
        device_id: 0,
        label: String::new(),
    };
    let app = |kind: &str| {
        let mut entry = info("com.example.basil", "iPhoneOS");
        entry.insert("ApplicationType".into(), kind.into());
        catalog::read_entry(&entry).unwrap()
    };
    let own = uninstall(&phone, &app("User")).await;
    assert_eq!(own, Err(AppsError::NotConnected));
    for kind in ["System", "Internal"] {
        let refused = uninstall(&phone, &app(kind)).await;
        assert_eq!(refused, Err(AppsError::Refused(CAME_WITH_PHONE.into())));
    }
}

#[test]
fn a_build_for_something_else_is_refused_by_name() {
    let simulator = why(judge(&info("com.example.basil", "iPhoneSimulator"), true));
    assert!(simulator.contains("simulator"), "{simulator}");
    let mac = why(judge(&info("com.example.basil", "MacOSX"), true));
    assert!(mac.contains("MacOSX"), "{mac}");
    let unsigned = why(judge(&info("com.example.basil", "iPhoneOS"), false));
    assert!(unsigned.contains("not signed"), "{unsigned}");
}

#[test]
fn an_old_info_without_platforms_is_left_to_the_phone() {
    let mut info = info("com.example.basil", "");
    info.remove("CFBundleSupportedPlatforms");
    assert_eq!(judge(&info, true), Ok(basil()));
    info.remove("CFBundleIdentifier");
    assert!(why(judge(&info, true)).contains("Info.plist"));
}
