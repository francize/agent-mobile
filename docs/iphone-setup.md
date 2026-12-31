# 第一次连接 iPhone（iOS 18 到 26）

[返回 README](../README.zh-CN.md)

只看画面，做完第 1 到 3 步就行。要在 Mac 上点击和滑动，还要做第 4、5 步。

图里是应用自己的界面，iPhone 是模拟的。你看到的设备名和 iOS 版本会不同，步骤一样。iOS 27 只有一处区别，见[重启以后](#重启以后)。

| 步骤 | 在哪里操作 | 以后还要做吗 |
| --- | --- | --- |
| 1. 接线，点“配对并连接” | Mac | 每次插线都要连接，可以设为自动 |
| 2. 信任这台 Mac | iPhone | 一般不用，还原“位置与隐私”后要重新信任 |
| 3. 允许使用相机 | Mac | 不用 |
| 4. 打开开发者模式 | iPhone，要重启一次 | 不用 |
| 5. 安装开发者磁盘镜像 | Mac | **iPhone 每次重启后都要** |

## 1. 接线，点“配对并连接”

用能传数据的 USB 线连接，并解锁 iPhone。有些线只能充电，左侧列表里没有出现 iPhone 时，先换一根线。

<img src="media/setup/1-trust.webp" width="640" alt="AgentMobile 窗口。左侧列表里有一台 iPhone，中间的卡片写着“请在 iPhone 上信任此 Mac”，下面是“配对并连接”按钮">

## 2. 在 iPhone 上点“信任”

Mac 显示下面这张卡片时，看 iPhone：弹窗问“要信任此电脑吗？”，点“信任”，再输入锁屏密码。

<img src="media/setup/2-trust-waiting.webp" width="640" alt="卡片写着“请在 iPhone 上轻点‘信任’”，下面在转圈">

- 没有弹窗：确认 iPhone 已解锁，重新插拔数据线。
- 点成了“不信任”：在 Mac 上点“重试”，弹窗会再出现。

弹窗的样子可以看 [Apple 的说明](https://support.apple.com/zh-cn/109054)。

## 3. 允许使用相机

macOS 会问是否允许 AgentMobile 使用相机，点“允许”。系统把 USB iPhone 的画面归为相机，应用不会使用 Mac 的摄像头。

<img src="media/setup/3-camera.webp" width="640" alt="卡片写着“请允许访问相机”，说明不会调用 Mac 摄像头">

点成了“不允许”时，点“打开隐私设置”，在列表里打开 AgentMobile。

<img src="media/setup/3-camera-denied.webp" width="640" alt="卡片写着“相机权限未开启”，下面是“打开隐私设置”按钮">

到这里，Mac 上已经有画面了。

## 4. 打开开发者模式

出现这条提示，说明开发者模式还关着：

<img src="media/setup/4-developer-mode.webp" width="600" alt="提示条写着“仅可预览 · 开启开发者模式以启用触控”，右侧是“重新检测”和“显示选项”两个按钮">

在 iPhone 上：

1. 打开“设置 → 隐私与安全性”，滑到最下面，在“安全性”一栏点“开发者模式”。没有这一项时，在 Mac 上点“显示选项”，再重新打开“设置”。
2. 打开开关，在弹窗里点“重新启动”。
3. **重启后还没有完成。** 解锁 iPhone，会再弹出一个窗口，确认打开，然后输入锁屏密码。在这里点了取消，开发者模式仍是关闭的。

回到 Mac，画面恢复后提示还在，就点“重新检测”。

开发者模式会降低 iPhone 的安全性，不再使用时可以在同一个地方关掉，也要重启。步骤依据 [Apple 的文档](https://developer.apple.com/documentation/xcode/enabling-developer-mode-on-a-device)。

## 5. 安装开发者磁盘镜像

先做完第 4 步，因为重启会清掉已经装好的镜像。看到这条提示时点“安装”：

<img src="media/setup/5-image.webp" width="600" alt="提示条写着“仅可预览 · 需要开发者磁盘镜像”，右侧是“安装”按钮">

Mac 上有 Xcode 27 的镜像时会直接安装。没有时先问你是否下载，点“下载并安装”，只下载一次：

<img src="media/setup/5-image-ask.webp" width="260" alt="弹窗“下载开发者磁盘镜像？”，写明大小 20.3 MB、来源 github.com/doronz88/DeveloperDiskImage、安装时会把芯片编号发给 Apple，按钮是“取消”和“下载并安装”">

下载和安装时，保持 iPhone 解锁，不要拔线：

<img src="media/setup/5-image-downloading.webp" width="600" alt="提示条写着“正在下载镜像”，有进度条和“取消”按钮">

<img src="media/setup/5-image-installing.webp" width="600" alt="提示条写着“正在安装到 iPhone，请保持解锁，不要拔线”">

它是什么、会发送什么，见 [README](../README.zh-CN.md#开发者磁盘镜像)。

## 完成

提示条消失，底部的状态变成绿点和“实时”，就可以直接在画面上点击和滑动了。

<img src="media/setup/6-ready.webp" width="640" alt="AgentMobile 正在投屏，底部显示绿点和“实时”，没有提示条。手机里是演示画面">

## 重启以后

iOS 18 到 26 的 iPhone 每次重启，镜像都会消失，提示条会再次出现，点“安装”就行，不用重新下载。iOS 27 装一次就一直在。

## 还是不行

| 看到的提示 | 做法 |
| --- | --- |
| iPhone 已锁定 | 解锁，再点“重新检测” |
| 开发者磁盘镜像过旧 | 退出旧版 Xcode，再点“更换” |
| 下载没有完成 | 检查这台 Mac 能不能访问 GitHub，再点“重试” |
| 没有拿到 Apple 的签名 | 检查网络，再点“重试” |
| 其他 App 正在控制此 iPhone | 退出那个 App，再点“重试” |
| 其他情况 | 重启 iPhone 再试，之后用 [`probe`](development.md#单独调试-helper) 查看状态 |

iOS 18.5 在真机上用过，iOS 26 还没有真机记录，见[验收记录](verification.md#兼容性)。
