//! Starts the AgentMobile app when the agent asks for it.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde_json::Value;
use tokio::process::Command;
use tokio::time::{sleep, timeout};

use super::error::{ToolError, APP_NOT_RUNNING};
use super::link::{Link, Reply};
use super::tools::Tool;

/// `CFBundleIdentifier` of app/Support/Info.plist.
const BUNDLE_ID: &str = "dev.francize.agentmobile";
/// Runs instead of `open`, for the tests. They must not start the app of the person.
const OPEN: &str = "AGENT_MOBILE_MCP_OPEN";
/// For starting the app and its first answer together.
const LIMIT: Duration = Duration::from_secs(10);
const PAUSE: Duration = Duration::from_millis(200);

/// Asks the app, and starts it first when it is not running. One that is open and hangs is left
/// to the person: opening it again changes nothing.
pub async fn ask(link: Link, tool: &'static Tool, args: Value) -> Reply {
    let reply = link.call(tool, args.clone()).await;
    if !matches!(&reply, Err(error) if error.app_is_gone) {
        return reply;
    }
    // What it comes to when the time is over.
    let mut so_far = Err(ToolError::new(
        APP_NOT_RUNNING,
        "AgentMobile was started but is not ready yet. Call phone_status again in a few seconds.",
    ));
    let started = timeout(LIMIT, start_and_ask(&link, tool, &args, &mut so_far)).await;
    started.unwrap_or(so_far)
}

async fn start_and_ask(
    link: &Link,
    tool: &'static Tool,
    args: &Value,
    so_far: &mut Reply,
) -> Reply {
    if !open_app().await {
        return Err(ToolError::new(
            APP_NOT_RUNNING,
            "AgentMobile could not be started. Ask the person to open it.",
        ));
    }
    loop {
        sleep(PAUSE).await;
        let reply = link.call(tool, args.clone()).await;
        match &reply {
            Err(error) if error.app_is_gone => {}
            Err(error) if error.code == APP_NOT_RUNNING => *so_far = reply,
            _ => return reply,
        }
    }
}

/// Without our stdin and stdout, which belong to the protocol.
async fn open_app() -> bool {
    let program = std::env::var_os(OPEN).unwrap_or_else(|| "/usr/bin/open".into());
    let status = Command::new(program)
        .args(which_app())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .status();
    matches!(status.await, Ok(status) if status.success())
}

/// The app that this program came with, else the installed one.
fn which_app() -> Vec<OsString> {
    let program = std::env::current_exe().and_then(|path| path.canonicalize());
    match program.ok().as_deref().and_then(own_bundle) {
        Some(bundle) => vec![bundle.into()],
        None => vec!["-b".into(), BUNDLE_ID.into()],
    }
}

fn own_bundle(program: &Path) -> Option<PathBuf> {
    let mut folders = program.ancestors().skip(1);
    let bundle = folders.find(|folder| folder.join("Contents/MacOS/AgentMobile").is_file());
    bundle.map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundle_id_is_the_one_of_the_app() {
        let plist = include_str!("../../../../app/Support/Info.plist");
        assert!(plist.contains(&format!("<string>{BUNDLE_ID}</string>")));
    }
}
