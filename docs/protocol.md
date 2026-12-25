# 应用与 helper 的协议（v1）

`AgentMobile.app` 启动 `mirror-helper` 子进程，用 stdin/stdout 通信。每行一个 JSON 对象，字段 `t` 是类型。stderr 只放诊断日志，不含画面、剪贴板、UDID 和凭据。

权威类型定义在 [protocol.rs](../crates/mirror-helper/src/protocol.rs)，Swift 镜像在 [Protocol.swift](../app/Sources/MirrorKit/Protocol.swift)。两边由同一组样例 [protocol-samples.jsonl](protocol-samples.jsonl) 测试约束。

## 规则

1. helper 第一行是 `hello`。`protocol` 不等于 1 时应用停止并提示重新安装。
2. 未知 `t` 双方都忽略并记日志。字段只增不改。
3. `{"t":"video","ts":…,"key":…,"len":N}` 换行后紧跟 N 个原始字节，再接下一行 JSON。N 上限 16 MiB。这是唯一带二进制的消息。
4. helper 读 stdin 的任务从不等待设备或网络。视频队列满时丢帧并要求关键帧，触控不排在视频后面等待。
5. stdin 关闭即退出：抬起所有触点和按键，结束会话。应用崩溃时手指不会粘在屏幕上。
6. 坐标是可见画面的 0 到 1，左上为原点，跟随画面当前方向。helper 负责换算到面板坐标。

## 顺序

开始采集会让 iPhone 从 USB 掉线约半秒，之前打开的通道全部失效。因此应用先采集，收到首帧后才发 `geometry` 和 `connect`。停止时先 `disconnect`，再停采集。

```text
应用  启动采集 ─ 首帧 ─ geometry ─ connect ────────── touch… ─ disconnect ─ 停止采集
helper hello ─ devices ─────────── control connecting ─ control ready
```

## 触控

`touch` 的 `down`、`up`、`cancel` 必达且保序。积压时同一触点的 `move` 只保留最新一个。人的 `down`、`button`、`text` 和修饰键以外的 `key` 随时抢占 agent：先抬起 agent 的手指，再执行人的输入，并发出 `skydive.session paused`。

## 准备 iPhone

两条命令都只在用户点击后发送，各用一个同名事件回答，带 `udid`。没有 `error` 就是成功。执行期间 helper 照常处理其他消息。

- `image.install` 把 `dir` 里的开发者磁盘镜像装到 iPhone。`dir` 的结构与 Xcode 的 `Restore` 目录相同。`replace` 为真时先卸下旧的。成功表示触控服务已经出现，应用随后重新 `connect`。
- `developer_mode.reveal` 让 iPhone 的“设置”显示“开发者模式”，不会打开它。

`error` 是 `signing`（没有拿到 Apple 的签名）、`locked`、`device_gone` 或 `other`。

## Android 的画面

iPhone 的画面由应用自己采集，Android 的画面由 helper 从手机取来。应用发 `screen.start`，helper 用 `screen` 事件回答：

| `state` | 含义 |
| --- | --- |
| `connecting` | 正在启动手机端程序，断线后也会回到这里 |
| `ready` | `socket` 是一个只有当前用户能访问的 Unix socket，应用连上后读取画面 |
| `unavailable` | 起不来，`reason` 与 `control` 的相同。不会自动重试 |
| `closed` | 回答 `screen.stop` |

socket 里每个包是 `u32 长度、u8 类型 1、u8 事件、u32 序号、内容`，小端，长度从类型算起。事件 2 是尺寸和转向编号，事件 3 是一帧 Annex-B H.264，第一帧必为关键帧。应用可以断开重连，每次都从关键帧开始。画面不走 stdout，读得慢只会丢画面，不会拖住其他消息。

首帧之后的顺序与 iPhone 相同，只是用 `screen.geometry` 代替 `geometry`，多带一个 `turn`。每次转向都要发，转 180 度时尺寸不变也要发。先显示新方向的首帧，再发新编号：两者之间的触控带着旧编号，手机会拒绝，不会点错位置。`screen.stop` 总会收到 `closed`，在那之前收到的 `screen` 都属于上一台手机。手机端程序正在重启时，`connect` 的回答是 `closed`，画面回来后再连。AI 会话期间应用不发 `video`，手机自己编码。

`paste.refused` 表示手机没有接受人粘贴的文字。`button` 的 `back` 只对 Android 有效。

## Skydive

`skydive.limits` 请求读取套餐额度，helper 用同名事件回答一次。`windows` 按时长从短到长排列，`used` 是已用百分比，`resets_at` 是 Unix 秒。`null` 表示没有读到，空数组表示账号没有这类限制。helper 从不主动读取，读取期间重复请求只回答一次，退出登录会取消。

`skydive.start` 之后应用开始送 `video`。会话状态依次为 `connecting`、`streaming`、`ready`。从 `streaming` 起画面离开这台 Mac，`ready` 起接受指令。`paused` 表示画面和麦克风都已停止上传，直到 `skydive.resume`、`skydive.text` 或 `skydive.mic on`。`skydive.halt` 只停动作，不停画面。

服务端没有转写、没有助手文字、没有语音起止信号，也不能取消一轮。`halt` 与 `pause` 的含义是本机拒绝后续动作，并如实回报为失败。
