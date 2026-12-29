//! Optional existing parent filter. Never installs, rebinds or modifies Windows drivers.
mod api;
mod mux;
use super::{Transport, device, play};
use crate::qt::config::{self, Pipes};
use crate::qt::identity::{canonical, raw_id, same_id, shape};
use anyhow::{Context, Result, bail, ensure};
use api::{Api, Handle};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::SyncSender,
    },
    thread::sleep,
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

pub(super) fn prerequisites(serial: &str) -> Result<()> {
    let installed = device::filter_present(serial)?;
    println!("Parent libusb0 / 父设备过滤驱动 {installed}");
    let driver = api::driver_verified();
    println!("Pinned driver / 官方驱动文件校验 {}", driver.is_ok());
    let library = api::verified();
    println!("Pinned DLL / 指定 DLL 校验 {}", library.is_ok());
    ensure!(
        installed,
        "Filter absent / 未检测到父设备过滤驱动，未做任何安装"
    );
    driver?;
    library?;
    Ok(())
}

pub(super) fn probe(serial: &str) -> Result<()> {
    prerequisites(serial)?;
    let api = Api::load()?;
    println!("Target UDID / 目标标识 {serial:?}");
    let dev = locate(&api, serial, true)?;
    println!(
        "Identity matched / 手机身份匹配 · direct / 直连 {}",
        dev.owned_node.is_some()
    );
    let active = dev.active()?;
    println!("Active config / 当前配置 {active}");
    let advertised = dev.video()?.is_some();
    println!("FF/2A advertised / 已公布视频接口 {advertised}");
    ensure!(!advertised, "Video already active / 请先关闭采集程序并拔插");
    println!("Ready for mode 10 / 可试模式 10");
    Ok(())
}

struct Phone<'a> {
    api: &'a Api,
    handle: Handle,
    claimed: Option<Pipes>,
    activated: bool,
    owned_node: Option<Box<api::Node>>,
}
impl Drop for Phone<'_> {
    fn drop(&mut self) {
        self.release();
        // SAFETY: unique open handle. No outstanding asynchronous operations.
        unsafe {
            (self.api.close)(self.handle);
        }
    }
}

fn identify(dev: &Phone<'_>, serial: &str, report: bool) -> Result<()> {
    let d = dev.descriptor(1, 0, 18)?;
    ensure!(
        d[..2] == [18, 1] && d[8..12] == [0xac, 5, 0xa8, 0x12],
        "Unexpected USB device / 设备描述不匹配"
    );
    ensure!(d[16] != 0, "Missing serial index / 无序列号索引");
    let mut id = [0u8; 256];
    // SAFETY: both calls use the live handle and bounded output buffer.
    let n = unsafe { (dev.api.string)(dev.handle, d[16].into(), id.as_mut_ptr(), id.len()) };
    let simple = id
        .get(..usize::try_from(n).unwrap_or(0))
        .unwrap_or_default();
    if report {
        println!(
            "DLL serial / DLL 标识 {:?} · n={n} {}",
            String::from_utf8_lossy(simple),
            shape(simple)
        );
    }
    // Compare the original descriptor independently of the DLL ASCII conversion.
    let mut raw = [0u8; 254];
    let m = unsafe {
        (dev.api.control)(
            dev.handle,
            0x80,
            6,
            0x300 + i32::from(d[16]),
            0x409,
            raw.as_mut_ptr(),
            254,
            1000,
        )
    };
    let wire = raw
        .get(..usize::try_from(m).unwrap_or(0))
        .unwrap_or_default();
    if report {
        let units = wire
            .get(2..)
            .unwrap_or_default()
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect::<Vec<_>>();
        println!(
            "USB serial / USB 原始标识 {:?} · bytes={m} declared={}",
            String::from_utf16_lossy(&units),
            raw[0]
        );
    }
    let simple_ok = same_id(simple, serial);
    ensure!(
        simple_ok || canonical(simple).is_none(),
        "Different full serial / 完整序列号不同，停止切换 ({})",
        shape(simple)
    );
    ensure!(
        if m > 0 {
            raw_id(wire, serial)
        } else {
            simple_ok
        },
        "Serial mismatch / 序列号校验失败 expected={} simple={n} ({}) raw={m} declared={}",
        serial.replace('-', "").len(),
        shape(simple),
        raw[0]
    );
    Ok(())
}

