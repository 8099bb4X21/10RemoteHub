/**
 * Platform-tailored first-run & setup checklist wizard:
 * - macOS: Permissions (Accessibility + Input Monitoring, live 1.5s polling & upgrade re-toggle tip)
 *          -> Add/Import Remote -> Live Physical Key Verification (animated pulse orb) -> Voice tip & Finish.
 * - Windows: Add/Import Remote -> Receiver Mode & Optional VB-CABLE (explicitly noting computer mic skips it)
 *            -> Live Physical Key Verification -> Voice tip & Finish.
 */

import { useEffect, useState } from "react";
import { ONBOARDING_COPY } from "../copy";
import type {
  DetectedDevice,
  PermissionsSnapshot,
  RemoteData,
  SourceStatus,
  UsbReceiverState,
} from "../types";
import { StatusPill } from "./Primitives";

export interface VerifiedKeySignal {
  name: string;
  seq: number;
}

export interface OnboardingReadiness {
  /** 0-based index of the first incomplete step, or `null` when every required setup step is satisfied. */
  firstPendingStep: number | null;
  /** Number of unmet setup prerequisites (used by the sidebar reminder badge). */
  pendingCount: number;
  /** True ONLY when every platform prerequisite (including remote mic / voice channel when selected) is ready. */
  complete: boolean;
}

/**
 * Single source of truth for onboarding & setup readiness shared by startup auto-check,
 * OnboardingModal step completion/persistence, and the persistent sidebar reminder (R5-22).
 */
export function evaluateOnboardingReadiness(params: {
  isMac: boolean;
  isWin: boolean;
  permissions: PermissionsSnapshot | null;
  status: SourceStatus | null;
  /** The receiver's own state; when absent, the active source's `exclusive_keys` is used. */
  receiver?: UsbReceiverState | null;
  remotes: RemoteData[];
  activeRemote: RemoteData | null;
}): OnboardingReadiness {
  const { isMac, isWin, permissions, status, receiver, remotes, activeRemote } = params;
  // Treat missing/unknown permissions (`permissions === null`) as unverified/incomplete — NEVER as ready (R6-19)!
  if (!permissions) {
    const hasRemotes = remotes.length > 0;
    const pendingCount = hasRemotes ? 1 : 2;
    return { firstPendingStep: 0, pendingCount, complete: false };
  }
  const accessOk = Boolean(permissions.accessibility_granted);
  const inputOk = Boolean(permissions.input_monitoring_granted);
  const micOk = Boolean(permissions.virtual_mic_installed);
  const hasRemotes = remotes.length > 0;
  const exclusiveOk = receiver ? receiver.taken_over : Boolean(status?.exclusive_keys);
  // No USB receiver plugged in (e.g. Bluetooth remotes only): the takeover step does not apply.
  const receiverNeeded = receiver ? receiver.present || receiver.taken_over : true;
  const needsRemoteMic = activeRemote?.voice.mic_source === "remote";
  const remoteHasVoiceProto = Boolean(activeRemote?.voice_protocol);
  const voiceChannelReady = !remoteHasVoiceProto || status?.voice.state === "ready";

  if (isMac) {
    let pendingCount = 0;
    if (!accessOk) pendingCount += 1;
    if (!inputOk) pendingCount += 1;
    if (needsRemoteMic && !micOk) pendingCount += 1;
    if (!hasRemotes) pendingCount += 1;
    const macAllPermsOk = accessOk && inputOk && (!needsRemoteMic || micOk);
    const firstPendingStep = !macAllPermsOk ? 0 : !hasRemotes ? 1 : null;
    return { firstPendingStep, pendingCount, complete: firstPendingStep === null };
  }
  if (isWin) {
    let pendingCount = 0;
    if (!hasRemotes) pendingCount += 1;
    if (receiverNeeded && !exclusiveOk) pendingCount += 1;
    if (needsRemoteMic && !micOk) pendingCount += 1;
    if (needsRemoteMic && !voiceChannelReady) pendingCount += 1;
    const winSetupDone =
      (!receiverNeeded || exclusiveOk) && (!needsRemoteMic || (micOk && voiceChannelReady));
    const firstPendingStep = !hasRemotes ? 0 : !winSetupDone ? 1 : null;
    return { firstPendingStep, pendingCount, complete: firstPendingStep === null };
  }
  const pendingCount = hasRemotes ? 0 : 1;
  const firstPendingStep = hasRemotes ? null : 0;
  return { firstPendingStep, pendingCount, complete: firstPendingStep === null };
}

