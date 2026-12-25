//! Pairing, only ever on an explicit click.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::Duration;

use agent_mobile_core::device::ios_pairing;
use idevice::IdeviceError;
use idevice::IdeviceService;
use idevice::lockdown::LockdownClient;
use idevice::provider::{IdeviceProvider, UsbmuxdProvider};
use tokio::sync::watch;
use tokio::time::{Instant, sleep, timeout, timeout_at};

use crate::tunnel::{find_usb_device, is_missing_record, provider};
use crate::types::Trust;

const STEP: Duration = Duration::from_secs(5);
const ANSWER: Duration = Duration::from_secs(60);
/// Every question generates new keys, so not more often.
const LOCKED_PAUSE: Duration = Duration::from_secs(2);

/// How pairings started here are going, by UDID. The device list shows it, because
/// lockdown cannot tell "dialog open" or "denied" from "never paired".
static PROGRESS: LazyLock<watch::Sender<HashMap<String, Trust>>> =
    LazyLock::new(|| watch::Sender::new(HashMap::new()));

/// Shows the Trust dialog and waits up to 60 s for the answer, also for a locked phone to be
/// unlocked first. A pair record that still works is left alone. The device list follows
/// along: `Pending`, then the result.
pub async fn pair(udid: &str) -> Trust {
    set_progress(udid, Some(Trust::Pending));
    let trust = request(udid).await;
    finished(udid, trust);
    trust
}

pub(crate) fn finished(udid: &str, trust: Trust) {
    let shown = match trust {
        Trust::Denied | Trust::Locked => Some(trust),
        // Until the device list has heard it from the phone itself. It would show the old answer
        // in between, as if the pairing had failed.
        Trust::Trusted => Some(Trust::Pending),
        _ => None,
    };
    set_progress(udid, shown);
    // Nothing changed for a trusted phone, but now is the time to ask it.
    PROGRESS.send_modify(|_| {});
}

pub(crate) fn progress() -> watch::Receiver<HashMap<String, Trust>> {
    PROGRESS.subscribe()
}

pub(crate) fn set_progress(udid: &str, trust: Option<Trust>) {
    PROGRESS.send_if_modified(|all| {
        let before = match trust {
            Some(trust) => all.insert(udid.to_owned(), trust),
            None => all.remove(udid),
        };
        before != trust
    });
}

async fn request(udid: &str) -> Trust {
    let Ok(Ok(device)) = timeout(STEP, find_usb_device(udid)).await else {
        return Trust::Unknown;
    };
    let provider = provider(&device);
    let current = read_trust(&provider, udid).await;
    if !needs_pairing(current) {
        return current;
    }
    match ask_until_unlocked(|| ios_pairing::pair(udid)).await {
        Ok(()) => read_trust(&provider, udid).await,
        Err(trust) => trust,
    }
}

/// A locked phone refuses at once and shows no dialog, so it is asked again until the user
/// has unlocked it.
async fn ask_until_unlocked<F>(mut ask: impl FnMut() -> F) -> Result<(), Trust>
where
    F: Future<Output = Result<(), IdeviceError>>,
{
    let deadline = Instant::now() + ANSWER;
    loop {
        let trust = match timeout_at(deadline, ask()).await {
            Ok(Ok(())) => return Ok(()),
            Ok(Err(error)) => trust_from(&error),
            // The phone keeps nothing for a dialog nobody answered.
            Err(_) => return Err(Trust::Untrusted),
        };
        // A question cut off by the deadline must have been a dialog, so none starts late.
        let late = Instant::now() + LOCKED_PAUSE + STEP > deadline;
        if trust != Trust::Locked || late {
            return Err(trust);
        }
        sleep(LOCKED_PAUSE).await;
    }
}

/// `Unknown` means the record could not be judged, so it must not be replaced.
fn needs_pairing(current: Trust) -> bool {
    current == Trust::Untrusted
}

/// Never shows a dialog and never creates a record.
pub(crate) async fn read_trust(provider: &UsbmuxdProvider, udid: &str) -> Trust {
    let record = match timeout(STEP, provider.get_pairing_file()).await {
        Ok(Ok(record)) => record,
        Ok(Err(error)) if is_missing_record(&error) => return Trust::Untrusted,
        _ => return Trust::Unknown,
    };
    let session = timeout(STEP, async {
        LockdownClient::connect(provider)
            .await?
            .start_session(&record)
            .await
    });
    match session.await {
        // Without macOS there is no picture. Earlier versions of this app wrote records it refuses.
        Ok(Ok(_)) if is_refused_by_macos(udid).await => Trust::Untrusted,
        Ok(Ok(_)) => Trust::Trusted,
        Ok(Err(error)) => trust_from(&error),
        Err(_) => Trust::Unknown,
    }
}

