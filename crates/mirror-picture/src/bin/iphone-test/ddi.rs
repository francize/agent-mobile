//! Only the user-confirmed, personalized iOS 18 path. Never unmount an image.
use anyhow::{Context, Result, ensure};
use mirror_input::{install_image, reserve_usb_phone, usb_touch_state};
use sha2::{Digest, Sha256};
use std::{ffi::OsString, io::Read, path::Path, time::Duration};

const ORIGIN: &str =
    "https://raw.githubusercontent.com/doronz88/DeveloperDiskImage/ddi-27C47.1/PersonalizedImages";
// Keep in sync with DeveloperImage.swift, personalized form.
const FILES: [(&str, usize, &str); 3] = [
    (
        "BuildManifest.plist",
        800_656,
        "9fee1f773fae2c81f313d4e04872a756d4cce2896354d6321e6d66fbb9b91816",
    ),
    (
        "Image.dmg.trustcache",
        1_983,
        "9a37d231c13a26745a40d5f786c57dc6b7ea9de4243fd196aba02cbd576370f5",
    ),
    (
        "Image.dmg",
        19_532_800,
        "90e3ceb3dfb331f1336a8825a033057ca9472ed7a327bb9aedf86caf734bc51e",
    ),
];

const CRYPTEX: [(&str, usize, &str); 5] = [
    (
        "BuildManifest.plist",
        804_097,
        "82dfaea6380c3c4e4c9f2d367b0f8524d3ccf3669ad5ce7d4a4f84b9daed61cb",
    ),
    (
        "Image.dmg.cryptex_info",
        428,
        "d4cc2a0ac05e7df055e508a121188f046e0c811fb51df3196b47fa6d27631dfc",
    ),
    (
        "Image.dmg.root_hash",
        229,
        "757685da3dbc0d572682359ae9fb6ddcc53bf46f9af178359d55a03c6d40f500",
    ),
    (
        "Image.dmg.trustcache",
        1_983,
        "d679b8aba65c3b38a0effb50c6e64865bcf83501bf614e212bd1343731b540ba",
    ),
    (
        "Image.dmg",
        19_717_632,
        "e4b0de4bdf85edaacd01da60813e19aace08c727acb4ceb0e5309c7a3d2d8cea",
    ),
];

fn files(cryptex: bool) -> &'static [(&'static str, usize, &'static str)] {
    if cryptex { &CRYPTEX } else { &FILES }
}

fn verify(bytes: &[u8], size: usize, hash: &str) -> bool {
    bytes.len() == size && format!("{:x}", Sha256::digest(bytes)) == hash
}

#[derive(Debug, PartialEq)]
enum Action<'a> {
    Check(&'a Path),
    Mount(&'a Path, bool),
}

fn parse(args: &[OsString]) -> Result<Action<'_>> {
    match args {
        [cmd, dir] if cmd == "--check-ddi" => Ok(Action::Check(Path::new(dir))),
        [cmd, dir] if cmd == "--mount-ddi" => Ok(Action::Mount(Path::new(dir), false)),
        [cmd, dir, allow] if cmd == "--mount-ddi" && allow == "--allow-apple" => {
            Ok(Action::Mount(Path::new(dir), true))
        }
        _ => anyhow::bail!("Usage / 用法 --check-ddi DIR | --mount-ddi DIR [--allow-apple]"),
    }
}

fn copy_verified(source: &Path, dest: &Path, files: &[(&str, usize, &str)]) -> Result<()> {
    for &(name, size, hash) in files {
        let path = source.join(name);
        let meta =
            std::fs::symlink_metadata(&path).with_context(|| format!("Missing / 缺少 {name}"))?;
        ensure!(
            meta.is_file() && meta.len() == size as u64,
            "Unexpected size or type / 文件大小或类型错误 {name}"
        );
        let mut data = Vec::with_capacity(size);
        std::fs::File::open(path)?
            .take(size as u64 + 1)
            .read_to_end(&mut data)?;
        ensure!(
            verify(&data, size, hash),
            "Digest mismatch / 校验失败 {name}"
        );
        std::fs::write(dest.join(name), data)?;
        println!("SHA256 OK / 校验通过 {name}");
    }
    Ok(())
}

pub(super) async fn command(args: &[OsString]) -> Result<()> {
    let action = parse(args)?;
    let dir = tempfile::tempdir()?;
    let source = match action {
        Action::Check(path) | Action::Mount(path, _) => path,
    };
    copy_verified(source, dir.path(), &FILES)?;
    match action {
        Action::Check(_) => Ok(()),
        Action::Mount(_, allow) => run(Some(dir), allow).await,
    }
}

pub(super) async fn mount() -> Result<()> {
    run(None, true).await
}

async fn run(local: Option<tempfile::TempDir>, allow_apple: bool) -> Result<()> {
    let (phone, guard) = reserve_usb_phone().await?;
    ensure!(
        phone.os_version.starts_with("18."),
        "Only iOS 18 / 仅适用 iOS 18"
    );
    if usb_touch_state(&phone.id).await? {
        println!("Touch services present / 触控服务已存在，未修改");
        return Ok(());
    }
    if local.is_some() {
        println!(
            "{} · iOS {} · Local DDI / 使用本地镜像，不下载文件",
            phone.model, phone.os_version
        );
        if allow_apple {
            println!(
                "Apple signing allowed on cache miss / 手机没有可用签名时会向苹果提交设备签名请求"
            );
        } else {
            println!("Offline · cached ticket only / 完全离线，仅使用手机已有签名");
        }
    } else {
        println!(
            "{} · iOS {}\nDownload ~20 MB from github.com/doronz88/DeveloperDiskImage, verify SHA256, request Apple device signing and mount until phone restarts.\n从上述第三方下载约 20 MB，校验后向苹果提交设备签名请求，挂载至手机重启。不会替换已有镜像。",
            phone.model, phone.os_version
        );
    }
    super::confirm("MOUNT")?;
    let dir = match local {
        Some(dir) => dir,
        None => download(false).await?,
    };
    apply(&phone.id, guard, dir, allow_apple).await
}

