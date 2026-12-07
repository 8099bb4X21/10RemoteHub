# 调试日志（trace.log）：开关、事件表与排障手册

> 目标：让「时灵时不灵」「按了没反应」这类只能靠猜的问题，变成一次复现就能定性的日志。
> 常驻正式版：默认关闭，关闭时每个调用点只花一次原子读；不需要为了发版删代码。

## 1. 开关（三种，任选）

| 方式 | 操作 | 适用 |
|---|---|---|
| 托盘菜单 | 右键托盘图标 → 勾选「调试日志（详细）」；再点一次关闭 | 最终用户、现场排障 |
| Tauri 命令 | `set_debug_trace("debug"\|"info"\|"warn"\|"off")`，`debug_trace_state()` 查看当前级别与文件路径 | 设置页控件、自动化脚本 |
| 环境变量 / 标记文件 | 启动前设置 `REMOTEHUB_TRACE=debug`；或把 `debug` 写进 `<配置目录>/logs/trace.level` | 启动即崩、拿不到托盘的情况 |

- 级别：`off` < `error` < `warn` < `info` < `debug`；写上层的级别会包含下层的全部事件。
- 托盘与命令会立刻生效并写入 `trace.level`，下次启动保持；环境变量优先级最高。
- 默认建议用 `debug`：它才会记录钩子判决（`hook`）和原始输入丢弃原因（`key_raw_drop`），这两类正是「按键丢了」的关键证据。

## 2. 文件位置与轮转

- `<配置目录>/logs/trace.log`
  - Windows：`%LOCALAPPDATA%\RemoteHub\logs\trace.log`
  - macOS：`~/Library/Application Support/RemoteHub/logs/trace.log`
- 超过 4 MiB 轮转为 `trace.log.1`（只保留一份历史）。
- 「通用设置 → 导出日志」会把整个 `logs` 目录打包，`trace.log` 自动包含在内，无需单独收集。

## 3. 一行日志长什么样

```
ts=1796433271.957 utc=12:34:31.957 thread=remotehub-tick level=INFO event=inject_ok op=tap fg=exe=explorer.exe pid=4321 il=medium self_il=medium mods=lwin=0 rwin=0 ...
```

- `thread=` 区分按键线程、tick 线程、UI 线程；同一时刻多线程写文件时用 `try_lock`，忙则丢行，绝不阻塞按键或音频。
- `fg=` 是**注入那一刻**的前台进程画像：`exe` 只有文件名，`il` 是完整性级别，`self_il` 是本进程级别。`SendInput` 被 UIPI 静默拦截时不会有错误码，这一栏是唯一线索。
- `mods=` 记录注入后 LWin/RWin/Ctrl/Alt/Shift 的按下状态，用于抓「Win 键卡住」。

## 4. 事件表

| event | 级别 | 出现在 | 关键字段与含义 |
|---|---|---|---|
| `app_start` | info | 启动 | `version`、当前 `level` |
| `key_rx` | info | Raw Input 线程 | `trigger`、`down`、`device`：**按键真正进入 App** |
| `key_raw_drop` | warn/debug | Raw Input 线程 | `reason=not_accepted_device`（不是当前遥控器）/ `held_without_release`（上一次 key-up 丢了，之后这颗键全被去重吃掉）/ `unmapped_scan`（HID 用法没映射到键名）/ `up_without_down` / `still_held_elsewhere` |
| `hook` | debug | 低级键盘钩子 | `verdict=remote_record`（Raw Input 已证明确实是遥控器键，吞）/ `other_record`（别的设备，放行）/ `held_fallback`（等不到 Raw Input，按“仍按住”兜底吞）/ `no_correlation`（等不到记录，放行，物理键会泄漏给前台）；`swallow=` 是最终决定 |
| `key_leak` | warn | Raw Input 线程 | 这次按下既到了 App、也到了前台程序（物理键泄漏）——一次按键触发两个动作的直接证据；`leaks=` 为本次运行累计次数 |
| `key_repair` | warn | 钩子兜底吞掉抬起时 | `trigger`、`engine_notified`：抬起没有 Raw Input 记录，已清掉 `remote_held` 并（必要时）给引擎补发逻辑抬起 |
| `key_in` | info | 引擎入口 | `trigger`、`down`、`source` |
| `button` | info | 命中按键后 | `id`、`name`、`down`、`configured`、`layer`、`tap/double/long` 动作详情 |
| `engine_skip` | warn/debug | 执行前 | `reason=paused / source_not_active / no_active_remote_or_profile / button_not_mapped / button_not_configurable / overlay_consumed / learn_target_mismatch` |
| `action` | info | 执行动作 | `owner`、`what`（动作类型与参数，文本只有形状） |
| `action_error` | warn | 动作失败 | `owner`、`what`、`err`（会同时弹 Toast） |
| `inject_ok` | debug | 每次注入 | `op=tap/send/media/text/mouse...`、`fg`、`mods` |
| `inject_partial` | warn | 部分事件被拒 | `want`、`sent` |
| `inject_fail` | warn | `SendInput` 返回 0 | `err`、`fg`、`mods`（通常 UIPI 或前台线程拒绝输入） |
| `uhid_ready` / `uhid_unavailable` | info/warn | 启动或首次注入 | 虚拟 HID（WinUHid）是否可用；不可用时自动回退 SendInput |
| `uhid_fallback` | debug | 每次注入 | 虚拟 HID 提交失败的原因，随后走 SendInput |
| `tap_keys` / `send_keys` / `type_text` / `send_media` | debug/info | 注入前 | 输出的键名、是否走 Alt 慢路径；文本只记 `shape=len=.. lines=..` |
| `fg_change` | debug | 每 400 ms 轮询 | `from` → `to`：应用层与「前台是谁」相关问题的证据 |
| `suppress_sync` | debug | 配置/遥控器变化 | 监听的设备数、被吞的触发键数 |
| `device_arrived` / `device_removed` | debug/warn | 设备插拔 | `handle`、移除时还按着的键数 |

