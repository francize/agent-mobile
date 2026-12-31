<div align="center">

<img src="docs/media/icon.png" width="72" alt="">

# AgentMobile

**让 Skydive 做你的个人 AI 助手，在 Mac 上说一句话，操作 USB 连接的 iPhone 和 Android 真机。也可以用鼠标直接控制，或通过 MCP 接入 Claude Code、Codex。**

支持 **iOS 18+** 和 **Android 8+**

[**下载 Mac 版**](https://agentmobile.run/zh/download/) · Windows 版即将推出 · [官网](https://agentmobile.run/zh/)

[Skydive](https://agentmobile.run/zh/skydive) · [连接指南 · MCP](https://agentmobile.run/zh/mcp) · [Claude Code](https://agentmobile.run/zh/mcp/claude-code) · [Codex](https://agentmobile.run/zh/mcp/codex) · [隐私](https://agentmobile.run/zh/privacy) · [兼容性](https://agentmobile.run/zh/compatibility)

**简体中文** · [English](README.en.md) · [日本語](README.ja.md)

<a href="https://agentmobile.run/zh/#films"><img src="docs/media/skydive.zh.webp" width="720" alt="左边是真机实拍，右边是同步的 AgentMobile 窗口。听到“打开备忘录，新增一条待办，提醒我下班回家路上顺路去加油”后，Skydive 打开备忘录，新建待办并写好内容"></a>

<sub>左边是真机实拍，没有加速。右边按同一时间还原 AgentMobile 的窗口。<a href="https://agentmobile.run/zh/#films">到官网听原声</a></sub>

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

## 手机照用，Mac 上再开一块虚拟屏

Android 手机可以多出一块虚拟屏，像给手机接了一台扩展显示器。你在手机上看小说，Skydive 或 Claude Code 在虚拟屏里打开微信、点按、打字。[到官网看演示](https://agentmobile.run/zh/#virtual)

投屏时点顶栏的“虚拟屏”就能打开，手机上不用装桌面。这是实验功能，用之前请知道：

- 建议用 Android 16 或更新的系统。更早的系统可能只能查看应用，或者打断手机上的打字。能不能用还取决于机型和应用，目前主要在一款 OPPO 上验证过。
- 两块屏共用应用、账号和数据，不是应用分身。关闭虚拟屏可能丢失没保存的内容。
- 在虚拟屏的微信里打字，需要 Android 16、微信 8.0.79 和[输入组件](docs/android.md#微信草稿与主屏优先)。应用会提示安装，你同意后按手机提示确认即可，不改你的输入法。你在手机上打字时，AI 会等你打完，每次输入会短暂占用手机的焦点。
- Skydive 可以打开虚拟屏上的任何应用并点按、滑动，打字目前只支持微信。

## 要求

- 一台 Mac，macOS 15 起，Apple 芯片和 Intel 都可以。Windows 版即将推出。
- 一台 iPhone（iOS 18 起）或 Android 手机（Android 8 起），打开开发者模式，用 USB 线连接。
- 想用 Skydive，需要 macOS 26 起和能用 Skydive 的 ChatGPT 账号，Plus、Pro 都可以，以 [OpenAI 的说明](https://help.openai.com/en/articles/20001745-using-skydive-on-mac-and-windows)为准。

## 安装

从[官网](https://agentmobile.run/zh/#download)或 [Releases](https://github.com/francize/agent-mobile/releases) 下载对应芯片的 Mac 版：`arm64` 给 Apple 芯片，`x86_64` 给 Intel。应用还没有经过 Apple 公证，第一次打开被拦下时，到“系统设置 → 隐私与安全性”里点“仍要打开”。

也可以自己编译。`make run` 会先检查工具链，缺什么就给出安装命令：

```bash
git clone https://github.com/francize/agent-mobile.git
cd agent-mobile
make run      # 没有手机时用 make demo，打开一台模拟的 iPhone
```

## 第一次连接

iPhone 的图文步骤见[第一次连接 iPhone](docs/iphone-setup.md)。

1. 打开手机的开发者模式。
   - iPhone：“设置 → 隐私与安全性 → 开发者模式”。没有这一项时，先做完下面两步，再在应用里点“显示选项”。打开后要重启 iPhone，解锁后再确认一次并输入锁屏密码才生效。
   - Android：在开发者选项里打开“USB 调试”。Mac 上没有 adb 时，应用会告诉你怎么装。
2. 接上数据线并解锁手机，按应用里的提示连接，在手机上点“信任”或“允许”。
3. 连接 iPhone 时，macOS 会询问相机权限，请允许。系统把 USB iPhone 的画面归为相机，应用不会使用 Mac 的摄像头。
4. 应用提示需要[开发者磁盘镜像](#开发者磁盘镜像)时，点“安装”。

## 让 Claude Code 和 Codex 使用手机

<div align="center">

<a href="https://agentmobile.run/zh/#agents"><img src="docs/media/claude-code.webp" width="720" alt="左边是 Claude Code，右边是 AgentMobile 里的 iPhone。收到“在我的 iPhone 上打开无边记，画一只小黄鸭陪我，下面写上‘说说你的 bug’”后，Claude Code 打开无边记，画好小黄鸭并写上字"></a>

<sub>真机 iPhone，一次录完，2 倍速。开头的授权卡片来自旧版，现在连上就能用。</sub>

</div>

支持 MCP 的 agent 可以查看并操作正在投屏的手机：读出屏幕上的控件，点击、滑动、输入，打开和安装 App，读日志和崩溃记录。需要的命令已经在应用里。

1. 把 AgentMobile 放进“应用程序”文件夹，打开它并开始投屏。
2. 点底部栏的“MCP”，拷贝对应的命令，在终端里运行，然后重新启动 agent。命令是这样的：

```bash
claude mcp add --scope user agent-mobile -- /Applications/AgentMobile.app/Contents/Helpers/agent-mobile mcp
codex mcp add agent-mobile -- /Applications/AgentMobile.app/Contents/Helpers/agent-mobile mcp
```

3. 让 agent 做事就行。它连上后可以直接使用手机，不会先问你。

Android 能投屏和触控就能用。iPhone 要先装上用你自己的证书签名的 [Runner](docs/runner.md)，没有它时投屏和触控照常。

- **怎么叫停**：在电脑上点一下手机画面，或点“停止”。直接摸手机不会让 agent 停下。
- **停止之后**，它再想用手机会先问你：“拒绝”“仅查看”还是“可操作”。重新启动 agent 后不再问。
- 3 分钟没有调用，agent 就待命，不再看屏幕。下一次调用会自动继续，除非你在这期间动过画面。
- 移动应用后要重新拷贝命令。以前加过同名的 `agent-mobile`，要[先删掉它](docs/mcp.md#接入)。

## 隐私与风险

- **不用 Skydive 时**，画面和操作只经过 USB。截屏和录屏保存在 `~/Pictures/AgentMobile`。应用没有统计和遥测，日志不含画面、剪贴板、设备标识和凭据。
- **登录 Skydive** 在浏览器里的 OpenAI 页面完成，凭据保存在 `~/.sky4iphone/auth.json`，仅当前用户可读。登录后，应用会定时带着凭据和账号 ID 向 ChatGPT 查询剩余额度，不含画面和指令，退出登录后停止。
- **Skydive 会话中**，手机画面、你的指令和动作结果会发给 OpenAI。画面四周的蓝色光边亮着，就表示画面正在发送，或者外部 agent 能看到它。麦克风默认关闭，打开后声音也会发送。
- **在电脑上点一下手机画面就能接管**，AI 立即停手，画面和麦克风停止上传。直接摸手机屏幕不会让 AI 停下。继续会话时，之前开着的麦克风会恢复。“停止”按钮只停下动作并关闭麦克风，画面仍在发送，关闭控制条才会结束会话。
- **外部 agent 连上就能用，不会先问你。** 它能操作手机，也能得到画面、屏幕上的文字、App 列表、日志和崩溃记录，通常会再发给自己的模型服务商。能连上的不只是你添加的 agent，这台 Mac 上以你的账号运行的程序都可以。agent 能看到画面时，画面四周的光边会亮起，底部写着它的名称。不想让它们使用，就退出应用或断开投屏。
- **动作直接执行，不会逐步请你确认。** Skydive 和外部 agent 都是这样，只有安装和卸载 App 每次都会问你。不要让它们处理支付、密码或发消息，也请先关闭通知预览。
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

这是 Apple 提供给开发者的一组 iPhone 系统组件，在 Mac 上操作 iPhone 要用到它，只投屏不需要。用 Xcode 27 连接手机时会自动装好，没有装时在应用里点“安装”。

- Mac 上有 Xcode 27 的镜像就直接用。没有时，应用先请你确认，再从第三方仓库 [doronz88/DeveloperDiskImage](https://github.com/doronz88/DeveloperDiskImage) 下载约 20 MB，并校验文件。只下载一次。
- 安装要联网。iPhone 的芯片编号会发给 Apple，用来签名，这个请求没有加密。
- iOS 26 及更早的 iPhone 重启后，要再点一次“安装”。
- 提示镜像过旧时，先退出旧版 Xcode，再点“更换”。它正在进行的调试会中断。

装不上时，重启 iPhone 再试。仍然不行时，用 [`probe`](docs/development.md#单独调试-helper) 查看手机的状态。

## 更多

[架构](docs/architecture.md) · [交互设计](docs/design.md) · [协议](docs/protocol.md) · [外部 agent（MCP）](docs/mcp.md) · [iPhone 的 Runner](docs/runner.md) · [开发指南](docs/development.md) · [Android](docs/android.md) · [验收记录](docs/verification.md)

## 开源与商业授权

AgentMobile 采用 [AGPL-3.0-only](LICENSE)，遵守协议即可商用。闭源集成或 OEM 分发如需其他条款，可联系 [@Huaibro](https://x.com/Huaibro) 洽谈[商业授权](LICENSING.md)。v0.0.2 等已按 MIT 发布的版本继续适用 MIT。

第三方组件见 [NOTICE.md](NOTICE.md)。本项目与 OpenAI、Apple、Google 没有关联。
