//! Pairing, left to macOS where there is one.
//!
//! usbmuxd keeps one record per phone for everything on a Mac. A record made by idevice 0.1.65 satisfies the phone
//! and idevice, but the services of macOS refuse it, and then the screen capture never sees the phone.

use std::future::Future;
use std::time::Duration;

use idevice::IdeviceError;

const ASK_AGAIN: Duration = Duration::from_secs(1);

/// Shows the Trust dialog and waits for the answer without a limit. A record that macOS accepts is left alone.
pub async fn pair(udid: &str) -> Result<(), IdeviceError> {
    until_answered(|| platform::ask(udid.to_owned())).await
}

/// True if there is a record that macOS does not accept. False if in doubt.
pub async fn is_refused(udid: &str) -> bool {
    platform::is_refused(udid.to_owned()).await
}

async fn until_answered<F>(mut ask: impl FnMut() -> F) -> Result<(), IdeviceError>
where
    F: Future<Output = Result<(), IdeviceError>>,
{
    loop {
        match ask().await {
            Err(IdeviceError::PairingDialogResponsePending) => tokio::time::sleep(ASK_AGAIN).await,
            answer => return answer,
        }
    }
}

#[cfg(target_os = "macos")]
#[path = "ios_pairing_macos.rs"]
mod platform;

#[cfg(not(target_os = "macos"))]
mod platform {
    use idevice::lockdown::LockdownClient;
    use idevice::usbmuxd::{UsbmuxdAddr, UsbmuxdConnection};
    use idevice::{IdeviceError, IdeviceService};

    pub async fn ask(udid: String) -> Result<(), IdeviceError> {
        let mut mux = UsbmuxdConnection::default().await?;
        let device = mux.get_device(&udid).await?;
        let provider = device.to_provider(UsbmuxdAddr::default(), "agent-mobile");
        let buid = mux.get_buid().await?;
        let host_id = uuid::Uuid::new_v4().to_string().to_uppercase();
        let mut lockdown = LockdownClient::connect(&provider).await?;
        let record = lockdown.pair(host_id, buid, None).await?;
        mux.save_pair_record(&udid, record.serialize()?).await
    }

    pub async fn is_refused(_udid: String) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::Instant;

    #[tokio::test(start_paused = true)]
    async fn an_open_dialog_is_waited_for_and_every_other_answer_is_final() {
        let pending = || Err(IdeviceError::PairingDialogResponsePending);
        let start = Instant::now();
        let mut answers = vec![Ok(()), pending(), pending()];
        let result = until_answered(|| std::future::ready(answers.pop().unwrap())).await;
        assert!(result.is_ok());
        assert_eq!(start.elapsed(), 2 * ASK_AGAIN);

        let mut asked = 0;
        let result = until_answered(|| {
            asked += 1;
            std::future::ready(Err(IdeviceError::UserDeniedPairing))
        });
        assert!(matches!(result.await, Err(IdeviceError::UserDeniedPairing)));
        assert_eq!(asked, 1);
    }
}
