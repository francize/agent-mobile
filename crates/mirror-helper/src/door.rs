//! Where the app fetches the picture: a socket or pipe that only this user can reach.
//! It goes away with the value.

use std::hash::{BuildHasher, Hasher, RandomState};
use std::io;

#[cfg(unix)]
pub use unix::Door;
#[cfg(windows)]
pub use windows::Door;

fn name() -> String {
    let name = RandomState::new().build_hasher().finish();
    format!("agent-mobile-{name:016x}")
}

#[cfg(unix)]
mod unix {
    use std::fs::DirBuilder;
    use std::os::unix::fs::DirBuilderExt;
    use std::path::PathBuf;

    use tokio::net::{UnixListener, UnixStream};

    use super::io;

    pub struct Door {
        folder: Folder,
        listener: UnixListener,
    }

    struct Folder(PathBuf);

    impl Door {
        pub fn open() -> io::Result<Self> {
            let folder = Folder(std::env::temp_dir().join(super::name()));
            DirBuilder::new().mode(0o700).create(&folder.0)?;
            let listener = UnixListener::bind(folder.0.join("screen"))?;
            Ok(Self { folder, listener })
        }

        pub fn address(&self) -> String {
            let socket = self.folder.0.join("screen");
            socket.to_string_lossy().into_owned()
        }

        pub async fn accept(&mut self) -> io::Result<UnixStream> {
            Ok(self.listener.accept().await?.0)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

#[cfg(windows)]
mod windows {
    use std::ffi::c_void;
    use std::ptr::null_mut;

    use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::core::w;

    use super::io;

    pub struct Door {
        address: String,
        /// Waits for the app. There always is one, so that connecting never fails.
        next: NamedPipeServer,
    }

    impl Door {
        pub fn open() -> io::Result<Self> {
            let address = format!(r"\\.\pipe\{}", super::name());
            let next = instance(&address, true)?;
            Ok(Self { address, next })
        }

        pub fn address(&self) -> String {
            self.address.clone()
        }

        pub async fn accept(&mut self) -> io::Result<NamedPipeServer> {
            self.next.connect().await?;
            let next = instance(&self.address, false)?;
            Ok(std::mem::replace(&mut self.next, next))
        }
    }

    /// Without a descriptor of its own a pipe can be read by everyone on the computer.
    fn instance(address: &str, first: bool) -> io::Result<NamedPipeServer> {
        let mut descriptor = null_mut::<c_void>();
        // Full access for the owner, none for anybody else.
        let owner_only = w!("D:P(A;;GA;;;OW)");
        // SAFETY: a constant string in, one allocation out, freed below.
        let made = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                owner_only,
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            )
        };
        if made == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        // SAFETY: `attributes` and the descriptor it points to outlive the call.
        let pipe = unsafe {
            ServerOptions::new()
                .first_pipe_instance(first)
                .create_with_security_attributes_raw(address, (&raw mut attributes).cast())
        };
        // SAFETY: from the conversion above, and nothing uses it any more.
        unsafe { LocalFree(descriptor) };
        pipe
    }
}
