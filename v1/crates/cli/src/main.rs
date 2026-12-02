//! Native `10remotehub-cli`: fast configuration reader/editor for humans and AI assistants.
//!
//! Safety guarantees:
//! - Only reads/writes configuration files (`remotes.json` / read-only `profiles.json` migration).
//! - Never claims USB devices, injects keystrokes, or changes system audio routing.
//! - Supports `--json` and `--dry-run` on every write command.

use clap::{Parser, Subcommand, ValueEnum};
use remotehub_core::model::{
    Action, AppLayer, ConfigStoreLock, GestureSlot, MAX_MACRO_STEPS, MODIFIERS, RemoteBackupBundle,
    RemoteLibrary, SPECIAL_KEYS, all_common_actions, atomic_write,
    commit_library_and_chat_focus_unlocked, normalize_app_layer_id, parse_import_json,
    validate_app_layer_id,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

const EXIT_OK: u8 = 0;
const EXIT_USAGE: u8 = 2;
const EXIT_NOT_FOUND: u8 = 3;
const EXIT_REJECTED: u8 = 4;
const EXIT_STORAGE: u8 = 5;

#[derive(Parser, Debug)]
#[command(
    name = "10remotehub-cli",
    version,
    about = "10RemoteHub 配置命令行：查看和修改遥控器、配置方案与按键动作。只读写配置，不发送按键。"
)]
struct Cli {
    /// 输出 JSON，供 AI 或脚本解析
    #[arg(long, global = true)]
    json: bool,

    /// 只显示会改什么，不实际写入文件
    #[arg(long, global = true)]
    dry_run: bool,

    /// 配置目录（默认与主程序相同）
    #[arg(long, global = true, value_name = "DIR")]
    config_dir: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// 查看当前遥控器、配置方案和连接概况
    Status,
    /// 列出或切换遥控器
    Remotes {
        #[command(subcommand)]
        op: RemotesOp,
    },
    /// 列出或切换配置方案
    Profiles {
        #[command(subcommand)]
        op: ProfilesOp,
    },
    /// 查看、设置或清除按键动作
    Keys {
        #[command(subcommand)]
        op: KeysOp,
    },
    /// 查看或编辑应用层覆盖
    Layers {
        #[command(subcommand)]
        op: LayersOp,
    },
    /// 查询可用动作类型与参数说明
    Actions {
        #[command(subcommand)]
        op: ActionsOp,
    },
    /// 校验或迁移配置文件（支持 0.2.0 / 0.3.x 无损升级）
    Config {
        #[command(subcommand)]
        op: ConfigOp,
    },
}

#[derive(Subcommand, Debug)]
enum RemotesOp {
    List,
    Use { remote: String },
}

#[derive(Subcommand, Debug)]
enum ProfilesOp {
    List,
    Use { profile: String },
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum CliGesture {
    Tap,
    Double,
    Hold,
}

impl CliGesture {
    fn to_slot(self) -> GestureSlot {
        match self {
            Self::Tap => GestureSlot::Single,
            Self::Double => GestureSlot::Double,
            Self::Hold => GestureSlot::Long,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Tap => "tap",
            Self::Double => "double",
            Self::Hold => "hold",
        }
    }
}

#[derive(Subcommand, Debug)]
enum KeysOp {
    List,
    Set {
        key: String,
        #[arg(long, value_enum, default_value_t = CliGesture::Tap)]
        gesture: CliGesture,
        #[arg(long)]
        action: String,
    },
    Clear {
        key: String,
        #[arg(long, value_enum, default_value_t = CliGesture::Tap)]
        gesture: CliGesture,
    },
}

#[derive(Subcommand, Debug)]
enum LayersOp {
    List,
    Set {
        app: String,
        key: String,
        #[arg(long, value_enum, default_value_t = CliGesture::Tap)]
        gesture: CliGesture,
        #[arg(long)]
        action: String,
        #[arg(long, default_value = "")]
        name: String,
    },
    Clear {
        app: String,
        key: String,
        #[arg(long, value_enum, default_value_t = CliGesture::Tap)]
        gesture: CliGesture,
    },
}

#[derive(Subcommand, Debug)]
enum ActionsOp {
    Kinds,
}

#[derive(Subcommand, Debug)]
enum ConfigOp {
    Validate,
    Migrate,
    /// 导出包含全部遥控器、图片与按键初始报文的完整备份文件
    ExportBackup {
        /// 输出的备份文件路径（.json）
        #[arg(long, value_name = "FILE")]
        out: PathBuf,
        /// 只导出指定遥控器（id 或名称；省略则导出全部遥控器）
        #[arg(long)]
        remote: Option<String>,
    },
    /// 从完整备份、remotes.json 或旧版单方案文件恢复配置
    ImportBackup {
        /// 要导入的备份文件路径（.json）
        #[arg(long, value_name = "FILE")]
        file: PathBuf,
        /// 替换当前配置（默认保留为新增）
        #[arg(long)]
        replace: bool,
    },
}

struct CliErr {
    code: u8,
    message: String,
    hint: String,
}

impl CliErr {
    fn new(code: u8, message: impl Into<String>, hint: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            hint: hint.into(),
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "ok": false,
            "mode": "offline",
            "error": {
                "code": self.code,
                "message": self.message,
                "hint": self.hint,
            }
        })
    }
}

