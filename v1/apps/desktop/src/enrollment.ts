/**
 * Add-remote access verdicts, 「试按一次」guidance, capability boundaries and the
 * 「复制给 AI 的求助」text — ported from v0.3.1 `protocols.py` (ACCESS_* / MIC_*) and
 * `enrollment.py` (KEY_GUIDANCE / BOUNDARIES / STEP_HELP / classify / ai_request).
 *
 * Each boundary separates what this project actually did from directions worth trying;
 * nothing here is a fixed recipe. Texts never include serials, paths or key logs.
 */
import type { DetectedDevice, UnlistedDevice } from "./types";

export type AccessLevel = "direct" | "one_click" | "unsupported" | "not_seen";
export type MicLevel = "direct" | "dongle" | "none";

export const ACCESS_LEVELS: Record<AccessLevel, [string, string]> = {
  direct: ["✅", "直接接入"],
  one_click: ["🔧", "点一下就能接入"],
  unsupported: ["⚠️", "目前无法自动接入"],
  not_seen: ["❓", "看不到设备"],
};

export const MIC_LEVELS: Record<MicLevel, string> = {
  direct: "直接能用",
  dongle: "换蓝牙棒直连能用",
  none: "目前用不了",
};

export function accessHeading(level: AccessLevel): string {
  const [icon, title] = ACCESS_LEVELS[level];
  return `${icon} ${title}`;
}

const RECEIVER_0416_0602 = [0x0416, 0x0602] as const;
/** BLE TV-box voice remote (firmware FIBER0D) whose voice the dongle route decodes. */
const FIBER0D_PAIR = [0x0416, 0x0300] as const;
/** BLE remote with HID mSBC voice: the computer's own Bluetooth delivers about 1/4 of its audio. */
const MSBC_PAIR = [0x2717, 0x32b8] as const;

// -- the four kinds of remote (v1/docs/REMOTE-TYPES.md) ---------------------------------

export type RemoteKind = "receiver" | "standard_bt" | "partial_bt" | "dongle_bt";

export const REMOTE_KINDS: Record<RemoteKind, { n: number; title: string; examples: string }> = {
  receiver: { n: 1, title: "2.4G 接收器遥控器", examples: "运营商机顶盒配套的 2.4G 语音遥控器 0416:0602" },
  standard_bt: { n: 2, title: "标准蓝牙遥控器", examples: "蓝牙飞鼠 620A:0407、蓝牙键盘" },
  partial_bt: { n: 3, title: "系统读不全的蓝牙遥控器", examples: "谷歌遥控器 18D1:9450" },
  dongle_bt: {
    n: 4,
    title: "蓝牙棒直连遥控器",
    examples: "运营商 BLE 机顶盒遥控器 0416:0300、小米万能遥控器 2717:32B8",
  },
};

const KNOWN_KINDS: [readonly [number, number], RemoteKind][] = [
  [RECEIVER_0416_0602, "receiver"],
  [[0x620a, 0x0407], "standard_bt"],
  [[0x18d1, 0x9450], "partial_bt"],
  [FIBER0D_PAIR, "dongle_bt"],
  [MSBC_PAIR, "dongle_bt"],
];

/**
 * Which of the four kinds a device is: already on the dongle or refused by the OS → 4; a
 * remote we have tested → its kind; otherwise USB → 1, Bluetooth whose keys the OS was seen
 * dropping → 3, other Bluetooth → 2.
 */
export function remoteKindOf(
  dev: { transport: string; vendor: number; product: number; id?: string; rejected_by_system?: boolean },
  opts: { keysDropped?: boolean } = {}
): RemoteKind | null {
  if (dev.id?.startsWith("ble:") || dev.rejected_by_system) return "dongle_bt";
  const known = KNOWN_KINDS.find(([pair]) => isPair(dev, pair));
  if (known) return known[1];
  if (isBluetooth(dev.transport)) return opts.keysDropped ? "partial_bt" : "standard_bt";
  if (dev.transport.toUpperCase().includes("USB")) return "receiver";
  return null;
}

/**
 * Kind 1 with no key at all: a receiver bought separately (not shipped with this remote) has to
 * be paired with the remote first. Shown on the test page after 「这次没收到所选设备的键」.
 */
export const RECEIVER_PAIRING_HINT =
  "如果这个接收器是后来单独买的（不是和遥控器一起来的），要先让遥控器和接收器配对：接收器插好后，" +
  "按遥控器说明书的配对方法操作（多数是同时按住两个键几秒，指示灯快闪后松开），配好后再按一次键。";

