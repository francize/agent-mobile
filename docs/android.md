# Android

[返回 README](../README.md)

## 能做什么

- 用 USB 投屏，鼠标怎么动，手机上的手指就怎么动。支持旋转、返回键、主屏幕、App 切换器、截屏和录屏。
- ⌘V 把任意文字粘贴到手机，包括中文和 Emoji。
- 用 Skydive 控制，文字和语音都可以。第一次打开时单独确认一次，在 iPhone 上同意过的不算。

实测记录见 [verification.md](verification.md)。只在 Android 13 上验证过，其他版本显示“未验证”，不拦截。

## 要求

| 项目 | 要求 |
| --- | --- |
| 手机 | Android 8 或更高版本，打开 USB 调试，并在手机上允许这台 Mac |
| Mac | 装有 adb，即 Google 的 Android 平台工具。它没有运行时，在应用里点一下“启动”，见下文 |

插上后点“连接”才开始投屏，也可以允许它以后自动开始，规则见 [design.md](design.md) 的“连接设备”。同时插着 iPhone 和 Android 时先选中 iPhone，只有 Android 时约 1.5 秒后选中它。

## adb

helper 通过 adb server 找到 Android 手机。只用 iPhone 的人不需要它，所以应用不在启动时检查，也不随包附带。

- **什么时候出现**：插着打开了 USB 调试的 Android 手机，而 adb server 没有运行。应用直接从 macOS 的 USB 列表认出这种手机，不需要 adb，也不向手机发送任何内容。没有打开 USB 调试的手机认不出来。
- **点“启动”**：运行 `adb -P 5037 start-server`。依次在 `ANDROID_HOME`、`ANDROID_SDK_ROOT`、`~/Library/Android/sdk`、`PATH`、Homebrew 和 `/Applications/platform-tools` 里找 adb。先用 SDK 的那份，因为 Android Studio 会替换版本不同的 server。
- **不用点的情况**：插上的手机已经允许自动投屏，它之前允许过调试，不会再弹询问。
- **没有安装**：说明怎么安装。装好回到应用后，按钮变回“启动”。
- **只启动，不停止**。server 由这台 Mac 上的所有工具共用，退出应用后它继续运行，重启 Mac 后需要再点一次。已经在运行的 server 不会被替换。
- **不找网络上的设备**。启动时带 `ADB_MDNS=0`，否则 macOS 可能以 AgentMobile 的名义询问本地网络权限。代价是由应用启动的 server 不会自动发现无线调试的手机，需要时执行 `adb kill-server && adb start-server`。

## 怎么工作

```text
手机                                        Mac
┌─ android/（app_process，shell 身份）─┐    ┌─ mirror-helper ─┐     ┌─ AgentMobile.app ─┐
│ 窗口画面  短边 720，60 fps  ─────────┼──▶ │ 原样转发 ───────┼───▶ │ 解码、显示        │
│ AI 画面   最多 3600 个宏块，30 fps ──┼──▶ │ 转给 Skydive    │     │                   │
│ 触控、按键、粘贴 ◀───────────────────┼─── │ 人与 AI 的仲裁 ◀┼──── │ 鼠标和键盘        │
└──────────────────────────────────────┘ adb└─────────────────┘ socket └────────────────┘
```

- **不安装应用**。helper 把约 12 KB 的 jar 放进 `/data/local/tmp`，用 `app_process` 运行。只保留当前版本的一份。
- **两路编码都在手机上**。窗口和 AI 各用一个编码器，Mac 不重新编码。AI 画面只在会话期间存在。
- **一条连接管一切**。helper 断开或数据线拔掉时，手机端取消触点并退出，不留进程。1 秒收不到消息也会取消触点，10 秒收不到就退出。
- **每次转向有一个编号**。触控带着所看画面的编号，编号过期就不执行，所以不会按旧方向点错位置。

启动命令里的 `trap '' HUP` 不能去掉。启动它的 shell 立刻结束，结束时的挂断信号常常比 `setsid` 先到，在真机上约一半的启动会因此失败。

## 设备端程序

源码在 `android/src`，编译结果 `android/agent-mobile.jar` 随仓库提交，编译应用不需要 JDK 和 Android SDK。

| 命令 | 作用 |
| --- | --- |
| `android/build.sh` | 重新编译 jar。需要 JDK、`platforms;android-36` 和 `build-tools;36.0.0` |
| `android/build.sh --check` | 从源码重编，与提交的 jar 逐字节比较。`make lint` 会运行它，没有工具时跳过并说明 |
| `android/test.sh` | 触控逻辑的单元测试，只需要 JDK |

改了源码必须同时提交新的 jar。

## 限制

- 键盘只支持回车、删除、Tab、空格、Esc 和方向键。其他按键不发送，也不会打断 AI。
- 粘贴会改写手机的剪贴板。
- 受保护的画面（例如部分支付和密码页）是黑的，这是系统的限制。
- 没有声音，不支持 Wi-Fi 连接。

## 旧的驱动

来源仓库的预编译设备端程序没有再分发授权，不能放进本仓库及其历史。现在的程序是从源码编写的，与它无关。

沿用的命令行工具 `agent-mobile` 仍可以通过 ADB 做截图、点击、滑动、启动应用和读取界面树，与这里的程序互不影响。
