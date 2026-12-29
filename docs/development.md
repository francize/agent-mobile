# 开发指南

[返回 README](../README.md)

## 环境

```bash
make doctor
```

它检查 macOS、芯片、Swift、Rust、`pkg-config` 和 `opus`，每个缺失项都附带安装命令。编译只需要 Command Line Tools。`swift test` 需要 Xcode 16 或更高版本，因为 Command Line Tools 不含 XCTest。

装有多个 Xcode 时，用 `DEVELOPER_DIR` 指定其中一个。

## 日常命令

| 命令 | 作用 |
| --- | --- |
| `make demo` | 打包并打开模拟的 iPhone。不访问真机、网络和凭据 |
| `make run` | 打包并连接真机。会先关闭正在运行的 AgentMobile |
| `make helper` | 只编译调试版 helper |
| `make tools` | 编译调试版 helper 和 `agent-mobile`，Swift 测试需要它们。`make test-swift` 会先运行它 |
| `make test` | Rust 与 Swift 测试并行运行，也可以分别用 `test-rust`、`test-swift`、`test-android` |
| `make lint` | rustfmt、clippy、plist、脚本语法，并核对 Android 设备端的 jar |
| `make icon` | 修改 `scripts/make-icon.swift` 后重新生成图标 |

### 启动参数

跟在 `open -n dist/AgentMobile.app --args` 后面使用：

| 参数 | 作用 |
| --- | --- |
| `--demo` | 模拟的 iPhone 和 helper，不接触真机。和真机一样，点“连接”后才有画面 |
| `--demo-ai` | 同上，但直接投屏，并跳过系统版本、登录和说明，打开 AI 控制条 |
| `--lang zh-Hans` | 指定界面语言，可选 `en` 或 `zh-Hans` |
| `--snapshot "$PWD/文件.png"` | 把窗口内容写成图片后退出，可配合 `--snapshot-size 1120x800` 和 `--snapshot-delay 3`。路径要写绝对路径，因为 `open` 启动的应用不使用终端的当前目录 |

不打包也能运行界面：

```bash
make helper
swift run --package-path app AgentMobile --demo
```

应用依次在应用包、环境变量 `AGENT_MOBILE_HELPER` 和仓库的 `target/debug` 中寻找 helper。

## 单独调试 helper

helper 用标准输入输出通信，可以直接在终端里试：

```bash
cargo run -p mirror-helper -- probe        # 只读的设备报告
printf '{"t":"connect","udid":"demo"}\n' | cargo run -p mirror-helper -- --simulate
```

下载的应用里也有它，放在“应用程序”时运行 `/Applications/AgentMobile.app/Contents/Helpers/mirror-helper probe`。