/** No key from a remote on the computer's own Bluetooth: it may be asleep, or unpaired. */
export const SYSTEM_BT_WAKE_HINT =
  "蓝牙遥控器闲置几分钟后会休眠，短按没有反应：先长按任意键约 3 秒唤醒（这一下不算），再按一次键。" +
  "不要在系统蓝牙里删除它，删除后 App 也找不到它；已经删了就重新配对（谷歌遥控器：同时按住 Home 和返回键 3–5 秒）。" +
  "连着却一直没反应时，取出电池 5 秒再装回。";

/** The four kinds for someone about to add a remote, from simplest to most work. */
export const REMOTE_KIND_GUIDE: { kind: RemoteKind; recognize: string; setup: string }[] = [
  {
    kind: "receiver",
    recognize: "自带一个插在电脑上的 USB 小接收器，多是运营商机顶盒配套的遥控器。",
    setup: "插上接收器就能用；Windows 上点一次「让 App 接管这个接收器」。",
  },
  {
    kind: "standard_bt",
    recognize: "飞鼠、蓝牙键盘这类，在系统蓝牙里配对后每个键都有反应。",
    setup: "在系统蓝牙里配对即可。",
  },
  {
    kind: "partial_bt",
    recognize: "能在系统蓝牙里配对，但只有部分键有反应，甚至只剩语音键，例如谷歌遥控器及各种兼容款。",
    setup: "配对后装一次补键组件（Windows 装好后用「重启」重启一次电脑），或改用蓝牙棒直连。",
  },
  {
    kind: "dongle_bt",
    recognize: "电脑自带蓝牙连不上、系统不认，或连上了但声音收不全，例如运营商 BLE 机顶盒遥控器、小米万能遥控器。",
    setup: "插一只外接 USB 蓝牙棒，在本页下方「外接 USB 蓝牙棒直连」扫描连接。",
  },
];

export const RECEIVER_VS_DONGLE =
  "2.4G 接收器和蓝牙棒长得都像一个 USB 小插头，但不是一回事：2.4G 接收器是遥控器自带、和它配好对的，只认这一只遥控器（第 1 类）；蓝牙棒是另外买的通用 USB 蓝牙适配器，给第 3、4 类蓝牙遥控器用。2.4G 接收器不能当蓝牙棒用，蓝牙棒也收不到 2.4G 遥控器的信号。";

export const UNSUPPORTED_REMOTES =
  "暂不支持：红外遥控器（只对着电视发红外光，电脑收不到）；用私有格式通信、App 还解不出来的遥控器。";

export const REMOTE_MIC_NOTE =
  "能不能用遥控器上的麦克风，只看 App 认不认得它的语音格式，和属于哪一类无关；认不得的，语音键照样能唤起输入法，用电脑麦克风说话。";

/** 「这只遥控器属于第 N 类：…」 with the remotes of that kind we tested. */
export function remoteKindText(kind: RemoteKind): string {
  const k = REMOTE_KINDS[kind];
  return `这只遥控器属于第 ${k.n} 类「${k.title}」（同类：${k.examples}）。`;
}

function isPair(dev: { vendor: number; product: number }, pair: readonly [number, number]) {
  return dev.vendor === pair[0] && dev.product === pair[1];
}

function isBluetooth(transport: string): boolean {
  const t = transport.toLowerCase();
  return transport === "蓝牙" || t.includes("bluetooth") || t === "ble";
}

/** Plain-language access level of a readable device, without protocol jargon. */
export function deviceAccess(dev: DetectedDevice): { level: AccessLevel; text: string } {
  if (dev.needs_takeover) {
    return {
      level: "one_click",
      text: `${accessHeading("one_click")}：点下方「让 App 接管这个接收器」，App 就能自己读它的全部按键。`,
    };
  }
  let detail: string;
  if (isPair(dev, RECEIVER_0416_0602) || dev.voice_protocol === "usb-0416-0602") {
    detail = "配套接收器 0416:0602，全部按键都能读。";
  } else if (dev.id.startsWith("ble:")) {
    detail = "已通过外接蓝牙棒直连，按键都能读。";
  } else if (isBluetooth(dev.transport)) {
    detail = "电脑蓝牙已经读到这只遥控器的按键。";
  } else {
    detail = "电脑已经读到这个 USB 接收器的按键。";
  }
  return { level: "direct", text: `${accessHeading("direct")}：${detail}` };
}

export function deviceMicLevel(dev: DetectedDevice): MicLevel {
  if (dev.voice_protocol) return "direct";
  if (
    isBluetooth(dev.transport) &&
    !dev.id.startsWith("ble:") &&
    (isPair(dev, FIBER0D_PAIR) || isPair(dev, MSBC_PAIR))
  ) {
    return "dongle";
  }
  return "none";
}

