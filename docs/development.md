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

诊断日志写到 stderr，级别由 `RUST_LOG` 控制。`idevice` 的 debug 日志包含配对信息，默认压在 `warn`，不要把打开后的日志贴到公开的地方。

## 修改协议

1. 改 [protocol.rs](../crates/mirror-helper/src/protocol.rs) 和 [Protocol.swift](../app/Sources/MirrorKit/Protocol.swift)。
2. 在 [protocol-samples.jsonl](protocol-samples.jsonl) 增加样例，两边的测试都会读取它。
3. 更新 [protocol.md](protocol.md)。字段只增不改，破坏兼容时提升 `PROTOCOL`。

## 打包

`make app` 调用 `scripts/build-app.sh`：

1. 编译 helper 和应用。最低系统版本固定为 macOS 15。
2. 在 `dist/.staging` 组装。helper 在 `Contents/Helpers`，资源包在 `Contents/Resources`。
3. 去掉符号，先签 helper，再签应用。
4. 检查签名、动态库和路径，最后才替换 `dist/AgentMobile.app`。任何一步失败，旧的应用都保持不变。

第 4 步会拒绝三种产物：链接了 `/opt/homebrew` 或 `/usr/local` 的，包含编译者目录路径的，以及架构不对的。

### 在 Apple Silicon 上打 Intel 包

```bash
brew install cmake
rustup target add x86_64-apple-darwin
make app-intel      # 产物在 dist/x86_64/AgentMobile.app，不影响 dist/AgentMobile.app
```

Homebrew 的 `opus` 只有本机架构，所以这时用 CMake 编译 `audiopus_sys` 自带的源码。最后一步会启动一次 helper，需要 Rosetta。在 Intel Mac 上直接用 `make app`，不需要这些。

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

## CI

| 工作流 | 内容 |
| --- | --- |
| `ci.yml` | 只能手动触发，以节省额度。平时在本机执行 `make lint test app`。在 macOS 15 和 26 上运行 lint、全部测试并打包，上传 macOS 15 上编译的 ad-hoc 签名应用 |
| `release.yml` | 打标签时编译 `agent-mobile` 命令行工具，作为工作流产物上传，不会创建 GitHub Release。`release_contract.rs` 会检查它的内容 |
