# 10RemoteHub 1.0 源码导航

1.0 是 Rust + Tauri 重写版，当前为 `1.0.0-alpha.57` 测试版。用户使用、安装、权限、隐私和已知限制统一看[根目录 README](../README.md)；安装包从 [GitHub Releases](https://github.com/yizhixiaoheigou/10RemoteHub/releases) 获取。

## 源码目录

| 路径 | 内容 |
|---|---|
| `apps/desktop/` | Tauri v2 桌面程序，React + TypeScript + Vite 前端，以及 macOS / Windows 打包脚本 |
| `apps/android/`、`apps/ios/` | 移动端雏形，不属于当前桌面测试版的发布范围 |
| `crates/core/` | 配置、协议、手势、九键/九宫格、照片校正和脱敏诊断等共享核心 |
| `crates/runtime/` | 按键分发、语音会话、聊天聚焦和平台运行时 |
| `crates/hal-macos/`、`crates/hal-windows/` | 各平台采集、输入、音频与系统组件适配 |
| `crates/ble-hci-direct/` | 外接 USB 蓝牙棒直连栈与固件说明 |
| `crates/cli/` | `10remotehub-cli`，供用户和 AI 安全查看、修改配置 |
| `crates/codec-*/` | 独立语音解码器及各自许可 |
| `crates/ffi-mobile/`、`crates/hal-linux/` | 尚未完成的平台边界或占位实现 |
| `scripts/` | 第三方许可清单、发布清单和专项研究工具 |
| `docs/` | 遥控器实测、旧版功能对照和文案/消融约束 |

模块职责和核心不变量以 [ARCHITECTURE.md](ARCHITECTURE.md) 为准。

## 开发入口

- 环境、测试、打包、第三方许可和贡献要求：[CONTRIBUTING.md](../CONTRIBUTING.md)。
- 四类遥控器、语音格式与各平台实测状态：[docs/REMOTE-TYPES.md](docs/REMOTE-TYPES.md)。
- 与 0.3.1 的功能对照和尚未移植项：[docs/PARITY-0.3.1.md](docs/PARITY-0.3.1.md)。
- 不再迁移的旧实现与文案约束：[docs/COPY-AND-ABLATION.md](docs/COPY-AND-ABLATION.md)。
- AI 使用 CLI 和脱敏诊断的完整步骤：[SKILL.md](SKILL.md)。
- 用户可见版本变化：[CHANGELOG.md](../CHANGELOG.md)。

常规验证是在 `v1/` 执行 `cargo test --workspace`，并在 `apps/desktop/` 执行 `pnpm test` 与 `pnpm build`。具体依赖安装和打包命令只在 `CONTRIBUTING.md` 维护。

## 验证边界

自动化默认使用临时配置和模拟设备，不接管 USB、不安装驱动、不改变真实音频路由，也不向前台发送按键。离屏或模拟通过不等于实机通过；硬件结论必须写进 `docs/REMOTE-TYPES.md`，功能缺口写进 `docs/PARITY-0.3.1.md`。

需要安装或排障时回到[根目录 README](../README.md)。不要把 0.3.x 的 `desktop/` 文档当作 v1 的操作步骤。