/** What the user can do with the remote's own microphone, one plain sentence each. */
export function micText(level: MicLevel, platform: string): string {
  const head = `遥控器麦克风${MIC_LEVELS[level]}：`;
  if (level === "direct") {
    const vmic = platform === "win32" ? "CABLE Output" : platform === "darwin" ? "10RemoteHub Microphone" : "本应用的虚拟麦克风";
    return (
      head +
      `保存后到「语音设置」选「用遥控器麦克风」，按语音键说话即可；输入法的麦克风请选「系统默认」或「${vmic}」。`
    );
  }
  if (level === "dongle") {
    return (
      head +
      "通过电脑自带蓝牙收不到这只遥控器的声音；插一只外接 USB 蓝牙棒直连后就能收音。" +
      "在那之前语音键可以触发识别，用电脑麦克风说话。"
    );
  }
  return (
    head +
    "语音键仍可触发识别，用电脑麦克风说话；想用遥控器自带的麦克风，可以点「复制给 AI 的求助」请 AI 协助适配。"
  );
}

// -- 「试按一次」 ---------------------------------------------------------------------

export type ProbeStep =
  | "not_visible"
  | "select_device"
  | "waiting"
  | "down_only"
  | "no_signal"
  | "missing_release"
  | "multiple_keys"
  | "duplicate_key"
  | "confirmed"
  | "open_failed"
  | "enumeration_failed"
  | "disconnected";

export const KEY_GUIDANCE: Record<ProbeStep, string> = {
  not_visible:
    "先插拔 USB 接收器，或在系统蓝牙设置确认已连接，再点「重新扫描」。系统已连接但这里仍看不到时，可复制接入诊断。",
  select_device: "选择这只遥控器，再按下并松开一个键。",
  waiting: "只按所选遥控器上的一个键，松开后等候确认。",
  down_only: "已经收到按下。请松开；若仍卡在这一步，可换一个普通键再试。",
  no_signal: "这次没收到所选设备的键。先检查连接、权限或占用，再试数字键或方向键。",
  missing_release: "收到按下后没有收到松开。换一个键试试；其他键可以正常学习。",
  multiple_keys:
    "这次收到多个信号。请只按一个键。如果同一个实体键反复发出多个信号，可复制接入诊断。",
  duplicate_key:
    "这个信号已绑定到现有位置。若按的是另一颗实体键，可以复制接入诊断检查原始报告能否区分。",
  confirmed: "已收到一对按下和松开，这只遥控器的按键能读。下一步导入照片学习按键。",
  open_failed: "找到设备，但暂时无法打开按键接口。检查输入监控、设备占用或驱动状态后重试。",
  enumeration_failed: "系统设备列表暂时读不到。点「重新扫描」；如果持续失败，可以复制接入诊断。",
  disconnected: "这次试按已结束。重新连接并确认新的连接后再学习。",
};

const RECOGNIZED_KEY = /^(?:hid:(?:7|12):[0-9]{1,5}|win:[0-9]{1,5}:[0246])$/;

/** Copy model and observations without device names, IDs beyond VID:PID, paths or packets. */
export function diagnosticText(opts: {
  step: ProbeStep | string;
  platform: string;
  device?: { transport: string; vendor: number; product: number } | null;
  trigger?: string;
  details?: Record<string, unknown>;
}): string {
  const report: Record<string, unknown> = { schema: 1, platform: opts.platform, step: opts.step };
  if (opts.device) {
    report.device = {
      transport: opts.device.transport,
      vendor: hex4(opts.device.vendor),
      product: hex4(opts.device.product),
    };
  }
  if (opts.trigger && RECOGNIZED_KEY.test(opts.trigger)) report.tested_key = opts.trigger;
  if (opts.details && Object.keys(opts.details).length > 0) report.observations = opts.details;
  return JSON.stringify(report, null, 2);
}

function hex4(n: number): string {
  return (n & 0xffff).toString(16).toUpperCase().padStart(4, "0");
}

// -- capability boundaries & AI help ----------------------------------------------

export const SKILL_URL =
  "https://raw.githubusercontent.com/yizhixiaoheigou/10RemoteHub/main/SKILL.md";

export type BoundaryCase =
  | "private_usb"
  | "vendor_page"
  | "gatt_only"
  | "system_control"
  | "gamepad_buttons"
  | "voice_private";

interface Boundary {
  title: string;
  signs: string;
  user: string;
  userTry: string[];
  proven: string[];
  try: string[];
  deliver: string;
  caution: string;
}

