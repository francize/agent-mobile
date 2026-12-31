# iPhone 上的 Runner

[返回 README](../README.zh-CN.md)

外部 agent（见 [mcp.md](mcp.md)）要读 iPhone 的控件和输入文字，手机上必须装有 Runner。它是一个 XCTest 程序，源码在 [ios/AgentMobileRunner](../ios/AgentMobileRunner)。只投屏、只用鼠标或 Skydive 时不需要它。

iOS 只运行签过名的程序，所以要用你自己的 Apple 账号编译一次。应用不会替你签名、安装或更新它。

## 要求

| 项目 | 要求 |
| --- | --- |
| Mac | 完整的 Xcode 和它的 iOS 平台。只有 Command Line Tools 不够 |
| 账号 | 任意 Apple 账号。**免费账号的签名 7 天后失效**，要重新编译和安装。付费开发者账号的签名有效一年 |
| iPhone | 已信任这台 Mac，并打开设置 → 隐私与安全性 → 开发者模式 |

## 编译和安装

1. 打开 Xcode → 设置 → Accounts，登录你的账号，记下团队的 Team ID。个人团队的 Team ID 也写在钥匙串里 Apple Development 证书的“组织单位”一栏。
2. 第一次使用这台手机时，用数据线连上它，在 Xcode → Window → Devices and Simulators 里等它准备好。免费账号只能给登记过的手机签名。
3. 在仓库根目录编译。前缀换成你自己的，例如反写的域名。默认的前缀已经属于别的账号，用它签名会失败：

   ```bash
   export AGENT_MOBILE_IOS_BUNDLE_ID_PREFIX=com.example.myname
   export AGENT_MOBILE_IOS_TEAM_ID=你的TeamID
   cargo run --locked -p agent-mobile-cli -- ios runner build
   ```

   有多个 Xcode 时，再用 `DEVELOPER_DIR` 指定装了 iOS 平台的那个。加 `--dry-run` 只看要执行的命令。
4. 解锁手机，安装编译出来的程序。它旁边的 `AgentMobileRunner.app` 会一起装上，两个都要有：

   ```bash
   cargo run --locked -p agent-mobile-cli -- ios runner install \
     target/ios-runner/Build/Products/Debug-iphoneos/AgentMobileRunnerUITests-Runner.app
   ```

5. 在手机上打开设置 → 通用 → VPN 与设备管理，信任你的账号。
6. 打开设置 → 开发者 → Enable UI Automation。

不用在手机上点开它。应用会认出用任何前缀签名的 Runner，不需要知道你的前缀。手机上有几个时，用版本够新、签名没过期的那个，所以旧的不删也行。agent 不能停止、卸载或替换它，不管是用哪个前缀签名的。

也可以用 Sideloadly 这类工具，把编译出来的两个 App 重新签名再装上。免费账号下它会在标识后面加上团队号，应用同样认得，但两个 App 必须用同一个账号签名。

## 运行时

