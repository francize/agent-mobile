#[cfg(windows)]
mod desktop;
#[cfg(windows)]
mod metrics;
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
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if !args.is_empty() {
        let result = if args[0] == "--desktop" {
            desktop::run(&args[1..]).await
        } else {
            ddi::command(&args).await
        };
        if let Err(error) = result {
            eprintln!("Error / 出错 {error:#}");
            std::process::exit(1);
        }
        return;
    }
    println!(
        "AgentMobile · USB v8.1 · Connect ONE unlocked iPhone / 只接一部已解锁的手机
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
13 iOS 18 developer image · confirm download + mount / 确认后下载并挂载开发者镜像
14 MI_02 setup window · reconnects USB, no install / 切换 USB 并等待，检查独立接口，不安装
15 Bind inbox WinUSB · admin + confirmation / 仅 MI_02，管理员确认后绑定系统驱动
16 Undo MI_02 binding · admin + confirmation / 管理员确认后撤销本工具的绑定
17 Independent video + touch · reconnects USB / 独立视频和触控，切换 USB，退出离线时模拟拔插
18 Parent video + Rust USBMux backup / 仅父驱动视频及备用触控（实验）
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

#[cfg(windows)]
mod ddi;
#[cfg(windows)]
fn confirm(word: &str) -> anyhow::Result<()> {
    if desktop::enabled() {
        return desktop::confirm(word);
    }
    println!("Type {word} to proceed, anything else cancels / 输入 {word} 继续，其他输入取消");
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    anyhow::ensure!(line.trim() == word, "Cancelled / 已取消");
    Ok(())
}