fn default_config_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("RemoteHub");
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(appdata) = std::env::var_os("LOCALAPPDATA") {
            return PathBuf::from(appdata).join("RemoteHub");
        }
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
            return PathBuf::from(xdg).join("RemoteHub");
        }
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(".config").join("RemoteHub");
        }
    }
    PathBuf::from(".remotehub")
}

fn current_platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(target_os = "windows") {
        "win32"
    } else {
        "linux"
    }
}

fn parse_action_arg(raw: &str) -> Result<Action, CliErr> {
    let val: Value = serde_json::from_str(raw).map_err(|e| {
        CliErr::new(
            EXIT_USAGE,
            format!("动作不是有效的 JSON：{e}"),
            r#"例：--action '{"kind":"shortcut","keys":["cmd","s"]}'"#,
        )
    })?;
    let val = if let Some(kind_str) = val.as_str() {
        json!({ "kind": kind_str })
    } else {
        val
    };
    let action: Action = serde_json::from_value(val).map_err(|e| {
        CliErr::new(
            EXIT_USAGE,
            format!("动作字段无效：{e}"),
            "用 actions kinds 查看每种动作需要的字段。",
        )
    })?;
    action
        .validate(Some(current_platform()))
        .map_err(|e| CliErr::new(EXIT_REJECTED, format!("动作无效：{e}"), "用 actions kinds 查看要求。"))?;
    Ok(action)
}

fn kinds_payload() -> Value {
    let common_targets: Vec<Value> = all_common_actions()
        .into_iter()
        .map(|(target, name)| json!({ "target": target, "name": name }))
        .collect();
    let kinds = json!([
        {"kind": "none", "name": "无操作", "gestures": ["tap", "double", "hold"]},
        {"kind": "shortcut", "name": "按键 / 组合键", "gestures": ["tap", "double", "hold"]},
        {"kind": "common", "name": "常见操作", "gestures": ["tap", "double", "hold"]},
        {"kind": "hold", "name": "按住 / 锁定修饰键", "gestures": ["tap", "double", "hold"]},
        {"kind": "toggle_app", "name": "打开 / 收起 App", "gestures": ["tap", "double", "hold"]},
        {"kind": "file", "name": "打开文件", "gestures": ["tap", "double", "hold"]},
        {"kind": "minimize_window", "name": "收起当前窗口", "gestures": ["tap", "double", "hold"]},
        {"kind": "close_window", "name": "关闭当前窗口", "gestures": ["tap", "double", "hold"]},
        {"kind": "quit_app", "name": "退出当前应用", "gestures": ["tap", "double", "hold"]},
        {"kind": "voice", "name": "语音输入", "gestures": ["tap"]},
        {"kind": "text", "name": "输入文本", "gestures": ["tap", "double", "hold"]},
        {"kind": "grid", "name": "九宫格面板", "gestures": ["tap", "double", "hold"]},
        {"kind": "nine_key", "name": "九键输入", "gestures": ["tap", "double", "hold"]},
        {"kind": "mouse_move", "name": "鼠标移动模式", "gestures": ["tap", "double", "hold"]},
        {"kind": "cheat_sheet", "name": "键位速查浮层", "gestures": ["tap", "double", "hold"]},
        {"kind": "macro", "name": "多步动作链", "gestures": ["tap", "double", "hold"], "max_steps": MAX_MACRO_STEPS},
        {"kind": "cycle_profile", "name": "循环切换方案", "gestures": ["tap", "double", "hold"]},
        {"kind": "ui_element", "name": "界面控件动作", "gestures": ["tap", "double", "hold"]},
        {"kind": "app_menu", "name": "应用菜单命令", "gestures": ["tap", "double", "hold"]},
        {"kind": "mouse", "name": "鼠标按键", "gestures": ["tap"]},
        {"kind": "mac_shortcut", "name": "运行快捷指令", "gestures": ["tap", "double", "hold"], "note": "仅 macOS 支持"},
        {"kind": "repeat_single", "name": "连发单击动作", "gestures": ["hold"], "note": "按住不放时连续重复当前单击动作，可与双击同时使用"}
    ]);
    json!({
        "ok": true,
        "mode": "offline",
        "kinds": kinds,
        "common_targets": common_targets,
        "keys": SPECIAL_KEYS,
        "modifiers": MODIFIERS,
        "mouse_targets": ["left", "right", "middle"],
        "example": {"kind": "shortcut", "keys": ["cmd", "s"]}
    })
}

