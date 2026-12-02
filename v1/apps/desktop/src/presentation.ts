/**
 * Pure presentation, OS-native shortcut formatting, and 1-click Action Palette.
 * Ported faithfully from 0.3.2 `presentation.py` with zero low-level jargon.
 */

import type {
  ActionData,
  AppLayerData,
  ButtonData,
  CommonActionEntry,
  ProfileData,
  RemoteData,
  RemoteLibraryData,
} from "./types";

const MAC_GLYPHS: Record<string, string> = {
  ctrl: "⌃",
  alt: "⌥",
  shift: "⇧",
  cmd: "⌘",
  rctrl: "右⌃",
  ralt: "右⌥",
  rshift: "右⇧",
  rcmd: "右⌘",
};

const MAC_ORDER = ["ctrl", "alt", "shift", "cmd", "rctrl", "ralt", "rshift", "rcmd"] as const;

const SPECIAL_LABELS: Record<string, string> = {
  enter: "↩",
  esc: "Esc",
  tab: "Tab",
  space: "Space",
  backspace: "⌫",
  delete: "Del",
  insert: "Ins",
  home: "Home",
  end: "End",
  pageup: "PgUp",
  pagedown: "PgDn",
  up: "↑",
  down: "↓",
  left: "←",
  right: "→",
  print_screen: "PrtSc",
};

export const MOUSE_TITLES: Record<string, string> = {
  left: "鼠标左键",
  right: "鼠标右键",
  middle: "鼠标中键",
  left_double: "鼠标左键双击",
};

export const KIND_TITLES: Record<string, string> = {
  shortcut: "按键 / 组合键",
  text: "输入文本",
  macro: "多步动作链",
  toggle_app: "打开 / 收起 App",
  file: "打开文件",
  mac_shortcut: "运行快捷指令",
  voice: "语音输入",
  grid: "九宫格面板",
  nine_key: "九键输入",
  cheat_sheet: "键位速查浮层",
  cycle_profile: "循环切换方案",
  ui_element: "界面控件动作",
  app_menu: "应用菜单命令",
  hold: "按住修饰键",
  latch: "保持修饰键",
  minimize_window: "收起当前窗口",
  close_window: "关闭当前窗口",
  quit_app: "退出当前应用",
  mouse: "鼠标按键",
  mouse_move: "鼠标移动模式",
  repeat_single: "连发单击动作",
};

/** Common operations safe to fire over and over; mirrors `REPEATABLE_COMMON` in runtime/engine.rs. */
export const REPEATABLE_COMMON = new Set([
  "scroll_up",
  "scroll_down",
  "page_up",
  "page_down",
  "volume_up",
  "volume_down",
  "previous_track",
  "next_track",
  "next_tab",
  "previous_tab",
  "next_window",
  "previous_window",
  "space_left",
  "space_right",
  "win_desktop_left",
  "win_desktop_right",
  "undo",
]);

export function canRepeatSingleAction(action: ActionData | undefined): boolean {
  if (!action || action.kind === "none") return false;
  if (action.kind === "common") return REPEATABLE_COMMON.has(action.target ?? "");
  return ["shortcut", "text", "ui_element", "app_menu", "mac_shortcut"].includes(action.kind);
}

export interface PaletteGroup {
  group: string;
  items: { id: string; title: string }[];
}