## 5. 隐私边界（必须保持）

- 不写按键**文本内容**、剪贴板、音频、完整用户路径；
- 文本动作只写 `len=` 与 `lines=`；
- 进程只写可执行文件名（如 `explorer.exe`），不写完整路径；
- 设备只写 `传输:VID:PID`（如 `os_hid_usb:1915:1025`）与句柄号，不写设备实例路径；
- 因此 `trace.log` 可以随「导出日志」一起交给他人排查。

## 6. 用 trace.log 定位一次「按键不灵」

1. 打开托盘「调试日志（详细）」。
2. 复现一次：按 3 次不灵的键。
3. 打开 `%LOCALAPPDATA%\RemoteHub\logs\trace.log`，按时间顺序看：

| 看到什么 | 结论 |
|---|---|
| 有 `key_rx`，没有 `button` | 引擎侧丢的：看中间的 `engine_skip` 原因 |
| 有 `key_rx` + `button` + `action` + `inject_ok`，但前台没反应 | 注入被系统丢弃：看 `inject_ok` 的 `fg=`/`self_il=`，对照 UIPI |
| `inject_fail` | `SendInput` 明确失败，通常前台是高完整性进程 |
| 只有 `key_raw_drop reason=held_without_release` | key-up 丢了，`held_keys` 去重把后续按键吃掉 |
| 有 `key_leak` | 物理键泄漏：钩子不得不放行这次按下（钩子内无法证明本次事件来自哪台设备），前台程序和映射动作会同时生效 |
| 有 `key_repair` | 抬起被兜底吞掉且没有 Raw Input，已自动修复；若频繁出现，说明 Raw Input 仍不稳定 |
| 只有 `hook verdict=no_correlation` | raw input 比钩子晚到，物理键泄漏给前台程序（例如资源管理器弹出右键菜单） |
| 连 `key_rx` 都没有 | 采集侧：设备没被接受（`not_accepted_device`）或设备掉了（`device_removed`） |

## 7. 为什么钩子必须“先等 Raw Input 再吞”（2026-12-07 修复）

1. 低级键盘钩子在**安装它的那个线程**（也就是 Raw Input 线程）里执行；钩子没返回之前，系统不会给这个线程投递本次按键的 `WM_INPUT`。所以“等 6~25 ms 再判定”等不到**本次**事件的记录，只能捞到上一次事件遗留的记录。
2. 钩子返回 1 后，这次事件不会再生成 Raw Input。
3. 因此：**按下必须放行**（否则 App 永远收不到按下），**抬起用“仍按住”兜底吞掉**（否则物理键会泄漏给前台程序），然后由钩子**补一次逻辑抬起**给 App。这是“没有设备级接管、只能靠钩子”时唯一自洽的组合。
4. 曾经的两个 bug：
   - `hook_flags_to_raw`：钩子的 `LLKHF_EXTENDED(0x01)` 被当成 Raw Input 的 `RI_KEY_E0(0x02)`，`hid:7:101` 被算成 `win:93:0`，补发的抬起清不掉 App 的按键状态；
   - 兜底吞掉抬起后没有修复，`held_keys` / `remote_held` 永久停在按下，之后每次按下都被吞掉且不产生 Raw Input —— 按键彻底失效，只能重启。

当前实现（`low_level_keyboard_proc`）：