- agent 第一次使用手机时，应用才启动 Runner，断开时结束它。启动要 1 到 7 秒，在后台进行，第一个调用等到它为止。
- 退出应用时，helper 最多留 1.5 秒给它结束。估计够用，正在启动时可能不够，那时 Runner 会留在手机上，它不做任何事，下一次启动会先结束它。这段时间没有在真机上量过。
- Runner 启动时会到前台，随后切回原来的 App。认不出原来是哪个 App 时回到主屏幕。
- 上一次留在手机上的 Runner 会先被结束。结束不了时会报错，在 App 切换器里关掉它，或重启手机。
- 输入文字前，Runner 自己再看一次屏幕：键盘必须在指定的输入框里，否则什么也不输入。
- 文字每次输入 20 个字符。每段之前再看一次：还有没有人在等结果，键盘是否还在同一个框里。人接管或取消之后，或者键盘离开了那个框，就不再输入。正在输入的那一段停不下来，在 iPhone 14 Plus 上约 1 秒；这时人刚好点了别的框，这一段剩下的字可能落在那里。
- XCTest 平时在每次输入的前后都等 App 完全静止，最多各等 60 秒。选中的文字、视频和动画会让它一直等，在真机上输入 5 个字用了 122 秒。Runner 用 XCTest 自己的选项跳过这两次等待（不是公开接口，没有时照旧等待），改为自己读屏，看字到了没有。转屏之后也有这样一次等待，在 Safari 里等满了 60 秒，Runner 同样跳过它，自己看画面转过来没有。
- 20 个字约 1.4 秒，其中约 0.5 秒是手机准备打字，4 个字也要约 1 秒。`com.apple.xctest.iOSMaximumTypingFrequency` 调到 120 和 240 都没有变快。换行和制表符会赶在同一段里前面的字之前到达，所以换行只放在一段的开头，制表符自己算一段，并且先等前面的字出现。
- 是不是同一个框，看 App、它在所有输入框里排第几、标识、名字和占位提示。有的 App 在框空着时把提示也写进名字，这不算换了框。框里原来的字和刚输入的字都不见了也会停：可能换到了另一页上名字相同的框，也可能是 App 按回车把它发出去了。同一个 App 换了一页，新框的这几样又都一样时，有两种情况分不出来：新框里的字开头相同；或者换页时框还空着，也就是刚清空，或正在输入第一段。没有名字的框刚清空时，换到有名字的空框也分不出来。
- 单行框不接受制表符，和换行一样整段拒绝，因为网页里它会跳到下一个框。多行框里，每输完一个制表符就先看键盘还在不在。
- 输入之后读回框里的字。App 报得晚时最多再等 0.8 秒，之后以读到的为准。清空也这样等。
- 读屏时 XCTest 只给框里前 512 个字。Runner 让它补读全文，否则会把后面的字当成没有输入进去。
- 没有要求清空时先按 ⌘↓ 把光标移到末尾，因为点框时光标落在手指的位置。清空先按 ⌘A 再删除，删除要当作文字输入：当作按键在网页里不起作用。
- 每位一个框的验证码，一次输入几个字会丢字，因为换框要一点时间。这种框逐格输入，每格最多等 0.8 秒让键盘跳到下一格。
- 内容正好和占位提示一样的框，读屏分不出它是空的还是有字，`observe` 当作空框。要求清空时先全选，再让新的字盖住它，不按删除键：验证码每位一个框时，在空框里按删除会退回上一个框。只清空、不输入时仍按删除键。输入的字正好和提示一样时，算输入成功。
- 按回车时，刚输入过字的框可能已经没有写在名字里的提示。它还排在原来的位置、键盘在里面、里面有字，就仍算同一个框。
- 输入或按回车之前读不出屏幕时，再读一次，还读不出来就拒绝，说明什么也没有发生。
- **iOS 自己弹出的询问**，例如权限询问，在 iOS 27.3 上读得到：弹窗在时，桌面程序算前台，读到的是弹窗，读不到它盖住的 App。更早的版本没有试过，也许只读得到被盖住的 App，而读屏结果仍写着已读全。App 没有反应时，让 agent 看截图（`observe` 带 `image: true`）。
- iOS 报的键盘范围不包括最下面一条（地球键和听写键）。读屏时把键盘延到屏幕底边，不然那一条会被当成页面，滚动的手指就会落在按键上。
- Runner 看屏幕左上方那一点属于哪个程序，来认前台的 App。通知横幅属于系统，会盖住这一点，所以那里是系统时再看左边缘偏上的一点：是 App 就读 App，不是才算主屏幕。iOS 27.3 上试过：竖屏横幅盖住顶部时，读到的一直是前台 App。投屏期间 iOS 默认不弹横幅（“设置 › 通知 › 屏幕共享”），所以平时很少遇到。
- 读一次屏最多等 10 秒。很长的网页可能更久，那时得到 `APP_NOT_RESPONDING`，不一定是 App 卡死了。真实的长网页要多久没有量过。
- 动作之后反复读屏，连着两次一样才算停下，最多等 2 秒。如果读到的还是动作之前的样子，或者只有文字变了（可能是时钟或会动的省略号），就要等到一次在 0.8 秒之后才开始的读屏，因为效果可能来得晚，而读到的是读屏开始那一刻的画面。动作没有效果，或者只改了文字时，因此要 1 秒多。读一次就很慢的画面会等到第二次读完。手里还只有动作之前的画面时最多等 5 秒：动作让 App 崩溃时，iOS 会把正在进行的读屏卡住约 3 秒再报错，之后才读得到桌面。到时间还没有这样一次读屏时，结果是“不知道有没有效果”（`UNKNOWN_OUTCOME`），不会说没有变化。自己出现又消失的控件（例如闪烁的标志）例外：它会被当作效果，读屏可能因此结束得太早，漏掉 0.4 秒之后才来的效果。
- 转屏时如果 App 不跟着转，手机的方向会恢复成 App 显示的样子，不影响下一个 App。
- 同一时间只有一个程序能用它。命令行工具正在用这台手机时，应用会说手机被占用。

