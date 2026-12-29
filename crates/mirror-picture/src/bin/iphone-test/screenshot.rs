//! iOS 18 live preview. Decode each independent image in memory using Windows Imaging Component.
use super::preview::{Bitmap, window};
use anyhow::{Context, Result, ensure};
use std::{ptr::null, sync::Arc, time::Instant};
use tokio::sync::watch;
use windows::Win32::{Graphics::Imaging::*, System::Com::*};

pub(super) async fn run() -> Result<()> {
    println!(
        "USB screenshots · Experimental, refresh rate varies / 连续截图，刷新率随设备和画面变化"
    );
    let (frames, view) = watch::channel(None);
    let mut started = Instant::now();
    let mut count = 0u64;
    mirror_input::preview_screenshots(
        async move |image, capture| {
            crate::metrics::packet(image.len());
            let decoding = Instant::now();
            let frame = tokio::task::spawn_blocking(move || decode(&image))
                .await?
                .context("Windows image decode / Windows 图片解码失败")?;
            let decoded = decoding.elapsed();
            crate::metrics::decode(decoded,1);
            count += 1;
            if count == 1 {
                println!("{}x{} · First picture / 首帧", frame.width, frame.height);
                started = Instant::now();
            } else if count.is_multiple_of(10) {
                println!(
                    "{count} frames / 帧 · capture / 采集 {:.1} fps · request / 请求 {:.1} ms · decode / 解码 {:.1} ms",
                    (count - 1) as f64 / started.elapsed().as_secs_f64(), capture.as_secs_f64()*1000., decoded.as_secs_f64()*1000.
                );
            }
            frames
                .send(Some(Arc::new(frame)))
                .map_err(|_| anyhow::anyhow!("Preview closed / 预览已关闭"))
        },
        async move |phone| window(phone, false, view).await,
    )
    .await
}

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: paired with a successful CoInitializeEx on this worker.
        unsafe { CoUninitialize() }
    }
}

fn decode(image: &[u8]) -> Result<Bitmap> {
    // SAFETY: no COM object leaves this thread. The stream borrows image only while decoding.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let _apartment = Apartment;
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = factory.CreateStream()?;
        stream.InitializeFromMemory(image)?;
        let decoder =
            factory.CreateDecoderFromStream(&stream, null(), WICDecodeMetadataCacheOnDemand)?;
        let frame = decoder.GetFrame(0)?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h)?;
        ensure!(
            (1..=8192).contains(&w) && (1..=8192).contains(&h) && w * h <= 16_777_216,
            "Invalid dimensions / 图片尺寸异常"
        );
        let source = WICConvertBitmapSource(&GUID_WICPixelFormat32bppBGRA, &frame)?;
        let mut pixels = vec![0u32; (w * h) as usize];
        // A u32 accepts every bit pattern. The slice spans exactly the allocated pixels.
        let bytes =
            std::slice::from_raw_parts_mut(pixels.as_mut_ptr().cast::<u8>(), pixels.len() * 4);
        source.CopyPixels(null(), w * 4, bytes)?;
        Ok(Bitmap {
            width: w as i32,
            height: h as i32,
            pixels,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_reaches_the_window_in_bgra_order() {
        // Synthetic 2x1 RGB: red, then blue.
        let png = [
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 1,
            8, 2, 0, 0, 0, 123, 64, 232, 221, 0, 0, 0, 13, 73, 68, 65, 84, 120, 156, 99, 248, 207,
            0, 4, 255, 1, 7, 0, 1, 255, 226, 35, 158, 89, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96,
            130,
        ];
        let frame = decode(&png).unwrap();
        assert_eq!((frame.width, frame.height), (2, 1));
        assert_eq!(frame.pixels, [0xffff0000, 0xff0000ff]);
        assert!(decode(&png[..12]).is_err());
    }
}
