//! The framework that Finder and the screen capture pair with. It is private, so it is looked up at run time and
//! its absence is an error, not a crash.

use std::ffi::{c_void, CStr};
use std::sync::LazyLock;

use core_foundation_sys::array::{CFArrayGetCount, CFArrayGetValueAtIndex, CFArrayRef};
use core_foundation_sys::base::{CFRelease, CFTypeRef};
use core_foundation_sys::string::{kCFStringEncodingUTF8, CFStringGetCString, CFStringRef};
use idevice::IdeviceError;

const PATH: &CStr = c"/System/Library/PrivateFrameworks/MobileDevice.framework/MobileDevice";

const INVALID_RESPONSE: u32 = 0xE800_0013;
const PASSWORD_PROTECTED: u32 = 0xE800_001A;
const MISSING_PAIR_RECORD: u32 = 0xE800_0025;
const USER_DENIED: u32 = 0xE800_0095;
const DIALOG_PENDING: u32 = 0xE800_0096;

const USB: i32 = 1;

pub async fn ask(udid: String) -> Result<(), IdeviceError> {
    blocking(move || {
        with_phone(&udid, |api, phone| unsafe {
            ask_once(|| (api.validate)(phone), || (api.pair)(phone))
        })?
    })
    .await?
}

pub async fn is_refused(udid: String) -> bool {
    let check = move || {
        with_phone(&udid, |api, phone| {
            is_refusal(|| unsafe { (api.validate)(phone) })
        })
    };
    matches!(blocking(check).await, Ok(Ok(true)))
}

/// A tap on "Trust" can let macOS pair by itself. Its record must not be replaced.
fn ask_once(validate: impl Fn() -> u32, pair: impl Fn() -> u32) -> Result<(), IdeviceError> {
    if validate() == 0 {
        return Ok(());
    }
    match pair() {
        0 => Ok(()),
        PASSWORD_PROTECTED => Err(IdeviceError::PasswordProtected),
        USER_DENIED => Err(IdeviceError::UserDeniedPairing),
        DIALOG_PENDING => Err(IdeviceError::PairingDialogResponsePending),
        other => Err(failed("AMDevicePair", other)),
    }
}

/// Asks twice, because a phone that drops off USB for a moment gives a wrong answer too.
fn is_refusal(validate: impl Fn() -> u32) -> bool {
    let refused = || matches!(validate(), INVALID_RESPONSE | MISSING_PAIR_RECORD);
    refused() && refused()
}

