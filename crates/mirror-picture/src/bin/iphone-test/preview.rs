use super::window::Window;
use anyhow::{Result, bail, ensure};
use mirror_input::{ControlEvent, ControlSession, DeviceSummary, preview_iphone, probe_report};
use mirror_picture::{Decoder, Frame};
use std::{
    io,
    sync::{
        Arc,
        mpsc::{Receiver, SyncSender, TrySendError, sync_channel},
    },
    time::{Duration, Instant},
};
use tokio::{
    sync::{mpsc, watch},
    time::{sleep, timeout},
};

struct Video(SyncSender<Vec<u8>>);

impl io::Write for Video {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        crate::metrics::packet(data.len());
        self.0.try_send(data.to_vec()).map_err(|err| match err {
            TrySendError::Full(_) => {
                crate::metrics::queue_full();
                eprintln!("Queue full, requesting key frame / 队列已满，正在请求关键帧");
                io::Error::from(io::ErrorKind::WouldBlock)
            }
            TrySendError::Disconnected(_) => {
                io::Error::new(io::ErrorKind::BrokenPipe, "Decoder exited / 解码线程已退出")
            }
        })?;
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub struct Bitmap {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u32>,
}

fn convert(f: &Frame) -> Result<Bitmap> {
    let (w, h, s) = (f.width as usize, f.height as usize, f.stride);
    ensure!(
        w > 0
            && h > 0
            && w.is_multiple_of(2)
            && h.is_multiple_of(2)
            && s >= w
            && f.data.len() / s >= h + h / 2,
        "Invalid NV12 layout"
    );
    let mut pixels = Vec::with_capacity(w * h);
    let clamp = |n: i32| ((n + 128) >> 8).clamp(0, 255) as u32;
    for y in 0..h {
        for x in 0..w {
            let uv = (h + y / 2) * s + (x & !1);
            let u = i32::from(f.data[uv]) - 128;
            let v = i32::from(f.data[uv + 1]) - 128;
            let l = 298 * (i32::from(f.data[y * s + x]) - 16);
            pixels.push(
                clamp(l + 409 * v) << 16 | clamp(l - 100 * u - 208 * v) << 8 | clamp(l + 516 * u),
            );
        }
    }
    Ok(Bitmap {
        width: w as i32,
        height: h as i32,
        pixels,
    })
}

// Colour conversion must not hold up H.264 decoding. Only decoded frames
// are interchangeable: always convert the latest, including the last still.
fn colours(
    mut raw: watch::Receiver<Option<Arc<Frame>>>,
    frames: watch::Sender<Option<Arc<Bitmap>>>,
) -> Result<()> {
    let runtime = tokio::runtime::Handle::current();
    while runtime.block_on(raw.changed()).is_ok() {
        let latest = raw.borrow_and_update().clone();
        if let Some(frame) = latest
            && frames.send(Some(Arc::new(convert(&frame)?))).is_err()
        {
            break;
        }
    }
    Ok(())
}

fn decode(
    gpu: bool,
    packets: Receiver<Vec<u8>>,
    frames: watch::Sender<Option<Arc<Frame>>>,
) -> Result<()> {
    let mut decoder = if gpu {
        Decoder::with_gpu()?
    } else {
        Decoder::new()?
    };
    println!("@decoder|{}", if gpu { "gpu_request" } else { "cpu" });
    let mut last = Instant::now();
    let mut count = 0;
    let mut total = Duration::ZERO;
    while let Ok(packet) = packets.recv_timeout(Duration::from_secs(1800)) {
        let start = Instant::now();
        let pictures = decoder.decode(&packet)?;
        let elapsed = start.elapsed();
        total += elapsed;
        crate::metrics::decode(elapsed, pictures.len());
        for frame in pictures {
            count += 1;
            if count == 1 || last.elapsed().as_secs() >= 2 {
                println!(
                    "{}x{} · {count} frames / 帧 · decode / 解码 {:.2} ms",
                    frame.width,
                    frame.height,
                    total.as_secs_f64() * 1000.0 / f64::from(count)
                );
                last = Instant::now();
            }
            if frames.send(Some(Arc::new(frame))).is_err() {
                return Ok(());
            }
        }
    }
    Ok(())
}

pub async fn run(mode: &str) -> Result<()> {
    match mode {
        "8" => {
            println!("{}", include_str!("../../../../../NOTICE.md"));
            return Ok(());
        }
        "13" => return super::ddi::mount().await,
        "14" => return super::qt::maintenance().await,
        "15" | "16" => return super::qt::bind(mode == "16"),
        "9" => return super::qt::probe_filter().await,
        "6" => return super::qt::probe().await,
        "5" => return super::screenshot::run().await,
        "4" => {
            println!("{}", probe_report().await?);
            return Ok(());
        }
        "1" | "2" | "3" | "7" | "10" | "11" | "12" | "17" | "18" => {}
        _ => bail!("Choose 1–18 / 请选择 1–18"),
    }
    let pad = mode == "3";
    let gpu = mode == "1";
    let qt = matches!(mode, "7" | "10" | "11" | "12" | "17" | "18");
    let (tx, rx) = sync_channel(if qt { 1 } else { 16 });
    let (frames, view) = watch::channel(None);
    if !pad {
        let (raw, latest) = watch::channel(None);
        tokio::task::spawn_blocking(move || {
            if let Err(err) = colours(latest, frames) {
                eprintln!("Colour conversion / 颜色转换: {err:#}");
            }
        });
        std::thread::spawn(move || {
            if let Err(err) = decode(gpu, rx, raw) {
                eprintln!("Decode / 解码: {err:#}. Try CPU mode / 请试 CPU 模式");
            }
        });
    }
    if qt {
        return super::qt::run(tx, view, mode).await;
    }
    preview_iphone((!pad).then_some(Video(tx)), async move |phone| {
        if !pad {
            println!("@video_display");
        }
        window(phone, pad, view).await
    })
    .await
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum TouchState {
    Starting(Instant),
    Ready,
    Offline,
}

impl TouchState {
    fn timed_out(self, now: Instant) -> bool {
        matches!(self, Self::Starting(start) if now.duration_since(start) >= Duration::from_secs(45))
    }
    fn retry(self, requested: bool) -> bool {
        requested && self == Self::Offline
    }
}

pub(super) async fn window(
    phone: DeviceSummary,
    pad: bool,
    view: watch::Receiver<Option<Arc<Bitmap>>>,
) -> Result<()> {
    controlled_window(phone, pad, view, None, None).await
}

pub(super) async fn controlled_window(
    phone: DeviceSummary,
    pad: bool,
    mut view: watch::Receiver<Option<Arc<Bitmap>>>,
    direct: Option<mirror_input::direct_mux::Control>,
    existing: Option<Window>,
) -> Result<()> {
    super::desktop::check(&phone.id)?;
    println!("{} · iOS {}", phone.model, phone.os_version);
    let parent = existing.is_some();
    let connect = |retry: bool| {
        println!("@touch_connect");
        let (events, status) = mpsc::unbounded_channel();
        let control = match &direct {
            Some(c) if retry && c.closed() => {
                // The USB worker has released its claim. A new VERSION is
                // unsafe in this configuration. Only retry through Apple.
                println!("@apple_retry");
                ControlSession::open(phone.id.clone(), events)
            }
            Some(c) => c.open(events),
            None => ControlSession::open(phone.id.clone(), events),
        };
        let input = control.input();
        (Some(control), status, input)
    };
    let (mut control, mut status, mut input) = connect(false);
    let mut window = match existing {
        Some(w) => w,
        None => Window::new(pad)?,
    };
    window.touch_status(false, true);
    let start = Instant::now();
    let mut state = TouchState::Starting(start);
    let result = loop {
        if super::desktop::stopping() {
            break Ok(());
        }
        window.retry |= super::desktop::retry();
        let previous = state;
        while let Ok(event) = status.try_recv() {
            match event {
                ControlEvent::Ready => {
                    println!("Touch ready / 触控已连接");
                    state = TouchState::Ready;
                    window.touch_status(true, false);
                }
                ControlEvent::Unavailable(reason, detail) => {
                    eprintln!("Touch / 触控: {reason:?} {detail}");
                    state = TouchState::Offline;
                }
                ControlEvent::Closed => state = TouchState::Offline,
                _ => {}
            }
        }
        if state.timed_out(Instant::now()) {
            eprintln!("Touch timeout / 触控连接超时");
            state = TouchState::Offline;
        }
        if status.is_closed() && status.is_empty() {
            state = TouchState::Offline;
        }
        if state == TouchState::Offline && previous != state {
            println!("@touch_offline");
            drop(control.take());
            status.close();
            window.touch_status(false, false);
            if !pad {
                eprintln!("View only · F8 retry touch / 仅预览，解锁原手机后按 F8 重试触控");
            }
        }
        if state.retry(std::mem::take(&mut window.retry)) {
            println!("@touch_retry");
            (control, status, input) = connect(true);
            window.touch_status(false, true);
            state = TouchState::Starting(Instant::now());
        }
        if !pad
            && (view.has_changed().is_err()
                || (view.borrow().is_none() && start.elapsed().as_secs() > 20))
        {
            break Err(anyhow::anyhow!("No video / 无画面，请检查连接和所选模式"));
        }
        if pad && !window.ready && (status.is_closed() || start.elapsed().as_secs() > 30) {
            break Err(anyhow::anyhow!("Touch unavailable / 触控不可用"));
        }
        // Read the change flag and pixels together. Release the watch lock before GDI.
        let (bitmap, changed) = {
            let current = view.borrow_and_update();
            (current.clone(), current.has_changed())
        };
        if !window.poll(Some(&input), bitmap.as_deref(), changed) {
            break Ok(());
        }
        sleep(Duration::from_millis(4)).await;
    };
    if parent && state != TouchState::Ready {
        println!("@parent-failed");
    }
    println!("@preview_end");
    if let Some(control) = control {
        let closed = timeout(Duration::from_secs(3), control.close())
            .await
            .is_ok();
        println!("@touch_release|{closed}");
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn retry_only_after_disconnect_and_on_request() {
        let start = Instant::now();
        let pending = TouchState::Starting(start);
        assert!(!pending.retry(true));
        assert!(!TouchState::Ready.retry(true));
        assert!(!TouchState::Offline.retry(false));
        assert!(TouchState::Offline.retry(true));
        let later = start + Duration::from_secs(45);
        assert!(!pending.timed_out(start));
        assert!(pending.timed_out(later));
        assert!(!TouchState::Ready.timed_out(later));
    }

    #[test]
    fn congestion_and_decoder_exit_are_distinct() {
        let (tx, rx) = sync_channel(1);
        let mut sink = Video(tx);
        sink.write_all(&[1]).unwrap();
        assert_eq!(
            sink.write_all(&[2]).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        assert_eq!(rx.try_recv().unwrap(), [1]);
        drop(rx);
        assert_eq!(
            sink.write_all(&[3]).unwrap_err().kind(),
            io::ErrorKind::BrokenPipe
        );
    }

    #[tokio::test]
    async fn the_last_still_is_converted_after_a_burst() {
        let (raw, latest) = watch::channel(None);
        let (out, view) = watch::channel(None);
        for y in 16..=235 {
            raw.send(Some(Arc::new(Frame {
                width: 2,
                height: 2,
                stride: 2,
                data: vec![y, y, y, y, 128, 128],
            })))
            .unwrap();
        }
        drop(raw);
        tokio::task::spawn_blocking(move || colours(latest, out))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(view.borrow().as_ref().unwrap().pixels, [0xffffff; 4]);
    }
}
