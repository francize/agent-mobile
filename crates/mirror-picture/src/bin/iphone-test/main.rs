#[cfg(windows)]
mod preview;
#[cfg(windows)]
mod screenshot;
#[cfg(windows)]
mod window;

#[cfg(windows)]
#[tokio::main]
async fn main() {
    println!(
        "AgentMobile · USB v3 · Connect ONE unlocked iPhone / 只接一部已解锁的手机
1  iOS 27 · GPU request / 尝试硬解
2  iOS 27 · CPU
3  Touch pad only / 仅触控板 (iOS 18 / 27)
4  USB diagnostics / 连接诊断
5  iOS 18 · USB live screenshots + touch / 连续截图投屏和反控（实验）
Close the preview first to restore the camera / 请先关闭预览窗口，等待相机恢复"
    );
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line).is_ok()
        && let Err(err) = preview::run(line.trim()).await
    {
        eprintln!("Error / 出错: {err:#}");
    }
    println!("Enter to exit / 回车退出");
    let _ = std::io::stdin().read_line(&mut line);
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Requires Windows / 需要 Windows");
}