const RAW_PALETTE: readonly [string, readonly string[]][] = [
  ["按键与应用", ["shortcut", "text", "macro", "toggle_app", "file", "mac_shortcut", "hold", "latch"]],
  ["鼠标", ["mouse:left", "mouse:right", "mouse:middle", "mouse_move"]],
  ["界面与菜单", ["ui_element", "app_menu"]],
  ["浮层与方案", ["grid", "cheat_sheet", "cycle_profile", "nine_key"]],
  [
    "窗口",
    [
      "minimize_window",
      "common:maximize_window",
      "common:snap_left",
      "common:snap_right",
      "close_window",
      "quit_app",
    ],
  ],
  ["滚动与翻页", ["common:scroll_up", "common:scroll_down", "common:page_up", "common:page_down"]],
  [
    "媒体",
    [
      "common:volume_up",
      "common:volume_down",
      "common:mute",
      "common:play_pause",
      "common:previous_track",
      "common:next_track",
    ],
  ],
  [
    "编辑",
    [
      "common:copy",
      "common:paste",
      "common:cut",
      "common:undo",
      "common:select_all",
      "common:find",
      "common:save",
    ],
  ],
  [
    "切换与浏览",
    [
      "common:app_switcher",
      "common:switch_app",
      "common:previous_app",
      "common:next_window",
      "common:previous_window",
      "common:next_tab",
      "common:previous_tab",
    ],
  ],
  [
    "桌面与窗口总览",
    [
      "common:overview",
      "common:app_overview",
      "common:show_desktop",
      "common:space_left",
      "common:space_right",
      "common:win_desktop_left",
      "common:win_desktop_right",
    ],
  ],
  [
    "导航与搜索",
    [
      "common:file_explorer",
      "common:clipboard_history",
      "common:dock",
      "common:toggle_dock",
      "common:menu_bar",
      "common:status_menu",
      "common:system_search",
      "common:finder_search",
    ],
  ],
  ["输入法", ["common:previous_input", "common:next_input", "common:win_input_switch"]],
  [
    "截图与录屏",
    [
      "common:screenshot_region",
      "common:screenshot",
      "common:screenshot_full",
      "common:screenshot_region_clipboard",
      "common:screenshot_full_clipboard",
    ],
  ],
  // v0.3.1 「高级导航」 (macOS keyboard navigation hotkeys 9–11).
  ["高级导航", ["common:focus_next_window", "common:focus_toolbar", "common:focus_floating"]],
  [
    "系统",
    [
      "common:system_settings",
      "common:task_manager",
      "common:lock_screen",
      "common:fullscreen",
      "common:hide_current_app",
    ],
  ],
];

const MAC_ONLY_COMMON = new Set([
  // v0.3.1 MAC_ONLY_ACTIONS: Windows has no same-app window cycling.
  "next_window",
  "previous_window",
  "focus_next_window",
  "focus_toolbar",
  "focus_floating",
  "app_overview",
  "space_left",
  "space_right",
  "menu_bar",
  "status_menu",
  "toggle_dock",
  "dock",
  "previous_input",
  "next_input",
  "finder_search",
  "screenshot_region",
  "screenshot_full",
  "screenshot_region_clipboard",
  "screenshot_full_clipboard",
]);

const WIN_ONLY_COMMON = new Set([
  "file_explorer",
  "clipboard_history",
  "win_input_switch",
  "win_desktop_left",
  "win_desktop_right",
  "snap_left",
  "snap_right",
  "maximize_window",
  "task_manager",
]);

/**
 * 「按一下开始，再按结束」 on a remote whose own microphone speaks ATV Voice (Google's remote):
 * the compatible batch sends no audio for a tap and resumes ~1.7 s after the release, so the
 * first ~3 s are lost (measured 2026-11-30). Hold-to-talk streams within 0.35 s.
 */
export function toggleLosesVoiceStart(remote: Pick<RemoteData, "voice_protocol" | "voice">): boolean {
  return (
    remote.voice_protocol === "atv_voice" &&
    remote.voice.mic_source === "remote" &&
    remote.voice.record_mode === "toggle"
  );
}

export function isMacPlatform(platform: string): boolean {
  return platform === "darwin" || platform === "macos";
}

export function isWinPlatform(platform: string): boolean {
  return platform === "windows" || platform === "win32";
}

export function filterCommonActionsForPlatform(
  commonActions: CommonActionEntry[],
  platform: string
): CommonActionEntry[] {
  const isMac = isMacPlatform(platform);
  const isWin = isWinPlatform(platform);
  return commonActions.filter((c) => {
    if (MAC_ONLY_COMMON.has(c.target) && !isMac) return false;
    if (WIN_ONLY_COMMON.has(c.target) && !isWin) return false;
    return true;
  });
}

export function kindTitle(ident: string, platform: string): string {
  if (ident === "hold") {
    return isMacPlatform(platform) ? "按住 ⌘ / ⇧ 等键" : "按住 Ctrl / Shift 等键";
  }
  if (ident === "latch") {
    return isMacPlatform(platform) ? "保持 ⌘ / ⇧ 等键" : "保持 Ctrl / Shift 等键";
  }
  return KIND_TITLES[ident] ?? ident;
}