/**
 * Shared first-launch / onboarding completion evaluator used by BOTH App startup auto-check
 * and OnboardingModal step indicators. Returns the 0-based index of the first incomplete step,
 * or `null` only when EVERY required setup step for the current platform is satisfied.
 */
export function evaluateOnboardingInitialStep(params: {
  isMac: boolean;
  isWin: boolean;
  permissions: PermissionsSnapshot | null;
  status: SourceStatus | null;
  receiver?: UsbReceiverState | null;
  remotes: RemoteData[];
  activeRemote: RemoteData | null;
}): number | null {
  return evaluateOnboardingReadiness(params).firstPendingStep;
}

interface OnboardingModalProps {
  isMac: boolean;
  isWin?: boolean;
  initialStep?: number;
  permissions: PermissionsSnapshot | null;
  status: SourceStatus | null;
  receiver?: UsbReceiverState | null;
  remotes: RemoteData[];
  activeRemote: RemoteData | null;
  lastPressedKey: VerifiedKeySignal | null;
  exclusiveBusy: boolean;
  virtualMicBusy?: boolean;
  usbDevices?: DetectedDevice[];
  selectedUsbDeviceId?: string;
  onSelectUsbDevice?: (id: string) => void;
  onPollStatus: () => Promise<void>;
  onOpenPermission: (kind: string) => void;
  onInstallVirtualMic?: () => Promise<void>;
  onEnableExclusive: () => Promise<void>;
  onOpenAddRemote: () => void;
  onOpenImportBackup: () => void;
  onFinishToMapping: () => void;
  onFinishToVoice: () => void;
  onClose: () => void;
}

type StepKind = "mac_perms" | "remote" | "win_setup" | "verify" | "done";

