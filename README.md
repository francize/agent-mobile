<div align="center">

<img src="docs/media/icon.png" width="72" alt="">

# AgentMobile

**Let AI use your real phone, iPhone or Android.**<br>
Plug it into your Mac and tell Skydive what to do, or connect Claude Code and Codex. Your mouse works too.

<a href="https://github.com/francize/agent-mobile/releases/latest"><img src="https://img.shields.io/github/v/release/francize/agent-mobile?label=release&amp;color=2f6fed" alt="Latest release"></a> <img src="https://img.shields.io/badge/iPhone-iOS%2018%2B-2f6fed" alt="iPhone, iOS 18+"> <img src="https://img.shields.io/badge/Android-8%2B-2f6fed" alt="Android 8+"> <a href="https://agentmobile.run/mcp"><img src="https://img.shields.io/badge/MCP-Claude%20Code%20%C2%B7%20Codex-2f6fed" alt="MCP"></a> <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0-2f6fed" alt="AGPL-3.0"></a>

[**Download for Mac**](https://github.com/francize/agent-mobile/releases/latest) · **Windows is coming soon** · [Website](https://agentmobile.run/) · [Quick start](#quick-start) · [MCP setup](https://agentmobile.run/mcp) · [Privacy](docs/privacy.en.md)

**English** · [简体中文](README.zh-CN.md) · [日本語](README.ja.md)

<a href="https://agentmobile.run/#virtual"><img src="docs/media/virtual-screen.webp" width="100%" alt="On the right, someone turns the pages of a novel on the phone. On the left, Skydive and then Claude Code open WeChat on the virtual screen and send a message"></a>

**New in 0.0.3: a virtual screen for Android.** You read a novel. AI sends WeChat messages on another screen.<br>
<sub>Recorded on a real phone. The steps play at 2× to 3× speed. <a href="docs/android.md#虚拟屏与多屏输入mac-实验功能">Experimental, see what it needs</a> (Chinese)</sub>

</div>

## What it does

<table>
<tr>
<td width="50%" align="center" valign="top"><a href="https://agentmobile.run/skydive"><img src="docs/media/skydive.en.webp" width="300" alt="Asked out loud to add a to-do, Skydive opens Notes on the iPhone, creates the to-do and writes it"></a><br><b>Just say it.</b> Skydive looks, taps, swipes and types.</td>
<td width="50%" align="center" valign="top"><a href="https://agentmobile.run/mcp"><img src="docs/media/claude-code.webp" width="100%" alt="Claude Code opens Freeform on the iPhone, draws a little yellow duck and adds words"></a><br><b>Hand it to Claude Code or Codex.</b> They tap, type, install apps and read logs.</td>
</tr>
<tr>
<td align="center" valign="top"><img src="docs/media/iphone.webp" width="240" alt="A swipe on the trackpad turns the page on the iPhone, and a tap on the iPhone shows on the computer"><br><b>iPhone, screen on.</b> <a href="https://agentmobile.run/features">Compare with iPhone Mirroring</a></td>
<td align="center" valign="top"><img src="docs/media/android.webp" width="240" alt="A swipe on the trackpad moves the Android phone, and a swipe on the phone shows on the computer"><br><b>Android, just as direct.</b> Mirrors without an app</td>
</tr>
</table>

## Quick start

**1. Install the app.** [Download](https://github.com/francize/agent-mobile/releases/latest) `arm64` (Apple silicon) or `x86_64` (Intel) and move it to Applications. It is not notarized by Apple yet. If macOS blocks it, click Open Anyway in System Settings → Privacy & Security.

**2. Connect the phone.** Turn on Developer Mode on an iPhone or USB debugging on Android, plug it in and follow the app. In Chinese: [iPhone, with pictures](docs/iphone-setup.md) · [Android](docs/android.md)

**3. Hand it to AI.** Press <kbd>⌘</kbd><kbd>K</kbd> and tell Skydive what to do. Or give the phone to your agent, then restart the agent:

```bash
claude mcp add --scope user agent-mobile -- /Applications/AgentMobile.app/Contents/Helpers/agent-mobile mcp
codex mcp add agent-mobile -- /Applications/AgentMobile.app/Contents/Helpers/agent-mobile mcp
```

Then ask it:

```text
Open Notes on my phone and add: buy fruit on the way home.
```

To operate an iPhone over MCP, install the [Runner](docs/runner.md) (Chinese) first. Android does not need it.

| | You need |
| --- | --- |
| Mac | macOS 15 or later, Apple silicon or Intel. Skydive needs macOS 26 or later |
| Phone | iPhone with iOS 18 or later, or Android 8 or later. Android 16 or later is recommended for the virtual screen |
| Skydive | [A ChatGPT account that can use Skydive](https://help.openai.com/en/articles/20001745-using-skydive-on-mac-and-windows). Nothing else needs one |

## Before you use it

- **Actions run directly**, without asking you at each step. Keep payments and passwords away from it, and be careful with messages. Click the phone's screen on your computer and it stops.
- **Who gets the picture**: when you operate the phone yourself, it only travels over USB. Skydive sends it to OpenAI. An agent usually sends it to the provider of its model.
- **The virtual screen is experimental.** So far it has mainly been verified on one OPPO phone with Android 16. Typing in WeChat works only with WeChat 8.0.79.

[Privacy in full](docs/privacy.en.md)

### Developer disk image

A set of Apple system components for operating an iPhone from the Mac. Mirroring alone does not need it. Click Install when the app asks. If it fails, restart the iPhone and try again. Without Xcode 27, the app asks you first, then downloads about 20 MB from [doronz88/DeveloperDiskImage](https://github.com/doronz88/DeveloperDiskImage). The chip ID of the iPhone is sent to Apple for signing, and this request is not encrypted. With iOS 26 or earlier, install it again after each restart of the iPhone.

## More

- **Use**: [compatibility](https://agentmobile.run/compatibility) · in Chinese: [Android and the virtual screen](docs/android.md) · [MCP tools](docs/mcp.md) · [test record](docs/verification.md)
- **Develop** (in Chinese): [build from source](docs/development.md) with `make run`, which checks your tools first, or `make demo` without a phone · [architecture](docs/architecture.md) · [protocol](docs/protocol.md) · [design](docs/design.md)
- **Feedback**: [issues](https://github.com/francize/agent-mobile/issues) · [@Huaibro](https://x.com/Huaibro)

## License

[AGPL-3.0-only](LICENSE), which permits commercial use. For proprietary integration or OEM distribution, see [commercial licensing](LICENSING.md). v0.0.2 and earlier remain under MIT. Third-party components are listed in [NOTICE.md](NOTICE.md). This project is not affiliated with OpenAI, Anthropic, Apple or Google.
