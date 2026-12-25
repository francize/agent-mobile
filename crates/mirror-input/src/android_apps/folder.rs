//! The way to files on this Mac. A person has chosen the folder they may be in, and the app has
//! resolved every link before it gave us a path. So a link in it was put there after that, to
//! lead out of the folder, and is never followed.

use std::ffi::{CString, c_char, c_int};
use std::fs::{File, OpenOptions};
use std::io::{Error, Result};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

// The numbers of macOS.
const O_WRONLY: c_int = 0x1;
const O_NONBLOCK: c_int = 0x4;
const O_CREAT: c_int = 0x200;
const O_EXCL: c_int = 0x800;
const O_DIRECTORY: c_int = 0x10_0000;
const O_CLOEXEC: c_int = 0x100_0000;
/// Fails with `ELOOP` when there is a link anywhere in the path.
const O_NOFOLLOW_ANY: c_int = 0x2000_0000;
const ELOOP: i32 = 62;

unsafe extern "C" {
    fn openat(folder: c_int, name: *const c_char, flags: c_int, ...) -> c_int;
    fn renameat(from: c_int, name: *const c_char, to: c_int, new: *const c_char) -> c_int;
    fn unlinkat(folder: c_int, name: *const c_char, flags: c_int) -> c_int;
}

/// For reading. Does not wait for the other end of a pipe.
pub fn open(path: &Path) -> Result<File> {
    without_links(path, O_NONBLOCK)
}

fn without_links(path: &Path, flags: c_int) -> Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).custom_flags(O_NOFOLLOW_ANY | flags);
    options.open(path)
}

pub fn is_link(why: &Error) -> bool {
    why.raw_os_error() == Some(ELOOP)
}

/// Stays the same folder, whatever happens to the path that led to it. Names are those of files
/// right in it.
pub struct Folder(File);

impl Folder {
    pub fn open(path: &Path) -> Result<Self> {
        without_links(path, O_DIRECTORY).map(Self)
    }

    /// A new file for writing.
    pub fn create(&self, name: &Path) -> Result<File> {
        let name = zero_ended(name)?;
        let flags = O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC;
        let everybody: c_int = 0o666;
        // SAFETY: the folder is open, and the name ends with a zero.
        let file = unsafe { openat(self.0.as_raw_fd(), name.as_ptr(), flags, everybody) };
        checked(file)?;
        // SAFETY: it was opened just now, and nobody else has it.
        Ok(unsafe { File::from_raw_fd(file) })
    }

    pub fn rename(&self, from: &Path, to: &Path) -> Result<()> {
        let folder = self.0.as_raw_fd();
        let (from, to) = (zero_ended(from)?, zero_ended(to)?);
        // SAFETY: the folder is open, and both names end with a zero.
        checked(unsafe { renameat(folder, from.as_ptr(), folder, to.as_ptr()) })
    }

    pub fn remove(&self, name: &Path) -> Result<()> {
        let name = zero_ended(name)?;
        // SAFETY: the folder is open, and the name ends with a zero.
        checked(unsafe { unlinkat(self.0.as_raw_fd(), name.as_ptr(), 0) })
    }
}

fn zero_ended(name: &Path) -> Result<CString> {
    Ok(CString::new(name.as_os_str().as_bytes())?)
}

fn checked(result: c_int) -> Result<()> {
    if result >= 0 {
        return Ok(());
    }
    Err(Error::last_os_error())
}
