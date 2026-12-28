//! Optional existing parent filter. Never installs, rebinds or modifies Windows drivers.
mod api;
use super::{Transport, device, play};
use crate::qt::config::{self, Pipes};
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

pub(super) fn probe(serial: &str) -> Result<()> {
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
    println!("Prerequisites detected / 已检测到前置条件，尚未验证驱动可用性");
    Ok(())
}

struct Phone<'a> {
    api: &'a Api,
    handle: Handle,
    claimed: Option<Pipes>,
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

fn locate<'a>(api: &'a Api, serial: &str) -> Result<Phone<'a>> {
    let expected = serial.replace('-', "");
    ensure!(!expected.is_empty(), "Missing phone identity");
    // SAFETY: no enumeration occurs while a node or handle is in use. Lists
    // belong to the pinned DLL. Re-read the identity on the actual open handle.
    unsafe {
        ensure!(
            (api.find_buses)() >= 0 && (api.find_devices)() >= 0,
            "USB enumeration failed"
        );
        let mut bus = (api.buses)();
        while !bus.is_null() {
            let mut node = (*bus).devices;
            while !node.is_null() {
                let current = node;
                node = (*node).next;
                let desc = (*current).descriptor;
                if desc[8..12] != [0xac, 5, 0xa8, 0x12] {
                    continue;
                }
                let handle = (api.open)(current);
                if handle.is_null() {
                    continue;
                }
                let dev = Phone {
                    api,
                    handle,
                    claimed: None,
                };
                let mut d = [0u8; 18];
                if (api.descriptor)(handle, 1, 0, d.as_mut_ptr(), 18) != 18
                    || d[8..12] != [0xac, 5, 0xa8, 0x12]
                    || d[16] == 0
                {
                    continue;
                }
                let mut id = [0; 256];
                let n = (api.string)(handle, d[16].into(), id.as_mut_ptr(), id.len());
                if (1..256).contains(&n)
                    && std::str::from_utf8(&id[..n as usize])
                        .is_ok_and(|s| s.replace('-', "").eq_ignore_ascii_case(&expected))
                {
                    return Ok(dev);
                }
            }
            bus = (*bus).next;
        }
    }
    bail!("No matching filtered phone / 未找到序列号匹配的过滤设备")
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
    fn switch(&self, on: bool) {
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
    fn release(&mut self) {
        if let Some(p) = self.claimed.take() {
            // SAFETY: release only the video interface claimed by this handle.
            unsafe {
                (self.api.release)(self.handle, p.interface.into());
            }
        }
    }
}

impl Transport for Phone<'_> {
    fn read(&self, buf: &mut [u8]) -> Result<usize> {
        let p = self.claimed.context("Video not claimed")?;
        // SAFETY: the synchronous transfer cannot outlive buf.
        let n = unsafe {
            (self.api.read)(
                self.handle,
                p.input.into(),
                buf.as_mut_ptr(),
                buf.len().try_into()?,
                500,
            )
        };
        if n == -116 {
            return Ok(0);
        }
        ensure!(n >= 0 && n as usize <= buf.len(), "Video read failed ({n})");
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
                500,
            )
        };
        ensure!(n == data.len() as i32, "Video write failed ({n})");
        Ok(())
    }
}

pub(super) fn capture(
    serial: &str,
    tx: SyncSender<Vec<u8>>,
    started: oneshot::Sender<()>,
    stop: &AtomicBool,
) -> Result<()> {
    probe(serial)?;
    let api = Api::load()?;
    let dev = locate(&api, serial)?;
    let old = dev.active()?;
    ensure!(
        dev.video()?.is_none(),
        "Video already advertised / 请先关闭采集程序并拔插"
    );
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    dev.switch(true);
    drop(dev);
    let end = Instant::now() + Duration::from_secs(12);
    let result = (|| {
        while Instant::now() < end && !stop.load(Ordering::Acquire) {
            sleep(Duration::from_millis(300));
            let Ok(mut dev) = locate(&api, serial) else {
                continue;
            };
            let Some(p) = dev.video()? else { continue };
            println!(
                "FF/2A · config / 配置 {} · MI_{:02X} · IN {:02X} OUT {:02X}",
                p.config, p.interface, p.input, p.output
            );
            dev.set(p.config)?;
            // SAFETY: this is the validated FF/2A interface in the selected configuration.
            let n = unsafe { (api.claim)(dev.handle, p.interface.into()) };
            ensure!(n == 0, "Video claim failed ({n})");
            dev.claimed = Some(p);
            return play(&dev, tx, started, stop);
        }
        bail!("No video interface / 未发现视频接口")
    })();
    // Always reopen by serial, never reuse a stale node after a USB reset.
    let restored = (|| -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let dev = loop {
            match locate(&api, serial) {
                Ok(dev) => break dev,
                Err(e) if Instant::now() >= deadline => return Err(e),
                Err(_) => sleep(Duration::from_millis(250)),
            }
        };
        dev.switch(false);
        drop(dev);
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            sleep(Duration::from_millis(300));
            if let Ok(dev) = locate(&api, serial)
                && matches!(dev.video(), Ok(None))
            {
                if dev.active()? != old {
                    dev.set(old)?
                }
                return Ok(());
            }
        }
        bail!("USB restore timeout")
    })();
    if let Err(e) = &restored {
        eprintln!("Reconnect cable / 请重新插拔手机 {e:#}");
    }
    result?;
    restored?;
    println!("USB configuration restored / 原配置已恢复");
    Ok(())
}
