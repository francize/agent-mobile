use std::cell::Cell;
use std::io;

use super::*;

fn state(developer_mode: Option<bool>, image: Option<DeveloperImage>) -> MounterState {
    MounterState {
        developer_mode,
        image,
    }
}

fn mounted(build: Option<&str>) -> Option<DeveloperImage> {
    Some(DeveloperImage::Mounted {
        build: build.map(str::to_owned),
    })
}

#[test]
fn missing_touch_services_are_explained_by_mode_then_image() {
    use Unavailable::*;
    let absent = Some(DeveloperImage::Absent);
    let cases = [
        (state(Some(false), absent.clone()), DeveloperModeOff),
        (state(Some(false), mounted(Some("22A1"))), DeveloperModeOff),
        (state(Some(false), None), DeveloperModeOff),
        (state(Some(true), absent.clone()), DdiMissing),
        (state(None, absent), DdiMissing),
        (state(Some(true), mounted(Some("22A1"))), DdiOutdated),
        (state(Some(true), mounted(None)), DdiOutdated),
        (state(Some(true), None), Error),
        (state(None, None), Error),
    ];
    for (state, reason) in cases {
        let failure = missing_services(&state);
        assert_eq!(failure.reason, reason, "{state:?}");
        // Only a silent mounter is worth asking again.
        assert_eq!(failure.transient, reason == Error, "{state:?}");
    }
    assert!(
        missing_services(&state(None, mounted(Some("22A1"))))
            .detail
            .contains("22A1")
    );
}

#[test]
fn errors_become_reasons() {
    use Unavailable::*;
    let cases = [
        (IdeviceError::DeviceNotFound, DeviceGone, true),
        (UsbmuxdError::BadDevice.into(), DeviceGone, true),
        (UsbmuxdError::ConnectionRefused.into(), Error, true),
        (
            io::Error::from(io::ErrorKind::BrokenPipe).into(),
            Error,
            true,
        ),
        (IdeviceError::Timeout, Error, true),
        (IdeviceError::InvalidHostID, Untrusted, false),
        (IdeviceError::PairingDialogResponsePending, Untrusted, false),
        (IdeviceError::UserDeniedPairing, Untrusted, false),
        (IdeviceError::PasswordProtected, Locked, false),
        (IdeviceError::DeviceLocked, Locked, false),
        (
            IdeviceError::DeveloperModeNotEnabled,
            DeveloperModeOff,
            false,
        ),
        (IdeviceError::ImageNotMounted, DdiMissing, false),
    ];
    for (error, reason, transient) in cases {
        let failure = Failure::at("tunnel", &error);
        assert_eq!(
            (failure.reason, failure.transient),
            (reason, transient),
            "{error}"
        );
        assert!(failure.detail.starts_with("tunnel: "));
    }
}

#[test]
fn a_damaged_pair_record_is_not_a_missing_one() {
    let response = |text: &str| IdeviceError::UnexpectedResponse(text.into());
    assert!(is_missing_record(&response(
        "missing PairRecordData in pair record response"
    )));
    assert!(!is_missing_record(&response(
        "missing HostID in pairing file"
    )));
    assert!(!is_missing_record(
        &io::Error::from(io::ErrorKind::BrokenPipe).into()
    ));
}

#[test]
fn a_taken_lock_is_busy() {
    assert_eq!(Failure::from(LeaseError::Busy).reason, Unavailable::Busy);
    let broken = LeaseError::Io(io::ErrorKind::PermissionDenied.into());
    assert_eq!(Failure::from(broken).reason, Unavailable::Error);
}

fn entry(pairs: &[(&str, plist::Value)]) -> plist::Value {
    plist::Value::Dictionary(
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect(),
    )
}

#[test]
fn finds_the_developer_image_among_the_mounted_ones() {
    let other = entry(&[("MountPath", "/private/other".into())]);
    let developer = ("MountPath", plist::Value::from("/System/Developer"));
    let version = entry(&[("ProductBuildVersion", "27X1".into())]);
    let bare = entry(std::slice::from_ref(&developer));
    let personalized = entry(&[developer, ("PersonalizedImageVersionInfo", version)]);
    assert_eq!(find_image(&[]), DeveloperImage::Absent);
    assert_eq!(
        find_image(&[other.clone(), "junk".into()]),
        DeveloperImage::Absent
    );
    assert_eq!(Some(find_image(&[other.clone(), bare])), mounted(None));
    assert_eq!(
        Some(find_image(&[other, personalized])),
        mounted(Some("27X1"))
    );
}

#[test]
fn springboard_orientations() {
    let cases = [
        (InterfaceOrientation::Portrait, Some(Orientation::Up)),
        (
            InterfaceOrientation::PortraitUpsideDown,
            Some(Orientation::Down),
        ),
        (
            InterfaceOrientation::LandscapeRight,
            Some(Orientation::Left),
        ),
        (
            InterfaceOrientation::LandscapeLeft,
            Some(Orientation::Right),
        ),
        (InterfaceOrientation::Unknown, None),
    ];
    for (raw, expected) in cases {
        assert_eq!(from_springboard(raw), expected);
    }
}

#[tokio::test(start_paused = true)]
async fn bring_up_survives_the_phone_leaving_usb_for_a_moment() {
    let tries = Cell::new(0);
    let result = with_retries(|| {
        tries.set(tries.get() + 1);
        let back = tries.get() == 4;
        async move {
            if back {
                Ok("up")
            } else {
                Err(Failure::transient(Unavailable::DeviceGone, "gone"))
            }
        }
    })
    .await;
    assert_eq!((result, tries.get()), (Ok("up"), 4));
}

#[tokio::test(start_paused = true)]
async fn bring_up_gives_up_after_twenty_seconds() {
    let start = Instant::now();
    let gone = || Failure::transient(Unavailable::DeviceGone, "gone");
    let result: Result<(), _> = with_retries(|| async { Err(gone()) }).await;
    assert_eq!(result, Err(gone()));
    let waited = start.elapsed();
    assert!(
        waited > Duration::from_secs(19) && waited <= BRING_UP_WINDOW,
        "{waited:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn lasting_failures_are_reported_at_once() {
    let start = Instant::now();
    let locked = || Failure::lasting(Unavailable::Locked, "locked");
    let result: Result<(), _> = with_retries(|| async { Err(locked()) }).await;
    assert_eq!(result, Err(locked()));
    assert_eq!(start.elapsed(), Duration::ZERO);
}

#[tokio::test(start_paused = true)]
async fn a_silent_stage_times_out() {
    let result: Result<(), _> = stage("tunnel", LONG, std::future::pending()).await;
    let failure = result.unwrap_err();
    assert_eq!(
        (failure.reason, failure.transient),
        (Unavailable::Error, true)
    );
    assert_eq!(failure.detail, "tunnel: timed out");
}
