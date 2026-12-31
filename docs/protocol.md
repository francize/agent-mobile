# 应用与 helper 的协议（v1）

`AgentMobile.app` 启动 `mirror-helper` 子进程，用 stdin/stdout 通信。每行一个 JSON 对象，字段 `t` 是类型。stderr 只放诊断日志，不含画面、剪贴板、UDID 和凭据。

权威类型定义在 [protocol.rs](../crates/mirror-helper/src/protocol.rs)，Swift 镜像在 [Protocol.swift](../app/Sources/MirrorKit/Protocol.swift)。两边由同一组样例 [protocol-samples.jsonl](protocol-samples.jsonl) 测试约束。

## 规则

1. helper 第一行是 `hello`。`protocol` 不等于 1 时应用停止并提示重新安装。
2. 未知 `t` 双方都忽略并记日志。字段只增不改。应用发的一行最长 1 MiB，更长的跳过。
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

`keyboard` 检查、安装或移除虚拟屏的微信输入组件，`action` 是 `check`、`install` 或 `remove`。后两个只在用户点击后发送。helper 用同名事件回答一次，带 `state` 或 `error`。`state` 是 `ready`、`missing`（可以安装）或 `unsupported`（没有安装，且这台手机或它的微信用不了）。`error` 的取值与准备 iPhone 相同。安装可能等手机上的人确认，最长 10 分钟，期间照常处理其他消息。装好后要重新打开虚拟屏才生效。

`paste.refused` 表示手机没有接受人粘贴的文字。`button` 的 `back` 只对 Android 有效。

## Skydive

`skydive.limits` 请求读取套餐额度，helper 用同名事件回答一次。`windows` 按时长从短到长排列，`used` 是已用百分比，`resets_at` 是 Unix 秒。`null` 表示没有读到，空数组表示账号没有这类限制。helper 从不主动读取，读取期间重复请求只回答一次，退出登录会取消。

`skydive.start` 之后应用开始送 `video`。会话状态依次为 `connecting`、`streaming`、`ready`。从 `streaming` 起画面离开这台 Mac，`ready` 起接受指令。`paused` 表示画面和麦克风都已停止上传，直到 `skydive.resume`、`skydive.text` 或 `skydive.mic on`。`skydive.halt` 只停动作，不停画面。

服务端没有转写、没有助手文字、没有语音起止信号，也不能取消一轮。`halt` 与 `pause` 的含义是本机拒绝后续动作，并如实回报为失败。

## 外部 agent

经 `agent-mobile mcp` 来的 agent 由应用授权，授权的规则和错误代码见 [mcp.md](mcp.md)。这里只有三条命令和三个事件，所有工具都走 `agent.call`。

| 消息 | 含义 |
| --- | --- |
| `agent.virtual` | Android 虚拟屏专用。带 `grant`、`level` 和当前可见的 `turn`，画面不匹配或正在切屏、运行 Skydive 时拒绝。 |
| `agent.start` | 从现在起可以用手机主屏，`level` 是 `view` 或 `act`。要等 `control ready` 之后再发。再发一次会换掉旧的授权 |
| `agent.stop` | 收回授权，抬起它的手指。不会再收到 `agent.revoked` |
| `agent.call` | 一个工具。每个调用恰好得到一个 `agent.result`，`id` 和 `grant` 原样带回 |
| `agent.revoked` | 授权作废。原因是人动了手机、打开了 Skydive、控制连接结束，或者 `agent.start` 时手机不可用 |
| `agent.touch` | 它的手指，供应用画出来。每次按下之后总会有 `up` 或 `cancel`。`grant` 是它所属的授权：取消一个调用会换新的授权，应用靠它认出上一个调用晚到的手指 |

