//! Only the user-confirmed, personalized iOS 18 path. Never unmount an image.
use anyhow::{Context, Result, ensure};
use mirror_input::{install_image, reserve_usb_phone, usb_touch_state};
use sha2::{Digest, Sha256};
use std::time::Duration;

const ORIGIN: &str = "https://raw.githubusercontent.com/doronz88/DeveloperDiskImage/ddi-27C47.1/PersonalizedImages/Xcode_iOS_DDI_Personalized";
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

fn verify(bytes: &[u8], size: usize, hash: &str) -> bool {
    bytes.len() == size && format!("{:x}", Sha256::digest(bytes)) == hash
}

pub(super) async fn mount() -> Result<()> {
    let (phone, guard) = reserve_usb_phone().await?;
    ensure!(
        phone.os_version.starts_with("18."),
        "Only iOS 18 / 仅适用 iOS 18"
    );
    if usb_touch_state(&phone.id).await? {
        println!("Touch services present / 触控服务已存在，未修改");
        return Ok(());
    }
    println!(
        "{} · iOS {}\nDownload ~20 MB from github.com/doronz88/DeveloperDiskImage, verify SHA256, request Apple device signing and mount until phone restarts.\n从上述第三方下载约 20 MB，校验后向苹果提交设备签名请求，挂载至手机重启。不会替换已有镜像。",
        phone.model, phone.os_version
    );
    super::confirm("MOUNT")?;
    let dir = tempfile::tempdir()?;
    let client = reqwest::Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(240))
        .build()?;
    for (name, size, hash) in FILES {
        println!("Download / 下载 {name}");
        let mut response = client
            .get(format!("{ORIGIN}/{name}"))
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
    ensure!(!usb_touch_state(&phone.id).await?, "Already ready / 已就绪");
    drop(guard);
    println!("Signing and mounting / 正在请求签名并挂载");
    tokio::time::timeout(
        Duration::from_secs(180),
        install_image(&phone.id, dir.path(), false),
    )
    .await
    .context("Mount timeout / 挂载超时，请检查模式 4")?
    .map_err(|e| anyhow::anyhow!("Mount / 挂载失败 {e:?}"))?;
    ensure!(
        usb_touch_state(&phone.id).await?,
        "Check mode 4 / 请检查模式 4"
    );
    println!("Touch services found / 已确认触控服务，请测试模式 3");
    Ok(())
}

#[test]
fn files_are_pinned_and_truncation_is_rejected() {
    let swift = include_str!("../../../../../app/Sources/MirrorKit/DeveloperImage.swift");
    for (name, size, hash) in FILES {
        assert!(swift.lines().any(|s| s.contains(name)
            && s.contains(hash)
            && s.replace('_', "").contains(&size.to_string())));
        assert!(!verify(&[1], size, hash));
        assert!(!verify(&[0, 0], 2, hash));
    }
}