fn failed(what: &str, code: u32) -> IdeviceError {
    IdeviceError::InternalError(format!("{what}: {code:#x}"))
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, IdeviceError> {
    let work = tokio::task::spawn_blocking(work).await;
    work.map_err(|error| IdeviceError::InternalError(error.to_string()))
}

type Phone = *const c_void;

struct Api {
    list: unsafe extern "C" fn() -> CFArrayRef,
    interface: unsafe extern "C" fn(Phone) -> i32,
    identifier: unsafe extern "C" fn(Phone) -> CFStringRef,
    connect: unsafe extern "C" fn(Phone) -> u32,
    disconnect: unsafe extern "C" fn(Phone) -> u32,
    validate: unsafe extern "C" fn(Phone) -> u32,
    pair: unsafe extern "C" fn(Phone) -> u32,
}

static API: LazyLock<Option<Api>> = LazyLock::new(load);

fn load() -> Option<Api> {
    let library = unsafe { libc::dlopen(PATH.as_ptr(), libc::RTLD_NOW) };
    if library.is_null() {
        return None;
    }
    let find = |name: &CStr| {
        let symbol = unsafe { libc::dlsym(library, name.as_ptr()) };
        (!symbol.is_null()).then_some(symbol)
    };
    // SAFETY: the C signatures of these functions, all pointers of the same size.
    unsafe {
        use std::mem::transmute;
        Some(Api {
            list: transmute::<*mut c_void, unsafe extern "C" fn() -> CFArrayRef>(find(
                c"AMDCreateDeviceList",
            )?),
            interface: transmute::<*mut c_void, unsafe extern "C" fn(Phone) -> i32>(find(
                c"AMDeviceGetInterfaceType",
            )?),
            identifier: transmute::<*mut c_void, unsafe extern "C" fn(Phone) -> CFStringRef>(find(
                c"AMDeviceCopyDeviceIdentifier",
            )?),
            connect: status(find(c"AMDeviceConnect")?),
            disconnect: status(find(c"AMDeviceDisconnect")?),
            validate: status(find(c"AMDeviceValidatePairing")?),
            pair: status(find(c"AMDevicePair")?),
        })
    }
}

/// # Safety
/// `symbol` must be a C function that takes a phone and returns a status.
unsafe fn status(symbol: *mut c_void) -> unsafe extern "C" fn(Phone) -> u32 {
    std::mem::transmute(symbol)
}

fn with_phone<T>(udid: &str, work: impl FnOnce(&Api, Phone) -> T) -> Result<T, IdeviceError> {
    let api = API.as_ref();
    let api = api.ok_or_else(|| IdeviceError::InternalError("no MobileDevice".into()))?;
    let phones = Owned(unsafe { (api.list)() }.cast());
    let phone = find(api, &phones, udid).ok_or(IdeviceError::DeviceNotFound)?;
    match unsafe { (api.connect)(phone) } {
        0 => {}
        code => return Err(failed("AMDeviceConnect", code)),
    }
    let result = work(api, phone);
    unsafe { (api.disconnect)(phone) };
    Ok(result)
}

/// The same phone can be listed a second time over Wi-Fi.
fn find(api: &Api, phones: &Owned, udid: &str) -> Option<Phone> {
    if phones.0.is_null() {
        return None;
    }
    let phones: CFArrayRef = phones.0.cast();
    let all = unsafe { 0..CFArrayGetCount(phones) };
    all.map(|index| unsafe { CFArrayGetValueAtIndex(phones, index) })
        .filter(|phone| unsafe { (api.interface)(*phone) } == USB)
        .find(|phone| text(&Owned(unsafe { (api.identifier)(*phone) }.cast())) == udid)
}

fn text(string: &Owned) -> String {
    let mut bytes = [0u8; 128];
    if string.0.is_null() {
        return String::new();
    }
    let (start, length) = (bytes.as_mut_ptr().cast(), bytes.len() as isize);
    let copied =
        unsafe { CFStringGetCString(string.0.cast(), start, length, kCFStringEncodingUTF8) };
    let text = CStr::from_bytes_until_nul(&bytes).unwrap_or_default();
    if copied == 0 {
        return String::new();
    }
    text.to_string_lossy().into_owned()
}

struct Owned(CFTypeRef);

impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[test]
    fn a_record_macos_accepts_is_never_replaced() {
        let paired = Cell::new(false);
        let pair = || {
            paired.set(true);
            0
        };
        assert!(ask_once(|| 0, pair).is_ok());
        assert!(!paired.get());
        assert!(ask_once(|| INVALID_RESPONSE, pair).is_ok());
        assert!(paired.get());
    }

    #[test]
    fn the_answers_of_the_phone_are_told_apart() {
        let ask = |code| ask_once(|| MISSING_PAIR_RECORD, || code).unwrap_err();
        use IdeviceError::*;
        assert!(matches!(ask(PASSWORD_PROTECTED), PasswordProtected));
        assert!(matches!(ask(USER_DENIED), UserDeniedPairing));
        assert!(matches!(ask(DIALOG_PENDING), PairingDialogResponsePending));
        assert!(matches!(ask(0xE800_0084), InternalError(text) if text.contains("0xe8000084")));
    }

    #[test]
    fn only_a_repeated_refusal_counts() {
        let answers = |first: u32, second: u32| {
            let next = Cell::new(first);
            is_refusal(move || next.replace(second))
        };
        assert!(answers(INVALID_RESPONSE, INVALID_RESPONSE));
        assert!(answers(MISSING_PAIR_RECORD, MISSING_PAIR_RECORD));
        assert!(!answers(INVALID_RESPONSE, 0), "a moment without USB");
        assert!(!answers(0, INVALID_RESPONSE));
        assert!(!answers(PASSWORD_PROTECTED, PASSWORD_PROTECTED));
    }

    /// Breaks when a macOS update takes the functions away.
    #[tokio::test]
    async fn this_macos_has_the_framework_and_does_not_know_a_phone_that_is_not_there() {
        assert!(API.is_some());
        let answer = ask("no-such-phone".into()).await;
        assert!(matches!(answer, Err(IdeviceError::DeviceNotFound)));
        assert!(!is_refused("no-such-phone".into()).await);
    }
}