export function buildPalette(
  commonActions: CommonActionEntry[],
  platform: string,
  gesture: "single" | "double" | "long"
): PaletteGroup[] {
  const commonMap = new Map(commonActions.map((c) => [c.target, c.name]));
  const isMac = isMacPlatform(platform);
  const isWin = isWinPlatform(platform);
  const groups: PaletteGroup[] = [];

  if (gesture === "long") {
    groups.push({
      group: "长按连发",
      items: [{ id: "repeat_single", title: "连发单击动作" }],
    });
  }

  for (const [group, ids] of RAW_PALETTE) {
    const items: { id: string; title: string }[] = [];
    for (const id of ids) {
      if (id === "mac_shortcut" && !isMac) continue;
      if (gesture !== "single" && (id.startsWith("mouse:") || id === "voice")) continue;
      if (id.startsWith("common:")) {
        const key = id.slice("common:".length);
        if (MAC_ONLY_COMMON.has(key) && !isMac) continue;
        if (WIN_ONLY_COMMON.has(key) && !isWin) continue;
        const name = commonMap.get(key);
        if (name) {
          items.push({ id, title: name });
        }
      } else if (id.startsWith("mouse:")) {
        const key = id.slice("mouse:".length);
        items.push({ id, title: MOUSE_TITLES[key] ?? "鼠标按键" });
      } else {
        items.push({ id, title: kindTitle(id, platform) });
      }
    }
    if (items.length > 0) {
      groups.push({ group, items });
    }
  }
  return groups;
}

export function chipId(action: ActionData): string {
  if (!action || action.kind === "none") return "none";
  if (action.kind === "hold") return action.target === "latch" ? "latch" : "hold";
  if (action.kind === "mouse") return `mouse:${action.target ?? "left"}`;
  if (action.kind === "common") return `common:${action.target ?? ""}`;
  return action.kind;
}

export function needsInlineEditor(chip: string): boolean {
  return [
    "shortcut",
    "text",
    "toggle_app",
    "file",
    "hold",
    "latch",
    "grid",
    "macro",
    "ui_element",
    "app_menu",
    "nine_key",
    "mouse_move",
    "mac_shortcut",
  ].includes(chip);
}

export function defaultActionForChip(id: string): ActionData {
  if (id.startsWith("common:")) {
    return { kind: "common", target: id.slice("common:".length) };
  }
  if (id.startsWith("mouse:")) {
    return { kind: "mouse", target: id.slice("mouse:".length) };
  }
  switch (id) {
    case "shortcut":
      return { kind: "shortcut", keys: [] };
    case "hold":
      return { kind: "hold", keys: ["shift"], target: "hold" };
    case "latch":
      return { kind: "hold", keys: ["cmd"], target: "latch" };
    case "toggle_app":
      return { kind: "toggle_app", target: "" };
    case "file":
      return { kind: "file", target: "", application: "" };
    case "text":
      return { kind: "text", text: "", enter: false };
    case "grid":
      return {
        kind: "grid",
        target: "",
        cells: Array.from({ length: 9 }, () => ({ title: "", action: { kind: "none" } })),
      };
    case "macro":
      return {
        kind: "macro",
        target: "",
        steps: [{ action: { kind: "common", target: "copy" }, delay_ms: 120 }],
      };
    case "nine_key":
      return { kind: "nine_key", spec: {} };
    case "mouse_move":
      return { kind: "mouse_move", spec: {} };
    case "ui_element":
      return {
        kind: "ui_element",
        application: "",
        target: "press",
        spec: { role: "AXButton", label: "", signature: "0".repeat(64) },
      };
    case "app_menu":
      return { kind: "app_menu", application: "", spec: { path: [] } };
    case "mac_shortcut":
      return { kind: "mac_shortcut", target: "" };
    default:
      return { kind: id };
  }
}

