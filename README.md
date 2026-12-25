<div align="center">

<img src="docs/media/icon.png" width="72" alt="">

# AgentMobile

**在电脑上操作你的 iPhone 和 Android：用鼠标直接点，或者说一句话，让 OpenAI 的 Skydive 替你做。**

[**下载 Mac 版**](https://agentmobile.run/#download) · Windows 版即将推出 · [官网](https://agentmobile.run)

**简体中文** · [English](README.en.md) · [日本語](README.ja.md)

<a href="https://agentmobile.run/#films"><img src="docs/media/skydive.zh.webp" width="720" alt="左边是真机实拍，右边是同步的 AgentMobile 窗口。听到“打开备忘录，新增一条待办，提醒我下班回家路上顺路去加油”后，Skydive 打开备忘录，新建待办并写好内容"></a>

<sub>左边是真机实拍，没有加速。右边按同一时间还原 AgentMobile 的窗口。<a href="https://agentmobile.run/#films">到官网听原声</a></sub>

</div>

> [!IMPORTANT]
> Skydive 是可选功能，使用 ChatGPT 的未公开接口，有账号风险，动作也会直接执行。[使用前请看这里](#隐私与风险)。自己操作手机不需要登录 ChatGPT。

## 自己动手，也一样跟手

<div align="center">

| iPhone | Android |
| :---: | :---: |
| <img src="docs/media/iphone.webp" width="260" alt="在触控板上滑动，iPhone 跟着翻页；再直接点 iPhone，电脑上的画面同步"> | <img src="docs/media/android.webp" width="260" alt="在触控板上滑动，Android 手机跟着动；再直接滑手机，电脑上的画面同步"> |

</div>

用 USB 线连接，手机上不用装应用。在电脑上点击、拖动、滚动，手机马上照做；直接滑手机，电脑上的画面也跟着动。还可以用 ⌘V 粘贴文字（包括中文）、截屏和录屏。

## 要求

- 一台 Mac，macOS 15 起，Apple 芯片和 Intel 都可以。Windows 版即将推出。
- 一台 iPhone（iOS 18 起）或 Android 手机（Android 8 起），打开开发者模式，用 USB 线连接。
- 想用 Skydive，需要 macOS 26 起和能用 Skydive 的 ChatGPT 账号，Plus、Pro 都可以，以 [OpenAI 的说明](https://help.openai.com/en/articles/20001745-using-skydive-on-mac-and-windows)为准。

## 安装

从[官网](https://agentmobile.run/#download)下载对应芯片的 Mac 版。应用还没有经过 Apple 公证，第一次打开被拦下时，到“系统设置 → 隐私与安全性”里点“仍要打开”。

也可以自己编译。`make run` 会先检查工具链，缺什么就给出安装命令：

```bash
git clone https://github.com/francize/agent-mobile.git
cd agent-mobile
make run      # 没有手机时用 make demo，打开一台模拟的 iPhone
```

## 第一次连接

1. 打开手机的开发者模式。
   - iPhone：先用 Xcode 27 连接一次，再到“设置 → 隐私与安全性”里打开。没有 Xcode 时看[这里](#开发者磁盘镜像)。
   - Android：在开发者选项里打开“USB 调试”。Mac 上没有 adb 时，应用会告诉你怎么装。
2. 接上数据线并解锁手机，按应用里的提示连接，在手机上点“信任”或“允许”。
3. 连接 iPhone 时，macOS 会询问相机权限，请允许。系统把 USB iPhone 的画面归为相机，应用不会使用 Mac 的摄像头。

## 隐私与风险

- **不用 Skydive 时**，画面和操作只经过 USB。截屏和录屏保存在 `~/Pictures/AgentMobile`。应用没有统计和遥测，日志不含画面、剪贴板、设备标识和凭据。
- **登录 Skydive** 在浏览器里的 OpenAI 页面完成，凭据保存在 `~/.sky4iphone/auth.json`，仅当前用户可读。登录后，应用会定时带着凭据和账号 ID 向 ChatGPT 查询剩余额度，不含画面和指令，退出登录后停止。
- **Skydive 会话中**，手机画面、你的指令和动作结果会发给 OpenAI。画面四周的蓝色光边亮着，就表示画面正在发送。麦克风默认关闭，打开后声音也会发送。
- **在电脑上点一下手机画面就能接管**，AI 立即停手，画面和麦克风停止上传。直接摸手机屏幕不会让 AI 停下。继续会话时，之前开着的麦克风会恢复。“停止”按钮只停下动作并关闭麦克风，画面仍在发送，关闭控制条才会结束会话。
- **动作直接执行，不会逐步请你确认。** 不要让它处理支付、密码或发消息，也请先关闭通知预览。
- **账号风险由你承担。** Skydive 连接的是 ChatGPT 的未公开接口，登录使用 OpenAI 的 Codex 命令行工具的客户端标识。OpenAI 没有提供或认可这种用法，它可能随时失效，也可能不符合服务条款。
- **额度与网络**：Pro 等套餐里，Skydive 与 Codex、ChatGPT Work 共用额度，执行动作和聆听都会消耗，没人说话也算。画面和声音不走系统代理，需要能直连 OpenAI 的网络。
- 粘贴会覆盖手机的剪贴板。

## 和苹果的“iPhone 镜像”有什么不同

| | AgentMobile | 苹果“iPhone 镜像” |
| --- | --- | --- |
| 支持的手机 | iPhone 和 Android | 只有 iPhone |
| 使用时的手机 | 亮着，手机和电脑可以同时操作 | 必须锁定，一解锁就停止 |
| Apple 账户 | 不要求是同一个 | 两边登录同一个，并开启双重认证 |
| 连接 | 只支持 USB 线 | 无线 |
| 操作 iPhone 要准备 | 开发者模式和[开发者磁盘镜像](#开发者磁盘镜像) | 不需要 |
| 手机的声音 | 不在电脑上播放 | 在 Mac 上播放 |

<sub>“iPhone 镜像”的要求来自 <a href="https://support.apple.com/120421">Apple 支持页面</a>，2026 年 12 月查看。</sub>

## 开发者磁盘镜像

这是 Apple 提供给开发者的一组 iPhone 系统组件，在 Mac 上操作 iPhone 要用到它。用 Xcode 27 连接手机时会自动装好，平时不用管，只投屏也不需要。应用提示缺少或过旧时：

- **有 Xcode 27**：重启手机，再用 Xcode 连接一次。
- **没有 Xcode 27**：用外部工具 [pymobiledevice3](https://github.com/doronz88/pymobiledevice3)，先运行 `pipx install pymobiledevice3`，再按情况选一条：
  - 找不到开发者模式的开关：`pymobiledevice3 amfi reveal-developer-mode`
  - 缺少镜像：`pymobiledevice3 mounter auto-mount`
  - 镜像过旧：`pymobiledevice3 mounter auto-mount --replace`，会中断正在使用它的 Xcode 调试

pymobiledevice3 会下载镜像，并把设备标识发给 Apple 的签名服务器。完成后在应用里点“重新检测”。仍然不行时，用 [`probe`](docs/development.md#单独调试-helper) 查看手机的状态。

## 更多

[架构](docs/architecture.md) · [交互设计](docs/design.md) · [协议](docs/protocol.md) · [开发指南](docs/development.md) · [Android](docs/android.md) · [验收记录](docs/verification.md)

代码使用 [MIT 许可](LICENSE)，第三方组件见 [NOTICE.md](NOTICE.md)。本项目与 OpenAI、Apple、Google 没有关联。
