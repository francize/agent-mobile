//! `ipa.rs` for Windows, whose `tar` skips every name that the language of the system cannot write.

use std::fs::File;
use std::path::Path;

use tokio::task::spawn_blocking;

use crate::zip::{Entry, directory, part};

/// Of everything in an `.ipa`, a line for each. Empty if it cannot be read to its end.
pub async fn names_in(ipa: &Path) -> String {
    let line = |entry: &Entry| {
        let name = String::from_utf8_lossy(&entry.name);
        // It must not pass for two names.
        name.replace(['\n', '\r'], "?") + "\n"
    };
    let names = read(ipa, move |_, entries| {
        Some(entries.iter().map(line).collect())
    });
    names.await.unwrap_or_default()
}

/// One file from the app in an `.ipa`. Empty if it is not there.
pub async fn unpacked(ipa: &Path, name: &str) -> Vec<u8> {
    let ending = format!(".app/{name}").into_bytes();
    let content = read(ipa, move |file, entries| {
        let mut names = entries.iter().map(|entry| &entry.name[..]);
        // An app for the watch or an extension inside has files of the same name.
        let is_outer = |name: &&[u8]| {
            let app = name.strip_prefix(b"Payload/");
            let app = app.and_then(|app| app.strip_suffix(&ending[..]));
            app.is_some_and(|app| !app.contains(&b'/'))
        };
        part(file, entries, names.find(is_outer)?)
    });
    content.await.unwrap_or_default()
}

async fn read<T: Send + 'static>(
    ipa: &Path,
    job: impl FnOnce(&mut File, &[Entry]) -> Option<T> + Send + 'static,
) -> Option<T> {
    let mut ipa = tokio::fs::File::open(ipa).await.ok()?.into_std().await;
    let read = spawn_blocking(move || {
        let entries = directory(&mut ipa)?;
        job(&mut ipa, &entries)
    });
    read.await.ok().flatten()
}
