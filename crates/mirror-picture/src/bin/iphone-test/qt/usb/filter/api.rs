//! Dynamically resolve the pinned 64-bit libusb-win32 1.4.0.2 C ABI.
//! No installer exports. Only the capture worker enumerates devices.
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{ffi::c_void, fs::File, io::Read, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{FreeLibrary, HMODULE},
    System::LibraryLoader::*,
};

const HASH: &str = "0cd18719d5701e9cc642fc93a83f13830931d6f29f664fedbdf212bcb7c349bd";
pub type Handle = *mut c_void;

// Only the prefixes consumed here, with the header's 1-byte packing.
#[repr(C, packed)]
pub struct Bus {
    pub next: *mut Bus,
    prev: *mut Bus,
    name: [u8; 512],
    pub devices: *mut Node,
}
#[repr(C, packed)]
pub struct Node {
    pub next: *mut Node,
    prev: *mut Node,
    name: [u8; 512],
    bus: *mut Bus,
    pub descriptor: [u8; 18],
    config: *mut c_void,
    private: *mut c_void,
    number: u8,
    child_count: u8,
    children: *mut *mut Node,
}
type Number = unsafe extern "C" fn(Handle, i32) -> i32;
pub(super) type Bulk = unsafe extern "C" fn(Handle, i32, *mut u8, i32, i32) -> i32;
struct Module(HMODULE);
impl Drop for Module {
    fn drop(&mut self) {
        // SAFETY: one reference from LoadLibraryExW, held longer than all handles.
        unsafe {
            FreeLibrary(self.0);
        }
    }
}
pub struct Api {
    _module: Module,
    pub buses: unsafe extern "C" fn() -> *mut Bus,
    pub find_buses: unsafe extern "C" fn() -> i32,
    pub find_devices: unsafe extern "C" fn() -> i32,
    pub open: unsafe extern "C" fn(*mut Node) -> Handle,
    pub close: unsafe extern "C" fn(Handle) -> i32,
    pub string: unsafe extern "C" fn(Handle, i32, *mut u8, usize) -> i32,
    pub descriptor: unsafe extern "C" fn(Handle, u8, u8, *mut u8, i32) -> i32,
    pub control: unsafe extern "C" fn(Handle, i32, i32, i32, i32, *mut u8, i32, i32) -> i32,
    pub configure: Number,
    pub claim: Number,
    pub release: Number,
    pub clear_halt: unsafe extern "C" fn(Handle, u32) -> i32,
    pub read: Bulk,
    pub write: Bulk,
}

pub fn driver_verified() -> Result<()> {
    let mut buf = [0u16; 512];
    // SAFETY: Windows returns the directory length excluding NUL on success.
    let n = unsafe {
        windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW(
            buf.as_mut_ptr(),
            buf.len() as u32,
        )
    } as usize;
    ensure!(n > 0 && n < buf.len(), "System directory unavailable");
    let path =
        std::path::PathBuf::from(String::from_utf16(&buf[..n])?).join(r"drivers\libusb0.sys");
    let mut bytes = Vec::new();
    File::open(path)?
        .take(4 * 1024 * 1024)
        .read_to_end(&mut bytes)?;
    ensure!(
        format!("{:x}", Sha256::digest(bytes))
            == "cda0070fe4f7c5de5d3bb06fa6d7e29e6f6740c0f2fa319fb5c1af235d78d616",
        "Unexpected driver / 驱动版本不匹配"
    );
    Ok(())
}

