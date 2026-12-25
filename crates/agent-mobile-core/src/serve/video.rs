//! Video WebSocket: platform H.264 streams + screenshot preview fallback.
//!
//! iOS subscribes to Runner frames through `Device` and pushes frame bodies
//! (`flags(u8) | pts(u64 LE) | Annex-B H.264`) as binary WS messages. Every other
//! platform, and any failed H.264 attach, uses screenshots (`frame:png` + binary).

use super::{AppState, VideoMode};
use crate::device::{Device, Platform, VideoFormat};
use crate::video_frame::{parse_client_text, ClientVideoMsg};
use axum::extract::ws::{Message, WebSocket};
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

pub static PREVIEW_FRAMES_SENT: AtomicU64 = AtomicU64::new(0);
pub static H264_FRAMES_SENT: AtomicU64 = AtomicU64::new(0);
static PREVIEW_CAPTURE_SEQ: AtomicU64 = AtomicU64::new(1);

enum OutFrame {
    /// Platform-neutral record frame body (flag+pts+h264) for player WebCodecs.
    H264(Vec<u8>),
    /// PNG preview with text marker `frame:png`.
    Png(Vec<u8>),
    /// format / rotate text
    Text(String),
}

pub async fn handle_video_socket(socket: WebSocket, state: AppState) {
    let (mut sender, mut receiver) = socket.split();

    let _ = sender.send(Message::Text("support_video".into())).await;
    let platform_state = state.clone();
    let platform = tokio::task::spawn_blocking(move || {
        platform_state
            .ensure_device()
            .ok()
            .map(|device| device.platform())
    })
    .await
    .ok()
    .flatten();
    let _ = sender
        .send(Message::Text(platform_banner(platform).into()))
        .await;

    let mut ka = tokio::time::interval(Duration::from_secs(3));
    let stop = Arc::new(AtomicBool::new(false));
    let keyframe_requested = Arc::new(AtomicBool::new(false));
    let (frame_tx, mut frame_rx) = mpsc::channel::<OutFrame>(8);
    let mut producer_started = false;

    loop {
        tokio::select! {
            _ = ka.tick() => {
                state.touch();
                if sender.send(Message::Text("ka".into())).await.is_err() {
                    break;
                }
            }
            Some(frame) = frame_rx.recv() => {
                state.touch();
                match frame {
                    OutFrame::Text(t) => {
                        if sender.send(Message::Text(t.into())).await.is_err() {
                            break;
                        }
                    }
                    OutFrame::H264(bytes) => {
                        if sender.send(Message::Binary(bytes.into())).await.is_err() {
                            break;
                        }
                        H264_FRAMES_SENT.fetch_add(1, Ordering::SeqCst);
                    }
                    OutFrame::Png(bytes) => {
                        if sender.send(Message::Text("frame:png".into())).await.is_err() {
                            break;
                        }
                        if sender.send(Message::Binary(bytes.into())).await.is_err() {
                            break;
                        }
                        PREVIEW_FRAMES_SENT.fetch_add(1, Ordering::SeqCst);
                    }
                }
            }
            msg = receiver.next() => {
                match msg {
                    Some(Ok(Message::Text(t))) => {
                        state.touch();
                        match parse_client_text(&t) {
                            ClientVideoMsg::DumpFormat => {
                                // If producer not started, send provisional format
                                let serial = state.serial();
                                let h264 = state.video_modes().1;
                                let device = state.device.lock().as_ref().cloned();
                                let device_format = match device {
                                    Some(device) => {
                                        lookup_video_format(move || device.video_format()).await
                                    }
                                    None => None,
                                };
                                let direct_h264 = device_format.is_some();
                                let text = format_text(
                                    device_format.as_ref(),
                                    serial.as_deref(),
                                    h264 || direct_h264,
                                );
                                let _ = sender.send(Message::Text(text.into())).await;
                                let _ = sender.send(Message::Text("rotate_0".into())).await;
                            }
                            ClientVideoMsg::Start => {
                                if producer_started {
                                    continue;
                                }
                                producer_started = true;
                                stop.store(false, Ordering::SeqCst);
                                let stop_c = stop.clone();
                                let keyframe_c = keyframe_requested.clone();
                                let st = state.clone();
                                let tx = frame_tx.clone();
                                let owner = state.begin_video_producer();
                                tokio::task::spawn_blocking(move || {
                                    stream_producer(st, owner, stop_c, keyframe_c, tx);
                                });
                            }
                            ClientVideoMsg::RequestKeyframe => {
                                keyframe_requested.store(true, Ordering::SeqCst);
                            }
                            ClientVideoMsg::Ka => {}
                            ClientVideoMsg::Unknown(u) => {
                                tracing::debug!("video ws unknown: {u}");
                            }
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(_)) => {}
                    Some(Err(_)) => break,
                }
            }
        }
    }
    stop.store(true, Ordering::SeqCst);
}

async fn lookup_video_format<F>(lookup: F) -> Option<VideoFormat>
where
    F: FnOnce() -> Option<VideoFormat> + Send + 'static,
{
    tokio::task::spawn_blocking(lookup).await.ok().flatten()
}

/// Blocking producer: try H.264 record stream, else PNG preview.
fn stream_producer(
    state: AppState,
    owner: u64,
    stop: Arc<AtomicBool>,
    keyframe_requested: Arc<AtomicBool>,
    tx: mpsc::Sender<OutFrame>,
) {
    let device = state.ensure_device().ok();
    let serial = device
        .as_ref()
        .map(|device| device.serial().to_string())
        .or_else(|| state.serial())
        .unwrap_or_default();

    if let Some(device) = device.filter(|device| device.platform() == Platform::Ios) {
        match try_ios_h264_loop(&device, &state, owner, &stop, &keyframe_requested, &tx) {
            Ok(()) => {
                finish_direct_video_mode(device.as_ref(), &state, owner, None);
                return;
            }
            Err(e) => {
                finish_direct_video_mode(device.as_ref(), &state, owner, Some(VideoMode::Preview));
                tracing::warn!(error = %e, "H.264 stream unavailable; falling back to PNG preview");
                let _ = tx.try_send(OutFrame::Text(preview_fallback_format(&serial)));
            }
        }
    }

    // PNG preview path (fake device or H.264 failed)
    state.set_video_mode(owner, VideoMode::Preview);
    let interval = Duration::from_millis(
        std::env::var("AGENT_MOBILE_PREVIEW_MS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(700),
    );
    while !stop.load(Ordering::SeqCst) {
        if let Some(png) = capture_preview_png(&state) {
            let _ = tx.try_send(OutFrame::Png(png));
        }
        std::thread::sleep(interval);
    }
    state.remove_video_producer(owner);
}

fn try_ios_h264_loop(
    device: &Arc<dyn Device>,
    state: &AppState,
    owner: u64,
    stop: &AtomicBool,
    keyframe_requested: &AtomicBool,
    tx: &mpsc::Sender<OutFrame>,
) -> Result<(), String> {
    let receiver = device
        .subscribe_video()
        .map_err(|error| error.to_string())?;
    {
        let _command_guard = state.command_lock.lock();
        state.set_video_mode(owner, VideoMode::H264);
        device.stream_start().map_err(|error| error.to_string())?;
    }
    if let Some(format) = device.video_format() {
        state.set_device_size(format.screen_width as i32, format.screen_height as i32);
        let _ = tx.try_send(OutFrame::Text(format_text(
            Some(&format),
            Some(device.serial()),
            true,
        )));
        let rotation = if matches!(format.rotation, 0 | 2) {
            "rotate_0"
        } else {
            "rotate_90"
        };
        let _ = tx.try_send(OutFrame::Text(rotation.into()));
    }
    let mut last_frame = std::time::Instant::now();
    (|| {
        while !stop.load(Ordering::SeqCst) {
            if keyframe_requested.swap(false, Ordering::SeqCst) {
                device
                    .request_keyframe()
                    .map_err(|error| error.to_string())?;
            }
            match receiver.recv_timeout(Duration::from_millis(100)) {
                Ok(frame) => {
                    last_frame = std::time::Instant::now();
                    let _ = enqueue_h264_frame(tx, frame);
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if ios_h264_stream_stalled(last_frame) {
                        return Err("iOS Runner video stalled".into());
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("iOS Runner video disconnected".into());
                }
            }
        }
        Ok(())
    })()
}

fn finish_direct_video_mode(
    device: &dyn Device,
    state: &AppState,
    owner: u64,
    next_mode: Option<VideoMode>,
) {
    let _command_guard = state.command_lock.lock();
    match next_mode {
        Some(mode) => state.set_video_mode(owner, mode),
        None => state.remove_video_producer(owner),
    }
    if !state.video_modes().1 && !state.explicit_stream_enabled.load(Ordering::SeqCst) {
        let _ = device.stream_stop();
    }
}

fn platform_banner(platform: Option<Platform>) -> &'static str {
    match platform {
        Some(Platform::Ios) => "iOS",
        Some(Platform::Android | Platform::Fake) | None => "Android",
    }
}

fn format_text(format: Option<&VideoFormat>, serial: Option<&str>, h264: bool) -> String {
    let (screen_width, screen_height, rotation, video_width, video_height) = format
        .map(|format| {
            (
                format.screen_width,
                format.screen_height,
                format.rotation,
                format.video_width,
                format.video_height,
            )
        })
        .unwrap_or((1080, 1920, 0, 720, 1280));
    let value = if h264 {
        json!({
            "ScreenWidth": screen_width,
            "ScreenHeight": screen_height,
            "Rotation": rotation,
            "VideoWidth": video_width,
            "VideoHeight": video_height,
            "Preview": false,
            "Mime": "video/avc",
            "Codec": "h264",
            "serial": serial,
        })
    } else {
        json!({
            "ScreenWidth": screen_width,
            "ScreenHeight": screen_height,
            "Rotation": rotation,
            "VideoWidth": video_width,
            "VideoHeight": video_height,
            "Preview": true,
            "Mime": "image/png",
            "serial": serial,
        })
    };
    format!("format:{value}")
}

/// Drop overflowing live frames instead of blocking the producer.
fn enqueue_h264_frame(tx: &mpsc::Sender<OutFrame>, body: Vec<u8>) -> bool {
    tx.try_send(OutFrame::H264(body)).is_ok()
}

fn h264_stream_stalled(last_frame: std::time::Instant, timeout: Duration) -> bool {
    last_frame.elapsed() >= timeout
}

fn ios_h264_stream_stalled(last_frame: std::time::Instant) -> bool {
    h264_stream_stalled(last_frame, Duration::from_secs(8))
}

fn preview_fallback_format(serial: &str) -> String {
    format!(
        "format:{}",
        json!({
            "Preview": true,
            "Mime": "image/png",
            "Fallback": "live H.264 unavailable; using preview",
            "serial": serial,
        })
    )
}

fn capture_preview_png(state: &AppState) -> Option<Vec<u8>> {
    let device = state.ensure_device().ok()?;
    let dir = std::env::temp_dir().join("agent-mobile-preview");
    let _ = std::fs::create_dir_all(&dir);
    let sequence = PREVIEW_CAPTURE_SEQ.fetch_add(1, Ordering::SeqCst);
    let path = dir.join(format!("frame-{}-{sequence}.img", std::process::id()));
    device.screenshot(path.to_str()?).ok()?;
    let bytes = std::fs::read(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    let is_png = bytes.len() > 8 && &bytes[0..4] == b"\x89PNG";
    let is_jpeg = bytes.len() > 2 && bytes[0] == 0xFF && bytes[1] == 0xD8;
    if is_png || is_jpeg {
        Some(bytes)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::FakeDevice;

    #[test]
    fn platform_banner_keeps_android_wire_and_names_ios() {
        assert_eq!(
            platform_banner(Some(crate::device::Platform::Android)),
            "Android"
        );
        assert_eq!(platform_banner(Some(crate::device::Platform::Ios)), "iOS");
        assert_eq!(
            platform_banner(Some(crate::device::Platform::Fake)),
            "Android"
        );
    }

    #[test]
    fn ios_dump_format_uses_device_video_metrics() {
        let format = crate::device::VideoFormat {
            screen_width: 1179,
            screen_height: 2556,
            video_width: 1179,
            video_height: 2556,
            rotation: 0,
            mime: "video/avc".into(),
        };
        let text = format_text(Some(&format), Some("ios-1"), true);
        assert!(text.starts_with("format:"));
        let value: serde_json::Value = serde_json::from_str(&text[7..]).unwrap();
        assert_eq!(value["ScreenWidth"], 1179);
        assert_eq!(value["ScreenHeight"], 2556);
        assert_eq!(value["VideoWidth"], 1179);
        assert_eq!(value["VideoHeight"], 2556);
        assert_eq!(value["Preview"], false);
    }

    #[tokio::test]
    async fn video_format_lookup_runs_outside_the_daemon_runtime() {
        let format = lookup_video_format(|| {
            let private_runtime = tokio::runtime::Runtime::new().unwrap();
            private_runtime.block_on(async { tokio::task::yield_now().await });
            Some(crate::device::VideoFormat {
                screen_width: 1179,
                screen_height: 2556,
                video_width: 1179,
                video_height: 2556,
                rotation: 0,
                mime: "video/avc".into(),
            })
        })
        .await;

        assert_eq!(format.unwrap().screen_width, 1179);
    }

    #[test]
    fn android_h264_dump_format_remains_byte_stable() {
        assert_eq!(
            format_text(None, Some("android-1"), true),
            "format:{\"Codec\":\"h264\",\"Mime\":\"video/avc\",\"Preview\":false,\"Rotation\":0,\"ScreenHeight\":1920,\"ScreenWidth\":1080,\"VideoHeight\":1280,\"VideoWidth\":720,\"serial\":\"android-1\"}"
        );
    }

    #[test]
    fn removing_one_video_producer_preserves_the_surviving_mode() {
        let state = AppState::new(0, Some("fake-device-001".into()));
        let first = state.begin_video_producer();
        let second = state.begin_video_producer();
        state.set_video_mode(first, super::super::VideoMode::Preview);
        state.set_video_mode(second, super::super::VideoMode::Preview);
        state.remove_video_producer(first);

        assert_eq!(state.video_modes(), (true, false));
    }

    #[test]
    fn closing_viewers_preserves_an_explicitly_enabled_ios_stream() {
        let device = FakeDevice::default();
        device.stream_start().unwrap();
        let state = AppState::new(0, Some("fake-device-001".into()));
        state.explicit_stream_enabled.store(true, Ordering::SeqCst);
        let first = state.begin_video_producer();
        let second = state.begin_video_producer();
        state.set_video_mode(first, super::super::VideoMode::H264);
        state.set_video_mode(second, super::super::VideoMode::H264);

        finish_direct_video_mode(&device, &state, first, None);
        assert!(device.stream_enabled());
        assert!(!device
            .actions()
            .iter()
            .any(|action| action.name == "stream_stop"));

        finish_direct_video_mode(&device, &state, second, None);
        assert!(device.stream_enabled());
        assert!(!device
            .actions()
            .iter()
            .any(|action| action.name == "stream_stop"));
    }

    #[test]
    fn viewer_owned_ios_stream_stops_after_the_last_h264_producer() {
        let device = FakeDevice::default();
        device.stream_start().unwrap();
        let state = AppState::new(0, Some("fake-device-001".into()));
        let first = state.begin_video_producer();
        let second = state.begin_video_producer();
        state.set_video_mode(first, super::super::VideoMode::H264);
        state.set_video_mode(second, super::super::VideoMode::H264);

        finish_direct_video_mode(&device, &state, first, None);
        assert!(device.stream_enabled());
        finish_direct_video_mode(&device, &state, second, None);

        assert!(!device.stream_enabled());
        assert_eq!(
            device
                .actions()
                .iter()
                .filter(|action| action.name == "stream_stop")
                .count(),
            1
        );
    }

    #[test]
    fn concurrent_preview_captures_use_distinct_paths() {
        let fake = FakeDevice::default();
        let state = AppState::new(0, Some("fake-device-001".into()));
        *state.device.lock() = Some(std::sync::Arc::new(fake.clone()));
        assert!(capture_preview_png(&state).is_some());
        assert!(capture_preview_png(&state).is_some());
        let paths: Vec<_> = fake
            .actions()
            .into_iter()
            .filter(|action| action.name == "screenshot")
            .map(|action| action.args[0].clone())
            .collect();
        assert_eq!(paths.len(), 2);
        assert_ne!(paths[0], paths[1]);
    }

    #[test]
    fn fallback_format_is_valid_json_and_does_not_expose_driver_errors() {
        let message = preview_fallback_format("serial-\"quoted\nline");
        let payload = message.strip_prefix("format:").unwrap();
        let value: serde_json::Value = serde_json::from_str(payload).unwrap();
        assert_eq!(value["serial"], "serial-\"quoted\nline");
        assert_eq!(value["Fallback"], "live H.264 unavailable; using preview");
    }

    #[test]
    fn h264_stall_decision_is_producer_local() {
        let last_frame = std::time::Instant::now() - Duration::from_secs(9);
        assert!(h264_stream_stalled(last_frame, Duration::from_secs(8)));
        assert!(!h264_stream_stalled(
            std::time::Instant::now(),
            Duration::from_secs(8)
        ));
    }

    #[test]
    fn ios_h264_stall_enters_preview_fallback_after_timeout() {
        assert!(ios_h264_stream_stalled(
            std::time::Instant::now() - Duration::from_secs(9)
        ));
        assert!(!ios_h264_stream_stalled(std::time::Instant::now()));
    }

    #[test]
    fn full_player_frame_queue_never_blocks_the_producer() {
        let (tx, mut rx) = mpsc::channel(1);
        tx.try_send(OutFrame::Text("occupied".into())).unwrap();

        assert!(!enqueue_h264_frame(&tx, vec![1, 2, 3]));
        assert!(matches!(rx.try_recv().unwrap(), OutFrame::Text(_)));
    }
}