/// The desktop confirms download and signing independently. Both sources
/// end in a private directory containing only the pinned, verified bytes.
pub(super) async fn desktop(source: Option<&Path>, allow_apple: bool, major: u32) -> Result<()> {
    let (phone, guard) = reserve_usb_phone().await?;
    super::desktop::check(&phone.id)?;
    ensure!(
        matches!(major, 18 | 27) && phone.os_version.starts_with(&format!("{major}.")),
        "iOS changed / 系统版本变化"
    );
    let cryptex = major == 27;
    ensure!(
        !cryptex || allow_apple,
        "Apple signing required / iOS 27 需要苹果签名"
    );
    ensure!(!usb_touch_state(&phone.id).await?, "Already ready / 已就绪");
    let dir = if let Some(path) = source {
        let dir = tempfile::tempdir()?;
        copy_verified(path, dir.path(), files(cryptex))?;
        dir
    } else {
        tokio::time::timeout(Duration::from_secs(240), download(cryptex))
            .await
            .context("Download timed out / 下载超时")??
    };
    apply(&phone.id, guard, dir, allow_apple).await
}

async fn apply(
    id: &str,
    guard: impl Send,
    dir: tempfile::TempDir,
    allow_apple: bool,
) -> Result<()> {
    ensure!(!usb_touch_state(id).await?, "Already ready / 已就绪");
    drop(guard);
    println!("Mounting / 正在挂载");
    let result = tokio::time::timeout(Duration::from_secs(180), async {
        if allow_apple {
            install_image(id, dir.path(), false).await
        } else {
            mirror_input::install_cached_image(id, dir.path()).await
        }
    })
    .await
    .context("Mount timeout / 挂载超时，请检查连接")?;
    if let Err(e) = result {
        if matches!(e, mirror_input::SetupError::Signing) && !allow_apple {
            println!("@ticket");
            anyhow::bail!(
                "Offline ticket unavailable / 未取得手机缓存签名。允许访问苹果签名服务时可加 --allow-apple 重试"
            );
        }
        anyhow::bail!("Mount / 挂载失败 {e:?}");
    }
    ensure!(usb_touch_state(id).await?, "Check USB / 请检查连接");
    println!("Touch services found / 已确认触控服务");
    Ok(())
}

#[test]
fn files_are_pinned_and_truncation_is_rejected() {
    let swift = include_str!("../../../../../app/Sources/MirrorKit/DeveloperImage.swift");
    for &(name, size, hash) in FILES.iter().chain(&CRYPTEX) {
        assert!(swift.lines().any(|s| s.contains(name)
            && s.contains(hash)
            && s.replace('_', "").contains(&size.to_string())));
        assert!(!verify(&[1], size, hash));
        assert!(!verify(&[0, 0], 2, hash));
    }
}

async fn download(cryptex: bool) -> Result<tempfile::TempDir> {
    let dir = tempfile::tempdir()?;
    let client = reqwest::Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(240))
        .build()?;
    let folder = if cryptex {
        "Xcode_iOS_DDI_Cryptex"
    } else {
        "Xcode_iOS_DDI_Personalized"
    };
    for &(name, size, hash) in files(cryptex) {
        println!("Download / 下载 {name}");
        let mut response = client
            .get(format!("{ORIGIN}/{folder}/{name}"))
            .send()
            .await?
            .error_for_status()?;
        let mut data = Vec::with_capacity(size);
        while let Some(chunk) = response.chunk().await? {
            ensure!(chunk.len() <= size - data.len(), "Oversized / 文件过大");
            data.extend_from_slice(&chunk);
        }
        ensure!(
            verify(&data, size, hash),
            "Digest mismatch / 校验失败 {name}"
        );
        std::fs::write(dir.path().join(name), data)?;
    }
    Ok(dir)
}

#[test]
fn local_commands_never_imply_online_consent() {
    let args = |s: &str| s.split(' ').map(OsString::from).collect::<Vec<_>>();
    assert_eq!(
        parse(&args("--mount-ddi abc")).unwrap(),
        Action::Mount(Path::new("abc"), false)
    );
    assert_eq!(
        parse(&args("--mount-ddi abc --allow-apple")).unwrap(),
        Action::Mount(Path::new("abc"), true)
    );
    assert!(parse(&args("--check-ddi abc --allow-apple")).is_err());
    assert!(parse(&args("--mount-ddi abc --online")).is_err());
}

#[test]
fn mount_uses_only_the_verified_copy() {
    let src = tempfile::tempdir().unwrap();
    let dst = tempfile::tempdir().unwrap();
    let file = src.path().join("fixture");
    let hash = format!("{:x}", Sha256::digest(b"ok"));
    let copy = || copy_verified(src.path(), dst.path(), &[("fixture", 2, &hash)]);
    assert!(copy().is_err());
    std::fs::write(&file, b"ok").unwrap();
    copy().unwrap();
    std::fs::write(&file, b"no").unwrap();
    assert!(copy().is_err());
    assert_eq!(std::fs::read(dst.path().join("fixture")).unwrap(), b"ok");
}