export const BOUNDARIES: Record<BoundaryCase, Boundary> = {
  private_usb: {
    title: "私有 USB 接口",
    signs:
      "系统 USB 列表里有这个设备，但它没有可读的键盘/媒体键接口；或接口被系统驱动独占、普通方式打不开。",
    user: "这只设备的按键或声音走厂商自己的 USB 接口，普通方式读不到，需要协助适配。",
    userTry: [
      "拔插接收器，换一个 USB 口，再点「重新扫描」。",
      "在 Windows 电脑上，选中它后可以点「让 App 接管这个接收器」再试。",
    ],
    proven: [
      "接收器 0416:0602：读 USB 配置描述符发现 5 个接口都是 HID class，但接口 3 有 0x84 interrupt IN 和 0x05 bulk OUT；接口 class 与端点类型要分开判断。",
      "系统 HID 驱动独占接口：Mac 上 libusb claim 返回 ACCESS、非特权 IOHID 独占返回 0xe00002c1。最终 Mac 用特权读取组件接管，Windows 用系统自带 winusb.inf 一键接管 Interface 3/4，Linux 用 udev + libusb。",
      "HID SetReport 返回成功但设备不应答，同样的命令走 bulk OUT 才有回包；之后逐条验证出最小录音流程（批准 01 82 01 00、同步 01 08、启动 01 01、每秒保活 01 0a）。",
      "Windows 的 # 键在 Raw Input 路径丢失，WinUSB 读接口 4 原始报文后按 usage 0xCC 解码恢复。",
      "Mac 上接管接收器时只卸一次内核 HID 驱动，绝不 set_configuration / reset，也不在失败后循环重连（反复卸挂驱动曾触发 IOHIDFamily 内核崩溃）。",
    ],
    try: [
      "先读设备与配置描述符，列出每个接口的 class、端点地址、方向和传输类型。",
      "确认是谁占着接口：Mac 看 ioreg，Windows 看设备管理器里的驱动；先只读监听，再决定是否接管。",
      "如果有厂商盒子、App 或 Android 设备能用这只遥控器，在那边抓 USB 包（usbmon、adb）对照命令序列。",
      "输出命令两条路都试：HID SetReport 和 bulk/interrupt OUT。",
      "Windows 可试 WinUSB 或 libusbK（替换前备份原驱动，只改目标接口）；Mac 需要特权组件或 DriverKit。",
      "找公开资料：同芯片方案的开源驱动、Linux 内核 quirk、论坛抓包。",
    ],
    deliver: "接口与端点清单、谁占用接口、最小可复现的读取或命令样本、读取端方案和回放测试。",
    caution:
      "替换驱动、接管设备都会让原功能暂时失效，必须先征得用户同意，只改目标接口，并写清恢复方法。",
  },
  vendor_page: {
    title: "厂商私有报告",
    signs: "设备声明的报告在厂商自定义页（0xFF00 以上），或按键/语音用私有 Report ID 和前缀发送。",
    user: "这只设备的按键或语音用厂商自己的报告格式，需要先采样分析再写解析规则。",
    userTry: [
      "拔插后点「重新扫描」，排除暂时读不到的情况。",
      "这类设备要先采样它的按键格式，AI 可以一步步带你做。",
    ],
    proven: [
      "0416:0602：语音键发 01 82 03 厂商请求，会话状态 01 86，音频 01 81；按前缀识别，40 字节一帧、50 帧每秒，用 G.722.1 解码器还原 PCM。",
      "BLE 遥控器 FIBER0D：F8 是语音键事件，FB 是写入的录音开关，FC 是音频——三个通知按序号拼成一帧，松手后还会到最后一帧，停止命令和音频结束要分开处理。",
      "验收方式：同链路连续两次录音（753 个通知重组 251 帧）完整生成 WAV 且无错误隐藏，再分别核对松手尾帧和断线清理。",
    ],
    try: [
      "只读监听所选设备的全部报告，对照每次按键和说话的时间。",
      "同一颗键多按几次、不同键各按一次，找变化的字节：Report ID、前缀、序号、长度。",
      "音频看帧长和速率推断编码，先试项目已有的解码器（G.722.1、IMA-ADPCM）。",
      "搜公开研究和同型号抓包（FIBER0D 用过公开的同型号抓包做离线对照）。",
      "厂商 App 或库只用于本机对照线索，不分发、不打包。",
    ],
    deliver:
      "按键/报告对照表、解析规则（参考 v1/crates/core/src/protocols.rs 与 hid_reports.rs）、样本回放测试；语音分段验收结果。",
    caution: "采集只针对目标设备和约定时段，原始音频和抓包留在本机，不上传。",
  },
  gatt_only: {
    title: "只有 GATT 的蓝牙",
    signs: "系统蓝牙显示已连接，但系统里没有这只遥控器的可用 HID 键盘设备（常见于电视盒 BLE 遥控器）。",
    user: "这只电视盒蓝牙遥控器在电脑自带蓝牙下无法当键盘使用。插一只普通外接 USB 蓝牙棒，在添加窗口里用「外接 USB 蓝牙棒直连」扫描并直连即可（不影响电脑自带蓝牙）。",
    userTry: ["插一只普通外接 USB 蓝牙棒，让遥控器直连 App（不影响电脑自带蓝牙）。"],
    proven: [
      "BLE 遥控器 FIBER0D 在 Windows 自带蓝牙下因非标准 HID 描述表被系统驱动报 Code 10 拒载；改用外接 USB 蓝牙棒（如 0BDA:8771）走 BLE 直连模式后连接稳定，所有按键可正常读取。",
      "外接适配器 33FA:0001 在 WinUSB、libusbK 下都启动失败（Code 10）；外接适配器 0BDA:8771 能建立稳定的 GATT 会话并保持 120 秒以上。",
      "读 0x180A 设备信息和 0x1812 HID 服务的 Report Map（0x2A4B），订阅按键和语音通知。",
    ],
    try: [
      "先换系统试：同一只遥控器在 Mac 或手机上是否被识别成键盘（HID over GATT）。",
      "用手机 nRF Connect 等工具看服务和特征：0x1812 HID、0x180A 设备信息、厂商自定义 UUID，订阅通知看按键。",
      "系统原生 GATT 不稳定时，试外接蓝牙适配器 + 用户态协议栈（v1/crates/ble-hci-direct），注意适配器芯片兼容性。",
      "检查配对加密、连接参数和重连：短连接断开可能是加密或参数问题。",
    ],
    deliver: "服务与特征清单、Report Map、按键通知样本、连接稳定性记录、读取端方案。",
    caution: "给外接适配器换驱动前备份原驱动；不改电脑内置蓝牙的驱动。",
  },
  system_control: {
    title: "电源/睡眠类按键",
    signs:
      "设备声明了系统控制集合（Generic Desktop 0x80：电源、睡眠、唤醒），或某颗键按下后没有任何 HID 输出。",
    user: "电源、睡眠这类键通常由系统直接处理，有的只发红外，App 可能读不到或不该拦截。",
    userTry: ["电源、睡眠键由系统直接处理，跳过这颗键，其他键照常学。"],
    proven: [
      "这个项目还没遇到走系统控制页的键。",
      "BLE 遥控器 FIBER0D 的红色电源键实际发的是键盘页 usage 102（Power），能正常读取。",
      "BLE 遥控器 FIBER0D 的 TV 键两次试按都没有 HID 输出（其他厂商自定义服务与红外均未测），不能据此断定只走红外。",
      "0416:0602 的电源、TV 键按用户决定禁配，从未采集，不虚构键码。",
    ],
    try: [
      "先只读监听全部页，看这颗键到底发了什么：键盘页 Power(102) 可直接学；系统控制页另行处理。",
      "系统控制页的键系统会直接执行睡眠/关机：可评估只读不拦截，或记为限制。",
      "完全没有输出时，查是否另有厂商自定义服务或只走红外；红外电脑收不到，记为限制。",
      "长按、组合键可能发不同报告，分别试。",
    ],
    deliver: "每颗键实际发出的报告、能否读取、是否会触发系统行为的结论。",
    caution: "不要为了读取电源键去拦截或改动系统电源行为。",
  },
  gamepad_buttons: {
    title: "手柄按钮页",
    signs: "设备声明的是手柄/摇杆集合，或按键在 HID 按钮页（Usage Page 9）。",
    user: "这只设备把按键报成手柄按钮，当前版本只读键盘和媒体键，需要放宽读取范围。",
    userTry: ["如果遥控器能在键盘模式和手柄模式之间切换，切到键盘模式后点「重新扫描」。"],
    proven: [
      "这个项目还没遇到这类遥控器。",
      "v1 的 macOS 读取回调已接受按钮页（hid:9:编号），但设备枚举只收键盘页和媒体键页（crates/hal-macos/src/iohid_reader.rs），Windows Raw Input 只注册了键盘和消费者控制。",
    ],
    try: [
      "先确认报告描述：按钮个数、是否有摇杆或方向帽（Hat switch）、按下/松开是否成对。",
      "放宽枚举与键码校验，补按钮页的样本回放测试；方向帽需要单独把角度值映射成四个方向键。",
      "Windows 可注册 Generic Desktop 的 Gamepad(5)/Joystick(4) Raw Input，或改用 HID API 读取。",
    ],
    deliver: "报告描述、按钮编号对照表、读取端和校验的改动、回放测试。",
    caution: "手柄类设备常同时被游戏或系统手柄服务占用，先确认读取不会打断它们。",
  },
  voice_private: {
    title: "遥控器私有语音通道",
    signs:
      "系统声音输入列表里找不到这只遥控器的麦克风（它不是标准 USB Audio / 蓝牙 HFP 麦克风），语音通过厂商私有 USB 接口或 BLE GATT 特征回传。",
    user: "当前软件内置配套 0416:0602、BLE FIBER0D、ATV Voice 与 HID mSBC（如 2717:32B8）的私有收音，连接时按服务与报告结构自动识别。其他遥控器推荐先用「用电脑麦克风」；要接入这只遥控器自带的私有麦克风，需要先采样分析控制命令、分片格式与编码。",
    userTry: ["先用电脑麦克风：在「语音设置」选「用电脑麦克风」。"],
    proven: [
      "0416:0602（USB 2.4G）：通过 Interface 3（bulk OUT 控制 + interrupt IN 音频）发送批准/同步/启动/保活命令，每 20ms 一帧 40 字节 G.722.1 解码为 PCM，经本地虚拟麦克风送入识别软件。",
      "FIBER0D（BLE 语音遥控器）：通过厂商 GATT 特征 F8（语音键事件）、FB（录音开关）、FC（音频通知）三包拼一帧解码，松手后保留尾帧。",
      "2717:32B8（BLE 语音遥控器）：HID 报告 5 的 01/00 标记说话开始/结束，音频是 mSBC（16 kHz，HFP H2 头 + AD 00 00 帧头），每帧 60 字节拆成 3 条 20 字节通知、轮流走报告 6/7/8；这几个报告标成 feature 却会通知，需单独订阅，且连接间隔要固定 7.5 ms 才收得全。",
    ],
    try: [
      "先确认系统声音设置 → 输入里有没有出现这只遥控器：若已出现，直接在识别软件里选它并配合「用电脑麦克风」即可，无需任何逆向。",
      "如系统完全没有音频输入设备，先看 USB 接口列表（厂商自定义 HID 页 >= 0xFF00 / 独立端点）或蓝牙 GATT 服务特征（如 0x1812 / 厂商 UUID）。",
      "对照按下和松开语音键时的原始报文，依次确认：启动/停止控制命令 → 音频包序号与帧长 → 音频编码（常见 mSBC / ADPCM / G.722.1 / Opus）→ 解码成 WAV 验证人声清晰 → 再接入虚拟麦克风实时链路。",
    ],
    deliver:
      "语音控制命令与音频分片对照表、离线解码 WAV 验证结果、以及接入 v1 语音协议（crates/core/src/protocols.rs）的方案。",
    caution: "采样仅针对目标设备与指定录音时段，原始音频与抓包留在用户本机，严禁上传。",
  },
};