fn locate<'a>(api: &'a Api, serial: &str, report: bool) -> Result<Phone<'a>> {
    ensure!(same_id(serial.as_bytes(), serial), "Invalid phone identity");
    let (mut buses, mut nodes, mut candidates) = (0, 0, 0);
    let mut last = String::from("none");
    // SAFETY: DLL-owned nodes stay live until the next enumeration, which
    // happens only after dropping the returned phone.
    unsafe {
        let b = (api.find_buses)();
        ensure!(b >= 0, "USB bus scan / 总线枚举 {b}");
        let n = (api.find_devices)();
        ensure!(n >= 0, "USB scan / 设备枚举 {n}");
        let mut bus = (api.buses)();
        while !bus.is_null() {
            buses += 1;
            let mut node = (*bus).devices;
            while !node.is_null() {
                nodes += 1;
                let current = node;
                node = (*node).next;
                let desc = (*current).descriptor;
                if desc[8..12] != [0xac, 5, 0xa8, 0x12] {
                    continue;
                }
                candidates += 1;
                let handle = (api.open)(current);
                if handle.is_null() {
                    last = "open failed".into();
                    continue;
                }
                let dev = Phone {
                    api,
                    handle,
                    claimed: None,
                    activated: false,
                    owned_node: None,
                };
                match identify(&dev, serial, report) {
                    Ok(()) => return Ok(dev),
                    Err(e) => last = e.to_string(),
                }
            }
            bus = (*bus).next;
        }
    }
    let direct = || -> Result<Phone<'a>> {
        let mut node = api::Node::direct(device::filter_slot(serial)?);
        // SAFETY: stable boxed storage is retained through usb_close.
        let handle = unsafe { (api.open)(&mut *node) };
        if handle.is_null() {
            bail!("Direct open / 直连失败 {}", std::io::Error::last_os_error());
        }
        let dev = Phone {
            api,
            handle,
            claimed: None,
            activated: false,
            owned_node: Some(node),
        };
        identify(&dev, serial, report)?;
        Ok(dev)
    };
    direct().with_context(|| {
        format!(
            "Filter scan / 过滤枚举 buses={buses} nodes={nodes} candidates={candidates} last={last}"
        )
    })
}