export function keyLabel(keys: string[] | undefined, platform: string): string {
  if (!keys || keys.length === 0) return "未录制";
  const isMac = isMacPlatform(platform);
  const isWin = isWinPlatform(platform);
  const mods = MAC_ORDER.filter((m) => keys.includes(m));
  const rest = keys.filter((k) => !(MAC_ORDER as readonly string[]).includes(k));
  const main = rest.map((k) => SPECIAL_LABELS[k] ?? k.toUpperCase());

  if (isMac) {
    if (mods.length === 1 && main.length === 0) {
      const singleMod: Record<string, string> = {
        alt: "⌥ Option",
        ctrl: "⌃ Control",
        cmd: "⌘ Command",
        shift: "⇧ Shift",
        ralt: "右 ⌥ Option",
        rctrl: "右 ⌃ Control",
        rcmd: "右 ⌘ Command",
        rshift: "右 ⇧ Shift",
      };
      return singleMod[mods[0]] ?? MAC_GLYPHS[mods[0]];
    }
    return mods.map((m) => MAC_GLYPHS[m]).join("") + main.join("");
  }

  const pcNames: Record<string, string> = {
    ctrl: "Ctrl",
    alt: "Alt",
    shift: "Shift",
    cmd: isWin ? "Win" : "Super",
    rctrl: "右 Ctrl",
    ralt: "右 Alt",
    rshift: "右 Shift",
    rcmd: isWin ? "右 Win" : "右 Super",
  };
  return [...mods.map((m) => pcNames[m] ?? m), ...main].join(" + ");
}

function cleanFileName(raw: string, stripAppExt: boolean): string {
  const normalized = raw.replace(/\\/g, "/");
  const base = normalized.split("/").filter(Boolean).pop() ?? raw;
  if (!stripAppExt) return base;
  return base.replace(/\.(app|exe|lnk|desktop)$/i, "");
}

export function actionText(
  action: ActionData | undefined,
  commonMap: ReadonlyMap<string, string>,
  platform: string
): string {
  if (!action || action.kind === "none") return "未设置";
  switch (action.kind) {
    case "common":
      return commonMap.get(action.target ?? "") ?? "常见操作";
    case "shortcut":
      return keyLabel(action.keys, platform);
    case "hold":
      return (
        (action.target === "latch" ? "保持 " : "按住 ") +
        keyLabel(action.keys, platform) +
        (action.target === "latch" ? "（再按取消）" : " 不放")
      );
    case "mouse":
      return MOUSE_TITLES[action.target ?? "left"] ?? "鼠标按键";
    case "text": {
      const preview = (action.text ?? "").replace(/\s+/g, " ").trim();
      const short = preview.length > 18 ? `${preview.slice(0, 18)}…` : preview || "空白字符";
      return `${action.enter ? "文本并回车" : "输入文本"} · ${short}`;
    }
    case "toggle_app":
    case "app":
      return action.target ? `App · ${cleanFileName(action.target, true)}` : "打开 / 收起 App";
    case "file":
      return action.target ? `文件 · ${cleanFileName(action.target, false)}` : "打开文件";
    case "mac_shortcut":
      return action.target ? `快捷指令 · ${action.target}` : "运行快捷指令";
    case "grid": {
      const count = (action.cells ?? []).filter((c) => c.action?.kind !== "none").length;
      return action.target?.trim() ? `九宫格 · ${action.target.trim()}` : `九宫格（${count} 格）`;
    }
    case "macro": {
      const count = (action.steps ?? []).length;
      return action.target?.trim()
        ? `动作链 · ${action.target.trim()}`
        : count > 0
          ? `动作链（${count} 步）`
          : "多步动作链";
    }
    case "ui_element": {
      const label = String((action.spec as Record<string, unknown> | undefined)?.label ?? "").trim();
      const op = action.target === "focus" ? "聚焦" : "点击";
      return label ? `${op} · ${label}` : "界面控件动作";
    }
    case "app_menu": {
      const path = ((action.spec as Record<string, unknown> | undefined)?.path as string[] | undefined) ?? [];
      return path.length ? `菜单 · ${path.join(" → ")}` : "应用菜单命令";
    }
    case "repeat_single":
      return "连发单击动作";
    default:
      return kindTitle(action.kind, platform);
  }
}

/** Plain-language explanation of what an action does once mapped (v0.3.1 `chip_hint`), shown
 * when hovering an action, gesture or control for about a second. */
