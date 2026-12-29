//! The picture of an iPhone without the screen capture of a Mac: from iOS 27 on, the phone sends it
//! through the tunnel. So far only `mirror-helper picture` uses this, to find out what phones do.
//!
//! While the stream runs, the phone's own camera stays black, and it can stay so until a restart if the
//! stream is not stopped. So from the first request on, every way out leads through `stop`.

mod h264;
mod offer;
mod record;
mod screenshots;
pub use screenshots::preview_screenshots;
pub(crate) mod swipe;

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use idevice::core_device::{
    CallInfoBlob, DisplayServiceClient, build_screen_audio_offer, build_start_audio_parameters,
    build_start_video_parameters,
};
use idevice::rsd::RsdHandshake;
use idevice::tcp::adapter::UdpDatagram;
use idevice::tcp::handle::{AdapterHandle, UdpSocketHandle};
use idevice::usbmuxd::UsbmuxdDevice;
use tokio::task::JoinHandle;
use tokio::time::timeout;
use uuid::Uuid;

use crate::lease::Lease;
use crate::tunnel::{
    Failure, LONG, SHORT, Stream, attach, explain_missing_services, has_touch_services,
    open_tunnel, provider, stage, usb_devices,
};
use crate::types::{DeviceSummary, Trust};
use crate::watch::describe;
use record::{Files, Recorder, Wire};

type Display = DisplayServiceClient<Stream>;

pub(crate) const INSTRUMENTS: &str = "com.apple.instruments.dtservicehub";
pub(crate) const SERVICE: &str = "com.apple.coredevice.displayservice";
const MAIN_DISPLAY: i64 = 1;
/// What Apple's own client claims to support.
const FEATURES: u64 = 140;
/// Ports of the phone in the request. It sends from others.
const AUDIO_PORT: u16 = 50_000;
const VIDEO_PORT: u16 = 50_001;

/// Records the one iPhone on USB into the new folder `folder` until `length` is over or `stop` ends.
/// With `swipe` it also scrolls whatever is open. Returns a report for a person.
pub async fn record_picture(
    folder: &Path,
    length: Duration,
    swipe: bool,
    stop: impl Future<Output = ()>,
) -> Result<String> {
    let device = only_iphone().await?;
    let lease = Lease::acquire(&device.udid)
        .map_err(Failure::from)
        .map_err(|failure| anyhow::anyhow!("{}. Quit AgentMobile first.", failure.detail))?;
    // The touches take it for themselves.
    let _lease = (!swipe).then_some(lease);
    let provider = provider(&device);
    let phone = describe(device).await;
    ensure!(
        phone.trust == Trust::Trusted,
        "the iPhone does not trust this computer"
    );
    let (adapter, services) = open_tunnel(&provider).await.map_err(told)?;
    if !services.services.contains_key(SERVICE) {
        if !has_touch_services(&services) {
            return Err(told(explain_missing_services(&provider).await));
        }
        bail!(
            "iOS {} has no {SERVICE}. It needs iOS 27.",
            phone.os_version
        );
    }
    std::fs::create_dir(folder).with_context(|| format!("cannot create {}", folder.display()))?;
    let mut tunnel = Tunnel {
        adapter,
        services,
        not_alone: None,
    };
    let mut recorder = Recorder::new(Uuid::new_v4().as_u128() as u32);
    let mut swipes = String::from("none");
    let stop = async {
        tokio::select! {
            () = stop => {}
            () = swipe::swipe(phone.id.clone(), &mut swipes), if swipe => {}
        }
    };
    let mut ending = session(&mut tunnel, &mut recorder, folder, length, stop).await;
    ending.push_str(&format!("  {:<16}{swipes}\n", "swipes"));
    if let Some(problem) = tunnel.not_alone {
        ending.push_str(&format!("  {:<16}{problem}\n", "not alone"));
    }
    // Without the name and the UDID, because people paste this into bug reports.
    let DeviceSummary {
        model, os_version, ..
    } = &phone;
    let report = format!("{model}, iOS {os_version}\n{}{ending}", recorder.report());
    std::fs::write(folder.join("report.txt"), &report)?;
    ensure!(recorder.worked(), "no H.264 picture came\n{report}");
    Ok(report)
}

