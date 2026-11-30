/**
 * Add-remote 「测通信」step (v0.3.1 remote_enrollment / probe flow): the selected device must
 * deliver one press + release pair before the wizard continues, then the plain-language access
 * verdict (✅/🔧/⚠️/❓) and microphone level are shown.
 * `UnlistedDevices` (device step) lists connected HID devices the readers skip, each with its
 * boundary and AI help.
 */
import { useEffect, useMemo, useRef, useState } from "react";
import {
  type KeyTopUpStatus,
  appVersion,
  installKeyTopUp,
  keyTopUpStatus,
  listUnlistedDevices,
  openPermissionSettings,
  setLearnMode,
} from "../api";
import {
  KEY_GUIDANCE,
  type ProbeState,
  aiRequest,
  classify,
  deviceAccess,
  deviceMicLevel,
  diagnosticText,
  micText,
  probeOnKey,
  probeOnTick,
  probeStart,
  RECEIVER_PAIRING_HINT,
  SYSTEM_BT_WAKE_HINT,
  remoteKindOf,
  remoteKindText,
  unlistedAccessText,
} from "../enrollment";
import type { DetectedDevice, UnlistedDevice } from "../types";
import type { LearnedKeyEvent } from "./AddRemoteModal";

export function currentPlatform(): string {
  const ua = navigator.userAgent;
  if (/Windows/i.test(ua)) return "win32";
  if (/Mac/i.test(ua)) return "darwin";
  return "linux";
}

export function learnTargetForDevice(dev: DetectedDevice) {
  const ble =
    dev.id.startsWith("ble:") ||
    dev.transport === "蓝牙" ||
    dev.transport.toLowerCase().includes("bluetooth");
  return {
    vendor: dev.vendor,
    product: dev.product,
    bleAddress: dev.id.startsWith("ble:") ? dev.id.slice(4).toUpperCase() : undefined,
    transport: ble ? "ble" : "usb",
    sourceId: dev.id.startsWith("ble:") || dev.id === "usb:0416:0602" ? dev.id : undefined,
  };
}

async function copyText(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}

const TONE: Record<string, "good" | "warn" | "bad" | "muted"> = {
  waiting: "muted",
  down_only: "muted",
  confirmed: "good",
  no_signal: "bad",
  missing_release: "warn",
  multiple_keys: "warn",
  duplicate_key: "warn",
};

/** The OS dropped key reports of this VID:PID (seen below its HID stack), at `at` (ms). */
export interface KeysDroppedEvent {
  vendor: number;
  product: number;
  at: number;
}

/** Voice key of a remote on the Mac's own Bluetooth, heard on its voice service. */
export const VOICE_SERVICE_KEY = "atv:voice";

function isSystemBluetooth(dev: DetectedDevice): boolean {
  const t = dev.transport.toLowerCase();
  return !dev.id.startsWith("ble:") && (dev.transport === "蓝牙" || t.includes("bluetooth"));
}

/**
 * Keys of a remote on the computer's own Bluetooth that the OS drops: the 补键组件 (installed
 * with the app on Windows, once per Mac) recovers them; on Windows it needs one restart first.
 */