const KIND_HINTS: Record<string, string> = {
  none: "这个键还没有动作。从下面选一个，点一下即保存。",
  shortcut: "点「点击录制」，再按一个键或组合键；Esc 也可以录制，识别到后自动保存。系统保留的快捷键可能先由系统执行。",
  text: "保存后，按遥控器键粘贴到当前光标位置；勾选「输入后自动按回车」可在粘贴后自动发送。",
  macro:
    "按顺序依次执行多步操作（如：聚焦区域 → 翻页，或 粘贴提示词 → 等待 120 ms → 按回车发送）；执行等待期间按返回键可随时中止。",
  grid: "弹出 3×3 可视化动作面板；按遥控器数字键 1–9 直接执行，或用方向键选择、确定执行、返回收起。",
  ui_element:
    "通过系统辅助功能直接点击没有快捷键的按钮，或先聚焦到指定滚动/输入区域（推荐放进应用层或动作链）。",
  app_menu: "直接调用目标应用顶部菜单栏中的命令（如 显示 → 隐藏侧边栏），不依赖且不占用快捷键。",
  mouse: "模拟对应鼠标按键（在物理键上会独占整颗按键：短按单击 · 连按双击 · 按住不放即为鼠标长按）。",
  "mouse:left": "当前光标处模拟鼠标左键（独占整颗按键：短按左击 · 连按双击 · 按住不放即鼠标长按，松手释放）。",
  "mouse:right": "当前光标处模拟鼠标右键（独占整颗按键：短按右击 · 按住不放即保持按下，松手释放）。",
  "mouse:middle": "当前光标处模拟鼠标中键（独占整颗按键：短按中键点击 · 按住不放即保持按下，松手释放）。",
  mouse_move:
    "进入鼠标移动模式（支持单击/双击/长按触发）：用方向键移动光标（按住加速、支持斜向），确定键左击/长按拖拽/连按双击，且点击后保持在模式内；再按触发键或返回键退出。",
  app: "旧配置：每次按下都打开这个应用。改用「打开 / 收起 App」可在前台时收起。",
  toggle_app: "未运行时启动；在后台时显示；已在前台时收起。",
  file: "用系统默认应用打开，也可以指定打开方式。",
  mac_shortcut: "直接运行 macOS「快捷指令」App 中已有的快捷指令（支持下拉选择或输入名称）。",
  minimize_window: "只收起按下时的当前窗口，不关闭它，也不收起应用的其他窗口。",
  close_window: "关闭按下时的前台窗口，保留应用自己的保存提示。",
  quit_app: "请求退出按下时的前台应用，不强制结束进程。",
  voice: "录音方式与识别快捷键在「语音设置」页设置。",
  nine_key: "打开九键浮层。在「设置九键键位」按提示点遥控器图上的对应键。",
  common: "使用本机系统默认快捷键；若已自行更改，请改用「按键 / 组合键」。",
  cheat_sheet: "在屏幕中央显示当前生效的遥控器键位图；按住不放松手即收起，轻点可固定查看。",
  cycle_profile: "按一下切换到同遥控器的下一套配置方案（A → B → C → A），并在屏幕上方弹出当前方案提示。",
  "common:switch_app": "按系统最近使用顺序切换应用；不按图标栏顺序逐个启动。",
  "common:app_switcher": "按一次显示所有应用；继续按切换下一个，停顿 1 秒打开。左右键选择，确定打开，返回取消。",
  hold: "例如按住 Shift 再按方向键选择文字；松开遥控器按键就放开它。",
  latch: "例如保持 Command 后按 Tab 选择应用；再按一次取消保持。断连或退出也会取消。",
  "common:previous_app": "按系统应用切换器的反向顺序切换。",
  "common:dock": "把键盘焦点移到 Dock / 任务栏，再用方向键选择、回车打开。",
  "common:system_settings": "打开本机的系统设置。",
  "common:screenshot": "使用本机截图工具；按键可能因系统或应用版本不同。",
  repeat_single:
    "按住不放时每隔 80ms 连续触发当前「单击」动作（如连续删除、快速翻页），松手即停；可与「双击」同时开启。",
};

