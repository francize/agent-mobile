//! An in-process USBMux endpoint for a single, previously trusted phone.
//! No TCP listener, automatic pairing, or persistent storage.
mod wire;
use crate::{ControlEvent, ControlSession, tunnel};
use anyhow::{Result, ensure};
use idevice::{
    Idevice, IdeviceError, IdeviceService,
    pairing_file::PairingFile,
    provider::{IdeviceProvider, UsbmuxdProvider},
};
use std::{fmt, future::Future, pin::Pin, sync::Arc, time::Duration};
use tokio::{
    io::DuplexStream,
    sync::{mpsc, oneshot},
    time::timeout,
};

struct Connect {
    port: u16,
    reply: oneshot::Sender<DuplexStream>,
}

#[derive(Clone)]
pub(crate) enum Provider {
    Apple(UsbmuxdProvider),
    Direct(Control),
}

impl fmt::Debug for Provider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("iPhone USB provider")
    }
}

type Service<T> = Pin<Box<dyn Future<Output = Result<T, IdeviceError>> + Send>>;
impl IdeviceProvider for Provider {
    fn label(&self) -> &str {
        match self {
            Self::Apple(p) => p.label(),
            Self::Direct(_) => "agent-mobile",
        }
    }
    fn get_pairing_file(&self) -> Service<PairingFile> {
        match self {
            Self::Apple(p) => p.get_pairing_file(),
            Self::Direct(c) => {
                let file = c.record.clone();
                Box::pin(async move { Ok((*file).clone()) })
            }
        }
    }
    fn connect(&self, port: u16) -> Service<Idevice> {
        let tx = match self {
            Self::Apple(p) => return p.connect(port),
            Self::Direct(c) => c.requests.clone(),
        };
        Box::pin(async move {
            let (reply, rx) = oneshot::channel();
            tx.try_send(Connect { port, reply })
                .map_err(|_| IdeviceError::DeviceNotFound)?;
            let stream = timeout(Duration::from_secs(5), rx)
                .await
                .ok()
                .and_then(Result::ok)
                .ok_or(IdeviceError::DeviceNotFound)?;
            Ok(Idevice::new(Box::new(stream), "agent-mobile"))
        })
    }
}

/// The trust record is confined to the provider. The USB reader never receives it.
#[derive(Clone)]
pub struct Control {
    id: String,
    record: Arc<PairingFile>,
    requests: mpsc::Sender<Connect>,
}

impl Control {
    /// Once the reader has exited, the next user retry must use Apple.
    /// Never issue VERSION twice on one capture configuration.
    pub fn closed(&self) -> bool {
        self.requests.is_closed()
    }

    pub fn open(&self, events: mpsc::UnboundedSender<ControlEvent>) -> ControlSession {
        let direct = self.clone();
        ControlSession::start(events, async move {
            let id = direct.id.clone();
            tunnel::direct(&id, Provider::Direct(direct)).await
        })
    }
}

/// Prepare before changing configurations, while Apple USBMux is available.
pub async fn prepare(id: &str) -> Result<(Control, Runner)> {
    let record = timeout(Duration::from_secs(6), async {
        let device = tunnel::find_usb_device(id).await?;
        let p = tunnel::provider(&device);
        let file = p.get_pairing_file().await?;
        let mut client = idevice::lockdown::LockdownClient::connect(&p).await?;
        client.start_session(&file).await?;
        Ok::<_, IdeviceError>(file)
    })
    .await
    .ok()
    .and_then(Result::ok)
    .ok_or_else(|| anyhow::anyhow!("Check trust and unlock / 请先确认信任并解锁手机"))?;
    let (requests, rx) = mpsc::channel(8);
    Ok((
        Control {
            id: id.into(),
            record: Arc::new(record),
            requests,
        },
        Runner {
            id: id.into(),
            rx,
            started: false,
        },
    ))
}

/// Each write is a complete USB transfer, including an explicit empty transfer
/// after packets ending on a bulk packet boundary. Read timeouts return zero.
pub trait Bulk {
    fn negotiated(&mut self, _version: u32) {}
    fn closing(&mut self, _sent: usize, _total: usize) {}
    fn read(&mut self, buf: &mut [u8]) -> Result<usize>;
    fn write(&mut self, buf: &[u8]) -> Result<()>;
}

pub struct Runner {
    id: String,
    rx: mpsc::Receiver<Connect>,
    started: bool,
}

impl Runner {
    pub fn run(
        &mut self,
        id: &str,
        io: &mut impl Bulk,
        max_packet: u16,
        stop: impl Fn() -> bool,
    ) -> Result<()> {
        ensure!(self.id == id, "USB phone changed");
        ensure!(!self.started, "USBMux VERSION already attempted");
        self.started = true;
        wire::run(&mut self.rx, io, max_packet, stop)
    }
}

// Only transport failures authorize a direct attempt. A locked phone, invalid
// host identity or refused pairing must be handled by the user.
fn transport(e: &IdeviceError) -> bool {
    matches!(
        e,
        IdeviceError::Socket(_)
            | IdeviceError::DeviceNotFound
            | IdeviceError::Timeout
            | IdeviceError::Usbmuxd(idevice::usbmuxd::errors::UsbmuxdError::BadDevice)
    )
}

impl Control {
    pub async fn needs_direct(&self, report: impl Fn(&'static str)) -> Result<bool> {
        for attempt in 0..2 {
            let probe = async {
                let devices = tunnel::usb_devices().await?;
                match devices.as_slice() {
                    [] => Err(IdeviceError::DeviceNotFound),
                    [phone] if phone.udid == self.id => {
                        let mut client =
                            idevice::lockdown::LockdownClient::connect(&tunnel::provider(phone))
                                .await?;
                        client.start_session(&self.record).await?;
                        Ok(())
                    }
                    _ => Err(IdeviceError::UnexpectedResponse(
                        "USB device changed".into(),
                    )),
                }
            };
            match timeout(Duration::from_secs(2), probe).await {
                Ok(Ok(())) => return Ok(false),
                Ok(Err(e)) if !transport(&e) => {
                    anyhow::bail!("Check phone, trust and connection / 请检查手机、信任和连接")
                }
                Ok(Err(IdeviceError::DeviceNotFound)) => report("absent"),
                Ok(Err(IdeviceError::Timeout)) | Err(_) => report("timeout"),
                Ok(Err(IdeviceError::Socket(_))) => report("socket"),
                Ok(Err(_)) => report("bad_device"),
            }
            if attempt == 0 {
                tokio::time::sleep(Duration::from_millis(400)).await;
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_direct_on_permission_or_setup_errors() {
        for e in [
            IdeviceError::UserDeniedPairing,
            IdeviceError::DeviceLocked,
            IdeviceError::InvalidHostID,
            IdeviceError::PairingDialogResponsePending,
            IdeviceError::DeveloperModeNotEnabled,
            IdeviceError::ImageNotMounted,
        ] {
            assert!(!transport(&e));
        }
        assert!(transport(&IdeviceError::Socket(
            std::io::ErrorKind::BrokenPipe.into()
        )));
    }
}
