/**
 * Single source of truth for zero-jargon v1.0 user-facing UI copy.
 *
 * Rules enforced by unit tests (`src/__tests__/copy.test.ts`):
 * - Zero low-level transport/driver jargon in primary user screens.
 * - Zero hardware vendor or product brand names anywhere.
 */

export const NAV_TABS = [
  { id: "remotes", label: "我的遥控器" },
  { id: "mapping", label: "按键映射" },
  { id: "voice", label: "语音设置" },
  { id: "settings", label: "通用设置" },
] as const;

export type NavTabId = (typeof NAV_TABS)[number]["id"];

export const PAGE_HEADERS: Record<NavTabId, { title: string; subtitle: string }> = {
  remotes: {
    title: "我的遥控器",
    subtitle: "添加、切换和管理遥控器；同类型接收器插上即可自动识别。",
  },
  mapping: {
    title: "按键映射",
    subtitle: "点图上的按键或引线设置功能；可按前台应用创建专属覆盖层，未重定义的按键自动继承全局默认。",
  },
  voice: {
    title: "语音设置",
    subtitle: "选择麦克风来源，并把你语音软件正在用的快捷键录进来，两边设成一致即可。",
  },
  settings: {
    title: "通用设置",
    subtitle: "管理本机权限与组件、软件更新、配置备份、登录启动与诊断信息。",
  },
};

export const STATUS_COPY = {
  keysReady: "按键已就绪",
  keysWaiting: "等待遥控器接入",
  keysNeedReplug: "请拔下接收器重插一次，再点「重新检测」",
  voiceReady: "遥控器麦克风已就绪",
  voiceComputerMode: "使用电脑麦克风",
  voiceDisabled: "语音输入未启用",
  voiceUnavailable: "遥控器麦克风暂不可用（不影响按键使用）",
  exclusiveOn: "已接管接收器 · 按键不再触发原来的系统功能",
  exclusiveOff: "未接管接收器 · 请在通用设置开启接管",
  mappingIdleHint: "单击照片上的按键或引线进行选择 · 双击或 Enter 快速编辑 · 方向键切换按键",
} as const;

export const VOICE_SOURCE_OPTIONS = [
  {
    id: "computer",
    title: "用电脑麦克风",
    subtitle: "按遥控器语音键呼出输入法，直接对着电脑说话（所有遥控器可用）",
  },
  {
    id: "remote",
    title: "用遥控器麦克风",
    subtitle: "按住遥控器语音键对着遥控器说话，声音自动送入语音输入法",
  },
] as const;

export const VOICE_ALIGNMENT_COPY = {
  step3Title: "对齐语音软件的快捷键",
  step3Caption:
    "你平时在语音输入法里按什么键说话，就把那个键录在下面；如果还没设过，两边随便挑一个不冲突的快捷键设成一样即可。",
  shortcutLabel: "语音软件的唤起键",
  shortcutDesc:
    "点击右侧按钮后，直接按下你语音软件正在用的快捷键（支持任意单键、修饰键或组合键，无需迁就特定键位）。",
  modeLabel: "语音软件的触发方式",
  modeDesc: "与你在语音软件设置里的按法保持一致即可。",
  checkHeading: "去语音软件里核对这两项",
  winDoubaoNote:
    "Windows 提示：Windows 版豆包会拦截模拟快捷键导致无法唤起，建议使用微信输入法、讯飞输入法或系统听写。",
} as const;

export const ONBOARDING_COPY = {
  macPermIntro:
    "安装包已内置虚拟麦克风与全部组件。只需在系统设置里开启下面 2 项隐私授权，开启后这里会自动变为已授权。",
  macPermTip:
    "若之前装过旧版，系统设置里已勾着 10RemoteHub 但仍显示「未授权」（macOS 更新后旧签名条目会失效，只拨开关不会刷新），点右侧「已勾选仍未生效？」即可自动清除旧记录并重新添加。",
  winSetupIntro:
    "Windows 安装包已内置接收器与虚拟麦克风组件（VB-CABLE，安装时自动保留你原有的默认扬声器与麦克风）。下面确认状态即可。",
  verifyIntro:
    "现在按一下遥控器上任意一个按键，确认电脑已收到信号（无需先配置动作，也可以直接跳过）。",
  voiceOutro:
    "想用遥控器说话时，只需前往「语音设置」选好麦克风，把你语音输入法正在用的快捷键录进去（两边设成同一个键）即可。",
} as const;