export function OnboardingModal({
  isMac,
  isWin = !isMac,
  initialStep = 0,
  permissions,
  status,
  receiver = null,
  remotes,
  activeRemote,
  lastPressedKey,
  exclusiveBusy,
  virtualMicBusy = false,
  usbDevices = [],
  selectedUsbDeviceId = "",
  onSelectUsbDevice,
  onPollStatus,
  onOpenPermission,
  onInstallVirtualMic,
  onEnableExclusive,
  onOpenAddRemote,
  onOpenImportBackup,
  onFinishToMapping,
  onFinishToVoice,
  onClose,
}: OnboardingModalProps) {
  const steps: { id: StepKind; label: string }[] = isMac
    ? [
        { id: "mac_perms", label: "系统授权" },
        { id: "remote", label: "添加遥控器" },
        { id: "verify", label: "按一下测试" },
        { id: "done", label: "开始使用" },
      ]
    : isWin
      ? [
          { id: "remote", label: "添加遥控器" },
          { id: "win_setup", label: "组件确认" },
          { id: "verify", label: "按一下测试" },
          { id: "done", label: "开始使用" },
        ]
      : [
          { id: "remote", label: "添加遥控器" },
          { id: "verify", label: "按一下测试" },
          { id: "done", label: "开始使用" },
        ];

  const [stepIdx, setStepIdx] = useState(
    Math.max(0, Math.min(steps.length - 1, initialStep))
  );
  const [baselineKeySeq, setBaselineKeySeq] = useState(lastPressedKey?.seq ?? 0);
  const [verifiedKeyName, setVerifiedKeyName] = useState("");

  const current = steps[stepIdx] ?? steps[0];

  // Live 1.5s polling while viewing permissions / Windows component steps so green checkmarks pop automatically.
  useEffect(() => {
    if (current.id !== "mac_perms" && current.id !== "win_setup") return;
    void onPollStatus();
    const timer = window.setInterval(() => {
      void onPollStatus();
    }, 1500);
    return () => window.clearInterval(timer);
  }, [current.id, onPollStatus]);

  // Reset key baseline when entering verify step
  useEffect(() => {
    if (current.id === "verify") {
      setBaselineKeySeq(lastPressedKey?.seq ?? 0);
      setVerifiedKeyName("");
    }
    // Only reset on step entry, not when lastPressedKey ticks.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [current.id]);

  // Detect live physical key press on verify step
  useEffect(() => {
    if (
      current.id === "verify" &&
      lastPressedKey &&
      lastPressedKey.seq > baselineKeySeq
    ) {
      setVerifiedKeyName(lastPressedKey.name);
    }
  }, [current.id, lastPressedKey, baselineKeySeq]);

  const accessOk = Boolean(permissions?.accessibility_granted);
  const inputOk = Boolean(permissions?.input_monitoring_granted);
  const micOk = Boolean(permissions?.virtual_mic_installed);
  const hasRemotes = remotes.length > 0;
  const exclusiveOk = receiver ? receiver.taken_over : Boolean(status?.exclusive_keys);
  const receiverNeeded = receiver ? receiver.present || receiver.taken_over : true;
  const needsRemoteMic = activeRemote?.voice.mic_source === "remote";
  const remoteHasVoiceProto = Boolean(activeRemote?.voice_protocol);
  const voiceChannelReady = !remoteHasVoiceProto || status?.voice.state === "ready";
  const macAllPermsOk = accessOk && inputOk && (!needsRemoteMic || micOk);
  const winSetupDone =
    (!receiverNeeded || exclusiveOk) && (!needsRemoteMic || (micOk && voiceChannelReady));

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  return (
    <div
      className="rh-modal-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label="快速上手引导"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="rh-modal-card rh-guide-modal">
        <div className="rh-modal-head">
          <div>
            <h3 className="rh-modal-title">10RemoteHub · 快速上手</h3>
            <div className="rh-card-caption">
              {isMac
                ? "macOS 安装包已内置全部组件，只需按下面几步确认即可使用"
                : "按下面几步完成遥控器接入与验证，随时可跳过或重新打开"}
            </div>
          </div>
          <button type="button" className="rh-btn is-sm is-quiet" onClick={onClose}>
            稍后再说
          </button>
        </div>

        {/* Stepper progress bar */}
        <ol
          className="rh-stepper"
          style={{ gridTemplateColumns: `repeat(${steps.length}, minmax(0, 1fr))` }}
          aria-label="上手步骤"
        >
          {steps.map((s, idx) => {
            const done =
              (s.id === "mac_perms" && macAllPermsOk) ||
              (s.id === "remote" && hasRemotes) ||
              (s.id === "win_setup" && winSetupDone) ||
              (s.id === "verify" && Boolean(verifiedKeyName));
            const active = idx === stepIdx;
            return (
              <li key={s.id} className="rh-stepper-item">
                <button
                  type="button"
                  className={`rh-stepper-btn ${active ? "is-active" : ""} ${done ? "is-done" : ""}`}
                  onClick={() => setStepIdx(idx)}
                >
                  <span className="rh-stepper-num">{done ? "✓" : idx + 1}</span>
                  <span>{s.label}</span>
                </button>
              </li>
            );
          })}
        </ol>

        {/* Animated step content */}
        <div key={current.id} className="rh-guide-stage">
          {current.id === "mac_perms" && (
            <div className="rh-card-body">
              <div className="rh-guide-heading">
                {macAllPermsOk ? "系统授权已全部就绪" : "第 1 步：开启 macOS 系统授权"}
              </div>
              <p className="rh-card-caption">{ONBOARDING_COPY.macPermIntro}</p>

              <div className="rh-guide-list">
                <div className={`rh-guide-item ${accessOk ? "is-ok" : ""}`}>
                  <div className="rh-guide-item-head">
                    <div className="rh-guide-item-title">
                      <span className={`rh-check-badge ${accessOk ? "is-ok" : ""}`}>
                        {accessOk ? "✓" : "1"}
                      </span>
                      <span>辅助功能权限</span>
                      <span className="rh-tag-required">必做</span>
                    </div>
                    <div className="rh-guide-item-actions">
                      <StatusPill tone={accessOk ? "ok" : "bad"}>
                        {accessOk ? "已授权" : "未授权"}
                      </StatusPill>
                      {!accessOk && (
                        <>
                          <button
                            type="button"
                            className="rh-btn is-sm"
                            title="清除旧版本失效的辅助功能记录并重新添加当前版本"
                            onClick={() => onOpenPermission("reset_accessibility")}
                          >
                            已勾选仍未生效？
                          </button>
                          <button
                            type="button"
                            className="rh-btn is-sm is-primary"
                            onClick={() => onOpenPermission("accessibility")}
                          >
                            前往授权
                          </button>
                        </>
                      )}
                    </div>
                  </div>
                  <div className="rh-card-caption">
                    用于替你执行快捷键、切换应用、点击控件与输入文字。
                  </div>
                </div>

                <div className={`rh-guide-item ${inputOk ? "is-ok" : ""}`}>
                  <div className="rh-guide-item-head">
                    <div className="rh-guide-item-title">
                      <span className={`rh-check-badge ${inputOk ? "is-ok" : ""}`}>
                        {inputOk ? "✓" : "2"}
                      </span>
                      <span>输入监控权限</span>
                      <span className="rh-tag-required">必做</span>
                    </div>
                    <div className="rh-guide-item-actions">
                      <StatusPill tone={inputOk ? "ok" : "bad"}>
                        {inputOk ? "已授权" : "未授权"}
                      </StatusPill>
                      {!inputOk && (
                        <>
                          <button
                            type="button"
                            className="rh-btn is-sm"
                            title="清除旧版本失效的输入监控记录并重新添加当前版本"
                            onClick={() => onOpenPermission("reset_input_monitoring")}
                          >
                            已勾选仍未生效？
                          </button>
                          <button
                            type="button"
                            className="rh-btn is-sm is-primary"
                            onClick={() => onOpenPermission("input_monitoring")}
                          >
                            前往授权
                          </button>
                        </>
                      )}
                    </div>
                  </div>
                  <div className="rh-card-caption">
                    用于读取通用 USB 与蓝牙遥控器的实体按键信号（部分系统版本授权后需重启一次应用生效）。
                  </div>
                </div>
              </div>

              <div className="rh-flow-box" style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 10 }}>
                <span>{ONBOARDING_COPY.macPermTip}</span>
                <button
                  type="button"
                  className="rh-btn is-sm"
                  style={{ flexShrink: 0 }}
                  onClick={() => onOpenPermission("reveal_app")}
                >
                  在访达中显示应用
                </button>
              </div>

              {micOk && (
                <div className="rh-card-caption">
                  ✓ 虚拟麦克风组件已随安装包自动就绪，无需额外安装。
                </div>
              )}
            </div>
          )}

          {current.id === "remote" && (
            <div className="rh-card-body">
              <div className="rh-guide-heading">
                {hasRemotes
                  ? `已就绪：${activeRemote?.name ?? remotes[0].name}`
                  : isMac
                    ? "第 2 步：添加或恢复你的遥控器"
                    : "第 1 步：添加或恢复你的遥控器"}
              </div>
              <p className="rh-card-caption">
                插入 USB 接收器或连接蓝牙遥控器后，点下方「添加遥控器」导入照片并学习按键；如果之前保存过配置备份，可直接一键恢复。
              </p>

              <div className={`rh-guide-item ${hasRemotes ? "is-ok" : ""}`}>
                <div className="rh-guide-item-head">
                  <div className="rh-guide-item-title">
                    <span className={`rh-check-badge ${hasRemotes ? "is-ok" : ""}`}>
                      {hasRemotes ? "✓" : "+"}
                    </span>
                    <span>
                      {hasRemotes
                        ? `当前已保存 ${remotes.length} 只遥控器`
                        : "还没有添加遥控器"}
                    </span>
                  </div>
                  <div className="rh-guide-item-actions">
                    <button
                      type="button"
                      className="rh-btn is-sm"
                      onClick={onOpenImportBackup}
                    >
                      从备份导入…
                    </button>
                    <button
                      type="button"
                      className="rh-btn is-sm is-primary"
                      onClick={onOpenAddRemote}
                    >
                      {hasRemotes ? "再添加一只" : "+ 添加遥控器"}
                    </button>
                  </div>
                </div>
                <div className="rh-card-caption">
                  {hasRemotes
                    ? `正在使用「${activeRemote?.name ?? remotes[0].name}」，直接点下一步验证按键即可。`
                    : "支持导入完整备份（含照片与按键原始报文）或旧版配置文件。"}
                </div>
              </div>
            </div>
          )}

          {current.id === "win_setup" && (
            <div className="rh-card-body">
              <div className="rh-guide-heading">第 2 步：接管接收器，确认虚拟麦克风</div>
              <p className="rh-card-caption">{ONBOARDING_COPY.winSetupIntro}</p>

              <div className="rh-guide-list">
                <div className={`rh-guide-item ${exclusiveOk ? "is-ok" : ""}`}>
                  <div className="rh-guide-item-head">
                    <div className="rh-guide-item-title">
                      <span className={`rh-check-badge ${exclusiveOk ? "is-ok" : ""}`}>
                        {exclusiveOk ? "✓" : "1"}
                      </span>
                      <span>接管接收器</span>
                      {receiverNeeded ? (
                        <span className="rh-tag-required">必需</span>
                      ) : (
                        <span className="rh-tag-optional">未插接收器</span>
                      )}
                    </div>
                    <div className="rh-guide-item-actions">
                      {usbDevices.length > 1 && onSelectUsbDevice && (
                        <select
                          className="rh-select is-sm"
                          aria-label="选择要接管的接收器"
                          value={selectedUsbDeviceId}
                          onChange={(e) => onSelectUsbDevice(e.target.value)}
                        >
                          {usbDevices.map((d) => (
                            <option key={d.id} value={d.id}>
                              {d.name}
                            </option>
                          ))}
                        </select>
                      )}
                      <StatusPill tone={exclusiveOk ? "ok" : "accent"}>
                        {exclusiveOk ? "已接管" : "未接管"}
                      </StatusPill>
                      {!exclusiveOk && receiverNeeded && (
                        <button
                          type="button"
                          className="rh-btn is-sm is-primary"
                          disabled={exclusiveBusy}
                          onClick={() => void onEnableExclusive()}
                        >
                          {exclusiveBusy ? "正在接管…" : "开启接管"}
                        </button>
                      )}
                    </div>
                  </div>
                  <div className="rh-card-caption">
                    {receiverNeeded ? "" : "没有检测到 USB 接收器；只用蓝牙遥控器时不需要这一步，插上接收器后会自动出现。"}
                    {receiverNeeded && "App 接管接收器后才能读到全部按键和遥控器麦克风，按键也不会再同时触发原来的系统功能（比如调音量）。安装时插着接收器会自动接管；没插的话点右侧，确认一次管理员授权即可。卸载时自动还原。"}
                  </div>
                </div>

                <div className={`rh-guide-item ${micOk ? "is-ok" : ""}`}>
                  <div className="rh-guide-item-head">
                    <div className="rh-guide-item-title">
                      <span className={`rh-check-badge ${micOk ? "is-ok" : ""}`}>
                        {micOk ? "✓" : "2"}
                      </span>
                      <span>虚拟麦克风（VB-CABLE）</span>
                      <span className="rh-tag-optional">已内置 · 捐赠软件</span>
                    </div>
                    <div className="rh-guide-item-actions">
                      <StatusPill tone={micOk ? "ok" : "neutral"}>
                        {micOk ? "已就绪" : "待安装"}
                      </StatusPill>
                      {!micOk && onInstallVirtualMic && (
                        <button
                          type="button"
                          className="rh-btn is-sm is-primary"
                          disabled={virtualMicBusy}
                          onClick={() => void onInstallVirtualMic()}
                        >
                          {virtualMicBusy ? "正在安装…" : "一键安装内置虚拟麦克风"}
                        </button>
                      )}
                      <button
                        type="button"
                        className="rh-link-btn"
                        onClick={() => onOpenPermission("vbcable")}
                      >
                        VB-CABLE 官网（捐赠支持）
                      </button>
                    </div>
                  </div>
                  <div className="rh-card-caption">
                    {micOk
                      ? "已随安装包自动就绪（由 VB-Audio 捐赠软件 www.vb-cable.com 原样提供，安装时已自动保留你原有的默认扬声器与麦克风）。"
                      : "安装包已内置官方原版 VB-CABLE（来自 www.vb-cable.com 捐赠软件），点上方按钮即可一键补装并自动保护原默认扬声器与麦克风；如刚安装完未生效，重启一次电脑即可。"}
                  </div>
                </div>

                {/* Counted by evaluateOnboardingReadiness too: without it the sidebar said 「还差 1 步」
                    while this page showed everything done. */}
                {needsRemoteMic && remoteHasVoiceProto && (
                  <div className={`rh-guide-item ${voiceChannelReady ? "is-ok" : ""}`}>
                    <div className="rh-guide-item-head">
                      <div className="rh-guide-item-title">
                        <span className={`rh-check-badge ${voiceChannelReady ? "is-ok" : ""}`}>
                          {voiceChannelReady ? "✓" : "3"}
                        </span>
                        <span>遥控器麦克风通道</span>
                      </div>
                      <div className="rh-guide-item-actions">
                        <StatusPill tone={voiceChannelReady ? "ok" : "warn"}>
                          {voiceChannelReady ? "已接通" : "未接通"}
                        </StatusPill>
                        {!voiceChannelReady && (
                          <button type="button" className="rh-btn is-sm" onClick={() => void onPollStatus()}>
                            重新检测
                          </button>
                        )}
                      </div>
                    </div>
                    <div className="rh-card-caption">
                      {voiceChannelReady
                        ? "已接通，按住遥控器的语音键就能说话。"
                        : `${(status && "hint" in status.voice && status.voice.hint) || "遥控器麦克风通道还没打开。"} 拔插接收器后点「重新检测」；仍不行时到「通用设置」点「复制诊断信息给 AI」并「导出日志」，发给开发者。按键不受影响。`}
                    </div>
                  </div>
                )}
              </div>
            </div>
          )}

          {current.id === "verify" && (
            <div className="rh-card-body">
              <div className="rh-guide-heading">第 3 步：按一下遥控器实测</div>
              <p className="rh-card-caption">{ONBOARDING_COPY.verifyIntro}</p>

              <div className={`rh-verify-stage ${verifiedKeyName ? "is-verified" : ""}`}>
                <div className={`rh-verify-orb ${verifiedKeyName ? "is-verified" : ""}`}>
                  <span>{verifiedKeyName ? "✓" : "●"}</span>
                </div>
                <div className="rh-verify-text">
                  <div className="rh-setting-title">
                    {verifiedKeyName
                      ? `已收到「${verifiedKeyName}」按键信号`
                      : "等待按下遥控器任意按键…"}
                  </div>
                  <div className="rh-card-caption">
                    {verifiedKeyName
                      ? `已确认收到「${verifiedKeyName}」实体按键信号。按键通道：${status?.keys.state === "ready" ? "已就绪" : "请确认接收器模式"}；虚拟麦克风：${micOk ? "已就绪" : "未就绪（仅遥控器麦需要）"}。`
                      : hasRemotes
                        ? "拿起遥控器随便按一下已录入的键，这里会立刻变成绿色。"
                        : "请先回到上一步添加遥控器，或点「下一步」稍后再测。"}
                  </div>
                </div>
              </div>
            </div>
          )}

          {current.id === "done" && (
            <div className="rh-card-body">
              <div className="rh-guide-heading">准备完成，现在就可以用了</div>
              <div className="rh-guide-list">
                <div className="rh-guide-item is-ok">
                  <div className="rh-guide-item-head">
                    <div className="rh-guide-item-title">
                      <span className="rh-check-badge is-ok">1</span>
                      <span>配置每个按键的功能</span>
                    </div>
                  </div>
                  <div className="rh-card-caption">
                    进入「按键映射」，点击遥控器照片上的任意按键或引线，即可一键设置单击、双击、长按以及不同软件的专属按键层。
                  </div>
                </div>

                <div className="rh-guide-item">
                  <div className="rh-guide-item-head">
                    <div className="rh-guide-item-title">
                      <span className="rh-check-badge">2</span>
                      <span>可选：配置语音输入</span>
                    </div>
                  </div>
                  <div className="rh-card-caption">{ONBOARDING_COPY.voiceOutro}</div>
                </div>
              </div>
            </div>
          )}
        </div>

        {/* Footer navigation */}
        <div className="rh-modal-footer">
          <span className="rh-card-caption">
            步骤 {stepIdx + 1} / {steps.length}
          </span>
          <div className="rh-modal-footer-right">
            {stepIdx > 0 && (
              <button
                type="button"
                className="rh-btn"
                onClick={() => setStepIdx((i) => Math.max(0, i - 1))}
              >
                上一步
              </button>
            )}
            {current.id === "done" ? (
              <>
                <button type="button" className="rh-btn" onClick={onFinishToVoice}>
                  前往语音设置
                </button>
                <button
                  type="button"
                  className="rh-btn is-primary"
                  onClick={onFinishToMapping}
                >
                  进入按键映射
                </button>
              </>
            ) : (
              <button
                type="button"
                className="rh-btn is-primary"
                onClick={() => setStepIdx((i) => Math.min(steps.length - 1, i + 1))}
              >
                下一步
              </button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