/// Reserve a trusted phone before a USB mode switch. Release the guard only
/// once the same phone has returned, before handing over to ControlSession.
pub async fn reserve_usb_phone() -> Result<(DeviceSummary, impl Send + 'static)> {
    let phone = describe(only_iphone().await?).await;
    ensure!(
        phone.trust == Trust::Trusted,
        "Unlock and trust this computer / 请解锁并信任电脑"
    );
    let guard = Lease::acquire(&phone.id)
        .map_err(Failure::from)
        .map_err(told)?;
    Ok((phone, guard))
}

/// Identify the same trusted iOS 18 phone before explicit setup or HID preview.
pub async fn usb_touch_state(id: &str) -> Result<bool> {
    use crate::tunnel::{DeveloperImage, read_mounter};
    let device = only_iphone().await?;
    ensure!(device.udid == id, "USB device changed / 手机已变化");
    let provider = provider(&device);
    let state = read_mounter(&provider).await;
    ensure!(
        state.developer_mode == Some(true),
        "Check Developer Mode / 请检查开发者模式"
    );
    if state.image == Some(DeveloperImage::Absent) {
        return Ok(false);
    }
    let (_adapter, services) = open_tunnel(&provider).await.map_err(told)?;
    ensure!(
        has_touch_services(&services),
        "Touch services missing / 缺少触控服务，未替换已有镜像"
    );
    Ok(true)
}

/// Require a live Lockdown response after switching back. A stale USBMux
/// listing alone cannot establish that Apple has reopened the device.
pub async fn usb_phone_responsive(id: &str) -> bool {
    use idevice::IdeviceService;
    timeout(Duration::from_secs(2), async {
        let device = only_iphone().await?;
        ensure!(device.udid == id, "USB device changed");
        let mut client = idevice::lockdown::LockdownClient::connect(&provider(&device)).await?;
        let value = client.get_value(Some("ProductType"), None).await?;
        Ok::<_, anyhow::Error>(value.as_string().is_some_and(|s| !s.is_empty()))
    })
    .await
    .is_ok_and(|r| matches!(r, Ok(true)))
}

