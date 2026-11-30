# 10RemoteHub 1.0 架构契约

## 1. Crate 与应用分层

| 路径 | 许可证 | 职责 |
|---|---|---|
| `v1/crates/codec-g7221` | LGPL-2.1-or-later | 纯 Rust G.722.1（16 kHz / 16 kbit/s）语音解码器（独立 crate 隔离 LGPL 边界） |
| `v1/crates/codec-msbc` | LGPL-2.1-or-later | 纯 Rust mSBC（16 kHz 宽带语音 SBC）解码器，FFmpeg `sbcdec.c` 移植，与 `ffmpeg -f sbc` 逐样本一致（用于 HID mSBC） |
| `v1/crates/codec-adpcm` | MIT | 纯 Rust IMA-ADPCM 解码器与 8 kHz → 16 kHz 上采样（用于 ATV Voice） |
| `v1/crates/core` | MIT | 零 OS 依赖共享核心：HID 描述符解析、`0416:0602` / `FIBER0D` / `ATV Voice` / HID mSBC 协议状态机与 BLE 语音协议按结构有序识别（`select_ble_voice_protocol`）、`InputSource` 健康度模型、手势/保持/九键/九宫格/动作链引擎、四角单应透视矫正、Schema v2 配置与 `0.3.x` 无损迁移、脱敏诊断 |
| `v1/crates/runtime` | MIT | 桌面运行时：按键分发引擎（手势、应用层、连发、浮层、九键/九宫格/动作链）、语音会话、聊天框聚焦、`0416:0602` USB 会话、平台抽象 `Platform`，以及 CLI 与主程序之间的本地控制通道 |
| `v1/crates/cli` | MIT | 单二进制 `10remotehub-cli`：直接读写配置，写入后通知正在运行的主程序重新载入 |
| `v1/crates/ffi-mobile` | MIT | *(阶段 3，雏形)* 面向 Android（Kotlin）与 iOS（Swift）的移动端 FFI 桥接层（UniFFI 契约） |
| `v1/crates/ble-hci-direct` | MIT | 基于 `nusb` 的外接蓝牙棒直连栈（含 `0BDA:*` 固件搬运与注册、BLE Central、SMP、GATT） |
| `v1/crates/hal-{macos,windows}` | MIT | 各桌面平台采集、原按键屏蔽、键鼠/AX/UIA 注入与音频路由（macOS、Windows 均已实机测试，四类遥控器见 [docs/REMOTE-TYPES.md](docs/REMOTE-TYPES.md)）。Windows 虚拟麦克风为 WASAPI 写入线程（`wasapi.rs`），说话期间保持自身会话不被静音、暂时静音 CABLE Input 上的其他程序；对系统的改动记在 `vmic_state.rs`，启动时补恢复 |
| `v1/crates/hal-linux` | MIT | *(雏形)* Linux 平台占位，尚无采集与注入 |
| `v1/crates/win-driver-service` | MIT | Windows 轻量化安装期与按需 WinUSB 管理服务（预写 GUID → 安装 → 校验上线 → 卸载自动还原） |
| `v1/apps/desktop` | MIT | Tauri v2 桌面主程序（React + TypeScript + Vite）与 NSIS `Setup.exe` / macOS `Setup.pkg`（Linux `.deb` 为雏形） |
| `v1/apps/android` | MIT | *(阶段 3，雏形)* Kotlin + Compose 原生安卓应用（非 Root 主力 + Root `evdev/uinput` 可选增强） |
| `v1/apps/ios` | MIT | *(阶段 3，雏形)* SwiftUI 伴侣与 BLE 私有语音 / 快捷指令工具 |

## 2. 核心不变量

1. **按键健康度与语音健康度严格解耦**：`SourceStatus` 分别记录 `keys: ChannelHealth` 与 `voice: ChannelHealth`。禁止仅凭空 Raw Input 钩子假报 `keys = Ready`，禁止因语音接口失败连坐中断按键采集。
2. **所有内部驱动与协议全黑盒**：前端界面只消费 `ChannelHealth` 的大白话提示和恢复按钮枚举，禁止将底层驱动名/接口号直接暴露为主界面主文案。
3. **配置向前兼容**：`remotes.json` Schema v2 可直接加载并无损迁移 `0.3.x` 配置（含自动移除运行时 `is_fixed_model` 特判、将旧 `app` 动作升级为 `toggle_app`）。
4. **隐私与去品牌红线**：日志只落盘白名单枚举和数值错误码；遥控器/接收器/蓝牙棒用 ID 称呼，只有谷歌遥控器（`18D1:9450`）与小米万能遥控器（`2717:32B8`）可以写名字。
5. **对系统的改动必须能恢复**：临时切换默认麦克风、静音其他程序等，先落盘记录再动手，结束时恢复；崩溃或被结束后，下次启动按记录补恢复。只处理自己这条链路上的问题；要改识别软件设置或系统权限时才提示用户。

## 3. 移动端能力边界（规划，未实现）

- **Android（非 Root）**：`UsbManager` OTG 独占 USB 接收器（全键 + 语音）、`BluetoothGatt` 直连 BLE 语音、`AccessibilityService` 全局改键/屏蔽原键/UI 控件、`SYSTEM_ALERT_WINDOW` 浮层、`InputMethodService` 文字上屏与语音转写直接上屏（无需虚拟麦克风）。
- **Android（Root / Shizuku 可选）**：复用 Linux `evdev + uinput` 静态 Rust 守护进程，补齐内核全键抓取与硬件级键鼠注入。
- **iOS / iPadOS**：遵守系统沙盒边界，定位为 `CoreBluetooth` BLE 私有语音转写 + 快捷指令（`AppIntents`）触发 + 前台控制与配置伴侣，不承诺后台全局改键或 USB 私有驱动。