async fn is_refused_by_macos(udid: &str) -> bool {
    let check = timeout(STEP, ios_pairing::is_refused(udid));
    check.await.unwrap_or(false)
}

fn trust_from(error: &IdeviceError) -> Trust {
    match error {
        IdeviceError::InvalidHostID => Trust::Untrusted,
        IdeviceError::PairingDialogResponsePending => Trust::Pending,
        IdeviceError::UserDeniedPairing => Trust::Denied,
        IdeviceError::PasswordProtected | IdeviceError::DeviceLocked => Trust::Locked,
        _ => Trust::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lockdown_errors_become_trust_states() {
        let cases = [
            (IdeviceError::InvalidHostID, Trust::Untrusted),
            (IdeviceError::PairingDialogResponsePending, Trust::Pending),
            (IdeviceError::UserDeniedPairing, Trust::Denied),
            (IdeviceError::PasswordProtected, Trust::Locked),
            (IdeviceError::DeviceLocked, Trust::Locked),
            (IdeviceError::SessionInactive, Trust::Unknown),
        ];
        for (error, trust) in cases {
            assert_eq!(trust_from(&error), trust, "{error}");
        }
    }

    /// A phone that is unlocked after `locked_for` and answers the dialog after `thinking`.
    /// Returns the result, how long it took, and when the phone was asked.
    async fn pair_with(
        locked_for: Duration,
        thinking: Duration,
        answer: fn() -> Result<(), IdeviceError>,
    ) -> (Result<(), Trust>, Duration, Vec<Duration>) {
        let start = Instant::now();
        let mut asked = Vec::new();
        let result = ask_until_unlocked(|| {
            asked.push(start.elapsed());
            async move {
                // Connecting and generating the keys.
                sleep(Duration::from_millis(500)).await;
                if start.elapsed() < locked_for {
                    return Err(IdeviceError::PasswordProtected);
                }
                sleep(thinking).await;
                answer()
            }
        });
        (result.await, start.elapsed(), asked)
    }

    const NOBODY: Duration = Duration::from_secs(3600);

    #[tokio::test(start_paused = true)]
    async fn unlocking_the_phone_after_the_click_still_brings_up_the_dialog() {
        let (unlocked, thinking) = (Duration::from_secs(20), Duration::from_secs(5));
        let (result, _, asked) = pair_with(unlocked, thinking, || Ok(())).await;
        assert_eq!(result, Ok(()));
        let dialog = *asked.last().unwrap();
        assert!(dialog < unlocked + Duration::from_secs(3), "{dialog:?}");
        let pauses = asked.windows(2).map(|pair| pair[1] - pair[0]);
        assert!(pauses.min().unwrap() >= Duration::from_secs(2), "{asked:?}");

        let denied = || Err(IdeviceError::UserDeniedPairing);
        let (result, ..) = pair_with(unlocked, thinking, denied).await;
        assert_eq!(result, Err(Trust::Denied));
    }

    #[tokio::test(start_paused = true)]
    async fn a_phone_that_stays_locked_is_reported_as_locked_within_the_window() {
        let (result, took, _) = pair_with(NOBODY, NOBODY, || Ok(())).await;
        assert_eq!(result, Err(Trust::Locked));
        assert!((50..=60).contains(&took.as_secs()), "{took:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_dialog_nobody_answers_ends_untrusted_after_a_minute() {
        for locked_for in [Duration::ZERO, Duration::from_secs(20)] {
            let (result, took, _) = pair_with(locked_for, NOBODY, || Ok(())).await;
            assert_eq!(result, Err(Trust::Untrusted));
            assert_eq!(took.as_secs(), 60);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn only_a_locked_phone_is_asked_again() {
        let cases = [
            (IdeviceError::UserDeniedPairing, Trust::Denied),
            (IdeviceError::DeviceNotFound, Trust::Unknown),
        ];
        for (error, trust) in cases {
            let mut error = Some(error);
            let answer = ask_until_unlocked(|| std::future::ready(Err(error.take().unwrap())));
            assert_eq!(answer.await, Err(trust));
        }
    }

    #[test]
    fn a_working_or_unreadable_record_is_never_replaced() {
        assert!(needs_pairing(Trust::Untrusted));
        for keep in [
            Trust::Trusted,
            Trust::Unknown,
            Trust::Locked,
            Trust::Pending,
            Trust::Denied,
        ] {
            assert!(!needs_pairing(keep), "{keep:?}");
        }
    }

    #[test]
    fn progress_wakes_listeners_only_on_a_change() {
        let mut seen = progress();
        set_progress("pair-test", Some(Trust::Pending));
        assert!(seen.has_changed().unwrap());
        assert_eq!(
            seen.borrow_and_update().get("pair-test"),
            Some(&Trust::Pending)
        );
        set_progress("pair-test", None);
        assert_eq!(seen.borrow_and_update().get("pair-test"), None);
    }
}
