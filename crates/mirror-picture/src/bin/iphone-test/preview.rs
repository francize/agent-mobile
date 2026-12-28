use super::window::Window;
use anyhow::{Result, bail, ensure};
use mirror_input::{ControlEvent, ControlSession, preview_iphone, probe_report};
use mirror_picture::{Decoder, Frame};
use std::{
    io,
    sync::mpsc::{Receiver, SyncSender, sync_channel},
    time::{Duration, Instant},
};
use tokio::{
    sync::{mpsc, watch},
    time::{sleep, timeout},
};

struct Video(SyncSender<Vec<u8>>);

impl io::Write for Video {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0
            .try_send(data.to_vec())
            .map_err(|_| io::Error::other("Decoder stopped or overloaded / 解码停止或过慢"))?;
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

fn convert(f: Frame) -> Result<Bitmap> {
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

fn decode(
    gpu: bool,
    packets: Receiver<Vec<u8>>,
    frames: watch::Sender<Option<Bitmap>>,
) -> Result<()> {
    let mut decoder = if gpu {
        Decoder::with_gpu()?
    } else {
        Decoder::new()?
    };
    let mut last = Instant::now();
    let mut count = 0;
    let mut total = Duration::ZERO;
    while let Ok(packet) = packets.recv_timeout(Duration::from_secs(1800)) {
        let start = Instant::now();
        let pictures = decoder.decode(&packet)?;
        total += start.elapsed();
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
            if frames.send(Some(convert(frame)?)).is_err() {
                return Ok(());
            }
        }
    }
    Ok(())
}

pub async fn run(mode: &str) -> Result<()> {
    match mode {
        "4" => {
            println!("{}", probe_report().await?);
            return Ok(());
        }
        "1" | "2" | "3" => {}
        _ => bail!("Choose 1–4 / 请选择 1–4"),
    }
    let pad = mode == "3";
    let gpu = mode == "1";
    let (tx, rx) = sync_channel(16);
    let (frames, mut view) = watch::channel(None);
    if !pad {
        std::thread::spawn(move || {
            if let Err(err) = decode(gpu, rx, frames) {
                eprintln!("Decode / 解码: {err:#}. Try CPU mode / 请试 CPU 模式");
            }
        });
    }
    preview_iphone((!pad).then_some(Video(tx)), async move |phone| {
        println!("{} · iOS {}", phone.model, phone.os_version);
        let (events, mut status) = mpsc::unbounded_channel();
        let control = ControlSession::open(phone.id, events);
        let input = control.input();
        let mut window = Window::new(pad)?;
        let start = Instant::now();
        let result = loop {
            while let Ok(event) = status.try_recv() {
                match event {
                    ControlEvent::Ready => {
                        println!("Touch ready / 触控已连接");
                        window.ready = true;
                    }
                    ControlEvent::Unavailable(reason, detail) => {
                        eprintln!("Touch / 触控: {reason:?} {detail}");
                        if pad {
                            break;
                        }
                    }
                    ControlEvent::Closed => window.ready = false,
                    _ => {}
                }
            }
            if !pad
                && (view.has_changed().is_err()
                    || (view.borrow().is_none() && start.elapsed().as_secs() > 20))
            {
                break Err(anyhow::anyhow!("No video / 无画面，请尝试 CPU 模式"));
            }
            if pad && !window.ready && (status.is_closed() || start.elapsed().as_secs() > 30) {
                break Err(anyhow::anyhow!("Touch unavailable / 触控不可用"));
            }
            let changed = view.has_changed().unwrap_or(false);
            if !window.poll(&input, &view.borrow_and_update(), changed) {
                break Ok(());
            }
            sleep(Duration::from_millis(4)).await;
        };
        let _ = timeout(Duration::from_secs(3), control.close()).await;
        result
    })
    .await
}