- 调用按顺序一个一个做，各自在单独的任务里，不挡住其他命令。参数不对时，碰手机之前就拒绝。
- 整行超过 1 MiB、嵌套太深或有解析不了的数字时，只要 `id` 和 `grant` 还读得出，同样回答 `INVALID_ARGUMENT`。
- 人的输入随时优先，规则与 Skydive 相同，单独按修饰键不算。只读不操作的授权同样会被人的输入收回。手机上先抬起 agent 的手指，再执行人的输入。iPhone 分不出取消和抬起，所以还没移动开的手指先挪开约屏幕的 4% 再抬起，不会变成一次点按。应用依次收到 `agent.touch cancel`、`agent.revoked`，最后是进行中和排队的调用的 `HUMAN_TAKEOVER`。
- 旧授权的结果带着旧的 `grant` 发送，由应用丢弃。用旧编号调用得到 `HUMAN_TAKEOVER`。人点“继续”后，应用用新编号再发 `agent.start`。
- 手机同一时间只归一个：打开 Skydive 等于人接管，会收回外部 agent 的授权。从 `skydive.start` 到 `skydive.session closed`，`agent.start` 的回答是 `agent.revoked`，调用得到 `DEVICE_BUSY`。
- 控制连接结束时，已经碰过手机的动作得到 `UNKNOWN_OUTCOME`。还没碰的，以及只读屏和排队的调用，得到 `PHONE_NOT_READY`。
- 人一动手机，进行中的调用就只回答 `HUMAN_TAKEOVER`，即使它刚好读完：读到的内容和候选都不再给出去。
- `batch` 开始以后没有做完时，不管是谁结束的（取消除外），错误的 `data` 都有 `step`（做到第几步，从 1 数起）和 `steps`（共几步）。前面的步骤都做完了，这一步可能做了一部分。人接管时只有这两个数。其他情况下 `message` 还列出做完的步骤。如果其中有步骤要靠画面判断，`data` 里另有 `done`：每一项是 `{"sent":true,"changed":…,"uncovered":[…]}`，由应用比较画面后去掉，不交给 agent。控制连接结束时没有 `done`。
- 手机可能到过别人手里时，helper 忘掉给过 agent 的观察，旧的 `observation_id` 得到 `STALE_REF`：人动了手机（没有授权时动的，到下一次 `agent.start` 才算）、`agent.stop`、控制连接结束，以及带着 `{"handed_over":true}` 的 `rest`。最后一种是应用请人接手，或者画面断了而触控还在，人可能直接在手机上操作，helper 看不到。单纯的 `rest` 和换一个新授权不影响旧的观察。
- 读屏的一端从 `agent.start` 起在后台准备，早到的调用等它。`agent.stop`、控制连接结束、换手机和 helper 退出时关掉，`rest` 和人接管时只是休息，见 [mcp.md](mcp.md)。
- `{"tool":"cancel","args":{"id":N}}` 取消一个进行中或排队的调用，不看授权，马上回答 `{"cancelled":true}`，那个调用已经结束时是 `false`。被取消的调用先得到 `CANCELLED`，这个代码只出现在这里，因为 agent 已经不等回答了。它的手指抬起、没按完的按键取消之后，才开始下一个调用。

动手指和按键的工具如下，坐标是可见画面的 0 到 1：

| 工具 | 参数 |
| --- | --- |
| `tap_text` | `{"text":"蓝牙"}`，可以加 `role` 和 `same_row_as` |
| `tap`、`double_tap` | `{"at":目标}`。目标是 `"文字"`、`{"label":…,"role":…,"same_row_as":…}`、`{"id":…}`、`{"observation_id":…,"ref":"e5"}` 或 `{"observation_id":…,"x":0.5,"y":0.5}` |
| `long_press` | 同上，`hold_ms` 是整数，默认 800，最多 10000 |
| `swipe` | `{"from":目标,"to":目标}`。给了 `hold_ms` 就是拖拽：先停住这么久，再慢慢移动，停稳了才松手 |
| `draw` | `{"path":"M0 0 L9 9","view_box":[x,y,宽,高],"frame":[左,上,右,下]}`。`view_box` 的四角对准 `frame` 的四角，超出的部分留在边上 |
| `press` | `{"key":"home"}`，还有 `app_switcher`、`back`、`lock`、`volume_up`、`volume_down`。iPhone 没有 `back` |

它们的结果是同一种结构，见 [mcp.md](mcp.md)：动作之前读一次屏，之后等画面停下来再读一次，差异就是 `what`。目标全是坐标时，读不了屏也照样执行，由应用比较画面。

- `swipe` 的 `hit` 是起点。`lock` 之后画面可能是黑的，所以读不到也算成功，文字里写明屏幕已锁。
- 和这次动作之前更早的一次读屏相比就已经在变的，例如秒表，写在最后并注明 `which also changes by itself`，不算 `changed`。更早的那次是上一个动作之后或 `observe` 读到的，中间有人动过手机就不用它。
- 手机刚转过屏时，画面、控件和触点要等三者方向一致才算数，最多等 1 秒。等不到时得到 `PHONE_NOT_READY`，什么也没有点。Android 手机还会拒绝按旧画面发来的触点。

`draw` 的路径支持 M L H V C S Q T Z，绝对和相对都可以，每一段抬手再落下。它以每秒约 1.5 个屏幕宽度移动，每 16 毫秒发一个点，比这更密的细节会被略过。整幅最多 45 秒、20000 个点，太长时错误里会请 agent 分几次画。画之前读屏花了太久、已经来不及画完时得到 `TIMEOUT`，一笔也不画。`view_box` 和 `frame` 的比例不同时图形会拉伸，结果里会写明合适的 `view_box`。

### 安装和卸载

每次都要人同意，由应用去问，所以分成两步。这三个工具只在应用和 helper 之间使用，agent 看到的是 `install_app` 和 `uninstall_app`。

| 工具 | 参数 | 回答 |
| --- | --- | --- |
| `inspect_app` | `{"path":"…"}` 或 `{"name":"…"}`，问人之前调用，不改动手机 | `{"name","id","version"?,"replaces"}`，或者应该交给 agent 的错误，例如手机自带的 App 不能卸载。`replaces` 只对安装包有意义。名称和标识不隐藏 `secret` 的文字，因为要给人看，错误里照样隐藏 |
| `install_app` | `{"path":"…"}`，应用自己的私有副本，装上的就是人同意的那一份 | 与动作类工具相同 |
| `uninstall_app` | `{"id":"…"}`，只认标识，不认名称 | 同上 |

