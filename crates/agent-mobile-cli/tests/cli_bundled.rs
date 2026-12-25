//! The `agent-mobile` that goes into the app. It answers agents like the full program does, and
//! has none of the commands that reach a phone without the app.

use assert_cmd::Command;

const FULL: &str = env!("CARGO_BIN_EXE_agent-mobile");
const BUNDLED: &str = env!("CARGO_BIN_EXE_agent-mobile-mcp");

fn run(program: &str, args: &[&str], stdin: &str) -> std::process::Output {
    let mut command = Command::new(program);
    command.args(args).write_stdin(stdin).output().unwrap()
}

fn stdout(program: &str, args: &[&str]) -> String {
    let output = run(program, args, "");
    assert!(output.status.success(), "{args:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn it_goes_by_the_name_and_version_of_the_full_program() {
    let version = stdout(BUNDLED, &["--version"]);
    assert_eq!(
        version.trim(),
        concat!("agent-mobile ", env!("CARGO_PKG_VERSION"))
    );
    assert_eq!(version, stdout(FULL, &["--version"]));
}

/// With two programs in the crate, `cargo run -p agent-mobile-cli -- tap …` has to know which one is meant.
#[test]
fn cargo_run_still_starts_the_full_program() {
    let manifest = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
    let args = [
        "metadata",
        "--no-deps",
        "--offline",
        "--format-version=1",
        "--manifest-path",
        manifest,
    ];
    let metadata: serde_json::Value = serde_json::from_str(&stdout(env!("CARGO"), &args)).unwrap();
    let packages = metadata["packages"].as_array().unwrap();
    let ours = packages
        .iter()
        .find(|package| package["name"] == env!("CARGO_PKG_NAME"));
    assert_eq!(ours.unwrap()["default_run"], "agent-mobile");
}

#[test]
fn it_has_no_command_that_goes_around_the_app() {
    let help = stdout(FULL, &["--help"]);
    let listed = help.lines().skip_while(|line| *line != "Commands:").skip(1);
    let names: Vec<&str> = listed
        .map_while(|line| line.split_whitespace().next())
        .filter(|name| !matches!(*name, "mcp" | "help"))
        .collect();
    assert!(names.contains(&"shell") && names.contains(&"tap"), "{help}");
    for name in names {
        let output = run(BUNDLED, &[name], "");
        assert_eq!(output.status.code(), Some(2), "{name} was accepted");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn it_offers_the_same_tools() {
    let ask = |program| {
        let request = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n";
        let output = run(program, &["mcp"], request);
        assert!(output.status.success());
        String::from_utf8(output.stdout).unwrap()
    };
    let tools = ask(BUNDLED);
    assert!(tools.contains("phone_status"), "{tools}");
    assert_eq!(tools, ask(FULL));
}