## 三种错误

| 代码 | 意思 | 怎么办 |
| --- | --- | --- |
| `RUNNER_REQUIRED` | 手机上没有 Runner，或两个程序只装了一个 | 按上面的步骤编译和安装 |
| `RUNNER_OUTDATED` | 装着的 Runner 比应用需要的旧 | 更新仓库，重新编译和安装，不用先删除旧的 |
| `RUNNER_FAILED` | 装了，但起不来。错误里带着原因 | 见下表 |

`RUNNER_FAILED` 常见的原因：

| 错误里说 | 怎么办 |
| --- | --- |
| `its signature ended on …` | 签名到期，免费账号每 7 天一次。重新编译和安装 |
| `iOS does not accept its signature` | 还没有信任你的账号，见第 5 步。信任过就是签名失效了，重新编译和安装 |
| `Developer Mode is disabled` | 打开开发者模式，手机会重启 |
| `the iPhone is locked` | 解锁后再试 |
| `Enable UI Automation` | 见第 6 步 |
| `it did not answer within 15 seconds` | 重新插拔数据线后再试，还不行就重启手机 |

想自己检查时运行下面的命令，它不启动 Runner，会列出配对、开发者模式、安装情况和签名到期时间。它只看你设置的前缀，所以先像第 3 步那样设好：

```bash
cargo run --locked -p agent-mobile-cli -- ios doctor
```

## 修改 Runner

应用需要 Runner 有新的能力时，或者旧的 Runner 会做错事而应用发现不了时，把版本号加一。现在是第 3 版：更旧的在人接管之后仍会把整段文字输完，可能输进人刚点的框里。三处必须相同，`ios_runner_project_contract.rs` 会检查：

- [RunnerVersion.swift](../ios/AgentMobileRunner/AgentMobileRunnerUITests/RunnerVersion.swift) 的 `number`，由运行中的 Runner 报告
- 工程的 `CURRENT_PROJECT_VERSION`，启动之前就能从手机上读到
- [ios_session.rs](../crates/agent-mobile-core/src/device/ios_session.rs) 的 `RUNNER_VERSION`，应用需要的最低版本

命令行工具用的旧路由保持原样。外部 agent 另有 `/runner/hello`、`/runner/bringBack`、`/runner/setOrientation`、`/runner/enterText` 和 `/runner/submit`。最后两个由 `RunnerServer` 直接交给 `AgentRoutes`，因为只有它知道对方是否还连着。后三个的逻辑在 [AgentRoutes.swift](../ios/AgentMobileRunner/AgentMobileRunnerUITests/AgentRoutes.swift)，它不依赖 UIKit，`ios_control_tree.rs` 在 Mac 上用假手机测试它。

不接手机也能检查类型：

```bash
xcodebuild -project ios/AgentMobileRunner/AgentMobileRunner.xcodeproj \
  -scheme AgentMobileRunnerUITests -destination generic/platform=iOS \
  -derivedDataPath target/ios-runner CODE_SIGNING_ALLOWED=NO build-for-testing
```