fn load_lib(dir: &Path) -> Result<(RemoteLibrary, Option<PathBuf>), CliErr> {
    RemoteLibrary::load_from_dir(dir).map_err(|e| {
        CliErr::new(
            EXIT_STORAGE,
            format!("无法读取配置：{e}"),
            "请检查配置目录或先恢复备份。",
        )
    })
}

fn notify_online_reload(dir: &Path) -> Result<(), CliErr> {
    match remotehub_runtime::send_live_request_checked(dir, "reload", json!({})) {
        Ok(Some(resp)) if !resp.ok => {
            let err = resp
                .payload
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("在线桌面端重载配置失败");
            Err(CliErr::new(
                EXIT_STORAGE,
                format!("配置已写入磁盘，但在线桌面端重载失败：{err}"),
                "请检查 remotes.json 与 chat-focus.json 是否有效，或在桌面端重试加载。",
            ))
        }
        Ok(_) => Ok(()),
        Err(err) => Err(CliErr::new(
            EXIT_STORAGE,
            format!("配置已写入磁盘，但通知在线桌面端重载失败：{err}"),
            "请确认桌面端正常运行，或在桌面端手动刷新/重启以加载最新配置。",
        )),
    }
}

/// Execute a read-modify-write mutation under the OS-backed exclusive `ConfigStoreLock` so
/// concurrent CLI / GUI edits NEVER overwrite each other's changes (R5-02).
fn mutate_locked<F>(dir: &Path, dry_run: bool, f: F) -> Result<Value, CliErr>
where
    F: FnOnce(&mut RemoteLibrary) -> Result<(Option<String>, Value), CliErr>,
{
    let (out, did_write) = {
        let _lock = ConfigStoreLock::lock_exclusive(dir).map_err(|e| {
            CliErr::new(EXIT_STORAGE, format!("获取配置写入锁失败：{e}"), "检查目录权限。")
        })?;
        // Replay any interrupted dual-file commit journal INSIDE the exclusive lock BEFORE reading
        // so read-modify-write commands NEVER read stale pre-journal state (R6-02)!
        remotehub_core::model::recover_pending_commit_journal_unlocked(dir).map_err(|e| {
            CliErr::new(EXIT_STORAGE, format!("恢复中断的配置事务日志失败：{e}"), "检查目录权限。")
        })?;
        let (mut lib, _) = RemoteLibrary::load_from_dir_unlocked(dir).map_err(|e| {
            CliErr::new(EXIT_STORAGE, format!("读取配置文件失败：{e}"), "先运行 config validate 查看详情。")
        })?;
        let (cf_text, out) = f(&mut lib)?;
        if dry_run {
            lib.validate(Some(current_platform())).map_err(|e| {
                CliErr::new(EXIT_REJECTED, format!("配置校验失败：{e}"), "")
            })?;
            (out, false)
        } else {
            commit_library_and_chat_focus_unlocked(
                dir,
                &lib,
                Some(current_platform()),
                cf_text.as_deref(),
            )
            .map_err(|e| {
                CliErr::new(EXIT_STORAGE, format!("写入配置失败：{e}"), "检查目录写权限。")
            })?;
            (out, true)
        }
    };
    if did_write {
        notify_online_reload(dir)?;
    }
    Ok(out)
}