impl Phone<'_> {
    fn descriptor(&self, kind: u8, index: u8, size: usize) -> Result<Vec<u8>> {
        let mut data = vec![0; size];
        // SAFETY: the whole descriptor buffer is writable until the call returns.
        let n = unsafe {
            (self.api.descriptor)(self.handle, kind, index, data.as_mut_ptr(), size as i32)
        };
        ensure!(n == size as i32, "USB descriptor {index} failed ({n})");
        Ok(data)
    }
    fn video(&self) -> Result<Option<Pipes>> {
        let count = self.descriptor(1, 0, 18)?[17];
        ensure!((1..=16).contains(&count), "Unexpected configuration count");
        for i in 0..count {
            let h = self.descriptor(2, i, 9)?;
            let n = u16::from_le_bytes([h[2], h[3]]) as usize;
            ensure!((9..=16384).contains(&n), "Unexpected configuration length");
            if let Some(p) = config::pipes(&self.descriptor(2, i, n)?)? {
                return Ok(Some(p));
            }
        }
        Ok(None)
    }
    fn active(&self) -> Result<u8> {
        let mut value = 0;
        // SAFETY: GET_CONFIGURATION returns one byte.
        let n = unsafe { (self.api.control)(self.handle, 128, 8, 0, 0, &mut value, 1, 1000) };
        ensure!(
            n == 1 && value != 0,
            "Cannot read current configuration ({n})"
        );
        Ok(value)
    }
    fn switch(&self, on: bool) -> i32 {
        // SAFETY: device request with no data phase. Verify via re-enumeration.
        let n = unsafe {
            (self.api.control)(
                self.handle,
                0x40,
                0x52,
                0,
                if on { 2 } else { 0 },
                &mut 0u8,
                0,
                2000,
            )
        };
        println!("USB mode request / 模式请求 {on} · result / 返回 {n}");
        n
    }
    fn set(&self, value: u8) -> Result<()> {
        // SAFETY: value comes from this device's own configuration descriptors.
        let n = unsafe { (self.api.configure)(self.handle, value.into()) };
        ensure!(
            n == 0 && self.active()? == value,
            "Select USB configuration {value} failed ({n})"
        );
        Ok(())
    }
    fn claim_video(&mut self, p: Pipes, select: bool, original: u8) -> Result<()> {
        if select {
            ensure!(
                self.active()? == original,
                "USB changed before selection / 选择前配置已变化"
            );
            self.set(p.config)?;
        }
        ensure!(
            self.active()? == p.config,
            "Video config changed / 视频配置已变化"
        );
        // SAFETY: only the interface from the matching active FF/2A descriptor.
        let claim = || unsafe { (self.api.claim)(self.handle, p.interface.into()) };
        let mut n = claim();
        println!("Video claim / 申请视频接口 result={n}");
        // libusb-win32 can open a device with no cached configuration.
        // Only initialize that handle once; never retry a busy interface.
        if n == -22 && !select && self.activated && self.active()? == p.config {
            println!("Initialize pipes / 初始化视频端点");
            self.set(p.config)?;
            n = claim();
        }
        ensure!(n == 0, "Video claim failed ({n})");
        self.claimed = Some(p);
        Ok(())
    }

    fn release(&mut self) -> i32 {
        if let Some(p) = self.claimed.take() {
            // SAFETY: release only the interface claimed by this handle.
            unsafe { (self.api.release)(self.handle, p.interface.into()) }
        } else {
            0
        }
    }
}

impl Transport for Phone<'_> {
    fn wake_video(&self) -> Result<()> {
        ensure!(self.activated, "No confirmed activation / 未确认本次切换");
        let p = self.claimed.context("No claimed video interface")?;
        ensure!(
            self.active()? == p.config,
            "Video configuration changed / 视频配置已变化"
        );
        // The mode-10 capture path only claims a freshly activated interface.
        // SAFETY: vendor OUT request without a data phase, on the verified phone.
        let n = unsafe {
            (self.api.control)(self.handle, 0x40, 0x40, 0x6400, 0x6400, &mut 0u8, 0, 1000)
        };
        println!("Handshake control / 握手控制请求 result={n}");
        ensure!(n == 0, "Control request failed / 控制请求失败 {n}");
        self.send(&crate::qt::ping())
            .context("Startup PING / 主动握手")?;
        println!("Startup PING sent / 已发送主动握手包");
        Ok(())
    }

    fn first_timeout(&self) -> Duration {
        Duration::from_secs(45)
    }
    fn read(&self, buf: &mut [u8]) -> Result<usize> {
        let p = self.claimed.context("Video not claimed")?;
        // Bound individual reads. Session reassembles split records.
        let size = buf.len().min(64 * 1024);
        // SAFETY: the synchronous transfer cannot outlive buf.
        let n = unsafe {
            (self.api.read)(
                self.handle,
                p.input.into(),
                buf.as_mut_ptr(),
                size.try_into()?,
                1500,
            )
        };
        if n == -116 {
            return Ok(0);
        }
        ensure!(n >= 0 && n as usize <= size, "Video read failed ({n})");
        Ok(n as usize)
    }
    fn send(&self, data: &[u8]) -> Result<()> {
        let p = self.claimed.context("Video not claimed")?;
        // SAFETY: bulk OUT consumes exactly this read-only buffer.
        let n = unsafe {
            (self.api.write)(
                self.handle,
                p.output.into(),
                data.as_ptr().cast_mut(),
                data.len().try_into()?,
                1000,
            )
        };
        ensure!(n == data.len() as i32, "Video write failed ({n})");
        Ok(())
    }
}