`developer image` 一行是开发者磁盘镜像的版本。27B52 和 27C47 确认可用，Xcode 16.4 自带的 16F6 不可用。下面三个服务都显示 `found` 才能触控，有一个 `MISSING` 就要挂载或更换镜像，见 [README](../README.md#开发者磁盘镜像)。报告含 UDID 的末四位，公开前请删掉。

### 试录 iPhone 的画面

Windows 没有 macOS 的 iPhone 采集，画面要由手机经 CoreDevice 通道发来。应用还没有用到这条路，这个命令用来弄清手机怎么回应。加 `--swipe` 时还会上下滑动手机上正开着的界面，用来看快速运动的画质，以及没有 Mac 采集时触控是否有效：

```bash
cargo run -p mirror-helper -- picture --swipe ~/Desktop/iphone-picture 20   # 新文件夹，秒数可省略
```

需要 iOS 27、已信任的电脑和开发者磁盘镜像，而且只接一台 iPhone。先退出 AgentMobile。录制时手机的相机是黑的，命令结束时会停掉画面流，按 Ctrl+C 也会。报告最后一行不是 `stopped` 时，相机可能要等手机重启才恢复。

| 文件 | 内容 |
| --- | --- |
| `report.txt` | 尺寸、帧率、丢包、第一帧和关键帧用了多久。不含设备名和 UDID |
| `picture.h264` | 画面，可以用 ffplay 或 VLC 播放。只向手机要 H.264，见 [offer.rs](../crates/mirror-input/src/iphone_picture/offer.rs) |
| `packets.bin` | 收到的所有数据包，不接手机也能重新分析 |
| `answer.plist` | 手机对请求的回答 |

后三个文件含有手机画面或会话信息，不要公开。

### 日志

诊断日志写到 stderr，级别由 `RUST_LOG` 控制。`idevice` 的 debug 日志包含配对信息，默认压在 `warn`，不要把打开后的日志贴到公开的地方。

## 单独调试 MCP

`agent-mobile mcp` 也用标准输入输出通信，一行一个 JSON-RPC 消息。stdin 关闭时它立即退出，不等还没回答的调用，所以手动试的时候要让 stdin 开着：

```bash
cargo build -p agent-mobile-cli
(printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"phone_status","arguments":{}}}'; sleep 1) \
  | target/debug/agent-mobile mcp
```

| 环境变量 | 作用 |
| --- | --- |
| `AGENT_MOBILE_MCP_SOCKET` | 应用的 socket 的位置。整个路径不能超过 103 字节 |
| `AGENT_MOBILE_MCP_OPEN` | 代替 `/usr/bin/open` 来启动应用的程序，参数相同。测试用它，避免打开用户的应用 |

全部 28 个工具和给 agent 看的说明在 `crates/agent-mobile-core/src/mcp/tools.rs`，总的用法在同一文件夹的 `server.rs`，不能超过 2048 个字符。

### 端到端测试

`EndToEndTests` 把真的程序接成一条线：`agent-mobile mcp` 进程、带窗口的应用、`mirror-helper --simulate`。只有手机是模拟的，画面由测试提供。测试像 agent 一样调用工具，像人一样点卡片和画面，再核对 agent 读到的文字和窗口里的文字。写法见 [EndToEndHarness.swift](../app/Tests/AgentMobileTests/EndToEndHarness.swift) 开头的例子，一个场景通常只要几行。

| 文件 | 内容 |
| --- | --- |
| [EndToEndTests](../app/Tests/AgentMobileTests/EndToEndTests.swift) | 授权、接管、断线和重启 |
| [EndToEndScenesTests](../app/Tests/AgentMobileTests/EndToEndScenesTests.swift) | 六个完整的场景，iPhone 和 Android 各一遍：画图、边用 App 边看请求、装刚编译的包、注册、查崩溃、看视频写评论 |
| [EndToEndToolsTests](../app/Tests/AgentMobileTests/EndToEndToolsTests.swift) | 场景里用不到的工具和它们拒绝时说的话 |

测试只能用 agent 已经读到的内容：引用、坐标、`handoff_id` 都从上一个回答里取，取法在 [EndToEndPhone.swift](../app/Tests/AgentMobileTests/EndToEndPhone.swift)。已知还没改的问题用 `XCTExpectFailure` 标出来，改好以后测试会失败，提醒删掉它。

```bash
make tools
DEVELOPER_DIR="$(scripts/xcode-dir.sh)" swift test --package-path app --scratch-path app/.build/test --filter EndToEnd
```

窗口放在屏幕外，socket 用临时位置，不打开也不影响用户的应用。每个测试最多 45 秒，结束时检查没有留下进程和 socket。

## 模拟手机

`mirror-helper --simulate` 里有一部画面会变化的手机，代码在 [sim](../crates/mirror-input/src/sim/mod.rs)。触控、按键、粘贴，以及外部 agent 的读屏和 App 工具用的是同一部。手指按控件树里的位置命中，下一次读屏就能看到结果。内容全是虚构的，只在内存里。时间取自 tokio 的时钟，Rust 测试可以暂停它。

应用的演示画面是另外画的，与这棵控件树无关。

### 上面有什么

| 位置 | 内容 |
| --- | --- |
| 桌面 | `Demo`、`Settings`、`Shop` 三个图标，标识是 `com.example.demo` 这样的形式 |
| Demo 首页 | `Count` 和旁边的 `Count: 0`；`Load`，300 毫秒后出现 `Loaded: 1`；禁用的 `Unavailable`；点了没反应的 `Nothing`；`Wi-Fi` 一行，开关自己没有文字，标识是 `wifi`；`Notifications`、`Sounds`、`Privacy` 三行，各有一个 `Edit`，点了显示 `Editing: Sounds` |
| Demo → `Fields` | 输入框的标识：`name` 普通，`password` 密码，`amount` 只收数字，`nickname` 截成 10 个字，`code` 转成大写，`notes` 只能粘贴，`account` 禁用。提交一次，`Submits: 0` 加一。模拟的 iPhone 与真机一样不区分这些种类：每个都直接输入，但要先点它，让它获得焦点 |
| Demo → `List` | 60 行，`Row 1` 到 `Row 60`，只给出看得见的。滑动没有惯性。点一行显示 `Chosen: Row 12` |
| Demo → `Stopwatch` | 一直在走的秒表，标识 `elapsed`；`Nothing` |
| Demo → `Drawing` | 按钮下面是画板，控件树里没有它，画了什么树也不变。`Show strokes` 列出最近 20 笔的起点、终点、范围和点数 |
| Demo → `Gestures` | `Double tap here`；`Photo`，长按出现 `Copy` 和 `Delete`；`Parcel`，按住半秒再拖到 `box` |
| Demo → `Sign up` | 两页的注册流程，最后显示 `Welcome, 名字` |
| Settings | 中文界面：开关 `蓝牙`；`WLAN，MyNet` 一行只有一个标签，点了出现 `已连接` |
| Shop | `Crash` 让 App 退出，留下崩溃记录和日志；`Freeze` 之后 3 秒内开始的读屏都得不到回答；`shop://` 和 `https://shop.example/` 链接由它打开 |

- 子页左上角有 `Back`。返回键只有 Android 有。
- 只有 Demo 可以横屏。模拟的 iPhone 也按竖屏的面板坐标收触控，所以横屏后要发送新的 `geometry`，否则 agent 按控件操作会得到 `PHONE_NOT_READY`。它没有画面，测试要自己发。
- 锁屏后只剩 `Locked`，向上滑解锁。
- 离开一页时，输入框失去焦点，长按菜单关闭，正在进行的手势到此为止，已经画出的部分留下。锁屏和安装确认盖住 App 时也一样。
- 触控被取消时（例如人在 agent 画到一半时接管），已经画出的部分同样留下。Android 上这不算点击；iPhone 分不清取消和抬起，没移动过的手指会算一次点击。
- 安装包是扩展名为 `.apk`（Android）或 `.ipa`（iPhone）的文本文件，每行一项：`name=Basil`、`id=com.example.basil`、`version=1.2`。加上 `signed=no` 时安装被拒绝，加上 `quits=yes` 时一打开就退出。
- 读屏的开始、休息和结束在画面上看不出来，所以记在 Settings 的日志里：`eyes open`、`eyes at rest`、`eyes closed`。只在变化时记一行。
- `shell` 只认 `echo`、`sleep` 和 `yes`（输出被截断）。

### 换平台和制造故障

环境变量 `AGENT_MOBILE_SIM`，用逗号隔开，例如 `AGENT_MOBILE_SIM=platform=android,tree=busy`。不认识的词会让 helper 报错退出，退出码 2。

| 词 | 作用 |
| --- | --- |
| `platform=android` | 设备列表里换成一部 Android 手机，标识 `DROID-0001`。它没有画面，`screen.start` 立即失败。应用的测试用 `FakeAndroid` 补上画面 |
| `tree=busy` | 控件树一直被别的程序占着 |
| `tree=cut` | 只读到前 12 个控件，标明不完整 |
| `runner=missing`、`runner=outdated`、`runner=failed` | iPhone 没装 Runner、版本太旧、起不来 |
| `runner=slow` | 第一次读屏之前要等 1 秒。这时关闭会取消启动 |
| `turned=left`、`turned=right` | 从一开始就横着拿，上边朝左或朝右。打开 Demo 就是横屏，主屏幕仍是竖的 |
| `install=ask` | 安装时手机上出现 `Install Basil?`，等人点 `Install` 或 `Cancel`，Android 的返回键等于 `Cancel`。同时装几个时逐个问，先来的先问。发起方放弃时，它的那一问消失 |
| `link=drops_after:N` | 手机收下 N 次写入后断开，各种操作算几次见下表。重新连接后从头数，手机上的状态不变 |

| 操作 | iPhone | Android |
| --- | --- | --- |
| 按下、每次移动、抬起 | 各 1 次，点一下是 2 次 | 同左 |
| 键盘的一个键、一个按钮 | 按下和松开各 1 次 | 同左 |
| 切换 App 的按钮 | 4 次，它是按两下 Home | 2 次 |
| 粘贴 | 5 次：写剪贴板，再加 Command V 的四下。第 3 次时文字出现 | 1 次 |

## 修改协议

1. 改 [protocol.rs](../crates/mirror-helper/src/protocol.rs) 和 [Protocol.swift](../app/Sources/MirrorKit/Protocol.swift)。
2. 在 [protocol-samples.jsonl](protocol-samples.jsonl) 增加样例，两边的测试都会读取它。
3. 更新 [protocol.md](protocol.md)。字段只增不改，破坏兼容时提升 `PROTOCOL`。

## 打包

`make app` 调用 `scripts/build-app.sh`：

1. 编译 helper、`agent-mobile` 和应用。最低系统版本固定为 macOS 15。
2. 在 `dist/.staging` 组装。helper 和 `agent-mobile` 在 `Contents/Helpers`，资源包在 `Contents/Resources`。
3. 去掉符号，先签这两个程序，再签应用。
4. 检查签名、动态库和路径，并各启动一次，最后才替换 `dist/AgentMobile.app`。任何一步失败，旧的应用都保持不变。

第 4 步会拒绝三种产物：链接了 `/opt/homebrew` 或 `/usr/local` 的，包含编译者目录路径的，以及架构不对的。

### 应用里的 `agent-mobile`

它给外部 agent 使用，只有 `mcp` 一个子命令。源码是 [bundled.rs](../crates/agent-mobile-cli/src/bundled.rs)，编译出来叫 `agent-mobile-mcp`，打包时改名。完整的命令行工具能绕过应用直接操作手机，agent 会在 `--help` 里看到这些子命令，所以不放进应用。从源码编译的 `agent-mobile` 不变，子命令一个不少。

它的版本必须和应用一致，否则 agent 会被要求重新启动。打包时会检查。

不打包运行界面时，“MCP”里的命令指向 `target/debug/agent-mobile`，要先运行 `make tools`。

### 在 Apple Silicon 上打 Intel 包

```bash
brew install cmake
rustup target add x86_64-apple-darwin
make app-intel      # 产物在 dist/x86_64/AgentMobile.app，不影响 dist/AgentMobile.app
```

Homebrew 的 `opus` 只有本机架构，所以这时用 CMake 编译 `audiopus_sys` 自带的源码。最后一步会启动 helper 和 `agent-mobile`，需要 Rosetta。在 Intel Mac 上直接用 `make app`，不需要这些。

### 不要使用 `Bundle.module`

SwiftPM 生成的 `Bundle.module` 只在 `.app` 的根目录和编译机器的绝对路径里找资源。前者不能通过签名校验，后者把本机路径写进程序，换一台机器就崩溃。界面文字请用 [Strings.swift](../app/Sources/AgentMobile/Support/Strings.swift) 里的 `L("key")`，它会先查 `Contents/Resources`。

### 签名

| 变量 | 作用 |
| --- | --- |
| `AGENT_MOBILE_SIGN_IDENTITY` | 签名身份，默认 `-`，即 ad-hoc |

ad-hoc 签名没有固定身份，每次编译后系统都会重新询问相机权限。给出证书时脚本会启用 hardened runtime，并附上相机和麦克风的 entitlements。用证书签名和公证的流程还没有实测。

## 权限相关的坑

- 用 `open` 启动应用。直接运行 `Contents/MacOS/AgentMobile` 时，相机权限算在终端头上，测不出真实情况。
- 重新编译后显示已授权却没有画面，用 `tccutil reset Camera dev.francize.agentmobile` 清除旧记录。麦克风同理，把 `Camera` 换成 `Microphone`。
- 开始采集会让 iPhone 从 USB 掉线约半秒，见[架构](architecture.md)中的连接顺序。
- 如果 Mac 弹出“允许配件连接”，需要先允许，否则手机可能要等数秒才重新出现。

## 编译依赖

- `opus` 静态链接。`audiopus_sys` 通过 `pkg-config` 找到它，找不到时会改用 CMake 编译内置源码，常见的报错就来自这里。先运行 `make doctor`。
- `idevice` 固定为 0.1.68，`jktcp` 不低于 0.1.8。更早的 `jktcp` 在写入被取消时可能让通道错位。0.1.68 安装镜像时把 `persistence` 填错了，上游已修但还没有发布，所以 `cryptex.rs` 自己发这个请求。升级到更新的版本后可以删掉它。

## Windows

helper 和画面解码库 `mirror-picture` 能在 Windows 上编译和测试，前者配合模拟的手机，后者用苹果编码器生成的测试视频。没有 Windows 版的界面，也没有接过真机。

```bash
cargo test --locked -p mirror-input -p mirror-picture -p skydive-session -p mirror-helper
gh workflow run ci.yml --ref 分支名 -f system=Windows   # 没有 Windows 电脑时
```

需要 Visual Studio Build Tools 的 C++ 部分和 CMake，后者用来编译 `audiopus_sys` 自带的 Opus。CMake 4 要先设置环境变量 `CMAKE_POLICY_VERSION_MINIMUM=3.5`。解码用系统的 Media Foundation，Windows 的 N 版和服务器版要先安装这个组件。

与 macOS 不同的地方：

| 项目 | Windows |
| --- | --- |
| Android 画面的本机通道 | 命名管道，只给当前用户，见 [door.rs](../crates/mirror-helper/src/door.rs) |
| 每台手机一把的锁 | `%LOCALAPPDATA%\AgentMobile\locks` |
| 登录文件 | `%USERPROFILE%\.sky4iphone\auth.json`，权限沿用用户目录的。别的程序正在读它时，保存会重试半秒 |
| 外部 agent 交来的文件路径 | 打开后核对真实位置，经过链接的一律拒绝，见 [folder_windows.rs](../crates/mirror-input/src/android_apps/folder_windows.rs) |
| 读 `.ipa` | 自己解压，见 [ipa_windows.rs](../crates/mirror-input/src/iphone_apps/ipa_windows.rs)。系统的 `tar.exe` 会跳过系统语言写不出来的文件名，例如英文 Windows 上的中文 App 名 |
| 停止 helper | 只有关闭 stdin 和 Ctrl+C，没有 SIGTERM |

假的 Android 手机要用本机的 shell，所以 `android_apps` 的那组测试只在 Unix 上运行。

## CI

| 工作流 | 内容 |
| --- | --- |
| `ci.yml` | 只能手动触发，以节省额度。平时在本机执行 `make lint test app`。在 macOS 15 和 26 上运行 lint、全部测试并打包，上传 macOS 15 上编译的 ad-hoc 签名应用。在 Windows 上只检查 helper 和解码库。用 `system` 选其中一个系统 |
| `release.yml` | 打标签时编译 `agent-mobile` 命令行工具，作为工作流产物上传，不会创建 GitHub Release。`release_contract.rs` 会检查它的内容 |

### Windows 真机验证程序

在 x64 Windows 上装好 Apple 设备，解锁、信任并一次只接一部 iPhone。需要手机已开启开发者模式，并已挂载匹配的开发者磁盘镜像。程序不会自动安装镜像。运行 `cargo build --locked --release -p mirror-picture --bin iphone-test`，或下载分支构建的 `iphone-test-win-x64`，解压后双击 EXE。

先用 4 检查连接。iOS 27 用 1 请求 D3D11 解码，在任务管理器观察 Video Decode，再用 2 对比 CPU。控制台时间仅含解码和画面读回。iOS 18 用 3，在空白窗口按手机屏幕相对位置点击或拖动，观察手机。模式 3 没有画面。先在竖屏的设置列表测试，看到触控已连接后再操作。没有自动滑动，也不保存画面。预览最多半小时。用 Esc 或关闭预览窗口结束，等控制台提示退出再拔线。强退可能导致手机相机黑屏，若未恢复请重启手机。

#### v8.1 本地挂载 iOS 18 开发者镜像

Windows 访问不了 GitHub 时，可在其他电脑上准备与模式 13 相同的个性化镜像。将同一版本的 `BuildManifest.plist`、`Image.dmg.trustcache`、`Image.dmg` 放入同一个目录。版本为 `ddi-27C47.1/PersonalizedImages/Xcode_iOS_DDI_Personalized`，程序按固定长度和 SHA-256 校验三个文件，校验失败即停止。镜像不随程序分发。

在 PowerShell 中使用解压后的程序文件名。第一条仅校验，不需要手机。第二条也会校验，确认输入 `MOUNT` 后仅用手机已有的签名挂载。

```powershell
.\iphone-test-v8.1.exe --check-ddi .\AgentMobile-DDI-27C47
.\iphone-test-v8.1.exe --mount-ddi .\AgentMobile-DDI-27C47
```

未取得缓存签名且允许电脑向苹果请求设备签名时，给第二条命令追加 `--allow-apple`。本地挂载不访问 GitHub，也不更改 Windows 驱动。完成后运行模式 4 检查三个服务，再用模式 3 测试触控。手机重启后可能需要重新挂载。

#### USB v3 的 iOS 18 实验模式

只接一部已信任且解锁的 iPhone。模式 4 增加 Instruments 服务检查，找到服务只说明可以尝试连接。模式 5 经 USB 开发者隧道持续请求截图，Windows Imaging Component 在内存中解码，复用原有鼠标反控。不保存图片，不安装额外 USB 驱动，不切换 USB 配置。每次只请求一张，最短间隔 50 毫秒。控制台从首帧之后统计采集和解码的平均帧率，实际刷新受手机截图、传输和解码影响。这里没有 QuickTime 视频流或音频。

先在竖屏设置列表查看首帧和颜色，等待触控连接，按住拖动再松开，静置一分钟后再次滚动。按 Esc 关闭，重新打开再测。记录采集帧率、画面与手机的一致性、触控是否可用。若报错，记录出错阶段即可，无需上传手机画面。模式 3 仍可单独测触控。

#### USB v4 的 QuickTime 视频实验

1. 关闭其他采集软件，结束同步、备份和 USB 共享网络。只接一部解锁且信任电脑的 iPhone。先用 **6** 检查。此操作读取设备及 WinUSB 描述符，不切换 USB、不修改驱动。不输出序列号。
2. 仅支持与当前手机父节点匹配的 `USB\VID_05AC&PID_12A8&MI_02`。如果没有该节点，保留现状，继续用 5。若显示网络驱动或 unknown，请先确认设备管理器中该子接口的硬件 ID 和当前驱动。公司电脑请由 IT 评估能否为此接口部署经批准的 WinUSB 驱动包并注册 DeviceInterfaceGUIDs。绑定 WinUSB 会影响 USB 网络共享，也可能影响其他硬件 ID 相同的手机。应先记录原驱动和回退办法，需恢复网络时仅将此接口回退到原驱动。不要替换整机、MI_00 或 MI_01，不要禁用签名检查。EXE 不安装驱动、证书或过滤器。
3. 看到 “MI_02 accessible” 后才试 **7**。该操作会短暂断开再重新识别 iPhone，手机声音可能暂时静音。程序等待同一部手机和 FF/2A 视频接口，发现一对批量端点，握手并持续请求 H.264，丢弃音频。用 CPU 解码，控制窗口复用 HID。只在内存处理。若返回其他编码或 15 秒内无视频包则报告错误，不静默改用截图。
4. 在竖屏设置页面确认首帧、颜色和方向。连续滚动、按住往返拖动、静置一分钟后再拖动。观察每 120 个视频包统计的平均采集速率和解码时间，二者都不是端到端延迟。用 Esc 或关闭预览结束，等待 USB 恢复提示，检查 Apple 设备重新识别、手机相机和声音恢复，再试第二次。异常退出或恢复超时请重新插拔。恢复 USB 模式不会撤销之前的驱动绑定。

模式 5 为连续截图，独立于 QuickTime 路径。自动化测试使用合成数据，真机结果待用户验证。

#### USB v5

模式 5 在解码当前图片时允许发出下一次截图请求，最多同时有一个请求和一个解码任务。保留 50 毫秒请求间隔下限。每十帧打印累计平均帧率和该帧请求、解码耗时。请求包含手机截图和回传，解码包含 Windows 线程调度，两项都不含窗口绘制，不能用帧间隔推断端到端延迟。

模式 6 额外列出当前 Apple USB 设备的产品编号、接口编号、驱动服务和父设备匹配结果。只读检查，不打印序列号。只有目标子接口和父设备都匹配时才继续检查 WinUSB。

#### USB v6 在缺少 MI_02 时尝试 QuickTime

本节取代 v4 中要求预先安装 MI_02 的步骤。先保留现有 Apple 驱动，无需开启个人热点。实验只支持已信任、已解锁且父设备为 VID_05AC、PID_12A8 的单部 iPhone。不要在同步、备份或系统更新途中测试。

1. 运行 **6**。只读检查父设备和当前驱动，尝试通过 USB 集线器读取当前配置编号和所有配置中的默认接口。找不到对应的集线器或权限不足时仍会尝试 WinUSB。此步骤不发送模式切换命令。
2. 即使出现 MI_02 unavailable，若最后显示 Control ready，仍可重开程序选择 **7**。控制请求优先走可用的 MI_02，找不到时尝试同一部手机的 MI_01（WinUSB，FF/FE/02）。若打开失败，记录报错和 Windows 错误码。不要卸载苹果驱动或终止苹果进程。
3. 模式 7 会临时断开 USB，声音可能暂时转到电脑。重连后只使用父设备匹配的独立 MI_02 或 MI_01 的 WinUSB 关联接口。只允许在接口号至少为 2、类型为 FF/2A 且具有双向批量端点时读写视频数据。程序不会用 USBMux 端点收发视频或重置其管道。
4. 12 秒内无法打开视频接口时，再读一次配置并尝试恢复。若没有恢复，退出后拔插数据线。恢复后用模式 4 验证信任与开发者隧道。出画时验证连续滑动、静置一分钟再操作、关闭后再次连接和相机恢复。只反馈阶段、配置编号、接口、错误码和帧率，避免提供序列号或手机画面。

| 切换后观察 | 含义 |
| --- | --- |
| No FF/2A advertised | 当前读取的配置里无默认视频接口，需结合切换错误和重连情况分析 |
| FF/2A not selected | 手机提供视频配置，Windows 选择了其他配置 |
| FF/2A selected 但打不开 | 需检查该接口驱动、注册路径、所属的 WinUSB 接口组和占用情况 |
| Hub check unavailable | 配置未知，不能推断手机不支持 |
| H.264 First packet | 已收到视频数据，另需核对窗口出画与触控 |

##### 社区实现与系统限制

- [quicktime_video_hack 协议记录](https://github.com/danielpaulus/quicktime_video_hack/blob/main/doc/technical_documentation.md) 和 [iPhoneMirror 协议记录](https://github.com/PainnIrene/iPhoneMirror/blob/main/docs/PROTOCOL.md) 将设备级切换、重新枚举、选择配置和读取视频分开。接口号可能复用，FF/FD 不能作为视频判据。v6 沿用原有 0x40/0x52 请求。
- [DeviceShell](https://github.com/doplerer/DeviceShell/blob/main/docs/iphone.md) 使用独立 WinUSB 接口，启动视频后再连触控。[微软 WinUSB 文档](https://learn.microsoft.com/en-us/windows/win32/api/winusb/nf-winusb-winusb_controltransfer) 支持通过初始化句柄向设备发控制请求。借用现有 MI_01 是本项目待验证的实验，苹果进程可能占用它。共享打开标志不能保证成功。
- [微软复合设备文档](https://learn.microsoft.com/en-us/windows-hardware/drivers/usbcon/selecting-the-configuration-for-a-multiple-interface--composite--usb-d) 说明 usbccgp 负责选择配置，单个子接口驱动不能重选整机配置。WinUSB 关联接口也只能访问属于同一功能的接口。程序不会写注册表强行改配置。
- [USBMirror](https://github.com/elghifari/USBMirror) 采用父设备过滤驱动。这个方案涉及管理员授权、驱动签名、与 Apple 驱动共存和卸载回退，需独立评估。v6 不附带或安装驱动、证书或第三方运行库。社区设备上的成功案例不能替代本机验证。

#### USB v7 父设备过滤驱动实验

模式 9 仅检查受信手机的 usbccgp 父节点 UpperFilters、系统驱动目录中的 libusb0.sys 和程序同目录的 libusb0.dll。三个条件分别打印。文件校验针对 [libusb-win32 1.4.0.2 官方二进制包](https://github.com/mcuee/libusb-win32/releases/tag/release_1.4.0.2) 的 bin/amd64。scripts/check-iphone-filter.ps1 使用 -Archive 接收官方 ZIP 路径，只在临时目录核对文件和 Authenticode。签名检查不等于 Windows 内核会允许加载，也不能证明已运行的驱动就是磁盘上的文件。

模式 10 只供已单独批准并部署此过滤驱动的测试机使用。要求单独连接已信任的手机。核对当前句柄的设备身份，通过父设备请求切换，重新定位同一台手机，查找带 USBMux 和 FF/2A 双向批量端点的配置，按描述符选配置并只占用视频接口。退出时尝试释放接口、关闭视频模式并恢复原配置，若失败按提示拔插。若 Apple USBMux 暂时不可用，允许仅预览。未实现额外的 USBMux 服务。测试期间勿备份、同步、升级或使用 USB 共享上网。

未提供自动安装器。部署前须评估内核签名策略、已存在的服务和过滤驱动、单个父设备的过滤器顺序及回退。服务是系统级的。不要覆盖其他应用使用的驱动、设置类级过滤器、替换整个 USB 驱动或降低 Windows 安全设置。没有单独确认时仅运行模式 9 或继续使用模式 5。

#### 独立的 Windows x64 过滤驱动管理器

仅限明确同意并有管理员授权的单机测试。管理器和测试程序分别构建。公开构建产物不含第三方驱动。管理器使用时需将官方指定 x64 版 libusb0.sys、libusb0.dll 和 iphone-test.exe 放在同一目录。先退出备份、同步、升级和采集。普通权限运行 FilterManager.exe install，模式 4 核对单部受信 iOS 18 手机，随后请求系统授权。检测到已有相关服务、驱动文件、父设备上层过滤器或 USB 依赖时停止。Windows 文件信任和固定哈希均须通过。系统安全设置不变。

仅对目标实例使用 SetupAPI 添加上层过滤器，保留下层 AppleLowerFilter，按需注册内核服务，重启目标设备。安装记录含设备实例 ID，仅存于本机 HKLM 下的 SOFTWARE\\AgentMobile\\QuickTimeFilterV1，不要分享或提交。回退入口为 FilterManager.exe rollback。只清理本次记录且未被替换的服务和文件。如果其他设备已有依赖或驱动仍在运行则保留它们。若明确提示驱动仍在用，重启后再运行回退。不要手动删除在用的驱动文件。验证模式 4 和 5。

Windows CI 仅运行合成输入和文件哈希、签名校验，不执行安装、回退或真机操作。签名校验通过不能保证目标电脑驱动加载成功。管理器和测试程序自身未做代码签名。

## 构建 Windows iPhone 桌面应用

参阅 [Windows 窗口、选路和恢复](windows-iphone.md)。在带 .NET Framework 4.8、Windows SDK 和 Media Foundation 的 Windows x64 构建环境执行以下命令。完整环境变量见 [Windows 工作流](../.github/workflows/iphone-test.yml)。

```powershell
cargo build --locked --release -p mirror-picture --bin iphone-test
./windows/build.ps1 -Worker target/release/iphone-test.exe -Smoke
```

产出为 `dist/AgentMobile`。打包时先核对 CI 工件的摘要和提交。准备 `usb` 目录，放入已通过 `scripts/check-iphone-filter.ps1` 检查的 [libusb-win32 1.4.0.2](https://github.com/mcuee/libusb-win32/releases/tag/release_1.4.0.2) 的 `bin/amd64/libusb0.sys` 和 `libusb0.dll`，以及 [对应源码压缩包](https://github.com/mcuee/libusb-win32/archive/refs/tags/release_1.4.0.2.zip)，后者保存为 `usb/source/libusb-win32-1.4.0.2-source.zip`。

```sh
python3 windows/package.py dist/AgentMobile usb dist/AgentMobile-Win11-x64.zip
```

打包器核对 PE 类型、应用内嵌的工作进程哈希、两个驱动组件和源码压缩包的固定哈希。只收录指定文件，从源码包提取许可，生成 SHA256.txt。目标文件已存在时停止。苹果镜像和旧版命令行安装程序不打包。
