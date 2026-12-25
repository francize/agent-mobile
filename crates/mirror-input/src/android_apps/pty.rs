//! What adbd starts an `exec:` command on: a terminal that passes every byte on as it is. When
//! our end is closed, the system sends the command a hang-up signal.

use std::ffi::{CStr, OsStr, c_char, c_int, c_void};
use std::fs::{File, OpenOptions};
use std::io::{Error, Result};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::process::Command;

// The numbers of macOS, where these tests run.
const O_NONBLOCK: c_int = 0x4;
const O_NOCTTY: c_int = 0x2_0000;
/// Larger than what the system writes there.
type Settings = [u64; 32];

unsafe extern "C" {
    fn grantpt(fd: c_int) -> c_int;
    fn unlockpt(fd: c_int) -> c_int;
    fn ptsname_r(fd: c_int, name: *mut c_char, length: usize) -> c_int;
    fn tcgetattr(fd: c_int, settings: *mut c_void) -> c_int;
    fn tcsetattr(fd: c_int, when: c_int, settings: *const c_void) -> c_int;
    fn cfmakeraw(settings: *mut c_void);
    fn login_tty(fd: c_int) -> c_int;
}

/// Our end, which never blocks, and that of the command. No other child gets a copy of ours:
/// the command would not notice that we have closed it.
pub fn open() -> Result<(File, File)> {
    let mut both = OpenOptions::new();
    both.read(true).write(true);
    let near = both.custom_flags(O_NONBLOCK).open("/dev/ptmx")?;
    let mut name = [0; 128];
    // SAFETY: `near` is open, and the length is that of the buffer.
    unsafe {
        checked(grantpt(near.as_raw_fd()))?;
        checked(unlockpt(near.as_raw_fd()))?;
        checked(ptsname_r(near.as_raw_fd(), name.as_mut_ptr(), name.len()))?;
    }
    // SAFETY: the call above has ended it with a zero.
    let name = unsafe { CStr::from_ptr(name.as_ptr()) };
    let far = both
        .custom_flags(O_NOCTTY)
        .open(OsStr::from_bytes(name.to_bytes()))?;
    let mut settings: Settings = [0; 32];
    // SAFETY: `far` is open, and the settings have more room than they need.
    unsafe {
        checked(tcgetattr(far.as_raw_fd(), settings.as_mut_ptr().cast()))?;
        cfmakeraw(settings.as_mut_ptr().cast());
        checked(tcsetattr(far.as_raw_fd(), 0, settings.as_ptr().cast()))?;
    }
    Ok((near, far))
}

/// Gives a command this end, as the terminal of a session of its own.
pub fn attach(command: &mut Command, far: File) {
    command.stdin(far);
    // SAFETY: only system calls that are allowed between fork and exec.
    unsafe { command.pre_exec(|| checked(login_tty(0))) };
}

fn checked(result: c_int) -> Result<()> {
    if result == 0 {
        return Ok(());
    }
    Err(Error::last_os_error())
}