// Do not scan with libusb while the original composite stack is being
// torn down. Slot presence is only a timing hint; locate rechecks identity.
fn settle_interface(serial: &str) {
    let start = Instant::now();
    let mut previous = None;
    let mut since = start;
    while start.elapsed() < Duration::from_secs(4) {
        let slot = device::filter_slot(serial).ok();
        if slot != previous {
            previous = slot;
            since = Instant::now();
        }
        if slot.is_some() && since.elapsed() >= Duration::from_millis(900) {
            println!(
                "Filter stable / 过滤接口稳定 {} ms",
                start.elapsed().as_millis()
            );
            return;
        }
        sleep(Duration::from_millis(100));
    }
    println!("Filter status unknown / 未确认接口稳定，重新校验手机身份");
}

pub(super) fn cycle_original(serial: &str) -> Result<()> {
    prerequisites(serial)?;
    let api = Api::load()?;
    let dev = locate(&api, serial, false)?;
    ensure!(
        config::can_cycle(dev.active()?, dev.video()?.is_some()),
        "Not in normal configuration / 非正常配置，跳过拔插"
    );
    identify(&dev, serial, false)?;
    if crate::desktop::graceful() {
        ensure!(
            device::management_started(serial)?,
            "PnP is still starting / 通信接口未就绪"
        );
    }
    println!("Cycle original phone once / 正在模拟拔插原手机一次");
    // SAFETY: verified parent and serial, no active claims. CYCLE_PORT only.
    let n = unsafe { api.cycle(dev.handle)? };
    println!("USB cycle / 模拟拔插 result={n}");
    ensure!(n == 0, "usb_reset_ex {n}");
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Action {
    Normal,
    Diagnose,
    Hold,
    Independent,
    Parent,
}

fn restore_parent(api: &Api, serial: &str) -> Result<()> {
    let mut policy = config::ParentRestore::default();
    // Allow iOS to finish QuickTime teardown on its own before opening
    // another USB handle. Preserve the full observation window afterwards.
    println!("@restore_grace");
    sleep(Duration::from_secs(3));
    let mut requested = false;
    let deadline = Instant::now() + Duration::from_secs(12);
    while Instant::now() < deadline {
        sleep(Duration::from_millis(300));
        // Avoid filter I/O during a PnP transition. Both the original
        // parent and its Apple management child must be running again.
        let current = device::management_started(serial)
            .unwrap_or(false)
            .then(|| locate(api, serial, false).ok())
            .flatten();
        let state = current
            .as_ref()
            .and_then(|dev| Some((dev.active().ok()?, dev.video().ok()?.is_some())));
        if let Some((active, video)) = state {
            println!("@restore_observe|{active}|{}", u8::from(video));
        } else {
            println!("@restore_wait");
        }
        match policy.observe(state) {
            config::RestoreStep::Ready => {
                if requested {
                    println!("Original configuration selected automatically / 已自动恢复配置 3");
                } else {
                    println!("Natural USB restore / 手机已自行恢复 USB 配置 3");
                }
                return Ok(());
            }
            config::RestoreStep::Disable => {
                let dev = current.context("Missing USB parent")?;
                requested = true;
                dev.switch(false);
                drop(dev);
                settle_interface(serial);
            }
            config::RestoreStep::Wait => {}
        }
    }
    println!("@restore_timeout");
    bail!("USB restore timeout")
}

pub(super) fn capture(
    serial: &str,
    tx: SyncSender<Vec<u8>>,
    started: oneshot::Sender<()>,
    stop: &AtomicBool,
    action: Action,
    mux_request: Option<std::sync::mpsc::Receiver<mirror_input::direct_mux::Runner>>,
) -> Result<()> {
    let diagnose = action != Action::Normal;
    prerequisites(serial)?;
    let api = Api::load()?;
    let dev = locate(&api, serial, false)?;
    let old = dev.active()?;
    ensure!(
        !diagnose || old == 3,
        "Requires configuration 3 / 仅限配置 3"
    );
    ensure!(
        dev.video()?.is_none(),
        "Video already advertised / 请先关闭采集程序并拔插"
    );
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    println!(
        "Keep unlocked and connected / 保持解锁和连接，若出现信任提示，请核对电脑后在手机上操作"
    );
    let activation = dev.switch(true);
    drop(dev);
    settle_interface(serial);
    let reopened = Instant::now();
    let end = reopened + Duration::from_secs(12);
    let result = (|| {
        let mut last = String::from("waiting");
        while Instant::now() < end && !stop.load(Ordering::Acquire) {
            sleep(Duration::from_millis(300));
            let (mut dev, p) = match locate(&api, serial, false).and_then(|dev| {
                let p = dev.video()?.context("FF/2A absent")?;
                Ok((dev, p))
            }) {
                Ok(pair) => pair,
                Err(e) => {
                    last = format!("{e:#}");
                    continue;
                }
            };
            println!(
                "FF/2A · config / 配置 {} · MI_{:02X} · IN {:02X} OUT {:02X}",
                p.config, p.interface, p.input, p.output
            );
            dev.activated = activation == 0;
            let active = dev.active()?;
            let step = config::open_step(
                active,
                old,
                p.config,
                reopened.elapsed() >= Duration::from_secs(3),
            );
            println!("Before claim / 打开前 active={active} action={step:?}");
            if step == config::OpenStep::Wait {
                last = format!("Active config / 当前配置 {active}");
                continue;
            }
            if stop.load(Ordering::Acquire) {
                return Ok(());
            }
            println!(
                "@usb_config|{active}|{}|{}|{}|{}",
                p.config, p.interface, p.input, p.output
            );
            if matches!(action, Action::Hold | Action::Independent | Action::Parent) {
                ensure!(
                    active == 5 && p.config == 5 && p.interface == 2,
                    "Need active configuration 5 MI_02 / 需要系统选中配置 5"
                );
            }
            if diagnose {
                drop(dev);
                let live =
                    tokio::runtime::Handle::current().block_on(super::apple_ready(serial, 6));
                println!("Apple USB before claim / 申请视频前苹果连接 {live}");
                device::report_children(serial);
                if stop.load(Ordering::Acquire) {
                    return Ok(());
                }
                if action == Action::Hold {
                    let bound = match device::binding::inspect(serial) {
                        Ok(bound) => bound,
                        Err(e) if crate::desktop::enabled() => return Err(e),
                        Err(e) => {
                            eprintln!("Candidate check / 候选检查 {e:#}");
                            false
                        }
                    };
                    let _hold = device::binding::hold()?;
                    if crate::desktop::enabled() {
                        println!("@hold|{bound}");
                    }
                    println!(
                        "MI_02 HOLD · 5 min · Ctrl+C to restore / 保持接口五分钟，不安装。完成后按 Ctrl+C 恢复"
                    );
                    let limit = Instant::now() + Duration::from_secs(300);
                    while !stop.load(Ordering::Acquire) && Instant::now() < limit {
                        sleep(Duration::from_millis(200));
                    }
                    device::report_children(serial);
                    return Ok(());
                }
                if action == Action::Independent {
                    ensure!(
                        live,
                        "Apple offline before video / 申请视频前苹果服务未响应"
                    );
                }
                dev = locate(&api, serial, false)?;
                ensure!(
                    dev.active()? == active && dev.video()? == Some(p),
                    "USB changed during check / 检查期间接口变化"
                );
                dev.activated = activation == 0;
            }
            if action == Action::Parent {
                let request = mux_request.context("No USBMux coordinator")?;
                dev.claim_video(p, false, old)?;
                println!("Parent video / 父设备视频通道 FF/2A");
                // Stop control and join both mux workers before sending
                // QuickTime stop or releasing any video endpoints.
                let mut session = super::Session::default();
                let streamed = mux::with_reader(serial, p, request, stop, || {
                    if started.send(()).is_err() {
                        return Ok(());
                    }
                    super::stream(&dev, &mut session, tx, stop)
                });
                return super::finish_stream(&dev, &mut session, streamed);
            }
            if active == p.config && p.interface == 2 {
                match device::Device::separate_video(serial) {
                    Ok(video) => {
                        println!("Video path WinUSB MI_02 / 独立视频接口，保留苹果连接");
                        drop(dev);
                        return play(&video, tx, started, stop);
                    }
                    Err(e) => {
                        if action == Action::Independent && crate::desktop::enabled() {
                            println!("@video-unavailable");
                        }
                        println!("WinUSB MI_02 unavailable / 独立接口不可用 {e:#}");
                    }
                }
            }
            ensure!(
                action != Action::Independent,
                "MI_02 unavailable, no parent fallback / 独立视频接口不可用，已停止"
            );
            println!("Video path libusb0 / 使用父设备过滤接口");
            dev.claim_video(p, step == config::OpenStep::Select, old)?;
            println!("Video claimed / 视频接口已打开，开始读取");
            let result = play(&dev, tx, started, stop);
            if result.is_err() {
                println!("Config after failure / 失败时配置 {:?}", dev.active());
            }
            return result;
        }
        bail!("No video interface / 未发现视频接口 {last}")
    })();
    if let Err(e) = &result {
        eprintln!("Capture ended / 采集退出 {e:#}");
    }
    println!("Restoring USB / 正在恢复 USB 配置 {old}");
    // Always reopen by serial, never reuse a stale node after a USB reset.
    let restored = (|| -> Result<()> {
        if action == Action::Parent {
            return restore_parent(&api, serial);
        }
        if crate::desktop::graceful() && result.is_ok() {
            let until = Instant::now() + Duration::from_secs(3);
            while Instant::now() < until {
                sleep(Duration::from_millis(300));
                if let Ok(current) = locate(&api, serial, false)
                    && current.active().ok() == Some(old)
                    && matches!(current.video(), Ok(None))
                {
                    println!("Natural USB restore / 手机已自行恢复 USB 配置 {old}");
                    return Ok(());
                }
            }
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        let dev = loop {
            match locate(&api, serial, false) {
                Ok(dev) => break dev,
                Err(e) if Instant::now() >= deadline => return Err(e),
                Err(_) => sleep(Duration::from_millis(250)),
            }
        };
        dev.switch(false);
        drop(dev);
        settle_interface(serial);
        // Give the Apple composite driver a chance to select its own
        // configuration before considering a manual selection.
        let settle = Instant::now() + Duration::from_secs(2);
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            sleep(Duration::from_millis(300));
            if let Ok(dev) = locate(&api, serial, false)
                && matches!(dev.video(), Ok(None))
                && let Ok(active) = dev.active()
            {
                if active == old {
                    println!(
                        "Original configuration selected automatically / 已自动恢复配置 {old}"
                    );
                    return Ok(());
                }
                if Instant::now() >= settle {
                    println!("Restoring configuration / 切回原配置 {active} -> {old}");
                    dev.set(old)?;
                    return Ok(());
                }
            }
        }
        bail!("USB restore timeout")
    })();
    if let Err(e) = &restored {
        eprintln!("Reconnect cable / 请重新插拔手机 {e:#}");
    }
    if restored.is_ok() {
        println!("USB configuration restored / 原配置已恢复");
    }
    result.and(restored)
}