/** What helps at each failing step, beyond the on-screen hint. */
export const STEP_HELP: Partial<Record<string, [string, string[]]>> = {
  not_visible: [
    "系统已连接但 App 列表里没有这只设备",
    [
      "先排除权限：Mac 的输入监控；Windows 看设备管理器里有没有这只设备。",
      "在下方「没检测到我的接收器 / 蓝牙设备？」里选出它，App 会判断属于哪类边界。",
    ],
  ],
  no_signal: [
    "选中了设备，按键没有任何信号",
    [
      "换数字键或方向键再试；确认没有别的 App 独占这只设备。",
      "接收器 0416:0602 在 Windows 上，按键接口被 WinUSB 接管后只能由主程序读取，别同时开两个程序。",
      "如果系统里有多个同名接口，分别试；按键可能在另一个接口上。",
    ],
  ],
  down_only: [
    "只收到按下，没有松开",
    [
      "换一颗键；部分遥控器的某些键只发一次脉冲。",
      "记录这颗键，看是否所有键都如此：都如此时可能需要按时间自动补松开（需要改读取端）。",
    ],
  ],
  missing_release: [
    "收到按下后一直没有松开",
    ["换一颗键确认是不是个别键的问题。", "只读监听原始报告，看松开是否走了另一个报告或另一个接口。"],
  ],
  multiple_keys: [
    "按一颗键收到多个信号",
    [
      "确认只按了一颗；有的键会同时发键盘码和媒体码（0416:0602 的语音键同时发 hid:7:62 和厂商请求）。",
      "多个信号稳定一起出现时，可以选其中一个作为这颗键的键码（需要改学习规则）。",
    ],
  ],
  duplicate_key: [
    "两颗实体键得到同一个键码",
    [
      "比较两颗键的原始报告；字节完全相同时只能当作同一个键（已知边界）。",
      "原始报告有差异时，可以写归一化规则区分（参考 v1/crates/core/src/hid_reports.rs 和样本回放测试）。",
    ],
  ],
  open_failed: [
    "找到设备但打不开按键接口",
    [
      "Mac：输入监控是否已授权；是否有其他程序独占（0416:0602 的读取组件会独占接收器）。",
      "Windows：接口驱动是否被替换过（App 一键接管或 Zadig）；被 WinUSB 接管的接口不能再走 Raw Input。",
    ],
  ],
  enumeration_failed: ["系统设备列表读不到", ["重新扫描；持续失败时记录系统版本和报错原文。"]],
  native_audio_not_available: [
    "遥控器麦克风在系统/识别软件里找不到",
    [
      "先确认能否接受「用电脑麦克风」只触发识别（零驱动立即可用）。",
      "若确实需要直接收遥控器自带麦克风的声音，请按下方「遥控器私有语音通道」方向分步采样排查。",
    ],
  ],
  shortcut_sent: [
    "已发送识别快捷键，但识别软件没有出字",
    [
      "核对 10RemoteHub 里的识别快捷键与快捷键方式是否与识别软件完全一致。",
      "Windows 请确认没有使用豆包输入法（推荐微信输入法），且当前前台窗口不是管理员权限窗口（UIPI 隔离）。",
      "确认识别软件里选对了正在使用的麦克风。",
    ],
  ],
};