function KeyTopUpCard({ platform, onInstalled }: { platform: string; onInstalled: () => void }) {
  const mac = platform === "darwin";
  const [status, setStatus] = useState<KeyTopUpStatus | null>(null);
  const [opened, setOpened] = useState(false);
  const [hint, setHint] = useState("");
  const [error, setError] = useState("");
  const refresh = () => void keyTopUpStatus().then(setStatus);
  useEffect(refresh, []);
  if (status === null) return null;
  const { installed, restart_needed: restart } = status;
  return (
    <div className="rh-probe-status is-warn" role="status">
      <div className="rh-probe-title">
        {!installed
          ? `这只遥控器的部分按键被 ${mac ? "macOS" : "Windows"} 拦下了`
          : restart
            ? "补键组件已装好，还差重启一次电脑"
            : "补键组件已生效"}
      </div>
      <div className="rh-probe-text">
        {!installed
          ? mac
            ? "装一次「补键组件」（系统描述文件，只打开蓝牙日志，可随时在系统设置里移除）就能补回这些键，这台 Mac 上所有遥控器共用。"
            : "装一次「补键组件」（需要管理员授权的后台服务，只读取正在使用的遥控器，可随时在通用设置里移除）就能补回这些键，这台电脑上所有遥控器共用。"
          : restart
            ? "这只遥控器的键会被 Windows 拦下（常见是返回、音量；有的批次连方向键也收不到，只剩语音键有反应），补键组件要在重启一次电脑后才能补回。保存好手头的工作后请点「开始 → 电源 → 重启」（关机再开机不算：Windows 的快速启动会跳过这一步），再打开 App 添加这只遥控器即可；以后不用再重启。"
            : "请再按一次遥控器上的键。"}
      </div>
      {opened && !installed && hint && <div className="rh-probe-text">{hint}</div>}
      <div className="rh-probe-actions">
        {!installed && (
          <button
            type="button"
            className="rh-btn is-sm is-primary"
            onClick={() =>
              void installKeyTopUp()
                .then((h) => {
                  setOpened(true);
                  setHint(mac ? `${h}装好后点「装好了，重新检测」。` : h);
                  setError("");
                  if (!mac) refresh();
                })
                .catch((e) => setError(String(e)))
            }
          >
            一键安装补键组件
          </button>
        )}
        {opened && !installed && (
          <button
            type="button"
            className="rh-btn is-sm"
            onClick={() =>
              void keyTopUpStatus().then((s) => {
                setStatus(s);
                if (s.installed && !s.restart_needed) onInstalled();
              })
            }
          >
            装好了，重新检测
          </button>
        )}
        {error && <span className="rh-card-caption">{error}</span>}
      </div>
    </div>
  );
}

/**
 * 情况④: remotes paired with the computer's own Bluetooth whose keys the OS refused to load.
 * Shown on the device step without opening 「没检测到我的设备？」: only the dongle can read them.
 */
export function RejectedBluetoothRemotes() {
  const [devices, setDevices] = useState<UnlistedDevice[]>([]);
  useEffect(() => {
    void listUnlistedDevices()
      .then((list) => setDevices(list.filter((d) => d.rejected_by_system)))
      .catch(() => setDevices([]));
  }, []);
  if (devices.length === 0) return null;
  return (
    <>
      {devices.map((dev) => (
        <div key={`${dev.vendor}-${dev.product}-${dev.name}`} className="rh-probe-status is-warn" role="status">
          <div className="rh-probe-title">「{dev.name}」不能用电脑自带蓝牙</div>
          <div className="rh-probe-text">
            系统拒绝加载这只遥控器的按键（它的按键描述不符合标准），所以通过电脑自带蓝牙按键和语音都用不了。
            插一根普通 USB 蓝牙棒，在下方「外接 USB 蓝牙棒直连」扫描并连接，按键和遥控器麦克风就都能用，不影响电脑自带蓝牙。
            连接前请先在系统蓝牙设置里删除这只遥控器，免得它一直连回电脑蓝牙。
          </div>
          <div className="rh-probe-actions">
            <button type="button" className="rh-btn is-sm" onClick={() => void openPermissionSettings("bluetooth")}>
              打开系统蓝牙设置
            </button>
          </div>
        </div>
      ))}
    </>
  );
}

