//! A private, single-job worker for the Windows front end. Never accept a
//! device choice by index. Re-check the phone at the point of use.
use super::{ddi, preview, qt};
use anyhow::{Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    path::Path,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use windows_sys::{Win32::UI::WindowsAndMessaging::*, core::w};

static EXPECTED: OnceLock<String> = OnceLock::new();
static GRACEFUL: AtomicBool = AtomicBool::new(false);
pub fn graceful() -> bool {
    GRACEFUL.load(Ordering::Acquire)
}
static STOP: AtomicBool = AtomicBool::new(false);
static RETRY: AtomicBool = AtomicBool::new(false);

fn key(id: &str) -> String {
    format!(
        "{:x}",
        Sha256::digest(id.replace('-', "").to_ascii_uppercase().as_bytes())
    )
}

pub fn check(id: &str) -> Result<()> {
    ensure!(
        EXPECTED.get().is_none_or(|expected| *expected == key(id)),
        "Device changed / 手机已变化，请刷新"
    );
    Ok(())
}
pub fn enabled() -> bool {
    EXPECTED.get().is_some()
}
pub fn stopping() -> bool {
    STOP.load(Ordering::Acquire)
}
pub fn retry() -> bool {
    RETRY.swap(false, Ordering::AcqRel)
}
pub async fn interrupted() {
    if !enabled() {
        let _ = tokio::signal::ctrl_c().await;
        return;
    }
    while !stopping() {
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
}

fn listen() {
    std::thread::spawn(|| {
        let mut s = String::new();
        loop {
            s.clear();
            if !matches!(std::io::stdin().read_line(&mut s), Ok(1..)) {
                break;
            }
            match s.trim() {
                "stop" => {
                    println!("@stop");
                    break;
                }
                "retry" => RETRY.store(true, Ordering::Release),
                _ => {}
            }
        }
        STOP.store(true, Ordering::Release);
    });
}

fn message(s: &str, style: u32) -> i32 {
    let wide: Vec<_> = s.encode_utf16().chain([0]).collect();
    // SAFETY: terminated strings live throughout the modal prompt.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide.as_ptr(),
            w!("AgentMobile · USB"),
            style | MB_SETFOREGROUND,
        )
    }
}
pub fn confirm(action: &str) -> Result<()> {
    let prompt = match action {
        "INSTALL" => {
            "Bind Windows WinUSB to this iPhone's video interface (MI_02)?\n仅为这部 iPhone 的视频接口 MI_02 绑定系统 WinUSB？"
        }
        "REMOVE" => "Remove this app's MI_02 binding?\n撤销本应用对 MI_02 的绑定？",
        _ => bail!("Unsupported confirmation"),
    };
    ensure!(
        message(
            &format!("{prompt}\nUSB may reconnect. / USB 可能重连。"),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING
        ) == IDYES,
        "Cancelled / 已取消"
    );
    Ok(())
}
fn bit(b: Option<bool>) -> &'static str {
    match b {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown",
    }
}

async fn scan(ids: &[String]) -> Result<()> {
    let [id] = ids else {
        println!("@count|{}", ids.len());
        return Ok(());
    };
    let s = mirror_input::inspect_iphone(id).await?;
    let phone = s.phone;
    let filter = if phone.os_version.starts_with("18.") || phone.os_version.starts_with("27.") {
        qt::filter_status(id)
    } else {
        "na"
    };
    let clean = |s: String| s.replace(['|', '\r', '\n'], " ");
    println!(
        "@phone|{}|{}|{}|{:?}|{}|{}|{}|{}|{}|{}",
        key(id),
        clean(phone.model),
        clean(phone.os_version),
        phone.trust,
        bit(s.developer),
        bit(s.image),
        s.touch,
        s.display,
        s.screenshots,
        filter
    );
    Ok(())
}

pub async fn run(args: &[OsString]) -> Result<()> {
    let Some(cmd) = args.first().and_then(|s| s.to_str()) else {
        bail!("Missing action")
    };
    if matches!(cmd, "scan" | "list") {
        let ids = mirror_input::connected_iphones().await?;
        if cmd == "list" {
            println!(
                "@list|{}",
                match &ids[..] {
                    [id] => key(id),
                    many => many.len().to_string(),
                }
            );
            return Ok(());
        }
        return tokio::time::timeout(Duration::from_secs(55), scan(&ids)).await?;
    }
    let Some(token) = args.get(1).and_then(|s| s.to_str()) else {
        bail!("Missing target")
    };
    ensure!(
        token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid target"
    );
    EXPECTED
        .set(token.into())
        .map_err(|_| anyhow::anyhow!("Already running"))?;
    if matches!(cmd, "bind" | "unbind") {
        let result = qt::bind(cmd == "unbind");
        if let Err(e) = &result {
            message(&format!("{e:#}"), MB_ICONERROR);
        }
        return result;
    }
    let ids = mirror_input::connected_iphones().await?;
    let [id] = &ids[..] else {
        bail!("Connect one phone / 仅连接一部手机")
    };
    check(id)?;
    if cmd == "pair" {
        let trust = mirror_input::pair(id).await;
        ensure!(
            trust == mirror_input::Trust::Trusted,
            "Trust / 信任状态 {trust:?}"
        );
        return Ok(());
    }
    if cmd == "reveal" {
        let (p, _lease) = mirror_input::reserve_usb_phone().await?;
        check(&p.id)?;
        return mirror_input::reveal_developer_mode(id)
            .await
            .map_err(|e| anyhow::anyhow!("Developer Mode / 开发者模式 {e:?}"));
    }
    if cmd == "mount" {
        let major = args
            .get(2)
            .and_then(|s| s.to_str()?.parse::<u32>().ok())
            .unwrap_or_default();
        let allow = match args.get(3).and_then(|s| s.to_str()) {
            Some("apple") => true,
            Some("offline") => false,
            _ => bail!("Signing consent required"),
        };
        let source = match &args[4..] {
            [mode] if mode == "download" => None,
            [mode, path] if mode == "local" => Some(Path::new(path)),
            _ => bail!("Invalid image source"),
        };
        return ddi::desktop(source, allow, major).await;
    }
    listen();
    if cmd == "hold" {
        return qt::maintenance().await;
    }
    let mode = match cmd {
        "quicktime" => "17",
        "parent" => {
            GRACEFUL.store(true, Ordering::Release);
            "18"
        }
        "quicktime-graceful" => {
            GRACEFUL.store(true, Ordering::Release);
            "17"
        }
        "display" => "2",
        "gpu" => "1",
        "pad" => "3",
        "compat" => "5",
        _ => bail!("Unknown action"),
    };
    let _samples = matches!(
        cmd,
        "quicktime" | "display" | "parent" | "quicktime-graceful"
    )
    .then(crate::metrics::start);
    preview::run(mode).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matches_pnp_and_apple_formats_only_for_same_device() {
        assert_eq!(key("abcdefab-00112233"), key("ABCDEFAB00112233"));
        assert_ne!(key("abcdefab-00112233"), key("00000000-00112233"));
    }
}