/** Name the boundary an unlisted device falls into, or "" when unclear (v0.3.1 `classify`). */
export function classify(
  dev: Pick<UnlistedDevice, "collections" | "pages"> & Partial<Pick<UnlistedDevice, "rejected_by_system">>
): BoundaryCase | "" {
  if (dev.rejected_by_system) return "gatt_only";
  const collections = dev.collections ?? [];
  const pages = dev.pages ?? [];
  if (collections.some(([page]) => page >= 0xff00) || pages.some((p) => p >= 0xff00)) {
    return "vendor_page";
  }
  if (collections.some(([page, usage]) => page === 1 && usage === 0x80)) return "system_control";
  if (
    collections.some(([page, usage]) => page === 1 && (usage === 4 || usage === 5)) ||
    pages.includes(9)
  ) {
    return "gamepad_buttons";
  }
  return "";
}

/** Plain-language access level for a device the readers skipped. */
export function unlistedAccessText(
  kase: BoundaryCase | "",
  opts: { takeover?: boolean; dongle?: boolean; platform: string }
): string {
  if (opts.takeover) {
    return `${accessHeading("one_click")}：点下方「让 App 接管这个接收器」，App 就能自己读它的按键。`;
  }
  if (kase === "gatt_only") {
    return opts.dongle
      ? `${accessHeading("one_click")}：电脑自带蓝牙读不了这类电视盒遥控器的按键。插一只普通外接 USB 蓝牙棒，让遥控器直连 App，不影响电脑自带蓝牙。`
      : `${accessHeading("unsupported")}：电脑自带蓝牙读不了这类电视盒遥控器的按键。插一只普通外接 USB 蓝牙棒后可在本窗口直连。\n点「复制给 AI 的求助」，AI 可以帮你看还有没有别的办法。`;
  }
  const head = `${accessHeading("unsupported")}：`;
  const ask = "点「复制给 AI 的求助」，AI 会按这类问题以往的做法一步步带你排查。";
  if (!kase) return `${head}没能从系统信息判断它是哪类设备。\n${ask}`;
  const info = BOUNDARIES[kase];
  const tries = info.userTry.map((item) => `\n· ${item}`).join("");
  return `${head}可能是「${info.title}」。${info.user}\n可以试试：${tries}\n${ask}`;
}

