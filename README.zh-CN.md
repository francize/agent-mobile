<div align="center">

<img src="docs/media/icon.png" width="72" alt="">

# AgentMobile

**让 AI 操作你的真手机，iPhone 和 Android 都行。**<br>
用 USB 线连上 Mac，一句话交给 Skydive，或者接入 Claude Code、Codex。你也可以直接用鼠标操作。

<a href="https://github.com/francize/agent-mobile/releases/latest"><img src="https://img.shields.io/github/v/release/francize/agent-mobile?label=release&amp;color=2f6fed" alt="最新版本"></a> <img src="https://img.shields.io/badge/iPhone-iOS%2018%2B-2f6fed" alt="iPhone, iOS 18+"> <img src="https://img.shields.io/badge/Android-8%2B-2f6fed" alt="Android 8+"> <a href="https://agentmobile.run/zh/mcp"><img src="https://img.shields.io/badge/MCP-Claude%20Code%20%C2%B7%20Codex-2f6fed" alt="MCP"></a> <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0-2f6fed" alt="AGPL-3.0"></a>

[**下载 Mac 版**](https://github.com/francize/agent-mobile/releases/latest) · **Windows 版快来了** · [官网](https://agentmobile.run/zh/) · [快速开始](#快速开始) · [接入 MCP](https://agentmobile.run/zh/mcp) · [隐私](docs/privacy.md)

[English](README.md) · **简体中文** · [日本語](README.ja.md)

<a href="https://agentmobile.run/zh/#virtual"><img src="docs/media/virtual-screen.webp" width="100%" alt="右边的真机主屏在翻小说，左边的虚拟屏里，Skydive 和 Claude Code 先后打开微信，把消息发出去"></a>

**0.0.3 新功能：Android 虚拟屏。** 你在手机上看小说，AI 在另一块屏里发微信。<br>
<sub>真机录屏，操作过程 2 到 3 倍速。<a href="docs/android.md#虚拟屏与多屏输入mac-实验功能">实验功能，看要求和限制</a></sub>

</div>

## 能做什么

<table>
<tr>
<td width="50%" align="center" valign="top"><a href="https://agentmobile.run/zh/skydive"><img src="docs/media/skydive.zh.webp" width="300" alt="对着 iPhone 说要加一条待办，Skydive 打开备忘录，新建待办并写好内容"></a><br><b>说一句话。</b>Skydive 看着画面，自己点、滑、打字。</td>
<td width="50%" align="center" valign="top"><a href="https://agentmobile.run/zh/mcp"><img src="docs/media/claude-code.webp" width="100%" alt="Claude Code 在 iPhone 上打开无边记，画好小黄鸭并写上字"></a><br><b>交给 Claude Code、Codex。</b>读屏、点按、打字、装 App、看日志。</td>
</tr>
<tr>
<td align="center" valign="top"><img src="docs/media/iphone.webp" width="240" alt="在触控板上滑动，iPhone 跟着翻页；直接点 iPhone，电脑上的画面同步"><br><b>iPhone，亮着就能用。</b><a href="https://agentmobile.run/zh/features">对比苹果“iPhone 镜像”</a></td>
<td align="center" valign="top"><img src="docs/media/android.webp" width="240" alt="在触控板上滑动，Android 手机跟着动；直接滑手机，电脑上的画面同步"><br><b>Android，也一样跟手。</b>投屏和触控不用装应用</td>
</tr>
</table>

## 快速开始

**1. 装上应用。** [下载](https://github.com/francize/agent-mobile/releases/latest) `arm64`（Apple 芯片）或 `x86_64`（Intel），放进“应用程序”。应用还没有经过 Apple 公证，被拦下时到“系统设置 → 隐私与安全性”里点“仍要打开”。

**2. 接上手机。** iPhone 打开“开发者模式”，Android 打开“USB 调试”，插上线，按应用里的提示点。[iPhone 图文步骤](docs/iphone-setup.md) · [Android 说明](docs/android.md)

**3. 交给 AI。** 按 <kbd>⌘</kbd><kbd>K</kbd> 告诉 Skydive 做什么，或者把手机接给你的 agent，重新启动它就能用：

```bash
claude mcp add --scope user agent-mobile -- /Applications/AgentMobile.app/Contents/Helpers/agent-mobile mcp
codex mcp add agent-mobile -- /Applications/AgentMobile.app/Contents/Helpers/agent-mobile mcp
```

接着对它说：

```text
打开我手机上的备忘录，记一条：下班顺路买点水果。
```

用 MCP 操作 iPhone 还要先装 [Runner](docs/runner.md)，Android 不用。

| | 需要 |
| --- | --- |
| Mac | macOS 15 起，Apple 芯片或 Intel。Skydive 需要 macOS 26 起 |
| 手机 | iPhone（iOS 18 起）或 Android 8 起，虚拟屏建议 Android 16 起 |
| Skydive | [能用 Skydive 的 ChatGPT 账号](https://help.openai.com/en/articles/20001745-using-skydive-on-mac-and-windows)，其他功能不需要 |

## 用之前请知道

- **动作会直接执行**，不会逐步问你。支付和密码别交给它，发消息也要留意。在电脑上点一下手机画面，它就停手。
- **画面会发给谁**：自己操作时只走 USB。用 Skydive 时发给 OpenAI，接入 agent 时通常会发给它的模型服务商。
- **虚拟屏还在实验**，目前主要在一款 OPPO（Android 16）上验证过。在微信里打字只支持微信 8.0.79。

[完整的隐私说明](docs/privacy.md)

### 开发者磁盘镜像

在 Mac 上操作 iPhone 要用到的一组 Apple 系统组件，只投屏不需要。应用提示时点“安装”即可，装不上就重启 iPhone 再试。没有 Xcode 27 时，应用会先问你，再从 [doronz88/DeveloperDiskImage](https://github.com/doronz88/DeveloperDiskImage) 下载约 20 MB。安装时 iPhone 的芯片编号会发给 Apple 用来签名，这个请求没有加密。[图文步骤和常见问题](docs/iphone-setup.md#5-安装开发者磁盘镜像)

## 更多

- **使用**：[兼容性](https://agentmobile.run/zh/compatibility) · [Android 与虚拟屏](docs/android.md) · [MCP 工具](docs/mcp.md) · [验收记录](docs/verification.md)
- **开发**：[从源码编译](docs/development.md)，`make run` 会先检查工具链，没有手机时用 `make demo` · [架构](docs/architecture.md) · [协议](docs/protocol.md) · [交互设计](docs/design.md)
- **反馈**：[提交问题](https://github.com/francize/agent-mobile/issues) · [@Huaibro](https://x.com/Huaibro)

## 许可

[AGPL-3.0-only](LICENSE)，遵守协议即可商用。闭源集成或 OEM 分发见[商业授权](LICENSING.md)。v0.0.2 及更早的版本继续适用 MIT。第三方组件见 [NOTICE.md](NOTICE.md)。本项目与 OpenAI、Anthropic、Apple、Google 没有关联。
