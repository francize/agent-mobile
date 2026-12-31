<div align="center">

<img src="docs/media/icon.png" width="72" alt="">

# AgentMobile

**Use Skydive as your personal AI agent on a real iPhone or Android phone. Mirror and control it over USB on your Mac, or connect Claude Code and Codex through the built-in MCP server.**

Works with **iOS 18+** and **Android 8+**

[**Download for Mac**](https://agentmobile.run/download/) · Windows coming soon · [Website](https://agentmobile.run/)

[Skydive](https://agentmobile.run/skydive) · [Setup · MCP](https://agentmobile.run/mcp) · [Claude Code](https://agentmobile.run/mcp/claude-code) · [Codex](https://agentmobile.run/mcp/codex) · [Privacy](https://agentmobile.run/privacy) · [Compatibility](https://agentmobile.run/compatibility)

[简体中文](README.md) · **English** · [日本語](README.ja.md)

<a href="https://agentmobile.run/#films"><img src="docs/media/skydive.en.webp" width="720" alt="A real iPhone on the left, the AgentMobile window in step on the right. Asked to open Notes and add a to-do about filling up on the way home, Skydive opens Notes, adds the to-do and writes it"></a>

<sub>Left: filmed on a real iPhone, not sped up, spoken in Chinese. Right: the AgentMobile window, redrawn in step. <a href="https://agentmobile.run/#films">Hear it on the website</a></sub>

</div>

> [!IMPORTANT]
> Skydive is optional. It uses an undocumented ChatGPT interface, which puts your account at risk, and its actions run directly. [Read this first](#privacy-and-risks). Operating the phone yourself needs no ChatGPT account.

## Or use the mouse yourself

<div align="center">

| iPhone | Android |
| :---: | :---: |
| <img src="docs/media/iphone.webp" width="260" alt="A swipe on the trackpad turns the page on the iPhone, then a tap on the iPhone shows on the computer"> | <img src="docs/media/android.webp" width="260" alt="A swipe on the trackpad moves the Android phone, then a swipe on the phone shows on the computer"> |

</div>

Connect a USB cable. No app is installed on the phone. Click, drag and scroll on the computer, and the phone follows at once. Swipe on the phone, and the picture on the computer follows too. You can also paste text in any language with ⌘V, take screenshots and record the screen.

## Keep using the phone, and open a virtual screen on the Mac

An Android phone can get a second, virtual screen, much like an extra monitor. You read a novel on the phone while Skydive or Claude Code opens WeChat on the virtual screen, taps and types. [See it on the website](https://agentmobile.run/#virtual)

Click Virtual in the top bar while mirroring. No launcher is installed on the phone. This feature is experimental, so please note:

- We recommend Android 16 or later. Older versions may only show apps, or interrupt typing on the phone. Support also varies by device and app. So far it has mainly been verified on one OPPO phone.
- Both screens share the same apps, accounts and data. Apps are not cloned. Closing the virtual screen may discard unsaved work.
- Typing in WeChat on the virtual screen needs Android 16, WeChat 8.0.79 and a small [companion keyboard](docs/android.md#微信草稿与主屏优先) (Chinese). The app offers to install it: agree, then confirm on the phone. Your own keyboard stays as it is. While you type on the phone, the AI waits for you to finish. Each entry briefly takes the phone's focus.
- Skydive can open any app on the virtual screen, tap and swipe. For now it can type only in WeChat.

## Requirements

- A Mac with macOS 15 or later, Apple Silicon or Intel. Windows is coming soon.
- An iPhone (iOS 18 or later) or an Android phone (Android 8 or later) with Developer Mode on, and a USB cable.
- For Skydive, macOS 26 or later and a ChatGPT account that can use it, such as Plus or Pro. See [OpenAI's page](https://help.openai.com/en/articles/20001745-using-skydive-on-mac-and-windows) for the current terms.

## Install

Download the Mac build for your chip from the [website](https://agentmobile.run/#download) or from [Releases](https://github.com/francize/agent-mobile/releases): `arm64` for Apple silicon, `x86_64` for Intel. The app is not notarized by Apple yet. If macOS blocks it the first time, go to System Settings → Privacy & Security and click Open Anyway.

Or build it yourself. `make run` first checks the tools and prints the install command for each missing one:

```bash
git clone https://github.com/francize/agent-mobile.git
cd agent-mobile
make run      # without a phone, make demo opens a simulated iPhone
```

## First connection

For an iPhone there is an [illustrated guide](docs/iphone-setup.md) (Chinese).

1. Turn on Developer Mode on the phone.
   - iPhone: Settings → Privacy & Security → Developer Mode. If it is not listed, do the next two steps first, then click Show Option in the app. The iPhone has to restart. Unlock it, confirm once more and enter the passcode, or Developer Mode stays off.
   - Android: turn on USB debugging in the developer options. If the Mac has no adb, the app tells you how to install it.
2. Connect the cable, unlock the phone and follow the app's prompts. Tap Trust or Allow on the phone.
3. For an iPhone, macOS asks for camera access. Allow it. macOS treats the screen of a USB iPhone as a camera. The camera of your Mac is never used.
4. If the app says that the [developer disk image](#developer-disk-image) is required, click Install.

## Let Claude Code and Codex use the phone

<div align="center">

<a href="https://agentmobile.run/#agents"><img src="docs/media/claude-code.webp" width="720" alt="Claude Code on the left, the iPhone in AgentMobile on the right. Asked in Chinese to open Freeform on the iPhone, draw a little yellow duck and write “tell me about your bug” below it, Claude Code opens Freeform, draws the duck and adds the words"></a>

<sub>A real iPhone, recorded in one take, at 2× speed. The permission card at the start is from an older version. Agents no longer need it.</sub>

</div>

An agent that supports MCP can see and operate the phone you are mirroring: read the controls on the screen, tap, swipe and type, open and install apps, and read logs and crash reports. The command it needs is inside the app.

1. Put AgentMobile into the Applications folder, open it and start mirroring.
2. Click MCP in the bottom bar and copy the command for your agent. Run it in Terminal, then restart the agent. The commands are:

```bash
claude mcp add --scope user agent-mobile -- /Applications/AgentMobile.app/Contents/Helpers/agent-mobile mcp
codex mcp add agent-mobile -- /Applications/AgentMobile.app/Contents/Helpers/agent-mobile mcp
```

3. Tell the agent what to do. Once connected, it can use the phone without asking you first.

On Android, mirroring and touch are all it needs. An iPhone also needs the [Runner](docs/runner.md) (Chinese), signed with your own certificate. Without it, mirroring and touch still work.

- **To stop it**, click the phone's screen on your computer, or click Stop. Touching the phone itself does not stop the agent.
- **After you stop it**, it has to ask before it uses the phone again, and you choose Refuse, View Only or Allow Control. Once the agent is restarted, it no longer asks.
- After 3 minutes without a call, the agent stands by and no longer sees the screen. Its next call continues by itself, unless you used the picture in the meantime.
- Copy the command again after you move the app. If you added an `agent-mobile` before, [remove it first](docs/mcp.md#接入) (Chinese).

## Privacy and risks

- **Without Skydive**, the picture and your input only travel over USB. Screenshots and recordings are saved in `~/Pictures/AgentMobile`. The app has no analytics or telemetry, and its logs contain no screen content, clipboard, device identifiers or credentials.
- **Signing in to Skydive** happens on OpenAI's page in your browser. The credentials are stored in `~/.sky4iphone/auth.json`, readable only by you. While you are signed in, the app periodically sends your credentials and account ID to ChatGPT to check your remaining allowance, without screen content or instructions. This stops when you sign out.
- **During a Skydive session**, the phone's screen, your instructions and the results of actions are sent to OpenAI. While the blue glow around the screen is lit, the picture is being sent, or an outside agent can see it. The microphone is off by default. Once you turn it on, sound is sent as well.
- **Click the phone's screen on your computer to take over.** The AI stops at once, and picture and sound are no longer uploaded. Touching the phone itself does not stop the AI. Resuming turns the microphone back on if it was on before. The Stop button only stops the action and turns off the microphone, while the picture is still sent. Close the control bar to end the session.
- **An outside agent can use the phone as soon as it connects, without asking you first.** It can operate the phone and get its picture, the text on the screen, the list of apps, logs and crash reports, and usually sends them to the provider of its model. This is open to every program that runs under your account on this Mac, not only to the agents you added. While an agent can see the screen, the glow around it is lit and the agent's name is shown below. To keep agents out, quit the app or disconnect the phone.
- **Actions run directly, without asking you to confirm each step.** This is true of Skydive and of outside agents. Only installing and removing apps is confirmed each time. Do not let them handle payments, passwords or messages, and turn off notification previews first.
- **You bear the risk to your account.** Skydive is reached through an undocumented ChatGPT interface, with the client ID of OpenAI's Codex command line tool. OpenAI neither offers nor endorses this use. It may stop working at any time and may not comply with the terms of service.
- **Allowance and network**: On plans such as Pro, Skydive shares its allowance with Codex and ChatGPT Work. Acting and listening both use it, even when nobody speaks. Picture and sound do not go through the system proxy, so the network must reach OpenAI directly.
- Pasting overwrites the phone's clipboard.

## How it differs from Apple's iPhone Mirroring

| | AgentMobile | Apple's iPhone Mirroring |
| --- | --- | --- |
| Phones | iPhone and Android | iPhone only |
| The phone while in use | On, and you can use the phone and the computer at the same time | Must be locked, and unlocking it ends the session |
| Apple Account | Need not be the same | The same on both, with two-factor authentication |
| Connection | USB cable only | Wireless |
| Needed to operate an iPhone | Developer Mode and the [developer disk image](#developer-disk-image) | Nothing |
| Sound of the phone | Not played on the computer | Played on the Mac |

<sub>Requirements of iPhone Mirroring are from <a href="https://support.apple.com/120421">Apple Support</a>, checked in December 2026.</sub>

## Developer disk image

This is a set of iPhone system components that Apple provides for developers. Operating an iPhone from the Mac needs it, mirroring alone does not. Xcode 27 installs it when you connect the phone. If it is missing, click Install in the app.

- If this Mac has the image of Xcode 27, the app uses it. Otherwise the app asks you first, then downloads about 20 MB from the third-party repository [doronz88/DeveloperDiskImage](https://github.com/doronz88/DeveloperDiskImage) and verifies the files. This happens only once.
- Installing needs the internet. The chip ID of the iPhone is sent to Apple, which signs the image for it. This request is not encrypted.
- With iOS 26 or earlier, click Install again after each restart of the iPhone.
- If the app says that the image is too old, quit the older Xcode, then click Replace. This interrupts any debugging in that Xcode.

If it does not install, restart the iPhone and try again. If it still fails, [`probe`](docs/development.md#单独调试-helper) (Chinese) shows the state of the phone.

## More

In Chinese: [architecture](docs/architecture.md) · [interaction design](docs/design.md) · [protocol](docs/protocol.md) · [outside agents (MCP)](docs/mcp.md) · [Runner for iPhone](docs/runner.md) · [development](docs/development.md) · [Android](docs/android.md) · [test record](docs/verification.md)

## Open source and commercial licensing

AgentMobile is available under [AGPL-3.0-only](LICENSE), which permits commercial use. For alternative terms for proprietary integration or OEM distribution, contact [@Huaibro](https://x.com/Huaibro) about a [commercial license](LICENSING.md). Previous MIT releases, including v0.0.2, remain under MIT.
 Third-party components are listed in [NOTICE.md](NOTICE.md). This project is not affiliated with OpenAI, Apple or Google.