const WIN_HINTS: Record<string, string> = {
  shortcut: "点「点击录制」，再按一个键或组合键；Esc 也可以录制。Win+L 不用学习，直接选「系统 → 锁屏」。",
  ui_element: "通过 Windows UI 自动化直接点击界面按钮，或先聚焦到指定滚动/输入区域（推荐放进应用层或动作链）。",
  app_menu: "直接调用目标窗口顶部菜单栏中的命令（兼容传统菜单栏与现代应用菜单），不占用快捷键。",
  hold: "例如按住 Shift 再按方向键选择文字，或按住 Ctrl 配合滚轮缩放；松开遥控器按键即放开。",
  latch: "例如保持 Ctrl 或 Alt 后继续按其他键；再按一次取消保持。断连或退出也会取消。",
  "common:hide_current_app": "发送 Win+↓；最大化窗口先还原，再按可最小化。不是 macOS 的隐藏整个应用。",
  "common:overview": "发送 Win+Tab 打开任务视图。",
  "common:screenshot": "发送 Win+Shift+S 打开截图选区；框选后自动复制或进入截图工具。",
  "common:fullscreen": "发送 F11；是否支持全屏由当前应用决定。",
  "common:file_explorer": "发送 Win+E 打开文件资源管理器。",
  "common:clipboard_history": "发送 Win+V 打开剪贴板历史（需在系统设置 → 剪贴板中开启剪贴板历史记录）。",
  "common:win_input_switch": "发送 Win+Space 切换输入法或键盘布局。",
  "common:win_desktop_left": "发送 Ctrl+Win+← 切换到左侧虚拟桌面。",
  "common:win_desktop_right": "发送 Ctrl+Win+→ 切换到右侧虚拟桌面。",
  "common:snap_left": "发送 Win+← 将当前窗口贴靠到屏幕左半侧。",
  "common:snap_right": "发送 Win+→ 将当前窗口贴靠到屏幕右半侧。",
  "common:maximize_window": "发送 Win+↑ 最大化当前窗口。",
  "common:task_manager": "发送 Ctrl+Shift+Esc 直接打开任务管理器。",
  "common:lock_screen": "直接调用 Windows LockWorkStation 安全锁屏，不受输入法或修饰键状态影响。",
  quit_app: "请求关闭前台应用同一进程的窗口，保留保存提示；有些应用仍会驻留系统托盘。",
};

const LINUX_HINTS: Record<string, string> = {
  text: "保存后按遥控器键粘贴到光标处；X11 下识别到终端窗口时会自动改用 Ctrl+Shift+V 粘贴。",
  hold: "例如按住 Shift 再按方向键选择文字，或按住 Ctrl 配合滚轮缩放；松开遥控器按键即放开。",
  latch: "例如保持 Super 或 Alt 后继续按其他键；再按一次取消保持。断连或退出也会取消。",
  toggle_app: "X11 下支持启动、切换至前台与收起；Wayland 会话下受协议安全限制仅执行启动。",
  "common:screenshot": "发送 PrintScreen 键调用当前桌面环境的截图工具。",
  "common:lock_screen": "调用 loginctl / xdg-screensaver 锁定当前桌面会话。",
};

/** macOS operations run through the system's own keyboard shortcuts (read when executed). */
const MAC_SYSTEM_HOTKEY_DETAILS: Record<string, string> = {
  dock: "将焦点移到 Dock，方向键选择、回车打开、Esc 退出。",
  overview: "",
  show_desktop: "",
  system_search: "",
  next_window: "",
  previous_window: "在下一窗口的快捷键上加 Shift 切到上一个窗口。",
  app_overview: "只展开前台应用的窗口，不是所有应用的窗口总览。",
  space_left: "切换到左侧桌面空间或全屏应用；没有相邻空间时不切换。",
  space_right: "切换到右侧桌面空间或全屏应用；没有相邻空间时不切换。",
  menu_bar: "",
  status_menu: "",
  toggle_dock: "切换 Dock 的自动隐藏状态，不是将操作焦点移到 Dock。",
  previous_input: "切换输入法；需先在 macOS 添加多个输入法。",
  next_input: "切换输入法；需先在 macOS 添加多个输入法。",
  finder_search: "",
  focus_next_window: "",
  focus_toolbar: "",
  focus_floating: "",
  screenshot: "打开截图与录屏工具栏，由你选择截图或录屏，不自动开始录制。",
  screenshot_region: "进入区域选择，需要鼠标框选；按 Esc 取消。截图保存到系统配置的位置。",
  screenshot_full: "立即截取屏幕，保存到系统配置的位置。",
  screenshot_region_clipboard: "进入区域选择，需要鼠标框选；按 Esc 取消。结果复制到剪贴板。",
  screenshot_full_clipboard: "立即截取屏幕并复制到剪贴板。",
};