pub async fn wait_for_usb_phone(id: &str) -> Result<()> {
    timeout(LONG, async {
        loop {
            if let Ok(device) = only_iphone().await
                && device.udid == id
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    })
    .await
    .context("USB reconnect timed out / 等待手机重新连接超时")
}

/// Runs a local preview until the window closes. The window owns the HID session.
/// The sink accepts a whole picture or returns WouldBlock to request a new key picture.
/// With no picture sink this only identifies a trusted phone for the touch pad.
pub async fn preview_iphone(
    video: Option<impl Write>,
    window: impl AsyncFnOnce(DeviceSummary) -> Result<()>,
) -> Result<()> {
    let device = only_iphone().await?;
    let provider = provider(&device);
    let phone = describe(device).await;
    ensure!(
        phone.trust == Trust::Trusted,
        "Unlock and trust this computer in Apple Devices"
    );
    let Some(video) = video else {
        return window(phone).await;
    };
    let lease = Lease::acquire(&phone.id)
        .map_err(Failure::from)
        .map_err(told)?;
    let (adapter, services) = open_tunnel(&provider).await.map_err(told)?;
    ensure!(
        services.services.contains_key(SERVICE),
        "No display service. Try touch pad mode / 无画面服务，请用触控板模式"
    );
    let mut tunnel = Tunnel {
        adapter,
        services,
        not_alone: None,
    };
    let mut recorder = Recorder::preview(Uuid::new_v4().as_u128() as u32);
    let mut files = Files {
        video,
        packets: io::sink(),
    };
    let result = async {
        let (live, _) = tunnel.start(recorder.ours()).await?;
        drop(lease); // The control session takes ownership next.
        tokio::select! {
            result = window(phone) => result,
            result = recorder.run(&live, Duration::from_secs(1800), &mut files) => result,
            _ = tokio::signal::ctrl_c() => Ok(()),
        }
    }
    .await;
    tunnel
        .stop()
        .await
        .context("Stream stop failed. Restart iPhone if camera stays black / 相机黑屏请重启手机")?;
    result
}

/// The phone, or a test.
trait Screen {
    type Live: Wire;
    /// The running stream, and what the phone answered.
    async fn start(&mut self, ours: u32) -> Result<(Self::Live, plist::Value)>;
    async fn stop(&mut self) -> Result<()>;
}

/// Records, and stops the stream however that ends. Returns the last lines of the report.
async fn session(
    screen: &mut impl Screen,
    recorder: &mut Recorder,
    folder: &Path,
    length: Duration,
    stop: impl Future<Output = ()>,
) -> String {
    let recorded = tokio::select! {
        recorded = record(screen, recorder, folder, length) => recorded,
        () = stop => Err(anyhow::anyhow!("stopped early")),
    };
    let mut ending = String::new();
    if let Err(problem) = recorded {
        ending.push_str(&format!("  {:<16}{problem:#}\n", "ended"));
    }
    match screen.stop().await {
        Ok(()) => ending.push_str("  stream          stopped\n"),
        Err(problem) => ending.push_str(&format!(
            "  stream          NOT STOPPED: {problem:#}\n\
             If the camera of the phone stays black, restart the phone.\n"
        )),
    }
    ending
}

async fn record(
    screen: &mut impl Screen,
    recorder: &mut Recorder,
    folder: &Path,
    length: Duration,
) -> Result<()> {
    let mut files = Files {
        video: create(folder, "picture.h264")?,
        packets: create(folder, "packets.bin")?,
    };
    // One that an earlier program left running would refuse ours.
    if let Err(problem) = screen.stop().await {
        tracing::debug!("nothing to stop: {problem:#}");
    }
    let (live, answer) = screen.start(recorder.ours()).await?;
    plist::to_file_xml(folder.join("answer.plist"), &answer)?;
    let recorded = recorder.run(&live, length, &mut files).await;
    files.video.flush()?;
    files.packets.flush()?;
    recorded
}

fn create(folder: &Path, name: &str) -> Result<BufWriter<File>> {
    Ok(BufWriter::new(File::create_new(folder.join(name))?))
}

async fn only_iphone() -> Result<UsbmuxdDevice> {
    let mut devices = timeout(SHORT, usb_devices())
        .await
        .context("usbmuxd does not answer")??;
    ensure!(
        devices.len() < 2,
        "more than one iPhone on USB. Leave only one connected."
    );
    devices.pop().context("no iPhone on USB")
}

fn told(failure: Failure) -> anyhow::Error {
    anyhow::anyhow!(failure.detail)
}

struct Tunnel {
    adapter: AdapterHandle,
    services: RsdHandshake,
    /// Why the picture did not start without the sound.
    not_alone: Option<String>,
}

/// The stream runs for as long as the phone holds on to it. Dropping this does not stop it.
struct Live {
    video: UdpSocketHandle,
    _display: Display,
    _audio: Option<Audio>,
}

impl Wire for Live {
    async fn receive(&self) -> io::Result<UdpDatagram> {
        self.video.recv().await
    }

    async fn send(&self, port: u16, data: Vec<u8>) -> io::Result<()> {
        self.video.send_to(port, data).await
    }
}

/// Takes in the sound and throws it away, or it would pile up in memory.
struct Audio(JoinHandle<()>);

impl Drop for Audio {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Screen for Tunnel {
    type Live = Live;

    /// Asks for the picture alone. Apple's client starts the sound first, so that is the second try.
    async fn start(&mut self, ours: u32) -> Result<(Live, plist::Value)> {
        let alone = match self.request(ours, false).await {
            Ok(live) => return Ok(live),
            Err(problem) => problem,
        };
        self.not_alone = Some(format!("{alone:#}"));
        let _ = self.stop().await;
        let second = self.request(ours, true).await;
        second.context("with the sound first")
    }

    /// On a connection of its own: a second request on one that started a stream is said to crash the
    /// service on the phone. The second try is for a connection that broke.
    async fn stop(&mut self) -> Result<()> {
        match self.try_to_stop().await {
            Ok(()) => Ok(()),
            Err(_) => self.try_to_stop().await,
        }
    }
}

impl Tunnel {
    async fn connect(&mut self) -> Result<Display> {
        let display = attach(&mut self.adapter, &mut self.services);
        stage("display service", LONG, display).await.map_err(told)
    }

    async fn request(&mut self, ours: u32, sound_first: bool) -> Result<(Live, plist::Value)> {
        let session = Uuid::new_v4();
        let mut display = self.connect().await?;
        let audio = match sound_first {
            true => Some(self.request_audio(&mut display, session).await?),
            false => None,
        };
        let video = self.adapter.bind_udp(0).await?;
        let parameters = build_start_video_parameters(
            &self.adapter.host_ip().to_string(),
            video.local_port(),
            &self.adapter.peer_ip().to_string(),
            VIDEO_PORT,
            offer::h264_offer(&call(), &caller(), ours)?,
            FEATURES,
            MAIN_DISPLAY,
            session,
        );
        let answer = stage("picture", LONG, display.start_media_stream(parameters));
        let answer = answer.await.map_err(told)?;
        let live = Live {
            video,
            _display: display,
            _audio: audio,
        };
        Ok((live, answer))
    }

    async fn request_audio(&self, display: &mut Display, session: Uuid) -> Result<Audio> {
        let audio = self.adapter.bind_udp(0).await?;
        let parameters = build_start_audio_parameters(
            &self.adapter.host_ip().to_string(),
            audio.local_port(),
            &self.adapter.peer_ip().to_string(),
            AUDIO_PORT,
            build_screen_audio_offer(&call(), &caller())?,
            FEATURES,
            session,
        );
        let started = stage("sound", LONG, display.start_media_stream(parameters));
        started.await.map_err(told)?;
        let drain = async move { while audio.recv().await.is_ok() {} };
        Ok(Audio(tokio::spawn(drain)))
    }

    async fn try_to_stop(&mut self) -> Result<()> {
        let mut display = self.connect().await?;
        let stopped = stage("stop", LONG, display.stop_media_stream()).await;
        stopped.map(|_| ()).map_err(told)
    }
}

fn call() -> String {
    Uuid::new_v4().to_string().to_uppercase()
}

/// Copied from what Apple's client sends, because the phone picks its settings by it.
fn caller() -> CallInfoBlob {
    CallInfoBlob {
        call_id: 0,
        client_version: 1,
        device_type: "Mac17,7".into(),
        framework_version: "2205.3.1".into(),
        os_version: "25F71".into(),
        device_name: None,
        audio_device_uid: None,
    }
}

#[cfg(test)]
mod tests {
    use std::future::{pending, ready};

    use tokio::time::sleep;

    use super::*;

    /// Shows one picture and then goes on reporting, or does what the test says.
    #[derive(Default)]
    struct FakeScreen {
        calls: Vec<&'static str>,
        refuses: bool,
        dies: bool,
        cannot_stop: bool,
    }

    struct FakeStream {
        dies: bool,
        sent: std::sync::atomic::AtomicUsize,
    }

    impl Screen for FakeScreen {
        type Live = FakeStream;

        async fn start(&mut self, _ours: u32) -> Result<(FakeStream, plist::Value)> {
            self.calls.push("start");
            sleep(Duration::from_millis(200)).await;
            ensure!(!self.refuses, "error 9021");
            let stream = FakeStream {
                dies: self.dies,
                sent: Default::default(),
            };
            Ok((stream, plist::Value::String("answer".into())))
        }

        async fn stop(&mut self) -> Result<()> {
            self.calls.push("stop");
            ensure!(!self.cannot_stop, "no reply");
            Ok(())
        }
    }

    impl Wire for FakeStream {
        async fn receive(&self) -> io::Result<UdpDatagram> {
            const REPORT: [u8; 8] = [0x80, 200, 0, 1, 0, 0, 0, 7];
            let number = self.sent.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            // A closed wire stays ready even when a report tick cancels receive.
            if number > 0 && self.dies {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            if number > 0 {
                sleep(Duration::from_secs(1)).await;
            }
            let mut picture = vec![0x80, 0x80 | offer::H264];
            picture.extend([0, 1, 0, 0, 0, 0, 0, 0, 0, 7, 0x65, 1]);
            Ok(UdpDatagram {
                source_port: 9,
                destination_port: 9,
                data: if number == 0 {
                    picture
                } else {
                    REPORT.to_vec()
                },
            })
        }

        async fn send(&self, _port: u16, _data: Vec<u8>) -> io::Result<()> {
            Ok(())
        }
    }

    struct Outcome {
        ending: String,
        folder: tempfile::TempDir,
        worked: bool,
    }

    async fn run(screen: &mut FakeScreen, stop: impl Future<Output = ()>) -> Outcome {
        let folder = tempfile::tempdir().unwrap();
        let mut recorder = Recorder::new(1);
        let length = Duration::from_secs(5);
        let ending = session(screen, &mut recorder, folder.path(), length, stop).await;
        Outcome {
            ending,
            folder,
            worked: recorder.worked(),
        }
    }

    /// An old stream is stopped first, then ours is started, then ours is stopped.
    const ALL: [&str; 3] = ["stop", "start", "stop"];

    #[tokio::test(start_paused = true)]
    async fn a_recording_ends_with_a_stopped_stream_and_all_files() {
        let mut screen = FakeScreen::default();
        let outcome = run(&mut screen, pending()).await;
        assert_eq!(screen.calls, ALL);
        assert_eq!(outcome.ending, "  stream          stopped\n");
        assert!(outcome.worked);
        let read = |name: &str| std::fs::read(outcome.folder.path().join(name)).unwrap();
        assert_eq!(read("picture.h264"), [0, 0, 0, 1, 0x65, 1]);
        assert_eq!(read("packets.bin")[..4], [0, 0, 0, 14]);
        assert!(
            String::from_utf8(read("answer.plist"))
                .unwrap()
                .contains("answer")
        );
    }

    #[tokio::test(start_paused = true)]
    async fn an_interrupted_recording_stops_the_stream_and_keeps_the_picture() {
        let mut screen = FakeScreen::default();
        let outcome = run(&mut screen, sleep(Duration::from_secs(2))).await;
        assert_eq!(screen.calls, ALL);
        assert!(outcome.ending.contains("stopped early"));
        let video = std::fs::read(outcome.folder.path().join("picture.h264")).unwrap();
        assert_eq!(video.len(), 6);
    }

    #[tokio::test(start_paused = true)]
    async fn a_start_that_is_interrupted_or_refused_is_stopped_too() {
        let mut screen = FakeScreen::default();
        run(&mut screen, sleep(Duration::from_millis(100))).await;
        assert_eq!(screen.calls, ALL);

        let mut screen = FakeScreen {
            refuses: true,
            ..Default::default()
        };
        let outcome = run(&mut screen, pending()).await;
        assert_eq!(screen.calls, ALL);
        assert!(outcome.ending.contains("error 9021"));
        assert!(!outcome.worked);
    }

    #[tokio::test(start_paused = true)]
    async fn a_broken_tunnel_is_named_and_the_stream_is_stopped() {
        let mut screen = FakeScreen {
            dies: true,
            ..Default::default()
        };
        let outcome = run(&mut screen, pending()).await;
        assert_eq!(screen.calls, ALL);
        assert!(outcome.ending.contains("the tunnel closed"));
        assert!(outcome.worked);
    }

    #[tokio::test(start_paused = true)]
    async fn a_stream_that_cannot_be_stopped_is_said_out_loud() {
        let mut screen = FakeScreen {
            cannot_stop: true,
            ..Default::default()
        };
        let outcome = run(&mut screen, ready(())).await;
        assert_eq!(screen.calls.last(), Some(&"stop"));
        assert!(outcome.ending.contains("NOT STOPPED: no reply"));
        assert!(outcome.ending.contains("restart the phone"));
    }
}
