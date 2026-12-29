#[cfg(windows)]
mod preview;
#[cfg(any(test, windows))]
mod qt;
#[cfg(windows)]
mod screenshot;
#[cfg(windows)]
mod window;

#[cfg(windows)]
#[tokio::main]
async fn main() {
    println!(
        "AgentMobile · USB v7.9 · Connect ONE unlocked iPhone / 只接一部已解锁的手机
1  iOS 27 · GPU request / 尝试硬解
2  iOS 27 · CPU
3  Touch pad only / 仅触控板 (iOS 18 / 27)
4  USB diagnostics / 连接诊断
5  iOS 18 · USB live screenshots + touch / 连续截图投屏和反控（实验）
6  QuickTime USB check · read only / 只读检查 USB 配置及控制接口
7  QuickTime H.264 + touch · reconnects USB / 切换 USB，临时断开连接（实验）
8  Third-party notices / 第三方许可
9  Read only · shows full device ID / 只读检查过滤驱动，显示完整设备标识
10 QuickTime via installed filter · reconnects USB / 已安装过滤驱动时切换 USB（实验）
11 QuickTime + MI_01 restart if offline (UAC) / 模式 10 加通信接口恢复，可能两次请求管理员确认，先停同步
12 QuickTime · USB diagnostics + replug this phone if offline after exit / 诊断，退出后离线则模拟拔插整部手机，先停同步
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