- `install_app` 和 `uninstall_app` 不排队，其他调用照常进行，可以同时有几个。
- 开始时要有效的、可操作的授权。开始之后授权结束也不会停，因为人同意的就是这一件事，而且他可能要点投屏画面在手机上确认，那算接管。结果带着开始时的 `grant`，应用不能按旧编号丢弃它。
- 结束它们的只有 `cancel`（`CANCELLED`）、控制连接结束（`UNKNOWN_OUTCOME`）和自己的时限（安装 10 分钟，`TIMEOUT`）。中途结束时，手机上还没回答的确认随之取消，但不一定来得及。
- `batch` 的一步不能是这两个，helper 会回答 `INVALID_ARGUMENT`，一步也不做。

## Android 虚拟屏扩展

协议 1 的 `hello.virtual_screen` 为真时才提供入口。缺省即不支持，原 `screen.start` 仍为主屏。新命令使用不同的名字，旧 helper 即使忽略未知字段，也不能把直达虚拟屏解释成开始投主屏。

- `screen.virtual` 带设备 `id`，沿用 `screen` 事件。手机端在开始编码前创建虚拟屏并检查显示器标志。创建失败或已绑定显示器的连接中断，终止本次连接。
- `screen.target` 带 `id`、已显示的 `turn` 和 `action`。可用动作是 `main`、`virtual`、`home`、`back`、`wallpaper`、`find:关键词`、`move`。另有桌面翻页 `next`、`previous` 和仅限本地手动编辑的 `write:文字`。切换前结束旧共享。除返回外，以新编号的第一帧作为确认，超时断开。返回只给目标显示器发 Back，结果由应用决定，退出最后的任务时回到桌面。关闭沿用断开和 `screen.stop`，不自动显示主屏。
- 两路编码共用原有 24 位 `turn`。低 18 位是本次连接内的画面代次。位 18 表示从虚拟屏回到主屏后需绑定按键和粘贴，位 19 表示有待人工处理的主屏应用冲突，位 20 只与位 23 一起表示可以借焦的微信窗口，位 21 为桌面，位 22 为虚拟屏，位 23 标记未确认焦点保护。虚拟屏中位 18 复用为应用仅可查看，应用内位 19 表示本次本地写入已读回核对。完整值参与比对。编码尺寸相同也要重新发格式和关键帧。连接断开后旧 socket 和代次失效。
- 手机端设备消息 21 的内容为 `turn:action`。主屏从虚拟屏切回后，只接受消息 22 的 `turn:keyCode`、23 的 `turn:text`，保留文本中的冒号。虚拟屏拒绝普通按键和粘贴。触摸按下仍校验编号，非零序号需要确认。AI 可以点按虚拟桌面和其中的任意应用。已按下的手指在原显示器取消。未指定 `virtualTurn` 的树读取只可用于主屏。
- 虚拟屏的 AI 画面编号必须与当前窗口已经显示的编号相同。用户接管、目标变化、隐藏或断开终止虚拟屏共享。MCP 复用原工具和会话，切屏撤销旧代次。虚拟屏用 `agent.virtual` 绑定 grant、level、turn，不新增弹窗。设备消息 25 校验导航动作和代次，26 是仅限虚拟屏的 MCP 按下，27 中断借焦。虚拟树请求带 `virtualTurn`，只读取对应显示器，拒绝主屏回退。桌面和应用共用同一套窗口、录制与 AI 画面来源。

- 虚拟应用中位 20 和 23 同时置位、位 18 和 21 清零时表示支持临时借焦的微信窗口。位 23 仍表示没有禁止抢占顶层焦点。窗口与 Skydive 必须显示同一代次。手机端消息 24 只接受 `turn:文字`，由 Skydive 文字动作触发。MCP 的 `type_text` 用消息 25 的 `turn:write:文字` 复用消息 24 的等待和写入校验，单行最多 256 个 UTF-16 码元。回执为 1 代表读回成功，0 或中断需核对，不得自动重发。手动输入仍等待最多 8 秒，使用 `screen.target` 的 `write:`，复用位 19 回执。两条路径都不发送按键或使用剪贴板。Skydive 选择发送按钮使用独立点按动作。
- 在该窗口，Skydive、MCP 的按下、写入及 MCP 返回在设备线程上最多等 20 秒，等待包含连续 750 ms 空闲。忙时手机用设备事件 28（序号 0，内容为十进制 turn）通知一次，helper 发 `screen.waiting`，字段 `turn` 为整数。该通知不结束请求。原请求继续使用原序号，接管、撤销、切屏或心跳失效中断等待。按下确认后才开始手势计时。主屏操作时限不变。
- 设备复核任务、标题及目标区域。微信右下角发送区只允许已写入并读回、画面稳定且未变的草稿。发送需单独请求，按下时消耗校验结果。收到拒绝、取消或超时后先重新观察，不能由控制层重放。
