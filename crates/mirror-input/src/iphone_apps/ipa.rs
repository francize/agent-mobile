//! What is in an `.ipa`, which is a zip file.

use std::path::Path;
use std::process::Stdio;

use tokio::process::Command;

use super::package::start_of;

/// The one of macOS reads zip files.
pub const TAR: &str = "/usr/bin/tar";

/// Of everything in an `.ipa`, a line for each. Empty if it cannot be read to its end.
pub async fn names_in(ipa: &Path) -> String {
    let tar = Command::new(TAR)
        .arg("-tf")
        .arg(ipa)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output();
    match tar.await {
        Ok(tar) if tar.status.success() => String::from_utf8_lossy(&tar.stdout).into_owned(),
        _ => String::new(),
    }
}

/// One file from the app in an `.ipa`. Empty if it is not there.
pub async fn unpacked(ipa: &Path, name: &str) -> Vec<u8> {
    let tar = Command::new(TAR)
        .arg("-xOf")
        .arg(ipa)
        // An app for the watch or an extension inside has files of the same name.
        .args(["--exclude", &format!("Payload/*/*/{name}")])
        .arg(format!("Payload/*.app/{name}"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn();
    if let Ok(mut tar) = tar
        && let Some(output) = tar.stdout.take()
    {
        return start_of(output).await;
    }
    Vec::new()
}
