//! All USB operations stay on one blocking worker. The main thread owns the window.
mod device;
mod filter;
use super::super::preview::{Bitmap, controlled_window};
use super::Session;
use anyhow::{Context, Result, bail, ensure};
use device::Device;
use mirror_input::{reserve_usb_phone, wait_for_usb_phone};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{SyncSender, TrySendError},
    },
    thread::sleep,
    time::{Duration, Instant},
};
use tokio::sync::{oneshot, watch};

pub(crate) async fn probe() -> Result<()> {
    let (phone, _guard) = reserve_usb_phone().await?;
    crate::desktop::check(&phone.id)?;
    tokio::task::spawn_blocking(move || -> Result<()> {
        let dev = Device::initial(&phone.id)?;
        if dev.active() {
            println!("QuickTime already active / 接口已在采集模式，请先关闭其他采集程序并重新插拔");
        } else {
            println!("Control ready · mode 7 can try / 控制接口可用，可试模式 7，尚未切换");
        }
        Ok(())
    })
    .await?
}

pub(crate) fn filter_status(serial: &str) -> &'static str {
    match device::filter_present(serial) {
        Ok(false) => "absent",
        Ok(true) if filter::prerequisites(serial).is_ok() => "ready",
        Ok(true) => "invalid",
        Err(_) => "unknown",
    }
}
pub(crate) async fn probe_filter() -> Result<()> {
    let (phone, _guard) = reserve_usb_phone().await?;
    crate::desktop::check(&phone.id)?;
    tokio::task::spawn_blocking(move || filter::probe(&phone.id)).await?
}

trait Transport {
    fn wake_video(&self) -> Result<()> {
        Ok(())
    }
    fn first_timeout(&self) -> Duration {
        Duration::from_secs(15)
    }
    fn read(&self, buf: &mut [u8]) -> Result<usize>;
    fn send(&self, data: &[u8]) -> Result<()>;
}
impl Transport for Device {
    fn read(&self, buf: &mut [u8]) -> Result<usize> {
        Device::read(self, buf)
    }
    fn send(&self, data: &[u8]) -> Result<()> {
        Device::send(self, data)
    }
}