export function chipHint(ident: string, platform: string): string {
  if (isWinPlatform(platform) && WIN_HINTS[ident]) return WIN_HINTS[ident];
  if (platform.startsWith("linux") && LINUX_HINTS[ident]) return LINUX_HINTS[ident];
  const operation = ident.startsWith("common:") ? ident.slice("common:".length) : "";
  if (isMacPlatform(platform) && operation in MAC_SYSTEM_HOTKEY_DETAILS) {
    return `${MAC_SYSTEM_HOTKEY_DETAILS[operation]}每次执行时读取当前系统设置里的快捷键，改过也会自动跟上。`;
  }
  return KIND_HINTS[ident] ?? (ident.startsWith("common:") ? KIND_HINTS.common : "");
}

export function isButtonConfigurable(btn: ButtonData): boolean {
  return btn.id !== "tv-power" && btn.id !== "tv-tv";
}

export function isVoiceButton(btn: ButtonData | null): boolean {
  if (!btn) return false;
  return btn.role === "voice" || btn.id === "tv-voice";
}

export function effectiveButton(btn: ButtonData, layer: AppLayerData | null): ButtonData {
  if (!layer || !isButtonConfigurable(btn)) return btn;
  const ov = layer.overrides[btn.id];
  if (!ov) return btn;
  const single = ov.single ?? btn.action;
  if (single.kind === "mouse") {
    return {
      ...btn,
      action: single,
      double_action: { kind: "none" },
      long_action: { kind: "none" },
    };
  }
  return {
    ...btn,
    action: single,
    double_action: ov.double ?? btn.double_action,
    long_action: ov.long ?? btn.long_action,
  };
}

/** App-layer double/long overrides that can never fire: the key's single action there is a mouse
 *  button (inherited or overridden), and a mouse key owns the whole press. Returns the profile
 *  without them and how many slots were dropped. */
export function pruneMouseShadowedOverrides(profile: ProfileData): { profile: ProfileData; pruned: number } {
  let pruned = 0;
  const byId = new Map(profile.buttons.map((b) => [b.id, b]));
  const layers = profile.app_layers.map((layer) => {
    let changed = false;
    const overrides: AppLayerData["overrides"] = {};
    for (const [btnId, ov] of Object.entries(layer.overrides)) {
      const btn = byId.get(btnId);
      const single = ov.single ?? btn?.action;
      if (btn && isButtonConfigurable(btn) && single?.kind === "mouse" && (ov.double || ov.long)) {
        pruned += (ov.double ? 1 : 0) + (ov.long ? 1 : 0);
        changed = true;
        if (ov.single) overrides[btnId] = { single: ov.single };
        continue;
      }
      overrides[btnId] = ov;
    }
    return changed ? { ...layer, overrides } : layer;
  });
  return pruned > 0 ? { profile: { ...profile, app_layers: layers }, pruned } : { profile, pruned };
}

/** Why `action` cannot run on `platform` (an imported config from the other system), or null. */
export function platformUnsupported(action: ActionData | undefined, platform: string): string | null {
  if (!action) return null;
  const mac = isMacPlatform(platform);
  const win = isWinPlatform(platform);
  if (action.kind === "mac_shortcut" && !mac) return "快捷指令只能在 macOS 上运行";
  if (action.kind === "common" && action.target) {
    const t = action.target;
    // Windows runs 「聚焦 Dock」 as focusing the taskbar.
    if (!mac && MAC_ONLY_COMMON.has(t) && !(win && t === "dock")) return "这个常见操作只在 macOS 上可用";
    if (!win && WIN_ONLY_COMMON.has(t)) return "这个常见操作只在 Windows 上可用";
  }
  for (const step of action.steps ?? []) {
    const why = platformUnsupported(step.action, platform);
    if (why) return `动作链里有步骤无法执行（${why}）`;
  }
  for (const cell of action.cells ?? []) {
    const why = platformUnsupported(cell.action, platform);
    if (why) return `九宫格里有格位无法执行（${why}）`;
  }
  return null;
}

export interface ImportWarnings {
  /** Button slots whose action cannot run on this system. */
  unsupported: number;
  /** App-layer double/long overrides a mouse key would swallow. */
  mouseShadowed: number;
  /** Nine-key actions whose registered layout misses required keys. */
  nineKeyIncomplete: number;
}

