use idevice::core_device::ExecutableUrl;

use super::*;
use crate::iphone_apps::catalog::read_entry;

pub const CONTAINER: &str = "/private/var/containers/Bundle/Application";

pub fn installed(path: &str, executable: &str) -> Installed {
    let mut entry = Dictionary::new();
    entry.insert("CFBundleIdentifier".into(), "com.example.basil".into());
    entry.insert("Path".into(), path.into());
    entry.insert("CFBundleExecutable".into(), executable.into());
    read_entry(&entry).unwrap()
}

fn processes(programs: &[&str]) -> Vec<ProcessToken> {
    let programs = programs.iter().zip(100..);
    let mut all: Vec<_> = programs
        .map(|(program, pid)| ProcessToken {
            pid,
            executable_url: Some(ExecutableUrl {
                relative: format!("file://{program}"),
            }),
        })
        .collect();
    all.push(ProcessToken {
        pid: 1,
        executable_url: None,
    });
    all
}

fn at<'a>(value: &'a Dictionary, path: &[&str]) -> Option<&'a Value> {
    let (last, folders) = path.split_last()?;
    let mut current = value;
    for folder in folders {
        current = current.get(folder)?.as_dictionary()?;
    }
    current.get(last)
}

#[test]
fn a_link_is_only_in_the_request_when_there_is_one() {
    let link = ["options", "payloadURL", "relative"];
    let plain = launch_request("com.example.basil", None);
    assert_eq!(at(&plain, &["options", "payloadURL"]), None);

    let url = "https://example.com/a?b=c d&e=蓝";
    let request = launch_request("com.example.basil", Some(url));
    assert_eq!(at(&request, &link), Some(&url.into()));
    for request in [plain, request] {
        let id = ["applicationSpecifier", "bundleIdentifier", "_0"];
        assert_eq!(at(&request, &id), Some(&"com.example.basil".into()));
        // The app keeps its state when it runs already.
        let kill = ["options", "terminateExisting"];
        assert_eq!(at(&request, &kill), Some(&false.into()));
    }
}

#[test]
fn the_answer_to_a_launch_names_the_process() {
    let answer = |pid: Value| -> Value {
        let token = dictionary([("processIdentifier", pid)]);
        dictionary([("processToken", token.into())]).into()
    };
    assert_eq!(started_process(&answer(4321.into())), Some(4321));
    assert_eq!(started_process(&answer(4321_u64.into())), Some(4321));
    for odd in [
        answer((-1).into()),
        answer("x".into()),
        Value::Boolean(true),
    ] {
        assert_eq!(started_process(&odd), None);
    }
}

#[test]
fn the_process_is_found_by_the_folder_of_the_app() {
    let own = format!("{CONTAINER}/AAAA/Runner.app");
    let running = processes(&[
        "/usr/libexec/somed",
        // Every Flutter app is called like this.
        &format!("{CONTAINER}/BBBB/Runner.app/Runner"),
        // Its own widget.
        &format!("{CONTAINER}/AAAA/Runner.app/PlugIns/Widget.appex/Widget"),
        &format!("{CONTAINER}/AAAA/Runner.app/Runner"),
    ]);
    assert_eq!(
        find_process(&running, &installed(&own, "Runner")),
        Some(103)
    );
    let without_private = own.trim_start_matches("/private");
    assert_eq!(
        find_process(&running, &installed(without_private, "Runner")),
        Some(103)
    );

    let other = format!("{CONTAINER}/CCCC/Runner.app");
    assert_eq!(find_process(&running, &installed(&other, "Runner")), None);
}

#[test]
fn names_with_spaces_and_other_letters_are_found() {
    let running = processes(&[&format!(
        "{CONTAINER}/AAAA/My%20%E7%BD%97%E5%8B%92.app/My%20App"
    )]);
    let app = installed(&format!("{CONTAINER}/AAAA/My 罗勒.app"), "My App");
    assert_eq!(find_process(&running, &app), Some(100));
    assert_eq!(decoded("100%"), "100%");
    assert_eq!(decoded("%zz%4"), "%zz%4");
    assert_eq!(decoded("%+1"), "%+1");
}

#[test]
fn an_app_of_the_phone_is_found_wherever_its_copy_runs() {
    let running = processes(&[
        &format!("{CONTAINER}/AAAA/Browser.app/Browser"),
        "/private/preboot/Cryptexes/App/System/Applications/Browser.app/Browser",
    ]);
    let app = installed("/Applications/Browser.app", "Browser");
    assert_eq!(find_process(&running, &app), Some(101));
}

#[test]
fn an_app_without_a_known_place_is_never_mistaken_for_another() {
    let running = processes(&["/", ""]);
    for app in [
        installed("", ""),
        installed("", "x"),
        installed("/Applications/X.app", ""),
    ] {
        assert_eq!(find_process(&running, &app), None);
    }
}
