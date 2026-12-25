//! Who started this agent, for the person who has to allow it. Only a name to compare with what
//! they just did, never proof of anything.

use std::path::{Path, PathBuf};

/// More than any real chain of processes has. Ends the walk when the table changes under it.
const MOST: usize = 64;

/// The program on top of the chain that led here: the terminal, the editor, or `tmux`. Claude
/// Code is an app bundle too, so the nearest app would only repeat the name of the client.
pub fn launcher() -> String {
    let first = parent(std::process::id());
    std::iter::successors(first, |pid| parent(*pid))
        .take(MOST)
        .last()
        .and_then(executable)
        .and_then(|path| name(&path))
        .unwrap_or_else(|| "unknown".into())
}

/// Of the app when the program belongs to one, without any folder.
fn name(program: &Path) -> Option<String> {
    let app = program
        .ancestors()
        .skip(1)
        .filter(|folder| is_app(folder))
        .last();
    let name = match app {
        Some(bundle) => bundle.file_stem(),
        None => program.file_name(),
    };
    name.map(|name| name.to_string_lossy().into_owned())
}

fn is_app(folder: &Path) -> bool {
    folder
        .extension()
        .is_some_and(|extension| extension == "app")
}

/// `None` for whatever `launchd` started. Unlike the longer record, this one is also given for
/// processes of root, such as `login` between a terminal and its shell.
fn parent(pid: u32) -> Option<u32> {
    let mut info: libc::proc_bsdshortinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of_val(&info) as i32;
    let written = unsafe {
        libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDT_SHORTBSDINFO,
            0,
            (&raw mut info).cast(),
            size,
        )
    };
    (written == size && info.pbsi_ppid > 1).then_some(info.pbsi_ppid)
}

fn executable(pid: u32) -> Option<PathBuf> {
    let mut path = vec![0_u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let length =
        unsafe { libc::proc_pidpath(pid as i32, path.as_mut_ptr().cast(), path.len() as u32) };
    path.truncate(usize::try_from(length).ok().filter(|length| *length > 0)?);
    Some(PathBuf::from(String::from_utf8_lossy(&path).into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(path: &str) -> String {
        name(Path::new(path)).unwrap()
    }

    #[test]
    fn an_app_has_its_name_as_the_person_knows_it() {
        assert_eq!(
            named("/System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal"),
            "Terminal"
        );
        assert_eq!(
            named("/Applications/Some Editor.app/Contents/Frameworks/Helper (Plugin).app/Contents/MacOS/Helper (Plugin)"),
            "Some Editor"
        );
    }

    #[test]
    fn a_program_without_an_app_has_its_own_name() {
        assert_eq!(named("/opt/homebrew/bin/tmux"), "tmux");
        assert_eq!(named("/usr/libexec/sshd-session"), "sshd-session");
    }

    #[test]
    fn the_chain_above_this_test_leads_somewhere() {
        let launcher = launcher();
        assert!(
            !launcher.is_empty() && !launcher.contains('/'),
            "{launcher}"
        );
        assert_ne!(launcher, "unknown");
    }
}