- 先 `drain_raw_input()`，只用**已存在**的 Raw Input 记录判定（`decide_from_recorded_ex(..., false)`）；
- 最多等 6 ms，再允许 `held_fallback`；
- 靠兜底吞掉**抬起**时立刻 `key_repair`：清 `remote_held`，并在 App 仍认为按住时补发一次逻辑 key-up；
- 设备移除时按 trigger 清 `remote_held`，拔插可以恢复。

代价（已知且无法在钩子层消除）：**按下那一次仍会到达前台程序**（例如在资源管理器里按菜单键可能同时弹出右键菜单），因为钩子无法识别按键来自哪台设备。要彻底消除，需要设备级接管（WinUSB）或驱动层过滤。

## 8. HID 接口探针（只读，判断能否做“按键独占”）

```bat
"C:\Program Files\10RemoteHub\10RemoteHub.exe" --probe-hid 1915:1025 --probe-seconds 10
```

- 只枚举 `VID:PID` 的 HID 接口，**共享只读打开**，不绑驱动、不改设备状态；系统照常收到按键。
- 每个接口输出 `usage_page/usage`、`InputReportByteLength`、打开错误码，以及期间抓到的报文（hex + boot 键盘解读）。
- 结果同时写入 `<配置目录>/logs/hid-probe.log`。
- 典型判读：
  - `MI_02 open_failed err=5` = `ERROR_ACCESS_DENIED`：Windows 不允许用户态直接打开键盘集合；要读它必须先绑 WinUSB（即“接管”）。
  - `MI_03 usage=12/1 report_bytes=3` 能打开：Consumer（音量/媒体）接口可以直接读。
  - `open_failed err=5` 也说明该接口仍归系统 HID 驱动，**没有**被接管。

## 9. 独占键盘探针（会临时绑定驱动，结束自动还原）

```bat
"C:\Program Files\10RemoteHub\10RemoteHub.exe" --probe-exclusive-keys 1915:1025 --probe-seconds 10
```

- 自动找到该设备的 boot 键盘接口（class 3 / subclass 1 / protocol 1，即 `MI_02`）；
- 通过管理员助手把它绑到 WinUSB（这一步之后 Windows 暂时收不到这只遥控器的按键）；
- 用 WinUSB 读 HID 报告描述符 + 中断报文，按 `HidReports` 解码成 `hid:7:*` 的按下/抬起；
- **无论成功失败都会自动还原驱动**；结果写入 `<配置目录>/logs/exclusive-probe.log`。
  文件里 `stage` 表示走到哪一步（`parse` / `find_interface` / `takeover` / `done`），失败时 `error` 是原话。
- 判读：`descriptor_parsed=true` 且按下按键时 `edges` 出现 `hid:7:80 down` 等，说明这只接收器可以做“按键独占”（方向键不再泄漏给系统）。

## 10. 代码位置

| 位置 | 内容 |
|---|---|
| `crates/core/src/trace.rs` | 级别、开关、文件写入、轮转、脱敏、`trace_log!` 宏 |
| `crates/hal-windows/src/win_hid_live.rs` | `key_rx` / `key_raw_drop` / `hook` / 设备插拔 |
| `crates/hal-windows/src/win_keys.rs` | 注入前后的 `fg`/`mods`/返回码 |
| `crates/hal-windows/src/win_fg.rs` | 前台进程、完整性级别、修饰键状态快照 |
| `crates/runtime/src/engine.rs` | `button` / `engine_skip` / `action` / `action_error` / `fg_change` |
| `apps/desktop/src-tauri/src/lib.rs` | 初始化、托盘开关、`set_debug_trace` 命令 |

## 11. 虚拟 HID 注入（WinUHid）

- 目的：豆包/千问等输入法会忽略 `SendInput`（Windows 标记为注入事件），虚拟 HID 键盘在系统里是真实
  键盘设备，输入法会正常响应。
- 依赖：`WinUHid.dll`（随安装包放在 `winuhid/WinUHid.dll`，MIT，见同目录 LICENSE）+
  已安装的 WinUHid 驱动；驱动缺失时自动回退 `SendInput`，功能不受影响。
- 覆盖范围：所有按键/组合键/按住/媒体键注入；文本仍走 Unicode/剪贴板（HID 无法直接输入任意 Unicode）。
- 关闭方式：环境变量 `REMOTEHUB_INJECT=sendinput`（例如某些游戏只接受 SendInput 时）。
- 关键实现：`crates/hal-windows/src/win_uhid.rs`（键盘 + Consumer 两个设备、held 计数、
  修饰键分步、结束时全零报告防止 Win/Alt 粘滞）。