fn run(cli: Cli) -> Result<Value, CliErr> {
    let dir = cli.config_dir.unwrap_or_else(default_config_dir);

    match cli.command {
        Command::Actions {
            op: ActionsOp::Kinds,
        } => Ok(kinds_payload()),

        Command::Status => {
            if let Some(live) = remotehub_runtime::send_live_request(&dir, "status", json!({})) {
                if live.ok {
                    return Ok(live.payload);
                }
            }
            let (lib, source) = load_lib(&dir)?;
            let remote = lib.active_remote();
            let profile = remote.and_then(|r| r.active_profile());
            Ok(json!({
                "ok": true,
                "mode": "offline",
                "config_source": source.map(|p| p.file_name().unwrap_or_default().to_string_lossy().into_owned()),
                "remotes": lib.remotes.len(),
                "remote": remote.map(|r| json!({
                    "id": r.id,
                    "name": r.name,
                    "voice_protocol": r.voice_protocol,
                    "connections": r.connections.iter().map(|c| json!({
                        "transport": c.transport,
                        "id": c.id_hex(),
                    })).collect::<Vec<_>>()
                })),
                "profile": profile.map(|p| json!({
                    "id": p.id,
                    "name": p.name,
                    "keys": p.buttons.len(),
                    "layers": p.app_layers.len()
                })),
            }))
        }

        Command::Remotes { op } => match op {
            RemotesOp::List => {
                let (lib, _) = load_lib(&dir)?;
                Ok(json!({
                    "ok": true,
                    "mode": "offline",
                    "remotes": lib.remotes.iter().map(|r| json!({
                        "id": r.id,
                        "name": r.name,
                        "active": r.id == lib.active,
                        "profiles": r.profiles.len(),
                        "connections": r.connections.iter().map(|c| json!({
                            "transport": c.transport,
                            "id": c.id_hex()
                        })).collect::<Vec<_>>()
                    })).collect::<Vec<_>>()
                }))
            }
            RemotesOp::Use { remote } => mutate_locked(&dir, cli.dry_run, |lib| {
                let target_id = lib
                    .remotes
                    .iter()
                    .find(|r| r.id == remote || r.name == remote)
                    .map(|r| (r.id.clone(), r.name.clone()))
                    .ok_or_else(|| {
                        CliErr::new(
                            EXIT_NOT_FOUND,
                            format!("找不到遥控器「{remote}」。"),
                            "用 remotes list 查看遥控器 id。",
                        )
                    })?;
                let changed = lib.active != target_id.0;
                lib.active = target_id.0.clone();
                Ok((
                    None,
                    json!({
                        "ok": true,
                        "mode": "offline",
                        "dry_run": cli.dry_run,
                        "changed": changed,
                        "message": format!("已切换到遥控器「{}」。", target_id.1),
                    }),
                ))
            }),
        },

        Command::Profiles { op } => match op {
            ProfilesOp::List => {
                let (lib, _) = load_lib(&dir)?;
                let remote = lib.active_remote().ok_or_else(|| {
                    CliErr::new(EXIT_NOT_FOUND, "还没有添加遥控器。", "先在主程序里添加遥控器。")
                })?;
                let active_id = remote.active_profile().map(|p| p.id.clone()).unwrap_or_default();
                Ok(json!({
                    "ok": true,
                    "mode": "offline",
                    "remote": remote.name,
                    "profiles": remote.profiles.iter().map(|p| json!({
                        "id": p.id,
                        "name": p.name,
                        "active": p.id == active_id,
                        "keys": p.buttons.len(),
                        "layers": p.app_layers.len()
                    })).collect::<Vec<_>>()
                }))
            }
            ProfilesOp::Use { profile } => mutate_locked(&dir, cli.dry_run, |lib| {
                let remote = lib.active_remote_mut().ok_or_else(|| {
                    CliErr::new(EXIT_NOT_FOUND, "还没有添加遥控器。", "先在主程序里添加遥控器。")
                })?;
                let target = remote
                    .profiles
                    .iter()
                    .find(|p| p.id == profile || p.name == profile)
                    .map(|p| (p.id.clone(), p.name.clone()))
                    .ok_or_else(|| {
                        CliErr::new(
                            EXIT_NOT_FOUND,
                            format!("当前遥控器没有配置方案「{profile}」。"),
                            "用 profiles list 查看方案 id。",
                        )
                    })?;
                let changed = remote.active_profile_id != target.0;
                remote.active_profile_id = target.0;
                Ok((
                    None,
                    json!({
                        "ok": true,
                        "mode": "offline",
                        "dry_run": cli.dry_run,
                        "changed": changed,
                        "message": format!("已切换到配置方案「{}」。", target.1),
                    }),
                ))
            }),
        },

        Command::Keys { op } => match op {
            KeysOp::List => {
                let (lib, _) = load_lib(&dir)?;
                let remote = lib.active_remote().ok_or_else(|| {
                    CliErr::new(EXIT_NOT_FOUND, "还没有添加遥控器。", "先在主程序里添加遥控器。")
                })?;
                let profile = remote.active_profile().ok_or_else(|| {
                    CliErr::new(EXIT_NOT_FOUND, "没有可用配置方案。", "")
                })?;
                Ok(json!({
                    "ok": true,
                    "mode": "offline",
                    "remote": remote.name,
                    "profile": {"id": profile.id, "name": profile.name},
                    "keys": profile.buttons.iter().map(|b| json!({
                        "id": b.id,
                        "name": b.name,
                        "code": b.trigger,
                        "codes": b.all_triggers(),
                        "role": b.role,
                        "configurable": b.configurable(),
                        "tap": if b.action.is_none() { Value::Null } else { serde_json::to_value(&b.action).unwrap() },
                        "double": if b.double_action.is_none() { Value::Null } else { serde_json::to_value(&b.double_action).unwrap() },
                        "hold": if b.long_action.is_none() { Value::Null } else { serde_json::to_value(&b.long_action).unwrap() },
                    })).collect::<Vec<_>>()
                }))
            }
            KeysOp::Set {
                key,
                gesture,
                action,
            } => {
                let parsed = parse_action_arg(&action)?;
                let slot = gesture.to_slot();
                if slot != GestureSlot::Single
                    && matches!(parsed, Action::Voice | Action::Mouse { .. })
                {
                    return Err(CliErr::new(
                        EXIT_REJECTED,
                        "双击和长按不支持语音或鼠标按键动作。",
                        "请使用 --gesture tap。",
                    ));
                }
                if slot != GestureSlot::Long && matches!(parsed, Action::RepeatSingle) {
                    return Err(CliErr::new(
                        EXIT_REJECTED,
                        "「连发单击动作」只能用于长按手势。",
                        "请使用 --gesture hold。",
                    ));
                }
                mutate_locked(&dir, cli.dry_run, |lib| {
                    let remote = lib.active_remote_mut().ok_or_else(|| {
                        CliErr::new(EXIT_NOT_FOUND, "还没有添加遥控器。", "先在主程序里添加遥控器。")
                    })?;
                    let profile = remote.active_profile_mut().ok_or_else(|| {
                        CliErr::new(EXIT_NOT_FOUND, "没有可用配置方案。", "")
                    })?;
                    let button = profile
                        .buttons
                        .iter_mut()
                        .find(|b| b.id == key || b.name == key)
                        .ok_or_else(|| {
                            CliErr::new(
                                EXIT_NOT_FOUND,
                                format!("当前方案里没有键「{key}」。"),
                                "用 keys list 查看键 id 或准确名称。",
                            )
                        })?;
                    if !button.configurable() {
                        return Err(CliErr::new(
                            EXIT_REJECTED,
                            format!("「{}」是禁配键，不能配置。", button.name),
                            "",
                        ));
                    }
                    let btn_name = button.name.clone();
                    let is_mouse = matches!(parsed, Action::Mouse { .. });
                    match slot {
                        GestureSlot::Single => {
                            button.action = parsed;
                            if is_mouse {
                                button.double_action = Action::None;
                                button.long_action = Action::None;
                            }
                        }
                        GestureSlot::Double => button.double_action = parsed,
                        GestureSlot::Long => button.long_action = parsed,
                    }
                    let repeat_warning = if matches!(slot, GestureSlot::Long)
                        && matches!(button.long_action, Action::RepeatSingle)
                        && (button.action.is_none()
                            || matches!(
                                button.action,
                                Action::Hold { .. }
                                    | Action::Mouse { .. }
                                    | Action::Voice
                                    | Action::Grid { .. }
                                    | Action::NineKey { .. }
                                    | Action::MouseMove { .. }
                                    | Action::CheatSheet
                                    | Action::CycleProfile
                                    | Action::Macro { .. }
                                    | Action::ToggleApp { .. }
                                    | Action::File { .. }
                                    | Action::MinimizeWindow
                                    | Action::CloseWindow
                                    | Action::QuitApp
                            ))
                    {
                        Some("提示：当前「单击」未配置可连发的动作，请同时为 --gesture tap 设置按键/常见操作/文本动作后才会生效。")
                    } else {
                        None
                    };
                    let mut out = json!({
                        "ok": true,
                        "mode": "offline",
                        "dry_run": cli.dry_run,
                        "changed": true,
                        "message": if let Some(w) = repeat_warning {
                            format!("「{btn_name}」({}) 已更新。{w}", gesture.as_str())
                        } else {
                            format!("「{btn_name}」({}) 已更新。", gesture.as_str())
                        },
                    });
                    if let Some(w) = repeat_warning {
                        out["warning"] = json!(w);
                    }
                    Ok((None, out))
                })
            }
            KeysOp::Clear { key, gesture } => mutate_locked(&dir, cli.dry_run, |lib| {
                let remote = lib.active_remote_mut().ok_or_else(|| {
                    CliErr::new(EXIT_NOT_FOUND, "还没有添加遥控器。", "先在主程序里添加遥控器。")
                })?;
                let profile = remote.active_profile_mut().ok_or_else(|| {
                    CliErr::new(EXIT_NOT_FOUND, "没有可用配置方案。", "")
                })?;
                let button = profile
                    .buttons
                    .iter_mut()
                    .find(|b| b.id == key || b.name == key)
                    .ok_or_else(|| {
                        CliErr::new(
                            EXIT_NOT_FOUND,
                            format!("当前方案里没有键「{key}」。"),
                            "用 keys list 查看键 id 或准确名称。",
                        )
                    })?;
                let btn_name = button.name.clone();
                match gesture.to_slot() {
                    GestureSlot::Single => button.action = Action::None,
                    GestureSlot::Double => button.double_action = Action::None,
                    GestureSlot::Long => button.long_action = Action::None,
                }
                Ok((
                    None,
                    json!({
                        "ok": true,
                        "mode": "offline",
                        "dry_run": cli.dry_run,
                        "changed": true,
                        "message": format!("「{btn_name}」({}) 已清除。", gesture.as_str()),
                    }),
                ))
            }),
        },

        Command::Layers { op } => match op {
            LayersOp::List => {
                let (lib, _) = load_lib(&dir)?;
                let remote = lib.active_remote().ok_or_else(|| {
                    CliErr::new(EXIT_NOT_FOUND, "还没有添加遥控器。", "先在主程序里添加遥控器。")
                })?;
                let profile = remote.active_profile().ok_or_else(|| {
                    CliErr::new(EXIT_NOT_FOUND, "没有可用配置方案。", "")
                })?;
                Ok(json!({
                    "ok": true,
                    "mode": "offline",
                    "profile": {"id": profile.id, "name": profile.name},
                    "layers": profile.app_layers.iter().map(|l| json!({
                        "id": l.id,
                        "app": l.app_id,
                        "name": l.name,
                        "enabled": l.enabled,
                        "overrides": l.overrides.len(),
                    })).collect::<Vec<_>>()
                }))
            }
            LayersOp::Set {
                app,
                key,
                gesture,
                action,
                name,
            } => {
                let parsed = parse_action_arg(&action)?;
                if gesture.to_slot() != GestureSlot::Long
                    && matches!(parsed, Action::RepeatSingle)
                {
                    return Err(CliErr::new(
                        EXIT_REJECTED,
                        "「连发单击动作」只能用于长按手势。",
                        "请使用 --gesture hold。",
                    ));
                }
                let norm_app = validate_app_layer_id(&app).map_err(|e| {
                    CliErr::new(
                        EXIT_REJECTED,
                        format!("应用标识「{app}」无效：{e}"),
                        "macOS 用 Bundle ID，Windows 用 exe:程序名.exe。",
                    )
                })?;
                mutate_locked(&dir, cli.dry_run, |lib| {
                    let remote = lib.active_remote_mut().ok_or_else(|| {
                        CliErr::new(EXIT_NOT_FOUND, "还没有添加遥控器。", "先在主程序里添加遥控器。")
                    })?;
                    let profile = remote.active_profile_mut().ok_or_else(|| {
                        CliErr::new(EXIT_NOT_FOUND, "没有可用配置方案。", "")
                    })?;
                    let btn_id = profile
                        .buttons
                        .iter()
                        .find(|b| b.id == key || b.name == key)
                        .map(|b| b.id.clone())
                        .ok_or_else(|| {
                            CliErr::new(EXIT_NOT_FOUND, format!("当前方案里没有键「{key}」。"), "")
                        })?;
                    let idx = if let Some(i) = profile
                        .app_layers
                        .iter()
                        .position(|l| l.app_id.eq_ignore_ascii_case(&norm_app))
                    {
                        i
                    } else {
                        let display = if name.trim().is_empty() {
                            norm_app.clone()
                        } else {
                            name.trim().to_string()
                        };
                        profile.app_layers.push(AppLayer {
                            id: format!("layer-{}", profile.app_layers.len() + 1),
                            app_id: norm_app.clone(),
                            name: display,
                            enabled: true,
                            overrides: Default::default(),
                        });
                        profile.app_layers.len() - 1
                    };
                    profile.app_layers[idx]
                        .overrides
                        .entry(btn_id)
                        .or_default()
                        .insert(gesture.to_slot(), parsed);
                    Ok((
                        None,
                        json!({
                            "ok": true,
                            "mode": "offline",
                            "dry_run": cli.dry_run,
                            "changed": true,
                            "message": format!("已设置应用层「{norm_app}」的按键覆盖。"),
                        }),
                    ))
                })
            }
            LayersOp::Clear { app, key, gesture } => {
                let norm_app = normalize_app_layer_id(&app);
                mutate_locked(&dir, cli.dry_run, |lib| {
                    let remote = lib.active_remote_mut().ok_or_else(|| {
                        CliErr::new(EXIT_NOT_FOUND, "还没有添加遥控器。", "先在主程序里添加遥控器。")
                    })?;
                    let profile = remote.active_profile_mut().ok_or_else(|| {
                        CliErr::new(EXIT_NOT_FOUND, "没有可用配置方案。", "")
                    })?;
                    let btn_id = profile
                        .buttons
                        .iter()
                        .find(|b| b.id == key || b.name == key)
                        .map(|b| b.id.clone())
                        .ok_or_else(|| {
                            CliErr::new(EXIT_NOT_FOUND, format!("当前方案里没有键「{key}」。"), "")
                        })?;
                    let layer = profile
                        .app_layers
                        .iter_mut()
                        .find(|l| l.app_id.eq_ignore_ascii_case(&norm_app) || l.id == app)
                        .ok_or_else(|| {
                            CliErr::new(
                                EXIT_NOT_FOUND,
                                format!("当前方案没有「{app}」的应用层。"),
                                "用 layers list 查看已有的应用层。",
                            )
                        })?;
                    if let Some(map) = layer.overrides.get_mut(&btn_id) {
                        map.remove(&gesture.to_slot());
                        if map.is_empty() {
                            layer.overrides.remove(&btn_id);
                        }
                    }
                    Ok((
                        None,
                        json!({
                            "ok": true,
                            "mode": "offline",
                            "dry_run": cli.dry_run,
                            "changed": true,
                            "message": format!("已清除应用层「{norm_app}」的按键覆盖。"),
                        }),
                    ))
                })
            }
        },

        Command::Config { op } => match op {
            ConfigOp::Validate => {
                let (lib, source) = load_lib(&dir)?;
                lib.validate(Some(current_platform())).map_err(|e| {
                    CliErr::new(EXIT_REJECTED, format!("配置校验未通过：{e}"), "")
                })?;
                Ok(json!({
                    "ok": true,
                    "mode": "offline",
                    "valid": true,
                    "remotes": lib.remotes.len(),
                    "source": source.map(|p| p.file_name().unwrap_or_default().to_string_lossy().into_owned()),
                }))
            }
            ConfigOp::Migrate => mutate_locked(&dir, cli.dry_run, |lib| {
                let count = lib.remotes.len();
                Ok((
                    None,
                    json!({
                        "ok": true,
                        "mode": "offline",
                        "dry_run": cli.dry_run,
                        "remotes": count,
                        "message": "配置已升级并校验通过（Schema v2）。",
                    }),
                ))
            }),
            ConfigOp::ExportBackup { out, remote } => {
                let (lib_res, cf_res) = remotehub_core::model::load_library_and_chat_focus_raw(&dir);
                let (lib, _) = lib_res.map_err(|e| {
                    CliErr::new(EXIT_STORAGE, format!("读取配置文件失败：{e}"), "先运行 config validate 查看详情。")
                })?;
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let bundle = if let Some(target) = remote {
                    let found = lib
                        .remotes
                        .iter()
                        .find(|r| r.id == target || r.name == target)
                        .ok_or_else(|| {
                            CliErr::new(
                                EXIT_NOT_FOUND,
                                format!("找不到遥控器「{target}」。"),
                                "用 remotes list 查看遥控器 id 或名称。",
                            )
                        })?;
                    RemoteBackupBundle::from_remote(found, env!("CARGO_PKG_VERSION"), now)
                } else {
                    // Permit full-library export even when `remotes` is empty so saved settings and
                    // `chat_focus` survive backup/restore (R7-08).
                    let cf_raw_opt = cf_res.map_err(|e| {
                        CliErr::new(
                            EXIT_STORAGE,
                            format!("无法读取 chat-focus.json：{e}"),
                            "检查配置文件权限。",
                        )
                    })?;
                    let chat_focus_val = match cf_raw_opt {
                        Some(raw) => {
                            let cfg = remotehub_runtime::parse_persisted_chat_focus_json(&raw)
                                .map_err(|e| {
                                    CliErr::new(
                                        EXIT_REJECTED,
                                        format!("chat-focus.json 解析失败，无法导出完整备份：{e}"),
                                        "修复或备份 chat-focus.json 后重试。",
                                    )
                                })?;
                            Some(serde_json::to_value(&cfg).map_err(|e| {
                                CliErr::new(EXIT_REJECTED, format!("序列化 chat-focus 失败：{e}"), "")
                            })?)
                        }
                        None => {
                            // Explicitly encode default chat-focus state in full library backups so
                            // restoring with `--replace` onto a machine with an existing whitelist
                            // cleanly resets target chat-focus instead of leaking stale entries (R6-07)!
                            Some(
                                serde_json::to_value(remotehub_runtime::ChatFocusConfig::default())
                                    .map_err(|e| {
                                        CliErr::new(
                                            EXIT_REJECTED,
                                            format!("序列化默认 chat-focus 失败：{e}"),
                                            "",
                                        )
                                    })?,
                            )
                        }
                    };
                    RemoteBackupBundle::from_library_full(
                        &lib,
                        chat_focus_val,
                        env!("CARGO_PKG_VERSION"),
                        now,
                    )
                };
                let text = bundle
                    .to_json_pretty(Some(current_platform()))
                    .map_err(|e| CliErr::new(EXIT_REJECTED, format!("备份校验失败：{e}"), ""))?;
                if !cli.dry_run {
                    atomic_write(&out, text.as_bytes()).map_err(|e| {
                        CliErr::new(EXIT_STORAGE, format!("写入备份失败：{e}"), "检查输出路径权限。")
                    })?;
                }
                Ok(json!({
                    "ok": true,
                    "mode": "offline",
                    "dry_run": cli.dry_run,
                    "remotes": bundle.remotes.len(),
                    "has_chat_focus": bundle.chat_focus.is_some(),
                    "path": out.display().to_string(),
                    "message": format!("已导出完整备份（含配置、图片、聊天聚焦与按键初始报文）到 {}", out.display()),
                }))
            }
            ConfigOp::ImportBackup { file, replace } => {
                let raw = std::fs::read_to_string(&file).map_err(|e| {
                    CliErr::new(EXIT_STORAGE, format!("无法读取备份文件：{e}"), "检查文件路径是否正确。")
                })?;
                let payload = parse_import_json(&raw, Some(current_platform())).map_err(|e| {
                    CliErr::new(EXIT_REJECTED, format!("备份文件无效：{e}"), "")
                })?;
                let is_full_library_backup = matches!(
                    &payload,
                    remotehub_core::model::ImportedConfigPayload::Remotes { scope, .. }
                        if scope == "library"
                );
                let imported_chat_focus: Option<remotehub_runtime::ChatFocusConfig> = match &payload {
                    remotehub_core::model::ImportedConfigPayload::Remotes {
                        chat_focus: Some(cf_val),
                        ..
                    } => {
                        let cfg = remotehub_runtime::parse_persisted_chat_focus_value(cf_val)
                            .map_err(|e| {
                                CliErr::new(
                                    EXIT_REJECTED,
                                    format!("备份中的 chat_focus 配置无效：{e}"),
                                    "",
                                )
                            })?;
                        Some(cfg)
                    }
                    // When replacing the whole library from a full backup that omitted `chat_focus`,
                    // explicitly reset target `chat-focus.json` to default instead of keeping stale entries (R6-07).
                    _ if replace && is_full_library_backup => {
                        Some(remotehub_runtime::ChatFocusConfig::default())
                    }
                    _ => None,
                };
                mutate_locked(&dir, cli.dry_run, |lib| {
                    let cf_text = if let Some(ref cf) = imported_chat_focus {
                        // Protect an existing corrupt / structurally invalid chat-focus.json from silent overwrite (R5-06)
                        let cf_path = dir.join("chat-focus.json");
                        match std::fs::read_to_string(&cf_path) {
                            Ok(existing_raw) => {
                                if let Err(e) =
                                    remotehub_runtime::parse_persisted_chat_focus_json(&existing_raw)
                                {
                                    return Err(CliErr::new(
                                        EXIT_REJECTED,
                                        format!("现有 chat-focus.json 已损坏，已阻止覆盖：{e}"),
                                        "请先备份或修复现有 chat-focus.json 后再导入。",
                                    ));
                                }
                            }
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                            Err(e) => {
                                return Err(CliErr::new(
                                    EXIT_STORAGE,
                                    format!("无法读取现有 chat-focus.json，已阻止覆盖：{e}"),
                                    "检查配置目录权限。",
                                ));
                            }
                        }
                        Some(serde_json::to_string_pretty(cf).map_err(|e| {
                            CliErr::new(EXIT_STORAGE, format!("序列化 chat-focus 失败：{e}"), "")
                        })?)
                    } else {
                        None
                    };
                    let summary = lib
                        .apply_imported_payload(payload, replace)
                        .map_err(|e| CliErr::new(EXIT_REJECTED, format!("导入失败：{e}"), ""))?;
                    // Share exact same post-import normalization as desktop GUI (R5-07)!
                    remotehub_runtime::normalize_imported_library_with_chat_focus(
                        lib,
                        imported_chat_focus.as_ref(),
                    );
                    Ok((
                        cf_text,
                        json!({
                            "ok": true,
                            "mode": "offline",
                            "dry_run": cli.dry_run,
                            "chat_focus_restored": imported_chat_focus.is_some(),
                            "summary": summary,
                            "message": format!(
                                "已导入 {} 只遥控器、{} 套方案、{} 颗按键（含 {} 条原始报文与 {} 张图片）。",
                                summary.imported_remotes,
                                summary.imported_profiles,
                                summary.imported_buttons,
                                summary.raw_packets_present,
                                summary.photos_present
                            ),
                        }),
                    ))
                })
            }
        },
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let json_out = cli.json;
    match run(cli) {
        Ok(val) => {
            if json_out {
                println!("{}", serde_json::to_string_pretty(&val).unwrap());
            } else if let Some(msg) = val.get("message").and_then(Value::as_str) {
                println!("{msg}");
            } else {
                println!("{}", serde_json::to_string_pretty(&val).unwrap());
            }
            ExitCode::from(EXIT_OK)
        }
        Err(err) => {
            if json_out {
                println!("{}", serde_json::to_string_pretty(&err.to_json()).unwrap());
            } else {
                eprintln!("{}", err.message);
                if !err.hint.is_empty() {
                    eprintln!("提示：{}", err.hint);
                }
            }
            ExitCode::from(err.code)
        }
    }
}
