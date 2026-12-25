//! The apps of the phone, its files, logs and shell. What a person has to allow has been
//! allowed before a call gets here.

mod files;
mod launch;
mod logs;
mod package;
mod pick;

use std::sync::Arc;

use mirror_input::{AppInfo, Apps, AppsError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::observe::one_line;
use super::{Done, Kit, Outcome, error, tools, unknown_outcome, words};
use crate::protocol::CallError;

#[derive(Deserialize)]
struct Named {
    name: String,
}

#[derive(Deserialize)]
struct Command {
    command: String,
}

/// What is wrong with the arguments, whatever is on the phone.
pub fn check(tool: &str, args: &Value, android: bool) -> Result<(), CallError> {
    let args = args.clone();
    match tool {
        "open_app" => tools::read::<Named>(args).map(drop),
        "stop_app" => pick::refuse_needed(&tools::read::<Named>(args)?.name, ""),
        "open_url" => tools::read::<launch::Link>(args)?.check(android),
        "read_logs" => logs::Reading::parse(args).map(drop),
        "crash_logs" => tools::read::<logs::Crashed>(args).map(drop),
        _ => Ok(()),
    }
}

pub async fn run(tool: &str, args: Value, kit: &mut Kit) -> Outcome {
    let apps = kit.apps.as_ref();
    match tool {
        "list_apps" => list(apps).await,
        "open_app" => launch::open(&tools::read::<Named>(args)?.name, kit).await,
        "stop_app" => launch::stop(&tools::read::<Named>(args)?.name, kit).await,
        "open_url" => launch::open_url(tools::read(args)?, kit).await,
        "read_logs" => logs::read(logs::Reading::parse(args)?, apps, &kit.secrets).await,
        "crash_logs" => logs::crashes(tools::read(args)?, apps, &kit.secrets).await,
        "push_file" | "pull_file" | "shell" if !kit.hands.is_android() => Err(error(
            "UNSUPPORTED",
            "Only an Android phone takes files and shell commands from an agent.",
        )),
        "push_file" => files::push(tools::read(args)?, apps).await,
        "pull_file" => files::pull(tools::read(args)?, apps).await,
        "shell" => {
            let Command { command } = tools::read(args)?;
            files::shell(&command, apps, &kit.secrets).await
        }
        "inspect_app" => package::inspect(tools::read(args)?, apps).await,
        _ => Err(tools::unknown(tool)),
    }
}

/// Whether a person was asked about this very call. `run` does not know these, so a `batch`
/// cannot hide one.
pub fn is_agreed(tool: &str) -> bool {
    matches!(tool, "install_app" | "uninstall_app")
}

pub async fn run_agreed(tool: String, args: Value, apps: Arc<dyn Apps>) -> Outcome {
    match tool.as_str() {
        "install_app" => package::install(tools::read(args)?, apps.as_ref()).await,
        "uninstall_app" => package::uninstall(tools::read(args)?, apps.as_ref()).await,
        _ => Err(tools::unknown(&tool)),
    }
}

async fn list(apps: &dyn Apps) -> Outcome {
    let all = apps.list().await.map_err(|why| words::asked(&why))?;
    let mut lines = vec![counted(all.len(), "app")];
    lines.extend(all.iter().map(line));
    Ok(Done {
        ok: json!(all),
        text: lines.join("\n"),
    })
}

/// `Basil (com.example.basil) 1.2`
fn line(app: &AppInfo) -> String {
    let mut line = format!("{} ({})", one_line(&app.name), app.id);
    if let Some(version) = &app.version {
        line += &format!(" {version}");
    }
    if app.system {
        line += " system";
    }
    line
}

/// After something was sent that must not simply be sent again.
fn sent(failed: &AppsError) -> CallError {
    match failed {
        AppsError::NotConnected => unknown_outcome(),
        // One in whole sentences is about what was missing before anything could be sent.
        AppsError::Failed(why) if !words::is_whole(why) => error(
            "UNKNOWN_OUTCOME",
            format!(
                "The phone gave no answer that can be used: {why}. It may have done it all the \
                 same. Look at the phone first, and do not simply repeat it."
            ),
        ),
        other => words::apps(other),
    }
}

fn counted(count: usize, thing: &str) -> String {
    match count {
        1 => format!("1 {thing}"),
        _ => format!("{count} {thing}s"),
    }
}

#[cfg(test)]
mod runner_tests;
#[cfg(test)]
mod tests;