/** Plain-text request to paste into any AI assistant. No serials, paths or key logs. */
export function aiRequest(opts: {
  version: string;
  step: string;
  kase?: BoundaryCase | "";
  /** Which of the four kinds the remote is (v1/docs/REMOTE-TYPES.md), when known. */
  kind?: RemoteKind | null;
  device?: {
    transport: string;
    vendor: number;
    product: number;
    collections?: [number, number][];
  } | null;
  diagnostics?: string;
}): string {
  const lines: string[] = [
    `我在用 10RemoteHub（${opts.version}，开源遥控器映射软件）添加一只遥控器，卡住了，请协助判断和适配。`,
    `如有本地仓库，请优先阅读工作区 v1/SKILL.md（第 4 节判断遥控器类型、第 5 节逐步找出卡在哪一步）与 v1/docs/REMOTE-TYPES.md；若在线读取 ${SKILL_URL} 为旧版本，请以下方附带的阶段说明与事实为准。`,
    "规则：每次只给我一个能当场核对的步骤；不要让我关闭系统安全保护；替换驱动或抓取原始报文前先说明影响并征得我同意，只针对这只设备；原始音频和抓包留在我本机。",
    "",
  ];
  if (opts.kind) {
    const k = REMOTE_KINDS[opts.kind];
    lines.push(`遥控器类型：第 ${k.n} 类「${k.title}」（我们实测过的同类：${k.examples}）`, "");
  }
  const help = STEP_HELP[opts.step];
  if (help) {
    const [title, hints] = help;
    lines.push(`卡在哪一步：${title}`, ...hints.map((h) => `- ${h}`), "");
  }
  if (opts.device) {
    lines.push(
      `设备：${opts.device.transport || "未知连接"} ${hex4(opts.device.vendor)}:${hex4(opts.device.product)}`
    );
    const cols = [...(opts.device.collections ?? [])]
      .sort((a, b) => a[0] - b[0] || a[1] - b[1])
      .map(([p, u]) => `页 0x${p.toString(16).toUpperCase()} 用法 0x${u.toString(16).toUpperCase()}`)
      .join(", ");
    if (cols) lines.push(`系统报告的顶层集合：${cols}`);
    lines.push("");
  }
  if (opts.kase) {
    const info = BOUNDARIES[opts.kase];
    lines.push(
      `初步判断：${info.title}。判断依据：${info.signs}`,
      "这个项目以往的做法（可借鉴，不是固定答案）：",
      ...info.proven.map((p) => `- ${p}`),
      "可以尝试的方向：",
      ...info.try.map((t) => `- ${t}`),
      `希望得到：${info.deliver}`,
      `注意：${info.caution}`,
      ""
    );
  }
  if (opts.diagnostics) lines.push("App 生成的脱敏接入诊断：", opts.diagnostics);
  return `${lines.join("\n").trimEnd()}\n`;
}

