//! Screen preview over the existing USB developer tunnel, without a display stream.
//! One screenshot request at a time. Never store images or enqueue stale touches.
use super::{
    DeviceSummary, LONG, Stream, Trust, attach, describe, only_iphone, open_tunnel, provider,
    stage, told,
};
use anyhow::{Context, Result, ensure};
use idevice::dvt::{remote_server::RemoteServerClient, screenshot::ScreenshotClient};
use std::time::Duration;
use tokio::time::{Instant, sleep_until, timeout};

const MIN_INTERVAL: Duration = Duration::from_millis(50);
const MAX_IMAGE: usize = 32 * 1024 * 1024;

/// Use a separate tunnel for pictures. The window owns the HID connection and its lease.
pub async fn preview_screenshots(
    show: impl AsyncFnMut(Vec<u8>, Duration) -> Result<()>,
    window: impl AsyncFnOnce(DeviceSummary) -> Result<()>,
) -> Result<()> {
    let device = only_iphone().await?;
    let provider = provider(&device);
    let phone = describe(device).await;
    ensure!(
        phone.trust == Trust::Trusted,
        "Unlock and trust this computer / 请解锁并信任电脑"
    );
    let (mut adapter, mut services) = open_tunnel(&provider).await.map_err(told)?;
    ensure!(
        services.services.contains_key(super::INSTRUMENTS),
        "Instruments unavailable. Check mode 4 for Developer Mode and image / 请用 4 检查开发者模式和镜像"
    );
    let mut server: RemoteServerClient<Stream> =
        stage("Instruments", LONG, attach(&mut adapter, &mut services))
            .await
            .map_err(told)?;
    stage("Instruments hello", LONG, server.read_message(0))
        .await
        .map_err(told)?;
    let mut client = stage(
        "Screenshot channel",
        LONG,
        ScreenshotClient::new(&mut server),
    )
    .await
    .map_err(told)?;
    tokio::select! {
        result = window(phone) => result,
        result = pump(async || {
            stage("Screenshot", LONG, client.take_screenshot()).await.map_err(told)
        }, show) => result,
        _ = tokio::signal::ctrl_c() => Ok(()),
        _ = tokio::time::sleep(Duration::from_secs(1800)) => Ok(()),
    }
}

async fn pump(
    mut next: impl AsyncFnMut() -> Result<Vec<u8>>,
    mut show: impl AsyncFnMut(Vec<u8>, Duration) -> Result<()>,
) -> Result<()> {
    async fn capture(
        next: &mut impl AsyncFnMut() -> Result<Vec<u8>>,
    ) -> Result<(Instant, Vec<u8>, Duration)> {
        let tick = Instant::now();
        let bytes = next().await?;
        ensure!(
            (1..=MAX_IMAGE).contains(&bytes.len()),
            "Invalid screenshot size / 截图大小异常"
        );
        Ok((tick, bytes, tick.elapsed()))
    }

    // One request and one decoder. Never queue a sequence of old screenshots.
    let mut current = capture(&mut next).await?;
    loop {
        let (tick, bytes, elapsed) = current;
        let (_, upcoming) = tokio::try_join!(
            async {
                timeout(LONG, show(bytes, elapsed))
                    .await
                    .context("Decode timed out / 图片解码超时")?
            },
            async {
                sleep_until(tick + MIN_INTERVAL).await;
                capture(&mut next).await
            }
        )?;
        current = upcoming;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn capture_overlaps_decode_without_building_a_backlog() {
        let mut requests = 0;
        let mut displayed = 0;
        let start = Instant::now();
        let result = pump(
            async || {
                requests += 1;
                if requests == 4 {
                    anyhow::bail!("disconnected")
                }
                Ok(vec![42])
            },
            async |data, _| {
                assert_eq!(data, [42]);
                displayed += 1;
                if displayed == 2 {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                Ok(())
            },
        )
        .await;
        assert_eq!(result.unwrap_err().to_string(), "disconnected");
        assert_eq!(displayed, 3);
        assert_eq!(start.elapsed(), Duration::from_secs(1) + MIN_INTERVAL);
    }

    #[tokio::test(start_paused = true)]
    async fn failed_images_stop_the_session() {
        let bad = pump(
            async || Ok(vec![]),
            async |_, _| panic!("invalid image reached display"),
        )
        .await;
        assert!(bad.is_err());
        let slow = pump(
            async || Ok(vec![1]),
            async |_, _| std::future::pending().await,
        )
        .await;
        assert!(slow.unwrap_err().to_string().contains("timed out"));
    }
}
