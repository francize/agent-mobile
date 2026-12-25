//! Files and the shell of an Android phone. The app has checked the paths on this Mac, so no
//! answer repeats one.

use std::path::PathBuf;

use mirror_input::{Apps, AppsError};
use serde::Deserialize;
use serde_json::json;
use tokio::fs;

use super::super::typing::secret::Secrets;
use super::super::{Done, Outcome, error, invalid, words};
use super::{counted, sent};
use crate::protocol::CallError;

/// It may have been a file of the person that only had the same name.
const REPLACED: &str = "It replaced the file that was there";

#[derive(Deserialize)]
pub struct Push {
    from: PathBuf,
    /// On the phone.
    to: String,
}

#[derive(Deserialize)]
pub struct Pull {
    /// On the phone.
    from: String,
    to: PathBuf,
}

pub async fn push(Push { from, to }: Push, apps: &dyn Apps) -> Outcome {
    let Some(size) = size(&from).await else {
        return Err(invalid(
            "There is no such file in the folder on this Mac, so nothing was copied.",
        ));
    };
    let pushed = apps.push(&from, &to).await;
    let replaced = pushed.map_err(|why| refused(&why).unwrap_or_else(|| sent(&why)))?;
    Ok(copied(size, &format!("to {to}"), true).adding(replaced.then_some(REPLACED)))
}

pub async fn pull(Pull { from, to }: Pull, apps: &dyn Apps) -> Outcome {
    let folder = to.parent().unwrap_or(&to);
    if !fs::metadata(folder).await.is_ok_and(|it| it.is_dir()) {
        return Err(invalid(
            "There is no such folder on this Mac, so nothing was copied.",
        ));
    }
    let replaces = fs::symlink_metadata(&to).await.is_ok();
    let pulled = apps.pull(&from, &to).await;
    pulled.map_err(|why| refused(&why).unwrap_or_else(|| words::asked(&why)))?;
    let size = size(&to).await.unwrap_or_default();
    Ok(copied(size, &format!("from {from}"), false).adding(replaces.then_some(REPLACED)))
}

/// By the phone or by this Mac. Nothing of the file stays anywhere then.
fn refused(failed: &AppsError) -> Option<CallError> {
    let AppsError::Refused(why) = failed else {
        return None;
    };
    Some(invalid(format!(
        "Nothing was copied. {}",
        words::sentence(why)
    )))
}

/// `None`: it is no file, or cannot be read.
async fn size(file: &PathBuf) -> Option<u64> {
    let about = fs::metadata(file).await.ok()?;
    about.is_file().then_some(about.len())
}

fn copied(bytes: u64, way: &str, changed: bool) -> Done {
    let size = counted(bytes as usize, "byte");
    Done {
        ok: json!({"sent": true, "changed": changed, "bytes": bytes}),
        text: format!("Copied {size} {way}."),
    }
}

/// Ends with this future, so at once when a person takes over.
pub async fn shell(command: &str, apps: &dyn Apps, secrets: &Secrets) -> Outcome {
    let mut ran = apps.shell(command).await.map_err(|why| match why {
        AppsError::Timeout => error(
            "TIMEOUT",
            "The command took too long, so it was ended and its output is lost. What it did \
             until then stays. Run something shorter, or do it in parts.",
        ),
        other => sent(&other),
    })?;
    if !ran.complete {
        secrets.clear_end(&mut ran.output);
    }
    let mut text = format!("Exit code {}", ran.code);
    text += match (ran.output.is_empty(), ran.complete) {
        (true, true) => ", no output.",
        (false, true) => ".\n",
        (_, false) => ". Only the beginning of the output fits here:\n",
    };
    text += &ran.output;
    Ok(Done {
        ok: json!(ran),
        text,
    })
}
