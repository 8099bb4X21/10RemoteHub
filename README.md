# 10RemoteHub_USB_DouBao

> 基于 [10RemoteHub](https://github.com/yizhixiaoheigou/10RemoteHub) 的个人 Windows 构建，重点适配一只 **2.4G USB 接收器语音遥控器**（`1915:1025`）。
>
> 这是非官方分支，不是上游正式发布。上游功能、完整文档和通用安装说明以上游项目为准。

<p align="center">
  <img src="v1/docs/images/remote-1915-1025.jpg" width="360" alt="适配的 2.4G USB 接收器语音遥控器（1915:1025）">
</p>

<p align="center"><sub>本构建重点适配的遥控器：黑色 2.4G USB 接收器语音遥控器，VID:PID = 1915:1025。图片已压缩，仅用于识别按键布局。</sub></p>

## 这只遥控器

- **连接方式**：2.4G USB 接收器，不是蓝牙遥控器；接收器插在电脑上使用。
- **Windows 枚举为一个 USB 复合设备**，包含：
  - `MI_00`：标准 USB Audio 麦克风，系统里显示为「麦克风 (Mic Device)」；
  - `MI_02`：boot 键盘接口，包含方向键、OK、返回等按键；
  - `MI_03`：Consumer Control、System Control 和厂商自定义 HID 集合。
- **语音键**：Consumer Control `hid:12:207`（usage `0x00CF`）。
- **电源键**：System Control `hid:1:129`（usage `0x80`），App 可以读取并学习。
- **方向键 / OK**：`hid:7:82` / `hid:7:81` / `hid:7:80` / `hid:7:79` / `hid:7:40`。
- **主页 / 返回**：`hid:12:547` / `hid:12:548`。
- **音量 + / −**：Consumer Control `hid:12:233` / `hid:12:234`。

> 图片上的 TV、菜单、静音、PG+/PG- 等键以实际学习结果为准；不同批次或固件可能不同。

## 这个构建和上游有什么不同

| 改动 | 说明 |
|---|---|
| **WinUHid 虚拟 HID 注入** | 优先用虚拟键盘/Consumer 设备发送按键，而不是 `SendInput`。豆包输入法等会忽略注入事件，虚拟 HID 可以让它把这些按键当成真实键盘输入。 |
| **MI_02 键盘接口接管** | Windows 上把这只接收器的 boot 键盘接口绑定到 WinUSB，由 App 直接读取方向键、OK、返回等，避免按键同时泄漏给系统。 |
| **System Control 电源键** | 直接读取 `MI_03` 的 System Control 集合，电源键可以学习和映射。 |
| **快捷键支持纯修饰键组合** | 「快捷键」动作可以录制 `Ctrl + Shift`、`Alt + Shift` 这类没有主键的组合，用于切换输入法。 |
| **静默开机自启** | 开机自启项带 `--start-hidden`，启动后驻留托盘，不弹出主窗口；旧自启项会自动迁移。 |
| **Windows 构建/发版** | 手动运行 `build-windows`（只编译）或 `release-windows`（编译并发版），push 不会自动编译。 |

> **豆包输入法必须使用 WinUHid，不是可选项。** 安装包只包含 `WinUHid.dll` 和 App 的接入代码，**不包含 WinUHid 的 Windows 驱动**。
> 已经装过 WinUHid 驱动的电脑（例如当前这台，系统里有 `WinUHid Virtual HID Enumerator`）装完即可直接用；
> 全新电脑需要先单独安装一次 WinUHid 驱动，否则 App 会回退到 `SendInput`，豆包输入法会不响应。

### 安装 WinUHid 驱动（Windows 10 / 新电脑必做）

1. 打开 WinUHid Windows 10 兼容版发布页：  
   <https://github.com/8099bb4X21/WinUHid/releases/tag/umdf-2.23>
2. 下载 `WinUHid_Win10_2.23.zip`；
3. 解压到**不含中文**的路径（例如 `C:\WinUHid`）；
4. 右键 `Run-Install.cmd` → **以管理员身份运行**，看到 `Result: OK`；
5. 双击 `Run-Status.cmd`，确认输出 `device reachable`；
6. 打开 10RemoteHub，确认 `trace.log` 里有 `uhid_ready devices=2`。

适用 Windows 10 1709 及以上（含 19045 / 22H2）。驱动包证书指纹：

```text
9946D2514F32DC2A4115C280B8DE1A14ABBA72D7
```

可用 `certutil -dump WinUHidPublisher.cer` 核对。`Run-Install.cmd` 失败时，先确认解压路径不含中文并且是以管理员身份运行。

## 已验证的内容

- 这只 `1915:1025` 接收器的按键可以通过接管后的 `MI_02` 读取；
- 语音键 `hid:12:207` 可以触发映射；
- 配合 WinUHid 后，豆包输入法可以接收语音键注入（不再依赖 `SendInput`）；
- 电源键 `hid:1:129` 可以学习和保存；
- 快捷键动作可以保存 `Ctrl + Shift` 并调用注入；
- 开机自启会写入带 `--start-hidden` 的启动命令。

> `Ctrl + Shift` 是否切换输入法，还取决于 Windows 的「输入语言热键」设置。若系统设置的是 `Win + Space`，请改用「常见操作 → 切换输入法」，或在 Windows 设置里把热键改成 `Ctrl + Shift`。

## 下载与安装

优先从 **本仓库 Releases** 下载：

<https://github.com/8099bb4X21/10RemoteHub_USB_DouBao/releases>

发版 tag 形如 `v1.0.0-alpha.59-20261208`，Release 标题为 `10RemoteHub 1.0.0-alpha.59（测试版，2026-12-08）`；安装包文件名沿用上游格式 `10RemoteHub-<版本>-win-x64-Setup.exe`。

如果对应日期还没有 Release，可在 Actions 的 `build-windows` 或 `release-windows` 运行里下载 Artifact `10RemoteHub-win-x64-setup`。

- 仅提供 Windows x64 安装包；
- 安装包未签名，Windows 提示时选择「更多信息 → 仍要运行」；
- 安装包会一并安装 VB-CABLE 虚拟麦克风、补键组件和驱动助手；
- 首次使用前请阅读安装器的「安装说明」同意页。

> 不要从上游 Releases 下载后直接套用本 README 的按键说明：上游包不包含本分支的 WinUHid、`Ctrl + Shift` 快捷键和静默自启改动。

## 快速设置

1. 安装并启动 App，托盘里出现 10RemoteHub 图标；
2. 「我的遥控器 → 添加遥控器」，选择这只 `1915:1025` 接收器；
3. 按提示完成「让 App 接管接收器」，然后逐个学习按键；
4. 语音键：在「语音设置」里选择麦克风来源，并把语音输入法的唤起键设为与 App 一致；
   - 这只遥控器的麦克风在 Windows 中是「麦克风 (Mic Device)」；
   - 如果语音输入法使用系统默认麦克风，请把 Windows 默认输入设为它；
   - **豆包输入法必须使用 WinUHid**；不要设置 `REMOTEHUB_INJECT=sendinput`。SendInput 下豆包输入法不会响应（新电脑先按上文「安装 WinUHid 驱动」装一次）。
5. 切换输入法：在「按键映射」里选中一颗键 → 动作选「快捷键」→ 录制 `Ctrl + Shift`；
6. 开机自启：在「通用设置」打开「登录后自动启动」，新写入的启动项会带 `--start-hidden`。

## 构建与发版

本仓库有两个 Windows 工作流：

| 工作流 | 触发方式 | 作用 |
|---|---|---|
| `build-windows.yml` | 手动 `workflow_dispatch` | 只编译，安装包在本次 Run 的 Artifacts 里，不发版 |
| `release-windows.yml` | 手动 `workflow_dispatch` | 编译并创建 GitHub Release；发版日期默认用中国时区今天，可手动指定 |

推送代码不会自动触发编译。需要构建时到 Actions 手动运行对应工作流。

发版命名：

```text
tag:   v<版本>-<YYYYMMDD>       例如 v1.0.0-alpha.59-20261208
title: 10RemoteHub <版本>（测试版，YYYY-MM-DD）
```

同一天需要重复发版时，在 `release-windows` 的 `tag_suffix` 里填 `-2` 之类的后缀。

本地构建和完整开发说明见：

- [v1/README.md](v1/README.md)
- [v1/ARCHITECTURE.md](v1/ARCHITECTURE.md)
- Windows 打包脚本：[v1/apps/desktop/packaging/windows/build_setup_exe.ps1](v1/apps/desktop/packaging/windows/build_setup_exe.ps1)

## 和上游同步

本仓库是 `yizhixiaoheigou/10RemoteHub` 的 fork。上游的通用修复会按需 cherry-pick 到本仓库；本 README、WinUHid 接入、`Ctrl + Shift` 快捷键和静默自启属于本分支改动。

上游项目：

<https://github.com/yizhixiaoheigou/10RemoteHub>

## 许可与第三方组件

本项目代码以 MIT 许可发布，见 [LICENSE](LICENSE)。原项目版权归 `yizhixiaoheigou` 所有；本分支的修改部分按其作者保留权利。

- WinUHid：MIT，见 `v1/apps/desktop/src-tauri/resources/winuhid/LICENSE-WinUHid`；
- VB-CABLE：VB-Audio 捐赠软件，安装包内原样内置；
- G.722.1 与 mSBC 解码器：LGPL-2.1-or-later，见对应 crate 的 NOTICE；
- 完整第三方清单：`v1/apps/desktop/src-tauri/resources/THIRD_PARTY_NOTICES.txt`。

## 说明

这是一个个人构建，不承诺所有 `1915:1025` 批次、所有 Windows 版本或所有输入法都完全一致。遇到问题时请附上：

- Windows 版本；
- `trace.log`（托盘菜单开启「调试日志」后复现一次）；
- 接收器的 VID:PID；
- 具体是哪颗键、哪个输入法、哪种动作。

不要上传原始语音、按键文本或完整个人路径。