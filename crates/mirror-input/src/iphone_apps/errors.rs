//! What went wrong, in words for the agent. Never contains the UDID.

use idevice::IdeviceError;
use idevice::core_device::CoreDeviceError;
use idevice::installation_proxy::InstallationProxyError;

use crate::apps::AppsError;
use crate::tunnel::{Failure, is_missing_record};
use crate::types::Unavailable;

const UNTRUSTED: &str =
    "The phone does not trust this Mac. Ask the person to pair it in AgentMobile.";
const LOCKED: &str = "The phone is locked. Ask the person to unlock it.";
const NO_SERVICE: &str = "The phone does not offer this. It needs Developer Mode and the \
    developer disk image.";

impl From<Failure> for AppsError {
    fn from(failure: Failure) -> Self {
        match failure.reason {
            Unavailable::DeviceGone => Self::NotConnected,
            Unavailable::Untrusted => Self::Failed(UNTRUSTED.into()),
            Unavailable::Locked => Self::Refused(LOCKED.into()),
            Unavailable::DeveloperModeOff | Unavailable::DdiMissing => {
                Self::Failed(NO_SERVICE.into())
            }
            _ => Self::Failed(failure.detail),
        }
    }
}

impl From<IdeviceError> for AppsError {
    fn from(error: IdeviceError) -> Self {
        use IdeviceError::*;
        match error {
            DeviceNotFound | Usbmuxd(_) | Socket(_) => Self::NotConnected,
            Timeout => Self::Timeout,
            PasswordProtected | DeviceLocked => Self::Refused(LOCKED.into()),
            InvalidHostID | PairingDialogResponsePending | UserDeniedPairing => {
                Self::Failed(UNTRUSTED.into())
            }
            error if is_missing_record(&error) => Self::Failed(UNTRUSTED.into()),
            ServiceNotFound | DeveloperModeNotEnabled | ImageNotMounted => {
                Self::Failed(NO_SERVICE.into())
            }
            CoreDevice(CoreDeviceError::DeviceError(dump)) => Self::Refused(reason_in(&dump)),
            ApplicationVerificationFailed(why)
            | UnknownErrorType(why)
            | InstallationProxy(InstallationProxyError::OperationFailed(why)) => Self::Refused(why),
            InstallationProxy(InstallationProxyError::MalformedPackageArchive(_)) => {
                Self::Refused("the file is not a readable .ipa".into())
            }
            error => Self::Failed(error.to_string()),
        }
    }
}

/// The library only keeps the debug output of what the phone sent, which is mostly numbers.
fn reason_in(dump: &str) -> String {
    let keys = [
        "NSLocalizedDescription",
        "NSLocalizedFailureReason",
        "NSDebugDescription",
    ];
    let mut parts: Vec<String> = Vec::new();
    for text in keys.iter().flat_map(|key| texts_of(dump, key)) {
        if !parts.iter().any(|part| part.contains(&text)) {
            parts.push(text);
        }
    }
    match parts.is_empty() {
        true => "the phone refused and gave no reason".into(),
        false => parts.join(" "),
    }
}

fn texts_of(dump: &str, key: &str) -> Vec<String> {
    let start = format!("\"{key}\": String(\"");
    let texts = dump.split(&start).skip(1).map(unquoted);
    texts.filter(|text| !text.is_empty()).collect()
}

/// Up to the closing quotation mark.
fn unquoted(rest: &str) -> String {
    let mut text = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => break,
            '\\' => match chars.next() {
                Some('n' | 'r' | 't') => text.push(' '),
                Some(quoted) => text.push(quoted),
                None => break,
            },
            c => text.push(c),
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reason_of_the_phone_is_found_in_the_dump() {
        let mut inner = plist::Dictionary::new();
        let reason =
            "Unable to launch com.example.basil because its profile \"Dev\" is not trusted.";
        inner.insert(
            "NSLocalizedDescription".into(),
            "The app failed to launch.".into(),
        );
        inner.insert("NSLocalizedFailureReason".into(), reason.into());
        let mut error = plist::Dictionary::new();
        error.insert("domain".into(), "com.example.Error".into());
        error.insert("code".into(), 10002.into());
        error.insert("archive".into(), plist::Value::Data(vec![1, 2, 3]));
        error.insert("userInfo".into(), inner.into());
        let dump = format!("{:?}", plist::Value::from(error));
        let error = IdeviceError::from(CoreDeviceError::DeviceError(dump));
        let expected = format!("The app failed to launch. {reason}");
        assert_eq!(AppsError::from(error), AppsError::Refused(expected));
    }

    #[test]
    fn a_dump_without_a_reason_is_not_shown() {
        for dump in [
            "",
            "Dictionary({\"code\": Integer(4865)})",
            "\"NSLocalizedDescription\": String(\"",
        ] {
            let reason = reason_in(dump);
            assert!(reason.starts_with("the phone refused"), "{reason}");
        }
    }

    #[test]
    fn a_refused_installation_keeps_the_words_of_the_phone() {
        let why = "Failed to verify code signature: 0xe8008015 (no valid profile was found)";
        let errors = [
            IdeviceError::ApplicationVerificationFailed(why.into()),
            IdeviceError::UnknownErrorType(why.into()),
            InstallationProxyError::OperationFailed(why.into()).into(),
        ];
        for error in errors {
            assert_eq!(AppsError::from(error), AppsError::Refused(why.into()));
        }
    }

    #[test]
    fn a_phone_that_went_away_is_told_from_one_that_refuses() {
        let gone = [
            IdeviceError::DeviceNotFound,
            std::io::Error::from(std::io::ErrorKind::BrokenPipe).into(),
        ];
        for error in gone {
            assert_eq!(AppsError::from(error), AppsError::NotConnected);
        }
        let locked = AppsError::from(IdeviceError::DeviceLocked);
        assert_eq!(locked, AppsError::Refused(LOCKED.into()));
        let untrusted = IdeviceError::UnexpectedResponse("missing PairRecordData".into());
        assert_eq!(
            AppsError::from(untrusted),
            AppsError::Failed(UNTRUSTED.into())
        );
    }
}