pub fn verified() -> Result<(File, Vec<u16>)> {
    ensure!(cfg!(target_arch = "x86_64"), "Requires x64");
    let path = std::env::current_exe()?.with_file_name("libusb0.dll");
    let mut options = File::options();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1);
    }
    let mut file = options
        .read(true)
        .open(&path)
        .context("Missing pinned x64 libusb0.dll beside EXE / 缺少指定版本的 DLL")?;
    ensure!(
        file.metadata()?.len() == 123552,
        "Unexpected DLL size / DLL 大小不符"
    );
    let mut bytes = vec![0; 123552];
    file.read_exact(&mut bytes)?;
    ensure!(
        format!("{:x}", Sha256::digest(bytes)) == HASH,
        "DLL hash mismatch / DLL 校验失败"
    );
    let wide = path
        .to_str()
        .context("Invalid DLL path")?
        .encode_utf16()
        .chain([0])
        .collect();
    Ok((file, wide))
}

impl Api {
    // Resolve this optional export only for the port recovery experiment.
    pub unsafe fn cycle(&self, handle: Handle) -> Result<i32> {
        // SAFETY: pinned module, caller keeps the matching verified phone open.
        unsafe {
            let proc = GetProcAddress(self._module.0, c"usb_reset_ex".as_ptr().cast())
                .context("usb_reset_ex")?;
            let reset: unsafe extern "C" fn(Handle, u32) -> i32 = std::mem::transmute(proc);
            Ok(reset(handle, 2))
        }
    }

    pub fn load() -> Result<Self> {
        Self::open_module(true)
    }
    pub(super) fn open_module(initialize: bool) -> Result<Self> {
        let (_lock, path) = verified()?;
        // SAFETY: exact binary and signatures from its matching header. Dependencies
        // are resolved from System32. The DLL cannot be overwritten during loading.
        unsafe {
            let h = LoadLibraryExW(path.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            if h.is_null() {
                return Err(std::io::Error::last_os_error()).context("Load libusb0");
            }
            let module = Module(h);
            macro_rules! symbol {
                ($name:literal) => {{
                    let f = GetProcAddress(h, concat!($name, "\0").as_ptr()).context($name)?;
                    #[allow(clippy::missing_transmute_annotations)]
                    std::mem::transmute(f)
                }};
            }
            let init: unsafe extern "C" fn() = symbol!("usb_init");
            let api = Self {
                _module: module,
                buses: symbol!("usb_get_busses"),
                find_buses: symbol!("usb_find_busses"),
                find_devices: symbol!("usb_find_devices"),
                open: symbol!("usb_open"),
                close: symbol!("usb_close"),
                string: symbol!("usb_get_string_simple"),
                descriptor: symbol!("usb_get_descriptor"),
                control: symbol!("usb_control_msg"),
                configure: symbol!("usb_set_configuration"),
                claim: symbol!("usb_claim_interface"),
                release: symbol!("usb_release_interface"),
                clear_halt: symbol!("usb_clear_halt"),
                read: symbol!("usb_bulk_read"),
                write: symbol!("usb_bulk_write"),
            };
            if initialize {
                init();
            }
            Ok(api)
        }
    }
}
#[cfg(all(test, target_pointer_width = "64"))]
#[test]
fn packed_abi() {
    assert_eq!(std::mem::offset_of!(Bus, devices), 528);
    assert_eq!(std::mem::offset_of!(Node, descriptor), 536);
}

// usb_open retains the node until usb_close. This pinned Windows backend
// parses the filename before "--" and does not require a configuration tree.
impl Node {
    pub fn direct(slot: u8) -> Box<Self> {
        // SAFETY: all fields are raw pointers, bytes or byte arrays. The DLL
        // borrows this node but never owns it or adds it to its bus list.
        let mut node: Box<Self> = Box::new(unsafe { std::mem::zeroed() });
        let path = format!(r"\\.\libusb0-{slot:04}--0x05ac-0x12a8");
        node.name[..path.len()].copy_from_slice(path.as_bytes());
        node.number = slot;
        node
    }
}
#[cfg(test)]
#[test]
fn link_layout() {
    let node = Node::direct(3);
    assert!(
        node.name
            .starts_with(b"\\\\.\\libusb0-0003--0x05ac-0x12a8\0")
    );
    assert_eq!(std::mem::size_of::<Node>(), 580);
}