export function DeviceProbe({
  device,
  lastLearnedKey,
  keysDropped = null,
  onConfirmedChange,
}: {
  device: DetectedDevice;
  lastLearnedKey: LearnedKeyEvent | null;
  keysDropped?: KeysDroppedEvent | null;
  onConfirmedChange: (confirmed: boolean) => void;
}) {
  const platform = currentPlatform();
  const version = useAppVersion();
  const [probe, setProbe] = useState<ProbeState>(probeStart());
  const [attempt, setAttempt] = useState(0);
  const startedAtRef = useRef(Date.now());
  const startSeqRef = useRef(lastLearnedKey?.seq ?? 0);
  const [notice, setNotice] = useState("");

  // (Re)start a probe whenever the chosen device changes or the user asks to retry.
  useEffect(() => {
    setProbe(probeStart());
    setNotice("");
    startedAtRef.current = Date.now();
    startSeqRef.current = lastLearnedKey?.seq ?? 0;
    void setLearnMode(true, learnTargetForDevice(device));
    return () => {
      void setLearnMode(false, null);
    };
    // lastLearnedKey intentionally excluded: only marks where this attempt starts.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [device.id, attempt]);

  useEffect(() => {
    if (!lastLearnedKey || lastLearnedKey.seq <= startSeqRef.current) return;
    startSeqRef.current = lastLearnedKey.seq;
    setProbe((prev) => probeOnKey(prev, lastLearnedKey, Date.now()));
  }, [lastLearnedKey]);

  useEffect(() => {
    const timer = window.setInterval(() => {
      setProbe((prev) => probeOnTick(prev, startedAtRef.current, Date.now()));
    }, 400);
    return () => window.clearInterval(timer);
  }, [device.id, attempt]);

  const step = probe.step;
  const confirmed = step === "confirmed";
  const listening = step === "waiting" || step === "down_only";
  useEffect(() => {
    onConfirmedChange(confirmed);
  }, [confirmed, onConfirmedChange]);

  const access = deviceAccess(device);
  // Offer the 补键组件 only on evidence that the OS drops this remote's keys: its voice key got
  // through but no other key, or its key reports were seen below the HID stack during this
  // attempt. Silence alone (an asleep remote, a wrong device) is not evidence.
  const droppedSeen =
    keysDropped !== null &&
    keysDropped.at >= startedAtRef.current &&
    keysDropped.vendor === device.vendor &&
    keysDropped.product === device.product;
  // On Windows a 补键组件 still waiting for its one restart is reason enough: the keys it
  // recovers cannot arrive yet, however the probe goes.
  const [topUpRestart, setTopUpRestart] = useState(false);
  // Asked again on every key the probe sees: the first key the 补键组件 recovers proves it
  // already works (e.g. removed and re-added without a restart), so the restart notice goes.
  const keysSeen = probe.downs.length + (confirmed ? 1 : 0);
  useEffect(() => {
    if (platform === "win32" && isSystemBluetooth(device)) {
      void keyTopUpStatus().then((s) => setTopUpRestart(s.installed && !!s.restart_needed));
    }
  }, [platform, device, keysSeen]);
  const showKeyTopUp =
    (platform === "darwin" || platform === "win32") &&
    isSystemBluetooth(device) &&
    (topUpRestart || (confirmed && probe.confirmed === VOICE_SERVICE_KEY) || (!confirmed && droppedSeen));
  const kind = remoteKindOf(device, { keysDropped: showKeyTopUp });

  const diagnostics = useMemo(
    () =>
      diagnosticText({
        step,
        platform,
        device,
        trigger: probe.confirmed ?? probe.downs[0] ?? "",
        details: probe.downs.length > 1 ? { distinct_signals: probe.downs.length } : undefined,
      }),
    [step, platform, device, probe]
  );

  const copyDiagnostics = async () => {
    setNotice((await copyText(diagnostics)) ? "接入诊断已复制" : "复制失败，请重试");
  };
  const copyAiHelp = async () => {
    const text = aiRequest({ version, step, kase: "", kind, device, diagnostics });
    setNotice((await copyText(text)) ? "已复制，可粘贴给任意 AI 助手" : "复制失败，请重试");
  };

  return (
    <div className="rh-probe is-page">
      <div className={`rh-probe-status is-${TONE[step] ?? "muted"}`} role="status" aria-live="polite">
        <div className="rh-probe-device">正在测试：{device.name}</div>
        <div className="rh-probe-title">
          {confirmed
            ? "已确认能读到这只遥控器"
            : listening
              ? "按一下遥控器上的任意键并松开"
              : "这次没有读到完整的一次按键"}
        </div>
        <div className="rh-probe-text">{KEY_GUIDANCE[step]}</div>
        {step === "no_signal" && kind === "receiver" && (
          <div className="rh-probe-text">{RECEIVER_PAIRING_HINT}</div>
        )}
        {step === "no_signal" && isSystemBluetooth(device) && (
          <div className="rh-probe-text">{SYSTEM_BT_WAKE_HINT}</div>
        )}
        {confirmed && (
          <div className="rh-probe-verdict">
            {kind && <div>{remoteKindText(kind)}</div>}
            <div>{access.text}</div>
            <div>{micText(deviceMicLevel(device), platform)}</div>
          </div>
        )}
        {!confirmed && access.level === "one_click" && (
          <div className="rh-probe-verdict">{access.text}</div>
        )}
        {!confirmed && !listening && (
          <div className="rh-probe-text">也可以点「上一步」换一个设备再试。</div>
        )}
      </div>

      {showKeyTopUp && (
        <KeyTopUpCard platform={platform} onInstalled={() => setAttempt((n) => n + 1)} />
      )}

      {!listening && (
        <div className="rh-probe-actions">
          <button type="button" className="rh-btn is-sm" onClick={() => setAttempt((n) => n + 1)}>
            重新试按
          </button>
          {!confirmed && (
            <>
              <button type="button" className="rh-btn is-sm is-quiet" onClick={() => void copyDiagnostics()}>
                复制接入诊断
              </button>
              <button type="button" className="rh-btn is-sm is-quiet" onClick={() => void copyAiHelp()}>
                复制给 AI 的求助
              </button>
            </>
          )}
          {notice && <span className="rh-card-caption">{notice}</span>}
        </div>
      )}
    </div>
  );
}

function useAppVersion(): string {
  const [version, setVersion] = useState("v1");
  useEffect(() => {
    void appVersion().then(setVersion).catch(() => undefined);
  }, []);
  return version;
}

/** Device-step disclosure: connected HID devices the readers skip, with boundary and AI help. */
export function UnlistedDevices() {
  const platform = currentPlatform();
  const version = useAppVersion();
  const [unlisted, setUnlisted] = useState<UnlistedDevice[] | null>(null);
  const [open, setOpen] = useState(false);
  const [notice, setNotice] = useState("");

  const copyAiHelp = async (dev: UnlistedDevice | null, kase: ReturnType<typeof classify> | "") => {
    const text = aiRequest({
      version,
      step: "not_visible",
      kase,
      kind: dev ? remoteKindOf(dev) : null,
      device: dev,
      diagnostics: diagnosticText({ step: "not_visible", platform, device: dev }),
    });
    setNotice((await copyText(text)) ? "已复制，可粘贴给任意 AI 助手" : "复制失败，请重试");
  };

  const toggle = () => {
    const next = !open;
    setOpen(next);
    setNotice("");
    if (next) {
      setUnlisted(null);
      void listUnlistedDevices()
        .then((list) => setUnlisted(list.filter((d) => !d.listed || classify(d) !== "")))
        .catch(() => setUnlisted([]));
    }
  };

  return (
    <div className="rh-probe">
      <button type="button" className="rh-link-btn rh-probe-disclosure" onClick={toggle}>
        {open ? "▾" : "▸"} 没检测到我的设备？
      </button>
      {open && (
        <div className="rh-probe-unlisted">
          {unlisted === null && <div className="rh-card-caption">正在读取系统设备列表…</div>}
          {unlisted?.length === 0 && (
            <div className="rh-probe-unlisted-item">
              <div className="rh-probe-text">
                {`系统里没有其他像遥控器的输入设备。${KEY_GUIDANCE.not_visible}\n电视盒蓝牙遥控器可用上方「外接 USB 蓝牙棒直连」。`}
              </div>
              <button type="button" className="rh-btn is-sm is-quiet" onClick={() => void copyAiHelp(null, "")}>
                复制给 AI 的求助
              </button>
            </div>
          )}
          {unlisted?.map((dev) => {
            const kase = classify(dev);
            return (
              <div key={`${dev.transport}-${dev.vendor}-${dev.product}`} className="rh-probe-unlisted-item">
                <div className="rh-choice-title">
                  {dev.name}（{dev.transport}）
                </div>
                <div className="rh-probe-text">{unlistedAccessText(kase, { platform })}</div>
                <button
                  type="button"
                  className="rh-btn is-sm is-quiet"
                  onClick={() => void copyAiHelp(dev, kase)}
                >
                  复制给 AI 的求助
                </button>
              </div>
            );
          })}
          {notice && <span className="rh-card-caption">{notice}</span>}
        </div>
      )}
    </div>
  );
}
