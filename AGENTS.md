# 协作须知

## 阅读顺序

1. [README.zh-CN.md](README.zh-CN.md)：产品和要求。隐私边界见 [docs/privacy.md](docs/privacy.md)。
2. [docs/architecture.md](docs/architecture.md)：两个进程、画面和触控的路径、失败时的表现。
3. [docs/protocol.md](docs/protocol.md)：应用与 helper 的协议。
4. 改界面前读 [docs/design.md](docs/design.md)，改构建或测试前读 [docs/development.md](docs/development.md)。

## 命令

```bash
make doctor   # 缺什么工具，怎么装
make app      # 打包并签名
make demo     # 模拟的 iPhone，不接触真机
make test     # Rust 与 Swift 测试，Swift 部分需要 Xcode
make lint     # 提交前必须通过
```

## 硬性规则

- 仓库是公开的。不提交 UDID、设备名、邮箱、个人目录路径、凭据、手机画面和设备日志。例外是 `docs/media/` 里的演示动图，它们已在官网公开。测试只用明显虚构的标识。
- 不加入没有再分发授权的二进制。Android 设备端只能来自 `android/` 的源码，旧的预编译驱动不得进入本仓库及其历史，原因见 [docs/android.md](docs/android.md)。
- 不复制 pymobiledevice3 的代码，它是 GPL。可以引用协议事实，也可以让用户把它当外部工具运行。
- 自动化测试只用模拟设备。操作真机、登录和真实 Skydive 会话由人执行，结果写入 [docs/verification.md](docs/verification.md)。
- 只有用户点击后，应用才安装或替换开发者磁盘镜像。镜像不进仓库和安装包。应用不自动开启开发者模式，不在用户没有点击时弹出信任对话框。
- 不读取、不打印 `~/.sky4iphone/auth.json` 的内容。
- 协议改动必须同时改 `protocol.rs`、`Protocol.swift` 和 `protocol-samples.jsonl`。

## 约定

- 代码和注释用英文，文档用中文，README 有英文（`README.md`）、中文和日文三份，一起改。
- 每个外部等待都有超时。错误保持类型直到界面。
- 界面文字同时提供 en 与 zh-Hans。
