//! Files between this Mac and the phone. Each one is written next to its place first, so
//! that nobody ever finds a part of it there.

use std::fs::Metadata;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use tokio::fs::File;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

use super::folder::{self, Folder};
use super::quote::quote;
use super::{AndroidApps, from_adb, words};
use crate::adb::Adb;
use crate::apps::AppsError;

const LARGEST: u64 = 1 << 30;
/// The last line when it worked. `mv` ends with its complaint when it did not.
const MOVED: &str = "moved";

impl AndroidApps {
    pub(super) async fn push_file(&self, from: &Path, to: &str) -> Result<bool, AppsError> {
        let (file, about) = open(from).await?;
        if about.len() > LARGEST {
            return Err(refused("the file is larger than 1 GiB"));
        }
        let folder = folder_on_phone(to)?;
        let place = quote(to)?;
        let adb = self.adb();
        let look = format!("[ -d {place} ] && exit 2; [ -e {place} ]");
        let there = adb.run(&look, 0).await.map_err(from_adb)?.code;
        if there == 2 {
            return Err(refused("this is a folder. Add the name of the file"));
        }
        let part = format!("{folder}/{}", temporary());
        let quoted = quote(&part)?;
        let mover = format!(
            "trap '' HUP; echo; read -r go && mv -f {quoted} {place} && echo {MOVED} || rm -f {quoted}"
        );
        // It may still grow while we read it.
        let file = file.take(LARGEST);
        let said = send(&adb, file, modified(&about), &part, &mover).await;
        let said = said.map_err(from_adb)?;
        match said.lines().last() {
            Some(MOVED) => Ok(there == 0),
            Some(_) => Err(refused(&words(&said))),
            // The connection ended first, and the file may be in its place.
            None => Err(AppsError::NotConnected),
        }
    }

    pub(super) async fn pull_file(&self, from: &str, to: &Path) -> Result<(), AppsError> {
        folder_on_phone(from)?;
        // A zero byte would end the path early here too.
        quote(from)?;
        if to.is_dir() {
            return Err(refused("this is a folder. Add the name of the file"));
        }
        let (part, mut file) = Part::beside(to)?;
        self.adb()
            .pull(from, &mut file, LARGEST)
            .await
            .map_err(from_pull)?;
        drop(file);
        part.finish(to)
    }
}

/// Sends the file and then tells `mover` to go on. That one waits on the phone from the start
/// and deletes the file when we hang up, also when all of it has arrived.
async fn send(
    adb: &Adb<'_>,
    file: impl AsyncRead + Unpin,
    modified: u32,
    part: &str,
    mover: &str,
) -> std::io::Result<String> {
    let mut mover = adb.talk(mover).await?;
    // Its first word: from now on it ignores the hang-up signal.
    mover.read_u8().await?;
    adb.push(file, part, modified).await?;
    mover.write_all(b"\n").await?;
    let mut said = String::new();
    mover.read_to_string(&mut said).await?;
    Ok(said)
}

/// A regular file and what is known about it. A pipe or a device would never end.
pub(super) async fn open(path: &Path) -> Result<(File, Metadata), AppsError> {
    let file: File = folder::open(path)
        .map_err(|why| no_link(&why).unwrap_or_else(|| unreadable(why)))?
        .into();
    let about = file.metadata().await.map_err(unreadable)?;
    if !about.is_file() {
        return Err(refused("this is not a regular file"));
    }
    Ok((file, about))
}

/// In seconds since 1970.
fn modified(about: &Metadata) -> u32 {
    let time = about.modified().ok();
    let since = time.and_then(|time| time.duration_since(UNIX_EPOCH).ok());
    since.map_or(0, |since| since.as_secs().try_into().unwrap_or(u32::MAX))
}

fn folder_on_phone(path: &str) -> Result<&str, AppsError> {
    match path.rsplit_once('/') {
        Some((folder, name)) if path.starts_with('/') && !name.is_empty() => Ok(folder),
        _ => Err(refused(
            "the path on the phone has to be a whole one, like /sdcard/Download/notes.txt",
        )),
    }
}

fn no_link(why: &std::io::Error) -> Option<AppsError> {
    folder::is_link(why).then(|| refused("there is a link in the path of the file on this Mac"))
}

pub(super) fn temporary() -> String {
    let random = RandomState::new().build_hasher().finish();
    format!(".agent-mobile-{random:016x}")
}

/// Deleted unless it was finished. Made and moved without a pause in between, during which
/// this could be dropped and the file stay.
struct Part {
    folder: Folder,
    /// In there.
    name: PathBuf,
}

impl Part {
    fn beside(place: &Path) -> Result<(Self, File), AppsError> {
        let folder = Folder::open(place.parent().unwrap_or(place))
            .map_err(|why| no_link(&why).unwrap_or_else(|| unwritable(why)))?;
        let name = PathBuf::from(temporary());
        let file = folder.create(&name).map_err(unwritable)?;
        Ok((Self { folder, name }, file.into()))
    }

    fn finish(self, place: &Path) -> Result<(), AppsError> {
        let name = Path::new(place.file_name().unwrap_or_default());
        self.folder.rename(&self.name, name).map_err(unwritable)
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        let _ = self.folder.remove(&self.name);
    }
}

pub(super) fn refused(why: &str) -> AppsError {
    AppsError::Refused(why.into())
}

/// The phone has nothing to do with these. Without the path: the kind of the error says enough.
fn unreadable(error: Error) -> AppsError {
    AppsError::Refused(format!("This Mac cannot read the file: {error}."))
}

fn unwritable(error: Error) -> AppsError {
    AppsError::Refused(format!("This Mac cannot write the file: {error}."))
}

/// No connection ever fails like this, so it is the disk of this Mac.
fn from_pull(error: Error) -> AppsError {
    use ErrorKind::*;
    match error.kind() {
        StorageFull | QuotaExceeded | FileTooLarge => unwritable(error),
        _ => from_adb(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_disk_is_not_the_fault_of_the_phone() {
        let told = |kind: ErrorKind| from_pull(kind.into());
        let AppsError::Refused(why) = told(ErrorKind::StorageFull) else {
            panic!("the phone was blamed");
        };
        assert!(why.starts_with("This Mac cannot write the file"), "{why}");
        assert_eq!(told(ErrorKind::BrokenPipe), AppsError::NotConnected);
    }
}
