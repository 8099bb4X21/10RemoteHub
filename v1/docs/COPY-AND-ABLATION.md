# v1.0 代码消融清单与文案三类重整规范

## 一、代码与功能消融清单（从 0.3.x → 1.0 不再迁移）

| 序号 | 旧版内容 | 处置 | 替代方案 |
|---|---|---|---|
| 1 | `usb_worker.py` 及 `usb_bridge.py` TCP 回环子进程 | 删除 | 统一 `InputSource` 直连采集 |
| 2 | `models.py`、`key_survey.py`、逐键验证 `zones` 框架 | 删除 | 协议优先 + 照片点学；仅保留 0.2.0 一次性配置导入函数 |
| 3 | 运行时全局 `is_fixed_model` 特判分支 | 删除 | 导入时规范化为统一照片遥控器数据，运行时零特判 |
| 4 | `photo_hotspots.py` 自动画框/分割 + `numpy` | 删除 | `core::photo` 约 80 行纯 Rust 四角单应透视变换 |
| 5 | 旧动作 `kind = "app"`（仅打开） | 删除 | 导入旧配置时自动升级为 `toggle_app` |
| 6 | `mac_input.py`、`native/hid_capture*`、`native/loopback.*` | 删除 | 早期无特权探测与废弃测试代码 |
| 7 | Windows PowerShell USB 枚举回退、本地 Zadig 启动器 | 删除 | `windows-rs` SetupAPI/cfgmgr32 + `Setup.exe` 正式安装器 |
| 8 | `chat_focus*.py` 四文件重型软件特判启发式 | 瘦身 75% | 通用可编辑焦点探测 + 可配置轻量规则 |
| 9 | `PySide6` / `Qt` / `PyInstaller` / `Bumble` 打包链路 | 替换 | Rust Workspace + Tauri v2（~10–15 MB，零 518 MB LGPL 归档） |

## 二、文案、界面与 SKILL 三类重整规范

### 1. 描述不清 → 改为诚实、直白、单一信源

| 旧表述 | v1.0 标准表述 |
|---|---|
| 采集器未通仍显示「遥控器按键已接入」 | 严格按 `SourceStatus.keys` 显示「按键已就绪 / 按键未接通（附一键恢复）」 |
| 「仅触发识别（使用识别软件当前麦克风）」 | **「用电脑麦克风」** |
| 「使用遥控器麦克风」 | **「用遥控器麦克风」** |
| USB 语音未通却报错「虚拟麦克风尚未就绪」 | 区分「遥控器语音通道未就绪」与「虚拟麦克风未就绪」，并弹顶部可见提示 |
| 14+ 份文档重复描述同一事实 | 收敛为核心信源：`README.md` / `v1/SKILL.md` / `v1/ARCHITECTURE.md` / `CHANGELOG.md`，辅以 `v1/docs/REMOTE-TYPES.md` 与 `v1/docs/PARITY-0.3.1.md` |

### 2. 让人看不懂（黑话）→ 主界面零底层术语

- **禁用在主界面主文案出现的底层术语**：`WinUSB`、`Interface 3/4`、`HID`、`HOGP`、`BLE`、`GATT`、`Raw Input`、`UIPI`、`hidutil`、`FIBER0D`、`G.722.1`、`IMA-ADPCM`、`Bumble`、`unit_key`。硬件一律按 ID 指代，仅谷歌遥控器（`18D1:9450`）与小米万能遥控器（`2717:32B8`）可写名字，运营商遥控器写「运营商机顶盒遥控器」。
- **替换策略**：
  - 驱动与通道模式 → **「接管」 / 「不接管」**（添加页「让 App 接管这个接收器」、外接蓝牙棒「切换为直连」）；
  - 语音设置 → **选麦克风来源 + 直接录制语音输入法正在用的快捷键并对齐触发方式**（不再设输入法预设列表）；
  - 协议版本、接口号、错误码 → 全部收进折叠的 **「诊断与技术详情 / 复制给 AI」** 面板。

### 3. 根本不需要描述 → 彻底黑盒化

以下内容从用户界面主文案和根 README 的快速操作流程中删除，由程序静默完成并自检；只有适配新硬件或诊断故障时，才在 `REMOTE-TYPES.md`、`SKILL.md` 或技术证据中查阅：
- `DeviceInterfaceGUIDs` 写入时机、`winusb.inf` 安装、`pnputil` 节点重启与父节点重启；
- `MI_03` / `MI_04` 分接口绑定策略；
- Windows DriverStore 蓝牙固件与配置自动搬运、`0BDA:*` 芯片注册；8761B（`0BDA:8771` 类）USB 固件随包内置作兜底（来源与许可见 `crates/ble-hci-direct/firmware/README.md`）；
- macOS 对无驱动、未配置、非 HID 的外接蓝牙棒在接管前选定唯一配置（每次插入最多一次，失败不重试）；
- BLE `7.5–15 ms` 连接间隔协商、空闲 10 秒心跳同步、`hidutil` 退出清理；
- `SKILL.md` 去除所有安装教程与底层协议正文，保留 `~100` 行以内高密度执行指令。
