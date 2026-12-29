//! Single-phone parent-filter experiment. USBMux never enumerates, selects
//! configurations or takes the video worker's handle. Only its own claimed
//! management endpoints may be cleared, once before the first VERSION.
use super::{Api, Phone, Pipes, api, config, device, identify};
use anyhow::{Result, bail, ensure};
use mirror_input::direct_mux::{Bulk, Runner};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError},
    },
    thread,
    time::Duration,
};

struct End<'a>(&'a AtomicBool);
impl Drop for End<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

pub(super) fn with_reader(
    serial: &str,
    video: Pipes,
    requests: Receiver<Runner>,
    stop: &AtomicBool,
    play: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let ended = AtomicBool::new(false);
    let done = || ended.load(Ordering::Acquire) || stop.load(Ordering::Acquire);
    thread::scope(|scope| {
        let done = &done;
        scope.spawn(move || {
            while !done() {
                match requests.recv_timeout(Duration::from_millis(50)) {
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => break,
                    Ok(runner) => {
                        if let Err(e) = serve(serial, video, runner, done) {
                            eprintln!("Rust USBMux failed / 备用通道未连接 {e:#}");
                        }
                        println!("@mux_stopped");
                        break;
                    }
                }
            }
        });
        let _end = End(&ended);
        play()
    })
}

// The DLL allocates a separate OVERLAPPED per bulk call. One thread reads
// only the IN endpoint while the other writes only OUT. Neither changes the
// configuration or interface. Both join before Phone::drop releases the handle.
struct Input {
    handle: api::Handle,
    read: api::Bulk,
    endpoint: u8,
}
// SAFETY: only a single reader is moved into a scoped thread, with the owner
// keeping the handle and module alive. No enumeration or reconfiguration there.
unsafe impl Send for Input {}
impl Input {
    fn listen(self, tx: mpsc::SyncSender<Vec<u8>>, done: &AtomicBool) -> Result<()> {
        let mut data = vec![0; 16384];
        let mut first = true;
        while !done.load(Ordering::Acquire) {
            // SAFETY: a synchronous call with a bounded timeout and owned buffer.
            let n = unsafe {
                (self.read)(
                    self.handle,
                    self.endpoint.into(),
                    data.as_mut_ptr(),
                    data.len() as i32,
                    2000,
                )
            };
            if matches!(n, 0 | -116) {
                continue;
            }
            if !(1..=data.len() as i32).contains(&n) {
                println!("@mux_read_error|{n}");
                bail!("USBMux read {n}");
            }
            if first {
                println!("@mux_first_in|{n}");
                first = false;
            }
            if tx.send(data[..n as usize].to_vec()).is_err() {
                break;
            }
        }
        Ok(())
    }
}

struct Output {
    handle: api::Handle,
    write: api::Bulk,
    endpoint: u8,
    chunks: Receiver<Vec<u8>>,
}
impl Bulk for Output {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        match self.chunks.recv_timeout(Duration::from_millis(2)) {
            Ok(data) => {
                ensure!(data.len() <= buf.len(), "Oversize bulk read");
                buf[..data.len()].copy_from_slice(&data);
                Ok(data.len())
            }
            Err(RecvTimeoutError::Timeout) => Ok(0),
            Err(_) => bail!("USBMux reader closed"),
        }
    }
    fn closing(&mut self, sent: usize, total: usize) {
        println!("@mux_drain|{sent}|{total}");
    }
    fn negotiated(&mut self, version: u32) {
        println!("@mux_version|{version}");
    }
    fn write(&mut self, data: &[u8]) -> Result<()> {
        let size = i32::try_from(data.len())?;
        // SAFETY: the pinned backend consumes this buffer synchronously. Use
        // a valid address even for the zero-length packet.
        let mut empty = 0;
        let ptr = if size == 0 {
            &mut empty
        } else {
            data.as_ptr().cast_mut()
        };
        let n = unsafe { (self.write)(self.handle, self.endpoint.into(), ptr, size, 2000) };
        if n != size {
            println!("@mux_write_error|{size}|{n}");
            bail!("USBMux write {n}/{size}");
        }
        Ok(())
    }
}

fn serve(serial: &str, video: Pipes, mut runner: Runner, done: impl Fn() -> bool) -> Result<()> {
    // The Apple WinUSB child may still have open handles even if Lockdown
    // disappeared. Claim FF/FE through the same filter as FF/2A, using a
    // separate handle because the DLL caches one interface per handle.
    println!("@mux_parent");
    let api = Api::open_module(false)?;
    let mut node = api::Node::direct(device::filter_slot(serial)?);
    // SAFETY: use a private stable node, kept in Phone until usb_close.
    let handle = unsafe { (api.open)(&mut *node) };
    ensure!(!handle.is_null(), "USBMux parent open");
    let mut dev = Phone {
        api: &api,
        handle,
        activated: false,
        claimed: None,
        owned_node: Some(node),
    };
    identify(&dev, serial, false)?;
    println!("@mux_identified");
    ensure!(dev.active()? == 5, "USBMux configuration changed");
    let mut found = None;
    for i in 0..dev.descriptor(1, 0, 18)?[17].min(16) {
        let h = dev.descriptor(2, i, 9)?;
        if h[5] != 5 {
            continue;
        }
        let n = u16::from_le_bytes([h[2], h[3]]) as usize;
        ensure!(
            (9..=16384).contains(&n) && found.is_none(),
            "Invalid USBMux configuration"
        );
        found = Some(config::management(&dev.descriptor(2, i, n)?, video)?);
    }
    let (pipes, packet) = found.ok_or_else(|| anyhow::anyhow!("No FF/FE"))?;
    if done() {
        return Ok(());
    }
    println!(
        "@mux_pipes|{}|{}|{}|{packet}",
        pipes.interface, pipes.input, pipes.output
    );
    // SAFETY: revalidated the same active parent. Respect driver rejection;
    // never set configuration here as that would invalidate live video.
    let claim = unsafe { (api.claim)(handle, pipes.interface.into()) };
    println!("@mux_claim|{claim}");
    ensure!(claim == 0, "USBMux claim {claim}");
    dev.claimed = Some(pipes);
    ensure!(dev.active()? == 5, "USBMux configuration changed");
    for endpoint in [pipes.input, pipes.output] {
        if done() {
            return Ok(());
        }
        // SAFETY: only clear the claimed FF/FE bulk endpoints, neither of
        // which may alias FF/2A. No transfers have started on this handle.
        let result = unsafe { (api.clear_halt)(handle, endpoint.into()) };
        println!("@mux_clear|{endpoint}|{result}");
    }
    if done() {
        return Ok(());
    }
    println!("Rust USBMux FF/FE / 已申请管理接口，正在握手");
    let (tx, chunks) = mpsc::sync_channel(4);
    let input = Input {
        handle,
        read: api.read,
        endpoint: pipes.input,
    };
    let ended = AtomicBool::new(false);
    let result = thread::scope(|scope| {
        let end = &ended;
        scope.spawn(move || {
            if let Err(e) = input.listen(tx, end) {
                eprintln!("Rust USBMux failed / 读取失败 {e:#}");
            }
        });
        let _end = End(&ended);
        let mut usb = Output {
            handle,
            write: api.write,
            endpoint: pipes.output,
            chunks,
        };
        runner.run(serial, &mut usb, packet, done)
    });
    let released = dev.release();
    println!("@mux_release|{released}");
    result
}
