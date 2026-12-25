<div align="center">

<img src="docs/media/icon.png" width="72" alt="">

# AgentMobile

**Control your iPhone or Android phone from your computer. Use the mouse, or just tell OpenAI's Skydive.**

[**Download for Mac**](https://agentmobile.run/#download) · Windows coming soon · [Website](https://agentmobile.run)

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

## Requirements

- A Mac with macOS 15 or later, Apple Silicon or Intel. Windows is coming soon.
- An iPhone (iOS 18 or later) or an Android phone (Android 8 or later) with Developer Mode on, and a USB cable.
- For Skydive, macOS 26 or later and a ChatGPT account that can use it, such as Plus or Pro. See [OpenAI's page](https://help.openai.com/en/articles/20001745-using-skydive-on-mac-and-windows) for the current terms.

## Install

Download the Mac build for your chip from the [website](https://agentmobile.run/#download). The app is not notarized by Apple yet. If macOS blocks it the first time, go to System Settings → Privacy & Security and click Open Anyway.

Or build it yourself. `make run` first checks the tools and prints the install command for each missing one:

```bash
git clone https://github.com/francize/agent-mobile.git
cd agent-mobile
make run      # without a phone, make demo opens a simulated iPhone
```

## First connection

1. Turn on Developer Mode on the phone.
   - iPhone: connect it to Xcode 27 once, then turn it on in Settings → Privacy & Security. Without Xcode, see [here](#developer-disk-image).
   - Android: turn on USB debugging in the developer options. If the Mac has no adb, the app tells you how to install it.
2. Connect the cable, unlock the phone and follow the app's prompts. Tap Trust or Allow on the phone.
3. For an iPhone, macOS asks for camera access. Allow it. macOS treats the screen of a USB iPhone as a camera. The camera of your Mac is never used.

## Privacy and risks

- **Without Skydive**, the picture and your input only travel over USB. Screenshots and recordings are saved in `~/Pictures/AgentMobile`. The app has no analytics or telemetry, and its logs contain no screen content, clipboard, device identifiers or credentials.
- **Signing in to Skydive** happens on OpenAI's page in your browser. The credentials are stored in `~/.sky4iphone/auth.json`, readable only by you. While you are signed in, the app periodically sends your credentials and account ID to ChatGPT to check your remaining allowance, without screen content or instructions. This stops when you sign out.
- **During a Skydive session**, the phone's screen, your instructions and the results of actions are sent to OpenAI. While the blue glow around the screen is lit, the picture is being sent. The microphone is off by default. Once you turn it on, sound is sent as well.
- **Click the phone's screen on your computer to take over.** The AI stops at once, and picture and sound are no longer uploaded. Touching the phone itself does not stop the AI. Resuming turns the microphone back on if it was on before. The Stop button only stops the action and turns off the microphone, while the picture is still sent. Close the control bar to end the session.
- **Actions run directly, without asking you to confirm each step.** Do not let it handle payments, passwords or messages, and turn off notification previews first.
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

This is a set of iPhone system components that Apple provides for developers. Operating an iPhone from the Mac needs it. Xcode 27 installs it when you connect the phone, so you can usually ignore it, and mirroring alone does not need it. If the app says that it is missing or outdated:

- **With Xcode 27**: restart the phone, then connect it to Xcode once more.
- **Without Xcode 27**: use the external tool [pymobiledevice3](https://github.com/doronz88/pymobiledevice3). Run `pipx install pymobiledevice3`, then the one that fits:
  - The Developer Mode switch is not there: `pymobiledevice3 amfi reveal-developer-mode`
  - The image is missing: `pymobiledevice3 mounter auto-mount`
  - The image is outdated: `pymobiledevice3 mounter auto-mount --replace`, which interrupts Xcode debugging that uses it

pymobiledevice3 downloads the image and sends the device identifier to Apple's signing server. Then click Recheck in the app. If it still does not work, [`probe`](docs/development.md#单独调试-helper) (Chinese) shows the state of the phone.

## More

In Chinese: [architecture](docs/architecture.md) · [interaction design](docs/design.md) · [protocol](docs/protocol.md) · [development](docs/development.md) · [Android](docs/android.md) · [test record](docs/verification.md)

The code is under the [MIT license](LICENSE). Third-party components are listed in [NOTICE.md](NOTICE.md). This project is not affiliated with OpenAI, Apple or Google.