// -- probe state machine (pure, unit-tested) --------------------------------------

export interface ProbeState {
  step: ProbeStep;
  /** Distinct triggers pressed in this attempt. */
  downs: string[];
  /** Trigger of the confirmed press/release pair. */
  confirmed?: string;
  firstDownAt?: number;
}

export const PROBE_MISSING_RELEASE_MS = 3000;
export const PROBE_NO_SIGNAL_MS = 15000;

export function probeStart(): ProbeState {
  return { step: "waiting", downs: [] };
}

/** Feed one learn-mode key edge; `bound` lists triggers already learned on this remote. */
export function probeOnKey(
  state: ProbeState,
  ev: { trigger: string; down: boolean },
  now: number,
  bound: ReadonlySet<string> = new Set()
): ProbeState {
  if (state.step === "confirmed" || state.step === "multiple_keys" || state.step === "duplicate_key") {
    return state;
  }
  if (ev.down) {
    if (state.downs.length > 0 && !state.downs.includes(ev.trigger)) {
      return { ...state, step: "multiple_keys", downs: [...state.downs, ev.trigger] };
    }
    return {
      ...state,
      step: "down_only",
      downs: state.downs.includes(ev.trigger) ? state.downs : [...state.downs, ev.trigger],
      firstDownAt: state.firstDownAt ?? now,
    };
  }
  if (!state.downs.includes(ev.trigger)) return state;
  if (bound.has(ev.trigger)) return { ...state, step: "duplicate_key", confirmed: ev.trigger };
  return { ...state, step: "confirmed", confirmed: ev.trigger };
}

/** Advance timeouts: missing release after a press, or no signal at all. */
export function probeOnTick(state: ProbeState, startedAt: number, now: number): ProbeState {
  if (state.step === "down_only" && state.firstDownAt !== undefined) {
    if (now - state.firstDownAt >= PROBE_MISSING_RELEASE_MS) return { ...state, step: "missing_release" };
  }
  if (state.step === "waiting" && now - startedAt >= PROBE_NO_SIGNAL_MS) {
    return { ...state, step: "no_signal" };
  }
  return state;
}