export const ACTION_KIND_LABELS: Record<string, string> = {
  none: "未设置",
  shortcut: "按键 / 组合键",
  common: "常见操作",
  hold: "按住 / 锁定修饰键",
  toggle_app: "打开 / 收起应用",
  file: "打开文件",
  minimize_window: "收起当前窗口",
  close_window: "关闭当前窗口",
  quit_app: "退出当前应用",
  voice: "语音输入",
  text: "输入文本",
  grid: "九宫格面板",
  nine_key: "九键输入",
  cheat_sheet: "键位速查浮层",
  macro: "多步动作链",
  cycle_profile: "循环切换方案",
  ui_element: "界面控件动作",
  app_menu: "应用菜单命令",
  mouse: "鼠标按键",
  mouse_move: "鼠标移动模式",
  mac_shortcut: "运行快捷指令",
  repeat_single: "连发单击动作",
};

export const COMPATIBILITY_COPY = {
  heading: "能接入哪些遥控器",
  intro:
    "不限遥控器外观和按键数量。点「添加遥控器」，选中接入的设备后即可导入遥控器照片并学习按键。",
  levels: [
    {
      title: "直接可用",
      detail: "常见 USB 接收器与蓝牙遥控器的基础按键，插入或配对即可自动识别。",
    },
    {
      title: "接管后完整可用",
      detail: "USB 接收器由 App 接管、或蓝牙遥控器经外接蓝牙棒直连后，全部按键和遥控器麦克风都能用，按键也不会再触发原来的系统功能。",
    },
    {
      title: "暂不支持的按键",
      detail: "个别红外专用电源键、手柄式摇杆或私有按键；遇到问题可一键复制脱敏诊断给 AI 排查。",
    },
  ],
  micNote:
    "麦克风说明：支持语音的配套接收器与直连蓝牙遥控器可直接对着遥控器说话；其他遥控器的语音键同样可一键呼出电脑麦克风语音输入。",
} as const;

export const SETTINGS_COPY = {
  exclusiveTitle: "接管 USB 接收器",
  exclusiveDesc:
    "接管后，遥控器按键只触发你设置的动作，不再同时调系统音量或移动光标；需要时可切回「不接管」还原系统驱动。",
  autostartTitle: "登录后自动启动",
  autostartDesc: "开机后静默驻留后台，关闭窗口不会退出；随手拿起遥控器即可使用。",
  toggleLosesStart:
    "谷歌遥控器用「按一下」时，开头约 3 秒收不到声音（短按不出声，松开后约 2 秒才开始收音），建议改用「按住说话」。",
  autoFocusTitle: "语音前自动聚焦聊天输入框",
  autoFocusDesc: "按下语音键时自动把输入光标放回当前聊天软件输入框，避免漏字。",
  voiceHudTitle: "语音输入时显示状态浮窗",
  voiceHudDesc: "按下语音键或正在收音时，在屏幕上显示轻量状态与音量提示；关闭后静默触发语音，不弹出状态条。",
  appLayersTitle: "按前台应用自动切换按键层",
  appLayersDesc: "切换到已配置专属层的软件时自动生效，未覆盖的按键继续继承全局默认。",
  installHealthTitle: "系统授权",
  updateTitle: "软件更新",
  updateCaption: "应用内检查新版本并下载官方安装包；升级前会自动备份全部遥控器配置、照片与按键报文。",
  updateAutoCheckTitle: "启动时自动检查新版本",
  updateAutoCheckDesc: "每次打开软件后静默检查一次；仅在发现新版本时轻提示，不会打断当前操作。",
  updateCheckButton: "检查更新",
  backupTitle: "配置备份与恢复",
  backupCaption: "完整保存遥控器配置、照片、语音设置与每颗按键的原始报文，升级或重装时可随时一键导入恢复。",
  backupExportAllButton: "导出全部备份…",
  backupImportButton: "导入配置备份…",
  diagnosticsTitle: "诊断与技术详情",
  diagnosticsButton: "复制诊断信息给 AI",
  diagnosticsHint: "只包含脱敏状态与错误码，绝不记录按键内容、录音或个人路径。",
} as const;

/** Who drives an external Bluetooth dongle right now (Windows reports it; macOS needs no switch). */
export const DONGLE_MODE_COPY = {
  direct: { pill: "已直连", text: "已切换为直连，可以扫描蓝牙遥控器" },
  system: { pill: "系统蓝牙在用", text: "现在由系统蓝牙使用，切换为直连后才能在这里扫描" },
  failed: { pill: "系统用不了", text: "系统蓝牙没能用上它，切换为直连就能用" },
} as const;

export function dongleNeedsSwitch(mode?: string): boolean {
  return mode === "system" || mode === "failed";
}