/** Problems in a library that the editor would not let you create, for the import message. */
export function importWarnings(library: RemoteLibraryData, platform: string): ImportWarnings {
  const out: ImportWarnings = { unsupported: 0, mouseShadowed: 0, nineKeyIncomplete: 0 };
  const visit = (a: ActionData | undefined) => {
    if (!a) return;
    if (platformUnsupported(a, platform)) out.unsupported += 1;
    const bindings = (a.spec as { bindings?: Record<string, string> } | undefined)?.bindings;
    if (a.kind === "nine_key" && bindings && Object.keys(bindings).length > 0) {
      if (NINE_KEY_REQUIRED.some((slot) => !bindings[slot])) out.nineKeyIncomplete += 1;
    }
  };
  for (const remote of library.remotes) {
    for (const profile of remote.profiles) {
      for (const b of profile.buttons) [b.action, b.double_action, b.long_action].forEach(visit);
      for (const layer of profile.app_layers) {
        for (const ov of Object.values(layer.overrides)) [ov.single, ov.double, ov.long].forEach(visit);
      }
      out.mouseShadowed += pruneMouseShadowedOverrides(profile).pruned;
    }
  }
  return out;
}

/** Slots the runtime needs before it opens nine-key input (`REQUIRED_BINDING_ROLES` in core). */
const NINE_KEY_REQUIRED = [
  ..."0123456789".split(""),
  "symbols",
  "mode",
  "left",
  "confirm",
  "right",
];

export function importWarningText(w: ImportWarnings): string {
  const parts: string[] = [];
  if (w.unsupported > 0) parts.push(`${w.unsupported} 个按键动作在当前系统无法执行（已保留，按键详情里有标注）`);
  if (w.mouseShadowed > 0)
    parts.push(`${w.mouseShadowed} 个应用层双击/长按被鼠标键屏蔽，不会触发`);
  if (w.nineKeyIncomplete > 0) parts.push(`${w.nineKeyIncomplete} 个九键输入的键位不完整，需重新「设置九键键位」`);
  return parts.length > 0 ? `注意：${parts.join("；")}。` : "";
}

export function buttonHasAnyAction(btn: ButtonData): boolean {
  return (
    btn.action.kind !== "none" ||
    btn.double_action.kind !== "none" ||
    btn.long_action.kind !== "none"
  );
}

export function calloutMeta(
  btn: ButtonData,
  layer: AppLayerData | null,
  commonMap: ReadonlyMap<string, string>,
  platform: string
): { text: string; state: "empty" | "assigned" | "blocked"; overridden: boolean } {
  if (!isButtonConfigurable(btn)) {
    return { text: `${btn.name} · 不能设置`, state: "blocked", overridden: false };
  }
  if (layer) {
    const overridden = Boolean(layer.overrides[btn.id] && Object.keys(layer.overrides[btn.id]).length > 0);
    const eff = effectiveButton(btn, layer);
    if (overridden) {
      if (!buttonHasAnyAction(eff)) {
        return { text: `★ ${btn.name}  无操作`, state: "assigned", overridden: true };
      }
      const base = calloutMeta(eff, null, commonMap, platform);
      return { text: `★ ${base.text}`, state: "assigned", overridden: true };
    }
    const inherited = calloutMeta(eff, null, commonMap, platform);
    return { text: inherited.text, state: "empty", overridden: false };
  }
  if (!buttonHasAnyAction(btn)) {
    return { text: btn.name, state: "empty", overridden: false };
  }
  if (btn.double_action.kind === "none" && btn.long_action.kind === "none") {
    return {
      text: `${btn.name}  ${actionText(btn.action, commonMap, platform)}`,
      state: "assigned",
      overridden: false,
    };
  }
  if (btn.double_action.kind === "none" && btn.long_action.kind === "repeat_single" && btn.action.kind !== "none") {
    return {
      text: `${btn.name}  ${actionText(btn.action, commonMap, platform)} · 长按连发`,
      state: "assigned",
      overridden: false,
    };
  }
  const parts: string[] = [];
  if (btn.action.kind !== "none") parts.push(actionText(btn.action, commonMap, platform));
  if (btn.double_action.kind !== "none") {
    parts.push(`双击 ${actionText(btn.double_action, commonMap, platform)}`);
  }
  if (btn.long_action.kind === "repeat_single") {
    parts.push("长按连发");
  } else if (btn.long_action.kind !== "none") {
    parts.push(`长按 ${actionText(btn.long_action, commonMap, platform)}`);
  }
  return { text: `${btn.name}  ${parts.join(" / ")}`, state: "assigned", overridden: false };
}