async fn apple_ready(id: &str, seconds: u64) -> bool {
    tokio::time::timeout(Duration::from_secs(seconds), async {
        while !mirror_input::usb_phone_responsive(id).await {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    })
    .await
    .is_ok()
}

// Each phase permits one attempt. A denied or inconclusive launch disarms
// recovery for the rest of the session. Never retry pairing automatically.
async fn recover_mux(id: &str, allowed: &AtomicBool) -> bool {
    if !allowed.swap(false, Ordering::AcqRel) {
        return false;
    }
    println!(
        "MI_01 offline · check Windows UAC for PnPUtil / 苹果连接无响应，请核对系统设备工具的管理员提示"
    );
    let serial = id.to_owned();
    match tokio::task::spawn_blocking(move || device::restart_mux(&serial)).await {
        Ok(Ok(())) => allowed.store(true, Ordering::Release),
        Ok(Err(e)) => {
            eprintln!("MI_01 restart skipped or failed / 通信接口未重启或未确认 {e:#}");
            return false;
        }
        Err(_) => return false,
    }
    let live = apple_ready(id, 12).await;
    println!("MI_01 after restart / 重启接口后原手机响应 {live}");
    live
}

pub(crate) fn bind(remove: bool) -> Result<()> {
    device::binding::change(remove)
}

pub(crate) async fn maintenance() -> Result<()> {
    let (phone, _guard) = reserve_usb_phone().await?;
    crate::desktop::check(&phone.id)?;
    ensure!(
        phone.os_version.starts_with("18."),
        "Only iOS 18 / 仅适用 iOS 18"
    );
    let stop = Arc::new(AtomicBool::new(false));
    let quitting = stop.clone();
    let original = phone.id.clone();
    let mut worker = tokio::task::spawn_blocking(move || {
        let (tx, _rx) = std::sync::mpsc::sync_channel(1);
        let (started, _ready) = oneshot::channel();
        filter::capture(
            &phone.id,
            tx,
            started,
            &quitting,
            filter::Action::Hold,
            None,
        )
    });
    let result = tokio::select! {
        result=&mut worker=>result?,
        _=crate::desktop::interrupted()=>{
            stop.store(true,Ordering::Release);
            worker.await?
        }
    };
    if result.is_ok() && crate::desktop::enabled() && !apple_ready(&original, 10).await {
        restore_apple(&original).await;
    }
    result
}

pub(crate) async fn run(
    tx: SyncSender<Vec<u8>>,
    mut view: watch::Receiver<Option<Arc<Bitmap>>>,
    mode: &str,
) -> Result<()> {
    let parent = mode == "18";
    let filtered = matches!(mode, "10" | "11" | "12" | "17" | "18");
    let recover = mode == "11";
    let action = match mode {
        "17" => filter::Action::Independent,
        "18" => filter::Action::Parent,
        "12" => filter::Action::Diagnose,
        _ => filter::Action::Normal,
    };
    let diagnose = action != filter::Action::Normal;
    let (phone, guard) = reserve_usb_phone().await?;
    crate::desktop::check(&phone.id)?;
    if action == filter::Action::Independent || parent {
        ensure!(
            phone.os_version.starts_with("18.") || (parent && phone.os_version.starts_with("27.")),
            "Unsupported QuickTime route / 当前系统不支持此投屏方案"
        );
        ensure!(
            mirror_input::usb_touch_state(&phone.id).await?,
            "Developer image missing / 请先运行模式 13"
        );
    }
    let backup = if parent {
        Some(mirror_input::direct_mux::prepare(&phone.id).await?)
    } else {
        None
    };
    let (open_mux, requests) = std::sync::mpsc::sync_channel(1);
    let serial = phone.id.clone();
    let original = phone.id.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let quitting = stop.clone();
    let (started, ready) = oneshot::channel();
    let mut worker = tokio::task::spawn_blocking(move || {
        if filtered {
            filter::capture(
                &serial,
                tx,
                started,
                &quitting,
                action,
                parent.then_some(requests),
            )
        } else {
            capture(&serial, tx, started, &quitting)
        }
    });
    let permission = AtomicBool::new(recover);
    let during = &permission;
    let decoded = AtomicBool::new(false);
    let first_frame = &decoded;
    let preview_started = AtomicBool::new(false);
    let in_window = &preview_started;
    let session = async move {
        ready.await.context("QuickTime startup failed / 启动失败")?;
        if !filtered {
            wait_for_usb_phone(&phone.id).await?;
        } else {
            // Keep the original receiver unseen for the first window paint.
            println!("Waiting for decoded video / 等待首帧，暂不启动反控");
            wait_for_frame(view.clone()).await?;
            first_frame.store(true, Ordering::Release);
            if recover && !apple_ready(&phone.id, 5).await {
                recover_mux(&phone.id, during).await;
            }
            println!("Video ready / 首帧已就绪，开始连接触控");
        }
        let mut existing = None;
        let direct = if let Some((control, runner)) = backup {
            // Pump the preview on its owner thread during both probes. The
            // first paint must not depend on a successful control session.
            let mut window = crate::window::Window::new(false)?;
            window.touch_status(false, true);
            let needed = {
                let probe = control.needs_direct(|reason| println!("@apple_probe_{reason}"));
                tokio::pin!(probe);
                loop {
                    let (frame, changed) = {
                        let current = view.borrow_and_update();
                        (current.clone(), current.has_changed())
                    };
                    if crate::desktop::stopping() || !window.poll(None, frame.as_deref(), changed) {
                        println!("@preview_end");
                        return Ok(());
                    }
                    tokio::select! {
                        result = &mut probe => break result,
                        _ = tokio::time::sleep(Duration::from_millis(4)) => {}
                    }
                }
            };
            existing = Some(window);
            match needed {
                Ok(false) => {
                    println!("Apple USBMux ready / 使用苹果原生触控连接");
                    None
                }
                Ok(true) => {
                    println!("Rust USBMux starting / 苹果通信未响应，尝试备用通道");
                    open_mux
                        .try_send(runner)
                        .map_err(|_| anyhow::anyhow!("USBMux worker stopped"))?;
                    Some(control)
                }
                Err(e) => {
                    eprintln!("Parent control blocked / 触控暂停 {e:#}");
                    println!("@parent-blocked");
                    return Ok(());
                }
            }
        } else {
            None
        };
        drop(open_mux);
        drop(guard);
        let id = phone.id.clone();
        let probe = async {
            tokio::time::sleep(Duration::from_secs(4)).await;
            println!(
                "Apple USB during video / 投屏中原手机苹果连接 {}",
                mirror_input::usb_phone_responsive(&id).await
            );
        };
        in_window.store(true, Ordering::Release);
        let preview = controlled_window(phone, false, view, direct, existing);
        tokio::pin!(preview);
        tokio::select! {
            result = &mut preview => result,
            () = probe, if filtered && !parent => preview.await,
        }
    };
    let result = tokio::select! {
        result=&mut worker=>result?,
        preview=async {
            tokio::select! {
                result=session=>result,
                _=async {
                    crate::desktop::interrupted().await;
                    // Let the window close its control session before draining video.
                    if crate::desktop::enabled() && preview_started.load(Ordering::Acquire) {
                        std::future::pending::<()>().await;
                    }
                }=>Ok(()),
                _=tokio::time::sleep(Duration::from_secs(1800))=>Ok(()),
            }
        }=>{
            if let Err(e)=&preview {
                eprintln!("Preview ended / 预览结束 {e:#}");
            } else {
                println!("Preview stopped / 已请求结束预览");
            }
            stop.store(true, Ordering::Release);
            worker.await?.and(preview)
        }
    };
    if parent {
        // Configuration recovery is complete or has reported an error.
        // B leaves Lockdown and port cycling alone until explicit user action.
        println!("@parent_idle");
        return result;
    }
    if filtered {
        println!("Checking Apple USB / 检查苹果服务能否访问原手机");
        let connected = apple_ready(&original, 10).await
            || (recover && result.is_ok() && recover_mux(&original, &permission).await);
        if connected {
            println!("Apple USB responsive / 原手机已响应");
        } else if diagnose
            && result.is_ok()
            && (decoded.load(Ordering::Acquire) || crate::desktop::enabled())
        {
            restore_apple(&original).await;
        } else {
            eprintln!("Apple USB unavailable / 苹果服务未恢复，请退出后重新插拔原手机");
        }
    }
    result
}

async fn restore_apple(original: &str) {
    if crate::desktop::graceful() {
        // An error talking to usbmuxd or Lockdown is not evidence of absence.
        for _ in 0..2 {
            let list = mirror_input::connected_iphones().await;
            let count = list.as_ref().ok().map(Vec::len);
            if !super::config::confirmed_empty(count) {
                if list.is_ok_and(|v| v == [original]) && apple_ready(original, 3).await {
                    println!("Apple USB responsive / 原手机已响应");
                    return;
                }
                eprintln!("Apple USB unavailable / 无法确认手机已离线，跳过模拟拔插");
                return;
            }
            tokio::time::sleep(Duration::from_millis(350)).await;
        }
    }
    let connected = {
        let id = original.to_owned();
        match tokio::task::spawn_blocking(move || filter::cycle_original(&id))
            .await
            .unwrap_or_else(|e| Err(e.into()))
        {
            Ok(()) => apple_ready(original, 20).await,
            Err(error) => {
                eprintln!("USB replug / 模拟拔插未确认 {error:#}");
                apple_ready(original, 5).await
            }
        }
    };
    if connected {
        println!("Apple USB responsive / 原手机已响应");
    } else {
        eprintln!("Apple USB unavailable / 苹果服务未恢复，请退出后重新插拔原手机并检查模式 4");
    }
}

async fn wait_for_frame(mut view: watch::Receiver<Option<Arc<Bitmap>>>) -> Result<()> {
    tokio::time::timeout(Duration::from_secs(55), view.wait_for(Option::is_some))
        .await
        .context("First decode timeout / 等待解码超时")?
        .context("Video channel closed / 首帧前视频通道关闭")?;
    Ok(())
}

fn wait(serial: &str, on: bool) -> Result<Device> {
    let deadline = Instant::now() + Duration::from_secs(12);
    while Instant::now() < deadline {
        sleep(Duration::from_millis(150));
        if let Ok(d) = if on {
            Device::video(serial)
        } else {
            Device::control(serial, false)
        } && d.active() == on
        {
            return Ok(d);
        }
    }
    bail!("USB timeout / 未确认目标 USB 接口，请重新插拔手机")
}

fn capture(
    serial: &str,
    tx: SyncSender<Vec<u8>>,
    started: oneshot::Sender<()>,
    stop: &AtomicBool,
) -> Result<()> {
    let dev = Device::initial(serial)?;
    ensure!(
        !dev.active(),
        "QuickTime in use / 请关闭其他采集程序并重新插拔手机"
    );
    println!("Switching USB · audio may be muted / 正在切换 USB，手机声音可能暂时静音");
    // The phone disconnects during the setup transfer. Verify the new descriptor.
    if let Err(err) = dev.switch(true) {
        eprintln!("USB switch / USB 切换: {err:#}");
    }
    drop(dev);
    let mut dev = match wait(serial, true) {
        Ok(video) => video,
        Err(err) => {
            eprintln!("No FF/2A after switch / 切换后未找到可访问的视频接口");
            let _ = device::inspect(serial);
            match Device::control(serial, true).and_then(|control| control.switch(false)) {
                Ok(()) => println!("Reset requested / 已请求恢复，请重新插拔手机"),
                Err(e) => eprintln!("Restore unavailable / 未确认恢复，请重新插拔手机 {e:#}"),
            }
            return Err(err);
        }
    };
    let result = dev.prepare().and_then(|_| play(&dev, tx, started, stop));
    if let Err(e) = dev.switch(false) {
        eprintln!("Restore / 恢复请求 {e:#}");
    }
    drop(dev);
    let restored = wait(serial, false);
    if restored.is_err() {
        eprintln!("USB restore not confirmed / 未确认 USB 恢复，请重新插拔手机");
    }
    result?;
    restored?;
    println!("USB control reconnected / USB 控制接口已重新连接");
    Ok(())
}

fn play(
    dev: &impl Transport,
    tx: SyncSender<Vec<u8>>,
    started: oneshot::Sender<()>,
    stop: &AtomicBool,
) -> Result<()> {
    let mut session = Session::default();
    let result = (|| {
        if started.send(()).is_err() {
            return Ok(());
        }
        stream(dev, &mut session, tx, stop)
    })();
    finish_stream(dev, &mut session, result)
}

fn finish_stream(dev: &impl Transport, session: &mut Session, result: Result<()>) -> Result<()> {
    if let Err(e) = &result {
        eprintln!("Stream failed / 采集失败 {e:#}");
    }
    if session.audio.is_some() || session.video.is_some() {
        if let Err(error) = session.stop(|p| dev.send(p)) {
            eprintln!("Stop request / 停止采集请求失败 {error:#}");
        }
        let graceful = crate::desktop::graceful();
        let expected = session.expected_releases(graceful);
        let end = Instant::now() + Duration::from_secs(if graceful { 6 } else { 2 });
        let mut buf = vec![0; 1 << 20];
        while session.releases < expected && Instant::now() < end {
            let Ok(n) = dev.read(&mut buf) else { break };
            if session
                .push(&buf[..n], |p| dev.send(p), |_| Ok(()))
                .is_err()
            {
                break;
            }
        }
        println!("@release|{}|{expected}", session.releases);
        if graceful {
            println!(
                "Release count / 收到释放确认 {}/{expected}",
                session.releases
            );
            if expected == 2
                && session.releases >= expected
                && let Err(e) = dev.send(&super::message(1, b"hpd0", &[]))
            {
                eprintln!("Final HPD0 / 最终停止请求 {e:#}");
            }
        } else {
            println!("QuickTime release / 收到释放确认 {}", session.releases > 0);
        }
    }
    result
}

fn stream(
    dev: &impl Transport,
    s: &mut Session,
    tx: SyncSender<Vec<u8>>,
    stop: &AtomicBool,
) -> Result<()> {
    let mut buf = vec![0; 1 << 20];
    let mut count = 0u64;
    let mut first = Instant::now();
    let mut heard = first;
    let mut logged = false;
    let mut reads = 0u64;
    let mut writes = 0u64;
    let mut empty = 0u64;
    let mut attempted = false;
    while !stop.load(Ordering::Acquire) {
        let n = dev.read(&mut buf).with_context(|| {
            format!("Bulk IN / 视频读取 reads={reads} writes={writes} empty={empty}")
        })?;
        ensure!(
            count != 0 || first.elapsed() < dev.first_timeout(),
            "QuickTime first frame timeout / 等待首帧超时"
        );
        if n == 0 {
            if !logged
                && !attempted
                && first.elapsed() >= Duration::from_secs(1)
                && !stop.load(Ordering::Acquire)
            {
                attempted = true;
                if let Err(e) = dev.wake_video() {
                    eprintln!("Handshake recovery / 握手尝试未确认，继续监听 {e:#}");
                }
            }
            empty += 1;
            if !logged && (empty == 1 || empty.is_multiple_of(5)) {
                println!("Waiting for USB / 等待 USB 数据 empty={empty}");
            }
            ensure!(
                count == 0 || heard.elapsed() < Duration::from_secs(30),
                "USB silent / USB 无响应"
            );
            continue;
        }
        if !logged {
            println!("QuickTime USB data / 已收到 USB 数据");
            logged = true;
        }
        reads += 1;
        if reads <= 4 {
            println!("USB IN / 读取 #{reads} · {n} bytes");
        }
        heard = Instant::now();
        s.push(
            &buf[..n],
            |p| {
                dev.send(p).context("Bulk OUT / 握手写入")?;
                writes += 1;
                if writes <= 6 {
                    println!("USB OUT / 写入 #{writes} · {} bytes", p.len());
                }
                Ok(())
            },
            |mut picture| {
                crate::metrics::packet(picture.len());
                let mut blocked = false;
                let deadline = Instant::now() + Duration::from_millis(500);
                // The phone is pull-driven. Delay the next read instead of losing references.
                while !stop.load(Ordering::Acquire) {
                    match tx.try_send(picture) {
                        Ok(()) => break,
                        Err(TrySendError::Full(data)) => {
                            ensure!(Instant::now() < deadline, "Decoder stalled / 解码器阻塞");
                            if !blocked {
                                crate::metrics::queue_full();
                                blocked = true;
                            }
                            picture = data;
                            sleep(Duration::from_millis(1));
                        }
                        Err(TrySendError::Disconnected(_)) => bail!("Decoder exited / 解码器退出"),
                    }
                }
                count += 1;
                if count == 1 {
                    first = Instant::now();
                    println!("H.264 · First packet / 首个视频包");
                }
                if count.is_multiple_of(120) {
                    println!(
                        "QuickTime · {count} · capture / 采集 {:.1} fps",
                        (count - 1) as f64 / first.elapsed().as_secs_f64()
                    );
                }
                Ok(())
            },
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wake_once_only_before_any_data() {
        use std::cell::Cell;
        struct Silent {
            reads: Cell<usize>,
            wakes: Cell<usize>,
            initial_data: bool,
        }
        impl Transport for Silent {
            fn read(&self, buf: &mut [u8]) -> Result<usize> {
                let i = self.reads.get();
                self.reads.set(i + 1);
                if i == 0 && self.initial_data {
                    buf[0] = 16;
                    return Ok(1);
                }
                if i == 1 {
                    sleep(Duration::from_millis(1010));
                }
                ensure!(i < 4, "end of fixture");
                Ok(0)
            }
            fn wake_video(&self) -> Result<()> {
                self.wakes.set(self.wakes.get() + 1);
                bail!("synthetic timeout")
            }
            fn send(&self, _: &[u8]) -> Result<()> {
                bail!("unexpected write")
            }
        }
        for initial_data in [false, true] {
            let dev = Silent {
                reads: Cell::new(0),
                wakes: Cell::new(0),
                initial_data,
            };
            let (tx, _rx) = std::sync::mpsc::sync_channel(1);
            let error =
                stream(&dev, &mut Session::default(), tx, &AtomicBool::new(false)).unwrap_err();
            assert_eq!(error.root_cause().to_string(), "end of fixture");
            assert_eq!(dev.wakes.get(), usize::from(!initial_data));
        }
    }

    #[tokio::test]
    async fn first_frame_gate_preserves_first_paint() {
        let (tx, view) = watch::channel(None);
        tx.send(Some(Arc::new(Bitmap {
            width: 1,
            height: 1,
            pixels: vec![0],
        })))
        .unwrap();
        wait_for_frame(view.clone()).await.unwrap();
        assert!(view.has_changed().unwrap());
        let (tx, view) = watch::channel(None);
        drop(tx);
        assert!(wait_for_frame(view).await.is_err());
    }
}
