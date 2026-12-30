//! `folder.rs` for Windows, which has no flag to refuse links on the way. So a file is opened
//! first, and then has to be where its path says.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{Error, Result};
use std::os::windows::ffi::OsStringExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Component, Path, PathBuf, Prefix};

use windows_sys::Win32::Foundation::ERROR_CANT_RESOLVE_FILENAME;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_NAME_NORMALIZED, FILE_SHARE_READ, FILE_SHARE_WRITE,
    GetFinalPathNameByHandleW,
};

/// No path is longer, in UTF-16.
const LONGEST: usize = 32 * 1024;

/// For reading.
pub fn open(path: &Path) -> Result<File> {
    in_place(File::open(path)?, path)
}

pub fn is_link(why: &Error) -> bool {
    why.raw_os_error() == Some(ERROR_CANT_RESOLVE_FILENAME as i32)
}

/// As long as it is open, neither it nor a folder above it can be renamed or deleted, so its
/// path stays true. Names are those of files right in it.
pub struct Folder {
    path: PathBuf,
    _open: File,
}

impl Folder {
    pub fn open(path: &Path) -> Result<Self> {
        let folder = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            // Without this only files can be opened.
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)?;
        Ok(Self {
            _open: in_place(folder, path)?,
            path: path.into(),
        })
    }

    /// A new file for writing.
    pub fn create(&self, name: &Path) -> Result<File> {
        let path = self.path.join(name);
        let file = File::create_new(&path)?;
        // An empty folder can become a link while it is open. With a file in it, it cannot.
        in_place(file, &path).inspect_err(|_| {
            let _ = std::fs::remove_file(&path);
        })
    }

    pub fn rename(&self, from: &Path, to: &Path) -> Result<()> {
        std::fs::rename(self.path.join(from), self.path.join(to))
    }

    pub fn remove(&self, name: &Path) -> Result<()> {
        std::fs::remove_file(self.path.join(name))
    }
}

fn in_place(file: File, path: &Path) -> Result<File> {
    match parts(&place_of(&file)?) == parts(path) {
        true => Ok(file),
        false => Err(Error::from_raw_os_error(ERROR_CANT_RESOLVE_FILENAME as i32)),
    }
}

/// With every link on the way followed.
fn place_of(file: &File) -> Result<PathBuf> {
    let mut path = vec![0_u16; LONGEST];
    // SAFETY: the file is open, and the buffer is as long as we say.
    let length = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            path.as_mut_ptr(),
            LONGEST as u32,
            FILE_NAME_NORMALIZED,
        )
    };
    match path.get(..length as usize) {
        Some(path) if !path.is_empty() => Ok(OsString::from_wide(path).into()),
        _ => Err(Error::last_os_error()),
    }
}

fn parts(path: &Path) -> Vec<OsString> {
    path.components().map(plain).collect()
}

/// `\\?\C:` and `c:` are the same drive, and `Notes` and `notes` the same file.
fn plain(part: Component<'_>) -> OsString {
    let Component::Prefix(prefix) = part else {
        return part.as_os_str().to_ascii_lowercase();
    };
    match prefix.kind() {
        Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => {
            char::from(drive).to_ascii_lowercase().to_string().into()
        }
        Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
            let mut whole = server.to_ascii_lowercase();
            whole.push(r"\");
            whole.push(share.to_ascii_lowercase());
            whole
        }
        _ => prefix.as_os_str().into(),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::{Read, Write};
    use std::process::Command;

    use super::*;

    /// Its path has no link in it and no short names, as the app gives them to us.
    fn scratch() -> (tempfile::TempDir, PathBuf) {
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().canonicalize().unwrap();
        (scratch, path)
    }

    /// Everybody may make this kind of link to a folder.
    fn link(from: &Path, to: &Path) {
        let shown = |path: &Path| path.to_str().unwrap().replace(r"\\?\", "");
        let made = Command::new("cmd")
            .args(["/c", "mklink", "/J", &shown(from), &shown(to)])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }

    fn told<T>(result: Result<T>) {
        let why = result.err().expect("a link was followed");
        assert!(is_link(&why), "{why}");
    }

    #[test]
    fn a_file_is_read_however_its_path_is_written() {
        let (_scratch, root) = scratch();
        let file = root.join("Notes 罗勒.txt");
        fs::write(&file, "hello").unwrap();
        let short = file.to_str().unwrap().replace(r"\\?\", "");
        for path in [
            file.clone(),
            short.clone().into(),
            short.replace('\\', "/").into(),
            short.replace("Notes", "NOTES").into(),
        ] {
            let mut said = String::new();
            open(&path).unwrap().read_to_string(&mut said).unwrap();
            assert_eq!(said, "hello", "{path:?}");
        }
        let missing = open(&root.join("missing")).err().unwrap();
        assert!(!is_link(&missing), "{missing}");
    }

    #[test]
    fn a_link_on_the_way_is_refused() {
        let (_scratch, root) = scratch();
        let secret = root.join("private");
        fs::create_dir(&secret).unwrap();
        fs::write(secret.join("key"), "secret").unwrap();
        link(&root.join("sub"), &secret);
        told(open(&root.join("sub").join("key")));
        told(Folder::open(&root.join("sub")));
        fs::create_dir(secret.join("inner")).unwrap();
        told(Folder::open(&root.join("sub").join("inner")));
        assert!(open(&secret.join("key")).is_ok());
    }

    #[test]
    fn files_in_a_folder_are_made_replaced_and_removed() {
        let (_scratch, root) = scratch();
        fs::write(root.join("place"), "old").unwrap();
        let folder = Folder::open(&root).unwrap();
        let (part, place) = (Path::new("part"), Path::new("place"));
        folder.create(part).unwrap().write_all(b"new").unwrap();
        assert!(folder.create(part).is_err(), "it is there already");
        folder.rename(part, place).unwrap();
        assert_eq!(fs::read_to_string(root.join("place")).unwrap(), "new");
        folder.remove(place).unwrap();
        assert!(folder.remove(place).is_err());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    }

    #[test]
    fn an_open_folder_keeps_its_place() {
        let (_scratch, root) = scratch();
        let (above, sub) = (root.join("above"), root.join("above").join("sub"));
        fs::create_dir_all(&sub).unwrap();
        let folder = Folder::open(&sub).unwrap();
        for part in [&sub, &above] {
            assert!(fs::rename(part, root.join("moved")).is_err(), "{part:?}");
        }
        assert!(fs::remove_dir(&sub).is_err());
        folder.create(Path::new("part")).unwrap();
        drop(folder);
        fs::rename(&above, root.join("moved")).unwrap();
    }
}
