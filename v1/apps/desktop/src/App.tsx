/**
 * 10RemoteHub v1.0 Main Desktop Workbench
 *
 * Restores and refines every intentional 0.3.2 UX design decision:
 * - Light workbench (#F2F3F7) with centered remote photograph & non-crossing elbow leader lines
 * - 4 logical pages (⌘/Ctrl+1–4): 我的遥控器 / 按键映射 (with integrated App Layer bar) / 语音设置 / 通用设置
 * - Frozen-header 328px Inspector with 1-click categorized Action Palette + 1-step Undo feedback bar
 * - Strictly uniform horizontal ToggleSwitch + SegmentedControl + SettingRow geometry everywhere
 */

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  type AudioOutputDeviceInfo,
  cancelUpdateDownload,
  checkAudioDeviceReady,
  checkForUpdate,
  confirmExclusiveTakeover,
  downloadUpdate,
  emergencyStopVoice,
  exportRemoteBackupJson,
  fetchDiagnosticsBundle,
  exportProfileJson,
  fetchRemoteBatteries,
  fetchSourceStatus,
  retryConnection,
  appVersion,
  startWavTest,
  stopWavTest,
  checkVirtualMic,
  exportLogs,
  openLogsDir,
  setVoiceTakeRecording,
  voiceTakeRecording,
  openVoiceTakesDir,
  subscribeNavigate,
  getAutostart,
  getPermissionsStatus,
  getUpdateSettings,
  importBackupJson,
  installDownloadedUpdate,
  installVirtualMic,
  isTauriRuntime,
  listAudioOutputDevices,
  listBtDongles,
  listCommonActions,
  listDetectedDevices,
  listMacShortcuts,
  loadLibrarySnapshot,
  openBackupsFolder,
  openExternalUrl,
  openPermissionSettings,
  installKeyTopUp,
  keyTopUpStatus,
  uninstallKeyTopUp,
  type KeyTopUpStatus,
  recoverCorruptConfig,
  saveLibrary,
  setAutostart,
  setOnboardingCompleted,
  setUpdateSettings,
  setVoiceHudEnabled,
  subscribeRuntimeEvents,
  subscribeTakeoverConfirm,
  subscribeUpdateProgress,
  testAction,
  triggerExclusiveTakeover,
  getUsbReceiverState,
} from "./api";
import appIconSvg from "./assets/app-icon.svg";
import { AddRemoteModal, type LearnedKeyEvent } from "./components/AddRemoteModal";
import type { KeysDroppedEvent } from "./components/DeviceProbe";
import { ChatFocusCard } from "./components/ChatFocusCard";
import { AddLayerModal } from "./components/GridMacroModals";
import { HudOverlay } from "./components/HudOverlay";
import { HoverTipLayer } from "./components/HoverTip";
import { Inspector } from "./components/Inspector";
import { aiRequest, diagnosticText, remoteKindOf } from "./enrollment";
import { MouseMoveEditor } from "./components/MouseMoveEditor";
import { NineKeyEditor } from "./components/NineKeyEditor";
import { type MouseMoveBindings, initialMouseMoveBindings } from "./mouseMove";
import { type NineKeyBindings, initialBindings, shareBindings } from "./nineKey";
import {
  evaluateOnboardingInitialStep,
  evaluateOnboardingReadiness,
  OnboardingModal,
  type VerifiedKeySignal,
} from "./components/OnboardingModal";
import {
  BatteryBadge,
  ConfirmModal,
  Disclosure,
  NavIcon,
  PromptModal,
  SegmentedControl,
  SettingCard,
  SettingRow,
  StatusPill,
  ToggleSwitch,
  type Tone,
} from "./components/Primitives";
import { RemoteCanvas, resolveProfilePhotoSrc } from "./components/RemoteCanvas";
import { formatChordReadable, ShortcutRecorder } from "./components/ShortcutRecorder";
import { UpdateModal } from "./components/UpdateModal";
import {
  COMPATIBILITY_COPY,
  NAV_TABS,
  type NavTabId,
  ONBOARDING_COPY,
  PAGE_HEADERS,
  DONGLE_MODE_COPY,
  SETTINGS_COPY,
  STATUS_COPY,
  dongleNeedsSwitch,
  VOICE_ALIGNMENT_COPY,
  VOICE_SOURCE_OPTIONS,
} from "./copy";
import { releaseDelayMs } from "./learnPacing";
import {
  actionText,
  buttonHasAnyAction,
  isButtonConfigurable,
  isMacPlatform,
  importWarningText,
  importWarnings,
  isWinPlatform,
  keyLabel,
  pruneMouseShadowedOverrides,
  toggleLosesVoiceStart,
} from "./presentation";
import type {
  ActionData,
  ButtonData,
  ChannelHealth,
  CommonActionEntry,
  DetectedDevice,
  DiscoveredBtDongle,
  DownloadedUpdateData,
  GestureSlot,
  HudSnapshot,
  PermissionsSnapshot,
  RemoteData,
  RemoteLibraryData,
  SourceStatus,
  UsbReceiverState,
  UpdateCheckResult,
  UpdateProgressEvent,
  UpdateSettingsSnapshot,
} from "./types";

function channelView(
  health: ChannelHealth,
  kind: "keys" | "voice",
  micSource?: RemoteData["voice"]["mic_source"]
): { tone: Tone; text: string; detail: string } {
  if (kind === "voice" && micSource === "disabled") {
    return { tone: "neutral", text: STATUS_COPY.voiceDisabled, detail: "" };
  }
  if (kind === "voice" && micSource === "computer") {
    return { tone: "accent", text: STATUS_COPY.voiceComputerMode, detail: "" };
  }
  if (health.state === "ready") {
    return {
      tone: "ok",
      text: kind === "keys" ? STATUS_COPY.keysReady : STATUS_COPY.voiceReady,
      detail: "",
    };
  }
  if (health.state === "degraded") {
    return {
      tone: "warn",
      text: kind === "keys" ? "按键降级模式" : "语音暂不可用",
      detail: health.hint,
    };
  }
  if (health.state === "unavailable") {
    return {
      tone: kind === "keys" ? "neutral" : "warn",
      text: kind === "keys" ? STATUS_COPY.keysWaiting : STATUS_COPY.voiceUnavailable,
      detail: health.hint,
    };
  }
  return {
    tone: "neutral",
    text: kind === "keys" ? STATUS_COPY.keysWaiting : STATUS_COPY.voiceComputerMode,
    detail: "",
  };
}

const OVERLAY_POSITIONS: [string, string][] = [
  ["input", "输入框旁"],
  ["top_left", "左上"],
  ["top_right", "右上"],
  ["bottom_left", "左下"],
  ["bottom_right", "右下"],
];

export default function App() {
  const [tab, setTab] = useState<NavTabId>("mapping");
  const [status, setStatus] = useState<SourceStatus | null>(null);
  const [redetecting, setRedetecting] = useState(false);
  const [library, setLibrary] = useState<RemoteLibraryData | null>(null);
  const [configLoadError, setConfigLoadError] = useState<string | null>(null);
  const [permissions, setPermissions] = useState<PermissionsSnapshot | null>(null);
  const [keyTopUp, setKeyTopUp] = useState<KeyTopUpStatus | null>(null);
  // The receiver's own takeover state; `status` only describes the active remote's source.
  const [receiverState, setReceiverState] = useState<UsbReceiverState | null>(null);
  const [autostart, setAutostartState] = useState(false);
  const [commonActions, setCommonActions] = useState<CommonActionEntry[]>([]);
  const [macShortcuts, setMacShortcuts] = useState<string[]>([]);
  const [btDongles, setBtDongles] = useState<DiscoveredBtDongle[]>([]);
  /** Result of the last dongle switch, shown in its own row (the bottom bar is easy to miss). */
  const [dongleNote, setDongleNote] = useState<{ text: string; isError: boolean } | null>(null);
  const [selectedBtDongleKey, setSelectedBtDongleKey] = useState("");
  const [detectedDevices, setDetectedDevices] = useState<DetectedDevice[]>([]);
  const [selectedTakeoverDevId, setSelectedTakeoverDevId] = useState("");

  const [selectedBtnId, setSelectedBtnId] = useState("");
  const [selectedGesture, setSelectedGesture] = useState<GestureSlot>("single");
  const [editingLayerId, setEditingLayerId] = useState("");
  const [editMode, setEditMode] = useState(false);
  const [pressedIds, setPressedIds] = useState<Set<string>>(() => new Set());

  const [addRemoteOpen, setAddRemoteOpen] = useState(false);
  const [editingRemote, setEditingRemote] = useState<RemoteData | null>(null);
  const [addLayerOpen, setAddLayerOpen] = useState(false);
  const [promptDialog, setPromptDialog] = useState<{
    title: string;
    description?: string;
    initialValue: string;
    placeholder?: string;
    confirmLabel?: string;
    checkboxLabel?: string;
    checkboxDefault?: boolean;
    onConfirm: (val: string, checked: boolean) => void;
  } | null>(null);
  const [confirmDialog, setConfirmDialog] = useState<{
    title: string;
    description: string;
    confirmLabel?: string;
    secondaryLabel?: string;
    danger?: boolean;
    onConfirm: () => void;
    onSecondary?: () => void;
  } | null>(null);
  const guardUnsavedText = (proceed: () => void) => {
    const pending = pendingTextRef.current;
    if (!pending) {
      proceed();
      return;
    }
    setConfirmDialog({
      title: "未保存的文本",
      description: "当前文本尚未保存。离开前要保存吗？",
      confirmLabel: "保存",
      secondaryLabel: "不保存",
      onConfirm: () => {
        setConfirmDialog(null);
        pendingTextRef.current = null;
        pending.save();
        proceed();
      },
      onSecondary: () => {
        setConfirmDialog(null);
        pendingTextRef.current = null;
        proceed();
      },
    });
  };
  const [lastLearnedKey, setLastLearnedKey] = useState<LearnedKeyEvent | null>(null);
  const learnedHeldRef = useRef(new Set<string>());
  const learnedDownAtRef = useRef(new Map<string, number>());
  const [keysDropped, setKeysDropped] = useState<KeysDroppedEvent | null>(null);
  /** Saved remote id → battery percent, for remotes connected right now. */
  const [batteries, setBatteries] = useState<Record<string, number>>({});
  const learnedSeqRef = useRef(0);
  const [hud, setHud] = useState<HudSnapshot>({ kind: "hidden" });
  const [voiceLive, setVoiceLive] = useState(false);
  const [voiceLevel, setVoiceLevel] = useState(0);
  const [onboardingOpen, setOnboardingOpen] = useState(false);
  const [onboardingInitialStep, setOnboardingInitialStep] = useState(0);
  const [lastPressedKey, setLastPressedKey] = useState<VerifiedKeySignal | null>(null);
  const pressedSeqRef = useRef(0);
  const onboardingEvaluatedRef = useRef(false);
  const [techOpen, setTechOpen] = useState(false);
  const [diagPreview, setDiagPreview] = useState("");
  const [exclusiveBusy, setExclusiveBusy] = useState(false);
  const [takeoverConfirmSecs, setTakeoverConfirmSecs] = useState<number | null>(null);
  const [virtualMicBusy, setVirtualMicBusy] = useState(false);
  const [audioOutputDevices, setAudioOutputDevices] = useState<AudioOutputDeviceInfo[]>([]);
  const [selectedRouteStatus, setSelectedRouteStatus] = useState<{ ok: boolean; error?: string } | null>(null);
  const audioReadyReqRef = useRef(0);

  const probeSelectedAudioRoute = useCallback((device?: string | null) => {
    const reqId = ++audioReadyReqRef.current;
    const trimmed = device?.trim() || "";
    if (!trimmed) {
      setSelectedRouteStatus(null);
      return;
    }
    void checkAudioDeviceReady(trimmed).then((res) => {
      if (audioReadyReqRef.current === reqId) {
        setSelectedRouteStatus(res);
      }
    });
  }, []);

  const [updateSettings, setUpdateSettingsState] = useState<UpdateSettingsSnapshot | null>(null);
  const [updateFeedDraft, setUpdateFeedDraft] = useState("");
  const [updateSourceOpen, setUpdateSourceOpen] = useState(false);
  const [updateChecking, setUpdateChecking] = useState(false);
  const [updateCheck, setUpdateCheck] = useState<UpdateCheckResult | null>(null);
  const [updateModalOpen, setUpdateModalOpen] = useState(false);
  const [navRequest, setNavRequest] = useState<{ target: string; seq: number } | null>(null);
  // Nine-key key registration (v0.3.1 NineKeyBindingEditor): photo clicks pick keys while open.
  const [nineKeyEdit, setNineKeyEdit] = useState<{ gesture: GestureSlot; initial: NineKeyBindings } | null>(
    null
  );
  const [nineKeyPick, setNineKeyPick] = useState<{ id: string; seq: number } | null>(null);
  // Mouse Move Mode key registration: photo clicks pick control keys while open.
  const [mouseMoveEdit, setMouseMoveEdit] = useState<{
    gesture: GestureSlot;
    openerId: string;
    openerName: string;
    initial: MouseMoveBindings;
  } | null>(null);
  const [mouseMovePick, setMouseMovePick] = useState<{ id: string; seq: number } | null>(null);
  // v0.3.1 `confirm_text_saved`: never drop an unsaved text action silently when leaving a key.
  const pendingTextRef = useRef<{ save: () => void } | null>(null);
  const setPendingText = useCallback((pending: { save: () => void } | null) => {
    pendingTextRef.current = pending;
  }, []);
  const [updateDownloading, setUpdateDownloading] = useState(false);
  const [updateProgress, setUpdateProgress] = useState<UpdateProgressEvent | null>(null);
  const [downloadedUpdate, setDownloadedUpdate] = useState<DownloadedUpdateData | null>(null);
  const [updateError, setUpdateError] = useState("");
  const autoCheckedRef = useRef(false);

  const [feedback, setFeedback] = useState<{ text: string; isError: boolean }>({
    text: STATUS_COPY.mappingIdleHint,
    isError: false,
  });
  const [undoSnapshot, setUndoSnapshot] = useState<RemoteLibraryData | null>(null);
  const libraryRevisionRef = useRef<string | null>(null);
  const libraryEpochRef = useRef(0);
  const ackedLibrarySnapshotRef = useRef<{
    library: RemoteLibraryData;
    revision: string | null;
  } | null>(null);
  const photoUploadRef = useRef<HTMLInputElement | null>(null);
  const importProfileRef = useRef<HTMLInputElement | null>(null);

  // The footer status bar sits under every modal; while one is open, float the message above it.
  const [floatFeedback, setFloatFeedback] = useState<{ text: string; isError: boolean; id: number } | null>(
    null
  );
  const tell = useCallback((text: string, isError = false) => {
    setFeedback({ text, isError });
    if (text && typeof document !== "undefined" && document.querySelector(".rh-modal-backdrop")) {
      setFloatFeedback({ text, isError, id: Date.now() });
    }
  }, []);
  useEffect(() => {
    if (!floatFeedback) return;
    const t = window.setTimeout(() => setFloatFeedback(null), floatFeedback.isError ? 10_000 : 6_000);
    return () => window.clearTimeout(t);
  }, [floatFeedback]);

  const refresh = useCallback(async () => {
    const [
      stRes,
      snapRes,
      permsRes,
      autoRes,
      commonsRes,
      shortcutsRes,
      donglesRes,
      devicesRes,
      updCfgRes,
      audioDevsRes,
    ] = await Promise.allSettled([
      fetchSourceStatus(),
      loadLibrarySnapshot(),
      getPermissionsStatus(),
      getAutostart(),
      listCommonActions(),
      listMacShortcuts(),
      listBtDongles(),
      listDetectedDevices(),
      getUpdateSettings(),
      listAudioOutputDevices(),
    ]);

    if (stRes.status === "fulfilled") setStatus(stRes.value);
    if (permsRes.status === "fulfilled") setPermissions(permsRes.value);
    void keyTopUpStatus().then(setKeyTopUp);
    void getUsbReceiverState().then(setReceiverState, () => undefined);
    if (autoRes.status === "fulfilled") setAutostartState(autoRes.value);
    if (commonsRes.status === "fulfilled") setCommonActions(commonsRes.value);
    if (shortcutsRes.status === "fulfilled") setMacShortcuts(shortcutsRes.value);
    if (donglesRes.status === "fulfilled") setBtDongles(donglesRes.value);
    if (devicesRes.status === "fulfilled") setDetectedDevices(devicesRes.value);
    if (audioDevsRes.status === "fulfilled") setAudioOutputDevices(audioDevsRes.value);
    if (updCfgRes.status === "fulfilled") {
      setUpdateSettingsState(updCfgRes.value);
      setUpdateFeedDraft(updCfgRes.value.feed_url);
    }

    if (snapRes.status === "rejected") {
      const errMsg = String(snapRes.reason);
      libraryEpochRef.current += 1;
      libraryRevisionRef.current = null;
      ackedLibrarySnapshotRef.current = null;
      setConfigLoadError(errMsg);
      setLibrary({ version: 2, active: "", remotes: [], settings: {} });
      setTab("remotes");
      tell(errMsg, true);
      return;
    }

    const { library: lib, revision } = snapRes.value;
    libraryEpochRef.current += 1;
    libraryRevisionRef.current = revision;
    ackedLibrarySnapshotRef.current = { library: lib, revision };
    setConfigLoadError(null);
    setLibrary(lib);

    if (lib.remotes.length === 0) {
      setTab("remotes");
    }
    const activeRemote = lib.remotes.find((r) => r.id === lib.active) ?? lib.remotes[0];
    probeSelectedAudioRoute(activeRemote?.voice.output_device);
    const activeProfile =
      activeRemote?.profiles.find((p) => p.id === activeRemote.active_profile_id) ??
      activeRemote?.profiles[0];
    if (activeProfile?.buttons.length) {
      setSelectedBtnId((cur) => {
        if (cur && activeProfile.buttons.some((b) => b.id === cur)) return cur;
        const firstConfigurable = activeProfile.buttons.find((b) => isButtonConfigurable(b));
        return firstConfigurable?.id ?? activeProfile.buttons[0].id;
      });
    }
  }, [tell, probeSelectedAudioRoute]);

  useEffect(() => {
    void refresh();
    // Readings that arrived before this window subscribed.
    void fetchRemoteBatteries().then(setBatteries, () => undefined);
    let unlisten: (() => void) | undefined;
    let unlistenUpdate: (() => void) | undefined;
    let unlistenConfirm: (() => void) | undefined;
    let unlistenNavigate: (() => void) | undefined;
    void subscribeNavigate((target) => {
      setNavRequest((prev) => ({ target, seq: (prev?.seq ?? 0) + 1 }));
    }).then((fn) => {
      unlistenNavigate = fn;
    });
    void subscribeRuntimeEvents((note) => {
      if (note.type === "toast") {
        tell(note.message, note.is_error);
      } else if (note.type === "hud_changed") {
        setHud(note as unknown as HudSnapshot);
      } else if (note.type === "status_changed") {
        void fetchSourceStatus().then(setStatus);
      } else if (note.type === "learned_key") {
        // The dialog keeps one event at a time: a release of a key never pressed must not push a
        // real press out before it is read.
        const down = note.down !== false;
        const now = Date.now();
        if (down) {
          learnedHeldRef.current.add(note.trigger);
          learnedDownAtRef.current.set(note.trigger, now);
        } else if (!learnedHeldRef.current.delete(note.trigger)) return;
        const publish = () => {
          learnedSeqRef.current += 1;
          setLastLearnedKey({
            trigger: note.trigger,
            down,
            rawPacket: note.raw_packet ?? null,
            seq: learnedSeqRef.current,
          });
        };
        // A release right behind its press (keys from the 补键组件) waits until the press was
        // shown; a newer key meanwhile makes this release unnecessary.
        const wait = down ? 0 : releaseDelayMs(learnedDownAtRef.current.get(note.trigger), now);
        if (wait <= 0) {
          publish();
        } else {
          const seqAtRelease = learnedSeqRef.current;
          window.setTimeout(() => {
            if (learnedSeqRef.current === seqAtRelease) publish();
          }, wait);
        }
      } else if (note.type === "battery") {
        const { remote_id, percent } = note;
        setBatteries((prev) => {
          const next = { ...prev };
          if (percent == null) delete next[remote_id];
          else next[remote_id] = percent;
          return next;
        });
      } else if (note.type === "keys_dropped") {
        setKeysDropped({ vendor: note.vendor, product: note.product, at: Date.now() });
      } else if (note.type === "key_pressed") {
        setPressedIds((prev) => {
          const next = new Set(prev);
          if (note.down) next.add(note.button_id);
          else next.delete(note.button_id);
          return next;
        });
        if (note.down) {
          pressedSeqRef.current += 1;
          setLastPressedKey({ name: note.button_name, seq: pressedSeqRef.current });
          const layerSuffix = note.layer_name ? `（${note.layer_name} 层）` : "";
          const stateSuffix = note.configured ? "" : "，未配置动作";
          tell(`已收到「${note.button_name}」按键${layerSuffix}${stateSuffix}`);
        }
      } else if (note.type === "library_changed") {
        void loadLibrarySnapshot()
          .then(({ library: lib, revision }) => {
            libraryEpochRef.current += 1;
            libraryRevisionRef.current = revision;
            ackedLibrarySnapshotRef.current = { library: lib, revision };
            setConfigLoadError(null);
            setLibrary(lib);
          })
          .catch(() => {
            // Keep existing state if background reload failed.
          });
      } else if (note.type === "voice_active") {
        setVoiceLive(note.active);
        if (!note.active) setVoiceLevel(0);
      } else if (note.type === "voice_level") {
        setVoiceLevel(note.level);
      }
    }).then((fn) => {
      unlisten = fn;
    });
    void subscribeUpdateProgress((ev) => {
      setUpdateProgress(ev);
    }).then((fn) => {
      unlistenUpdate = fn;
    });
    void subscribeTakeoverConfirm((ev) => {
      // Show 2 s less than the helper actually waits, so a click at "1 秒" still lands in time.
      setTakeoverConfirmSecs(ev.active ? Math.max(1, (ev.seconds || 30) - 2) : null);
    }).then((fn) => {
      unlistenConfirm = fn;
    });
    return () => {
      if (unlisten) unlisten();
      if (unlistenUpdate) unlistenUpdate();
      if (unlistenConfirm) unlistenConfirm();
      if (unlistenNavigate) unlistenNavigate();
    };
  }, [refresh, tell]);

  // 1s visual countdown while Windows interactive WinUSB takeover awaits safety confirmation
  useEffect(() => {
    if (takeoverConfirmSecs === null || takeoverConfirmSecs <= 0) return;
    const timer = window.setTimeout(() => {
      setTakeoverConfirmSecs((s) => (s !== null && s > 0 ? s - 1 : s));
    }, 1000);
    return () => window.clearTimeout(timer);
  }, [takeoverConfirmSecs]);

  // Silent delayed update check on startup when auto_check is enabled
  useEffect(() => {
    if (!isTauriRuntime() || !updateSettings?.auto_check || autoCheckedRef.current) return;
    autoCheckedRef.current = true;
    const timer = window.setTimeout(() => {
      void checkForUpdate()
        .then((res) => {
          setUpdateCheck(res);
        })
        .catch(() => {
          // Silent startup check never disturbs the user on offline machines.
        });
    }, 4000);
    return () => window.clearTimeout(timer);
  }, [updateSettings?.auto_check]);

  const platform = permissions?.platform ?? "darwin";
  const isMac = isMacPlatform(platform);
  const isWin = isWinPlatform(platform);

  // A dongle plugged in after launch, and the 补键组件's current state, show up when Settings
  // is opened.
  useEffect(() => {
    if (tab !== "settings") return;
    void listBtDongles()
      .then(setBtDongles)
      .catch(() => undefined);
    void keyTopUpStatus()
      .then(setKeyTopUp)
      .catch(() => undefined);
  }, [tab]);

  // Live 2s permission polling while viewing Settings on macOS so newly granted permissions turn green immediately.
  useEffect(() => {
    if (
      tab !== "settings" ||
      !isMac ||
      !permissions ||
      (permissions.accessibility_granted && permissions.input_monitoring_granted)
    ) {
      return;
    }
    const timer = window.setInterval(() => {
      void getPermissionsStatus().then(setPermissions);
    }, 2000);
    return () => window.clearInterval(timer);
  }, [tab, isMac, permissions]);

  // Auto-open guided onboarding once on first launch when setup steps are pending
  useEffect(() => {
    if (!library || !permissions || (isWin && !status) || configLoadError || onboardingEvaluatedRef.current) return;
    onboardingEvaluatedRef.current = true;
    if (library.settings?.onboarding_completed === true) return;
    const activeRem =
      library.remotes.find((r) => r.id === library.active) ?? library.remotes[0] ?? null;
    const firstPending = evaluateOnboardingInitialStep({
      isMac,
      isWin,
      permissions,
      status,
      receiver: receiverState,
      remotes: library.remotes,
      activeRemote: activeRem,
    });
    if (firstPending !== null) {
      setOnboardingInitialStep(firstPending);
      setOnboardingOpen(true);
    } else {
      void setOnboardingCompleted(true);
    }
  }, [library, permissions, status, configLoadError, isMac, isWin]);

  // Keyboard shortcuts ⌘1-4 / Ctrl+1-4 (0.3.2 window.py parity)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const mod = isMac ? e.metaKey : e.ctrlKey;
      if (!mod || e.shiftKey || e.altKey) return;
      const idx = ["1", "2", "3", "4"].indexOf(e.key);
      if (idx >= 0) {
        const target = NAV_TABS[idx];
        if (target) {
          e.preventDefault();
          if (library && library.remotes.length === 0 && (target.id === "mapping" || target.id === "voice")) {
            setTab("remotes");
          } else {
            setTab(target.id);
          }
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [isMac, library]);

  const commonMap = useMemo(
    () => new Map(commonActions.map((c) => [c.target, c.name])),
    [commonActions]
  );

  // Receiver takeover comes from the receiver's own driver state when known (Windows); the
  // active source's `exclusive_keys` only applies while the receiver is the active remote.
  const receiverTakenOver = receiverState
    ? receiverState.taken_over
    : Boolean(status?.exclusive_keys);
  const activeRemote = useMemo(
    () => library?.remotes.find((r) => r.id === library.active) ?? library?.remotes[0] ?? null,
    [library]
  );

  const activeProfile = useMemo(() => {
    if (!activeRemote) return null;
    return (
      activeRemote.profiles.find((p) => p.id === activeRemote.active_profile_id) ??
      activeRemote.profiles[0] ??
      null
    );
  }, [activeRemote]);

  const editingLayer = useMemo(() => {
    if (!activeProfile || !editingLayerId) return null;
    return activeProfile.app_layers.find((l) => l.id === editingLayerId) ?? null;
  }, [activeProfile, editingLayerId]);

  const selectedBtn: ButtonData | null = useMemo(() => {
    if (!activeProfile) return null;
    return (
      activeProfile.buttons.find((b) => b.id === selectedBtnId) ??
      activeProfile.buttons.find((b) => isButtonConfigurable(b)) ??
      activeProfile.buttons[0] ??
      null
    );
  }, [activeProfile, selectedBtnId]);

  // Reset invalid editingLayerId and active key-registration panels when switching profiles/remotes
  useEffect(() => {
    if (editingLayerId && activeProfile && !activeProfile.app_layers.some((l) => l.id === editingLayerId)) {
      setEditingLayerId("");
    }
    setEditMode(false);
    setNineKeyEdit(null);
    setNineKeyPick(null);
    setMouseMoveEdit(null);
    setMouseMovePick(null);
  }, [activeRemote?.id, activeProfile?.id, editingLayerId, activeProfile]);

  const persistLibrary = async (
    next: RemoteLibraryData,
    message?: string,
    recordUndo = false
  ): Promise<boolean> => {
    const prev = library;
    const myEpoch = ++libraryEpochRef.current;
    const baseRevision = libraryRevisionRef.current;
    if (recordUndo && prev) {
      setUndoSnapshot(structuredClone(prev));
    }
    setLibrary(next);
    try {
      const nextRev = await saveLibrary(next, baseRevision);
      // Only update local revision & acked snapshot if no newer reload/save superseded us (R9-01).
      if (libraryEpochRef.current === myEpoch) {
        const committedRev = nextRev ?? baseRevision;
        libraryRevisionRef.current = committedRev;
        ackedLibrarySnapshotRef.current = { library: next, revision: committedRev };
      }
      if (message) tell(message);
      return true;
    } catch (err) {
      // Discard rollback from superseded saves so old content is NEVER paired with a newer
      // external revision received while this save was in flight (R9-01)!
      if (libraryEpochRef.current === myEpoch) {
        const acked = ackedLibrarySnapshotRef.current;
        if (acked) {
          setLibrary(acked.library);
          libraryRevisionRef.current = acked.revision;
        } else if (prev) {
          setLibrary(prev);
          libraryRevisionRef.current = baseRevision;
        }
      }
      tell(`保存失败：${String(err)}`, true);
      return false;
    }
  };

  const handleUndo = async () => {
    if (!undoSnapshot) return;
    const snap = undoSnapshot;
    setUndoSnapshot(null);
    await persistLibrary(snap, "已撤销上一步更改", false);
  };

  const updateActiveProfile = async (
    updater: (p: NonNullable<typeof activeProfile>) => NonNullable<typeof activeProfile>,
    message?: string,
    recordUndo = false
  ) => {
    if (!library || !activeRemote || !activeProfile) return;
    // A mouse key owns the whole press: app-layer double/long overrides under it never fire, so
    // drop them instead of keeping slots that silently do nothing.
    let pruned = 0;
    const next: RemoteLibraryData = {
      ...library,
      remotes: library.remotes.map((r) =>
        r.id !== activeRemote.id
          ? r
          : {
              ...r,
              profiles: r.profiles.map((p) => {
                if (p.id !== activeProfile.id) return p;
                const cleaned = pruneMouseShadowedOverrides(updater(p));
                pruned = cleaned.pruned;
                return cleaned.profile;
              }),
            }
      ),
    };
    const note =
      pruned > 0 ? `；鼠标键不支持双击和长按，已移除应用层里 ${pruned} 个不会触发的双击/长按` : "";
    await persistLibrary(next, message && `${message}${note}`, recordUndo);
  };

  const handleAssignAction = async (gesture: GestureSlot, action: ActionData) => {
    if (!selectedBtn) return;
    const summary = actionText(action, commonMap, platform);
    if (editingLayer) {
      await updateActiveProfile(
        (p) => ({
          ...p,
          app_layers: p.app_layers.map((l) => {
            if (l.id !== editingLayer.id) return l;
            const prevBtn = l.overrides[selectedBtn.id] ?? {};
            const nextBtn: Partial<Record<GestureSlot, ActionData>> =
              gesture === "single" && action.kind === "mouse"
                ? { single: action, double: { kind: "none" }, long: { kind: "none" } }
                : { ...prevBtn, [gesture]: action };
            return { ...l, overrides: { ...l.overrides, [selectedBtn.id]: nextBtn } };
          }),
        }),
        `「${editingLayer.name}」层「${selectedBtn.name}」→ ${summary}，已保存`,
        true
      );
      return;
    }

    const field =
      gesture === "single" ? "action" : gesture === "double" ? "double_action" : "long_action";
    await updateActiveProfile(
      (p) => ({
        ...p,
        buttons: p.buttons.map((b) =>
          b.id !== selectedBtn.id
            ? b
            : {
                ...b,
                [field]: action,
                ...(gesture === "single" && action.kind === "mouse"
                  ? { double_action: { kind: "none" }, long_action: { kind: "none" } }
                  : {}),
              }
        ),
      }),
      `「${selectedBtn.name}」→ ${summary}，已保存`,
      true
    );
  };

  /** Save nine-key bindings: set the action and share the bindings with every nine_key action of
   *  this remote (all profiles and layers) in one commit. Keys' own roles are left untouched. */
  const handleSaveNineKey = async (gesture: GestureSlot, bindings: NineKeyBindings) => {
    if (!library || !activeRemote || !activeProfile || !selectedBtn) return;
    const action: ActionData = { kind: "nine_key", spec: { bindings } };
    const field =
      gesture === "single" ? "action" : gesture === "double" ? "double_action" : "long_action";
    const btnId = selectedBtn.id;
    const next: RemoteLibraryData = {
      ...library,
      remotes: library.remotes.map((r) => {
        if (r.id !== activeRemote.id) return r;
        return {
          ...r,
          profiles: r.profiles.map((p) => {
            const shareLayer = (l: (typeof p.app_layers)[number]) => ({
              ...l,
              overrides: Object.fromEntries(
                Object.entries(l.overrides).map(([id, ov]) => [
                  id,
                  Object.fromEntries(
                    Object.entries(ov ?? {}).map(([g, a]) => [
                      g,
                      a && a.kind === "nine_key" ? { ...a, spec: { ...(a.spec ?? {}), bindings } } : a,
                    ])
                  ),
                ])
              ),
            });
            const synced = {
              ...p,
              buttons: shareBindings(p.buttons, bindings),
              app_layers: p.app_layers.map(shareLayer),
            };
            if (p.id !== activeProfile.id) return synced;
            if (editingLayer) {
              return {
                ...synced,
                app_layers: synced.app_layers.map((l) =>
                  l.id !== editingLayer.id
                    ? l
                    : {
                        ...l,
                        overrides: {
                          ...l.overrides,
                          [btnId]: { ...(l.overrides[btnId] ?? {}), [gesture]: action },
                        },
                      }
                ),
              };
            }
            return {
              ...synced,
              buttons: synced.buttons.map((b) => (b.id === btnId ? { ...b, [field]: action } : b)),
            };
          }),
        };
      }),
    };
    await persistLibrary(next, `「${selectedBtn.name}」→ 九键输入，键位已保存（全方案共用）`, true);
  };

  /** Save Mouse Move Mode bindings directly onto the chosen button & gesture. */
  const handleSaveMouseMove = async (
    gesture: GestureSlot,
    openerId: string,
    bindings: MouseMoveBindings
  ) => {
    if (!library || !activeRemote || !activeProfile) return;
    const opener = activeProfile.buttons.find((b) => b.id === openerId);
    if (!opener) return;
    const action: ActionData = { kind: "mouse_move", spec: { bindings } };
    const field =
      gesture === "single" ? "action" : gesture === "double" ? "double_action" : "long_action";
    const gestureText = gesture === "single" ? "单击" : gesture === "double" ? "双击" : "长按";
    await updateActiveProfile(
      (p) => {
        if (editingLayer) {
          return {
            ...p,
            app_layers: p.app_layers.map((l) =>
              l.id !== editingLayer.id
                ? l
                : {
                    ...l,
                    overrides: {
                      ...l.overrides,
                      [openerId]: { ...(l.overrides[openerId] ?? {}), [gesture]: action },
                    },
                  }
            ),
          };
        }
        return {
          ...p,
          buttons: p.buttons.map((b) => (b.id === openerId ? { ...b, [field]: action } : b)),
        };
      },
      `「${opener.name}」${gestureText} → 鼠标移动模式，控制键已保存`
    );
  };

  const handleClearAction = async (gesture: GestureSlot) => {
    if (!selectedBtn) return;
    if (editingLayer) {
      await updateActiveProfile(
        (p) => ({
          ...p,
          app_layers: p.app_layers.map((l) => {
            if (l.id !== editingLayer.id) return l;
            const prevBtn = { ...(l.overrides[selectedBtn.id] ?? {}) };
            delete prevBtn[gesture];
            const nextOverrides = { ...l.overrides };
            if (Object.keys(prevBtn).length === 0) {
              delete nextOverrides[selectedBtn.id];
            } else {
              nextOverrides[selectedBtn.id] = prevBtn;
            }
            return { ...l, overrides: nextOverrides };
          }),
        }),
        `已恢复「${selectedBtn.name}」继承全局默认`,
        true
      );
      return;
    }
    await handleAssignAction(gesture, { kind: "none" });
  };

  const handleMuteInLayer = async (gesture: GestureSlot) => {
    if (!selectedBtn || !editingLayer) return;
    await handleAssignAction(gesture, { kind: "none" });
  };

  const handleUpdateVoice = async (patch: Partial<RemoteData["voice"]>) => {
    if (!library || !activeRemote) return;
    const mergedVoice = { ...activeRemote.voice, ...patch };
    // Never leave hidden stale "manual" trigger_mode when switching to Computer Mic!
    if (mergedVoice.mic_source === "computer" && mergedVoice.trigger_mode === "manual") {
      mergedVoice.trigger_mode = "hold";
    }
    const next: RemoteLibraryData = {
      ...library,
      remotes: library.remotes.map((r) =>
        r.id === activeRemote.id ? { ...r, voice: mergedVoice } : r
      ),
    };
    await persistLibrary(next, "语音设置已保存");
  };

  const handleReplacePhoto = (file: File) => {
    const reader = new FileReader();
    reader.onload = () => {
      const result = typeof reader.result === "string" ? reader.result : "";
      const base64 = result.includes(",") ? result.split(",")[1] : result;
      if (base64) {
        void updateActiveProfile((p) => ({ ...p, image: base64 }), "已更新遥控器照片");
      }
    };
    reader.readAsDataURL(file);
  };

  const handleCreateProfile = () => {
    if (!library || !activeRemote || !activeProfile) return;
    const suggested = `方案 ${activeRemote.profiles.length + 1}`;
    setPromptDialog({
      title: "新建配置方案",
      description: "新方案沿用当前遥控器照片与按键位置。",
      initialValue: suggested,
      placeholder: "输入方案名称",
      confirmLabel: "新建方案",
      checkboxLabel: "复制当前方案的按键映射与应用层",
      checkboxDefault: false,
      onConfirm: (name, copyCurrent) => {
        setPromptDialog(null);
        const newId = `prof-${Date.now()}`;
        const clonedButtons = copyCurrent
          ? structuredClone(activeProfile.buttons)
          : activeProfile.buttons.map((b) => ({
              ...b,
              action: { kind: "none" },
              double_action: { kind: "none" },
              long_action: { kind: "none" },
            }));
        const clonedLayers = copyCurrent ? structuredClone(activeProfile.app_layers) : [];
        const next: RemoteLibraryData = {
          ...library,
          remotes: library.remotes.map((r) =>
            r.id !== activeRemote.id
              ? r
              : {
                  ...r,
                  active_profile_id: newId,
                  profiles: [
                    ...r.profiles,
                    {
                      ...activeProfile,
                      id: newId,
                      name,
                      buttons: clonedButtons,
                      app_layers: clonedLayers,
                    },
                  ],
                }
          ),
        };
        void persistLibrary(next, `已新建配置方案「${name}」`);
      },
    });
  };

  const handleRenameProfile = () => {
    if (!activeProfile) return;
    setPromptDialog({
      title: "重命名配置方案",
      initialValue: activeProfile.name,
      placeholder: "输入新的方案名称",
      confirmLabel: "保存名称",
      onConfirm: (name) => {
        setPromptDialog(null);
        if (name !== activeProfile.name) {
          void updateActiveProfile((p) => ({ ...p, name }), "已重命名配置方案");
        }
      },
    });
  };

  const handleDeleteProfile = () => {
    if (!library || !activeRemote || !activeProfile || activeRemote.profiles.length <= 1) return;
    setConfirmDialog({
      title: "删除配置方案",
      description: `确定删除配置方案「${activeProfile.name}」吗？此操作无法撤销。`,
      confirmLabel: "删除方案",
      danger: true,
      onConfirm: () => {
        setConfirmDialog(null);
        const remaining = activeRemote.profiles.filter((p) => p.id !== activeProfile.id);
        const next: RemoteLibraryData = {
          ...library,
          remotes: library.remotes.map((r) =>
            r.id !== activeRemote.id
              ? r
              : { ...r, active_profile_id: remaining[0].id, profiles: remaining }
          ),
        };
        void persistLibrary(next, `已删除配置方案「${activeProfile.name}」`);
      },
    });
  };

  const formatBackupDate = () => {
    const d = new Date();
    const pad = (n: number) => String(n).padStart(2, "0");
    return `${d.getFullYear()}${pad(d.getMonth() + 1)}${pad(d.getDate())}`;
  };

  const handleExportBackup = async (targetRemote?: RemoteData | "all") => {
    try {
      const isAll = targetRemote === "all";
      const remote = isAll ? null : (targetRemote ?? activeRemote);
      if (!isAll && !remote) return;
      const json = await exportRemoteBackupJson(isAll ? undefined : remote!.id);
      const blob = new Blob([json], { type: "application/json" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      const dateTag = formatBackupDate();
      const safeName = isAll
        ? `10RemoteHub-全部配置备份-${dateTag}`
        : `${remote!.name.replace(/[\\/:*?"<>|]/g, "-")}-完整备份-${dateTag}`;
      a.download = `${safeName}.json`;
      a.click();
      URL.revokeObjectURL(url);
      tell(
        isAll
          ? "已导出全部遥控器完整备份（含照片、配置与按键初始报文）"
          : `已导出「${remote!.name}」完整备份（含照片、配置与按键初始报文）`
      );
    } catch (err) {
      tell(`导出失败：${String(err)}`, true);
    }
  };

  const handleExportProfile = async () => {
    if (!activeProfile) return;
    try {
      const json = await exportProfileJson(activeProfile.id);
      const blob = new Blob([json], { type: "application/json" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = `${activeProfile.name.replace(/[\\/:*?"<>|]/g, "-")}-按键配置.json`;
      a.click();
      URL.revokeObjectURL(url);
      tell(`已导出配置方案「${activeProfile.name}」`);
    } catch (err) {
      tell(`导出失败：${String(err)}`, true);
    }
  };

  const executeBackupImport = (rawJson: string, replace: boolean) => {
    void importBackupJson(rawJson, replace)
      .then(({ library: updated, summary, revision }) => {
        libraryEpochRef.current += 1;
        const nextRev = revision ?? libraryRevisionRef.current;
        libraryRevisionRef.current = nextRev;
        ackedLibrarySnapshotRef.current = { library: updated, revision: nextRev };
        setLibrary(updated);
        if (updated.remotes.length > 0 && tab === "remotes") {
          setTab("mapping");
        }
        const parts: string[] = [];
        if (summary.imported_remotes > 0) parts.push(`${summary.imported_remotes} 只遥控器`);
        if (summary.imported_profiles > 0) parts.push(`${summary.imported_profiles} 套方案`);
        if (summary.photos_present > 0) parts.push(`${summary.photos_present} 张照片`);
        if (summary.raw_packets_present > 0)
          parts.push(`${summary.raw_packets_present} 条按键初始报文`);
        const detail = parts.length > 0 ? `（含 ${parts.join("、")}）` : "";
        const warn = importWarningText(importWarnings(updated, platform));
        tell(`已导入配置备份${detail}${warn ? `。${warn}` : ""}`);
      })
      .catch((err) => tell(`导入失败：${String(err)}`, true));
  };

  const handleImportProfile = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) return;
    try {
      const text = await file.text();
      if (!library || library.remotes.length === 0) {
        // Restore a full-library backup into a fresh/empty library with replace=true so saved
        // settings, chat_focus, and 0-remote library backups survive intact (R8-05)!
        let isLibraryBackup = false;
        try {
          const parsed = JSON.parse(text) as { format?: string; scope?: string; remotes?: unknown };
          isLibraryBackup =
            parsed?.scope === "library" ||
            (parsed?.format !== "10remotehub.backup.v1" && Array.isArray(parsed?.remotes));
        } catch {
          // Let backend parser report the exact validation error.
        }
        executeBackupImport(text, isLibraryBackup);
        return;
      }
      setConfirmDialog({
        title: "导入配置备份",
        description:
          "支持完整备份、旧版配置文件或单方案文件（自动恢复照片、按键动作与初始报文）。选择覆盖当前配置，还是作为新增保留？",
        confirmLabel: "覆盖当前",
        secondaryLabel: "保留为新增",
        onConfirm: () => {
          setConfirmDialog(null);
          executeBackupImport(text, true);
        },
        onSecondary: () => {
          setConfirmDialog(null);
          executeBackupImport(text, false);
        },
      });
    } catch (err) {
      tell(`导入失败：${String(err)}`, true);
    }
  };

  const handleCreateLayer = async (appId: string, name: string) => {
    const id = `layer-${Date.now()}`;
    setAddLayerOpen(false);
    await updateActiveProfile(
      (p) => ({
        ...p,
        app_layers: [...p.app_layers, { id, app_id: appId, name, enabled: true, overrides: {} }],
      }),
      `已创建「${name}」应用覆盖层`
    );
    setEditingLayerId(id);
  };

  const handleDeleteCurrentLayer = () => {
    if (!editingLayer) return;
    const removedId = editingLayer.id;
    const removedName = editingLayer.name;
    setConfirmDialog({
      title: "删除应用层",
      description: `确定删除「${removedName}」应用覆盖层吗？此操作无法撤销。`,
      confirmLabel: "删除应用层",
      danger: true,
      onConfirm: () => {
        setConfirmDialog(null);
        setEditingLayerId("");
        void updateActiveProfile(
          (p) => ({ ...p, app_layers: p.app_layers.filter((l) => l.id !== removedId) }),
          `已删除「${removedName}」应用层`
        );
      },
    });
  };

  const handleCopyDiagnostics = async () => {
    const bundle = await fetchDiagnosticsBundle();
    const text = JSON.stringify(bundle, null, 2);
    setDiagPreview(text);
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
    }
    tell("已复制脱敏诊断信息到剪贴板，可直接发给 AI 分析");
  };

  // Nine-key / voice overlay preferences (v0.3.1 input_overlay_preferences, same settings key).
  const overlayPref = (key: string, fallback: string | number | boolean) => {
    const prefs = (library?.settings?.input_overlays ?? {}) as Record<string, unknown>;
    const v = prefs[key];
    return v === undefined || v === null ? fallback : (v as string | number | boolean);
  };
  const updateOverlayPref = async (key: string, value: string | number | boolean) => {
    if (!library) return;
    const prev = (library.settings?.input_overlays ?? {}) as Record<string, unknown>;
    await persistLibrary(
      {
        ...library,
        settings: { ...(library.settings ?? {}), input_overlays: { ...prev, [key]: value } },
      },
      "已保存浮层设置"
    );
  };

  const [takeRecording, setTakeRecording] = useState(false);
  useEffect(() => {
    void voiceTakeRecording().then(setTakeRecording).catch(() => undefined);
  }, []);
  const [vmicChecking, setVmicChecking] = useState(false);
  const handleCheckVirtualMic = async () => {
    setVmicChecking(true);
    tell("正在检查虚拟声卡：往 CABLE Input 播一段测试音，看 CABLE Output 能否收到…");
    try {
      const r = await checkVirtualMic();
      if (r.detected) {
        tell(
          `虚拟声卡正常：测试音从 CABLE Input 到 CABLE Output 约 ${r.latency_ms ?? 0} ms。若输入法仍收不到声音，请把输入法的麦克风设为「CABLE Output」。`,
        );
      } else {
        tell(
          "虚拟声卡不通：往 CABLE Input 播放的测试音没在 CABLE Output 收到。请在 Windows 声音设置里确认两个设备都已启用，必要时重新安装 VB-CABLE 并重启电脑。",
          true,
        );
      }
    } catch (err) {
      tell(String(err), true);
    } finally {
      setVmicChecking(false);
    }
  };

  const [wavTesting, setWavTesting] = useState(false);
  const wavTimerRef = useRef<number | undefined>(undefined);
  const handleWavTest = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) return;
    if (file.size > 24 * 1024 * 1024) {
      tell("录音文件太大，请用 60 秒以内的 WAV", true);
      return;
    }
    try {
      const bytes = new Uint8Array(await file.arrayBuffer());
      const seconds = await startWavTest(bytes);
      setWavTesting(true);
      tell(`正在播放 ${seconds.toFixed(1)} 秒录音到虚拟麦克风，请看识别软件是否出字`);
      window.clearTimeout(wavTimerRef.current);
      wavTimerRef.current = window.setTimeout(() => setWavTesting(false), seconds * 1000 + 800);
    } catch (err) {
      setWavTesting(false);
      tell(String(err), true);
    }
  };

  const handleCopyVoiceHelp = async () => {
    const remoteMic = activeRemote?.voice.mic_source === "remote";
    const conn = activeRemote?.connections[0];
    const text = aiRequest({
      version: await appVersion().catch(() => "v1"),
      step: remoteMic ? "native_audio_not_available" : "shortcut_sent",
      kase: remoteMic || !activeRemote?.voice_protocol ? "voice_private" : "",
      // A remote saved with dongle units is connected through the dongle (kind 4).
      kind: conn ? remoteKindOf({ ...conn, id: conn.units?.length ? "ble:" : "" }) : null,
      device: conn ? { transport: conn.transport, vendor: conn.vendor, product: conn.product } : null,
      diagnostics: diagnosticText({
        step: remoteMic ? "remote_mic" : "shortcut_sent",
        platform,
        device: conn ? { transport: conn.transport, vendor: conn.vendor, product: conn.product } : null,
        details: {
          mic_source: activeRemote?.voice.mic_source ?? "",
          voice_protocol: activeRemote?.voice_protocol ?? "",
          virtual_mic_ready: Boolean(permissions?.virtual_mic_installed),
        },
      }),
    });
    try {
      await navigator.clipboard.writeText(text);
      tell("已复制语音求助，可粘贴给任意 AI 助手");
    } catch {
      tell("复制失败，请重试", true);
    }
  };

  const handleCheckForUpdate = async (openModalIfFound = true) => {
    setUpdateChecking(true);
    setUpdateError("");
    try {
      const res = await checkForUpdate();
      setUpdateCheck(res);
      if (res.available && res.release) {
        if (openModalIfFound) {
          setUpdateModalOpen(true);
        }
        tell(`发现新版本 v${res.release.version}，可一键备份并升级`);
      } else {
        tell(`当前已是最新版本（v${res.current_version}）`);
      }
    } catch (err) {
      const msg = String(err);
      setUpdateError(msg);
      tell(`检查更新失败：${msg}`, true);
    } finally {
      setUpdateChecking(false);
    }
  };

  // Tray / menu-bar entries (v0.3.1 parity): 通用设置 · 重新运行新手引导 · 检查更新.
  const handleCheckForUpdateRef = useRef(handleCheckForUpdate);
  handleCheckForUpdateRef.current = handleCheckForUpdate;
  useEffect(() => {
    if (!navRequest) return;
    if (navRequest.target === "settings") {
      setTab("settings");
    } else if (navRequest.target === "onboarding") {
      setOnboardingInitialStep(0);
      setOnboardingOpen(true);
    } else if (navRequest.target === "update") {
      setTab("settings");
      void handleCheckForUpdateRef.current(true);
    }
  }, [navRequest]);

  const handleStartUpdateDownload = async () => {
    const rel = updateCheck?.release;
    if (!rel) return;
    setUpdateDownloading(true);
    setUpdateError("");
    setDownloadedUpdate(null);
    setUpdateProgress({
      stage: "backing_up",
      downloaded_bytes: 0,
      total_bytes: rel.size_bytes ?? null,
      percent: 0,
      message: "正在准备自动备份与下载…",
    });
    try {
      const result = await downloadUpdate(rel);
      setDownloadedUpdate(result);
      tell(
        result.sha256_verified
          ? `新版本 v${result.version} 已下载并通过完整性校验`
          : `新版本 v${result.version} 已下载完成，请确认后安装`
      );
    } catch (err) {
      const msg = String(err);
      if (!msg.includes("已取消")) {
        setUpdateError(msg);
        tell(`下载更新失败：${msg}`, true);
      } else {
        tell("已取消下载更新");
      }
    } finally {
      setUpdateDownloading(false);
    }
  };

  const handleInstallDownloadedUpdate = async () => {
    setUpdateError("");
    try {
      await installDownloadedUpdate();
      tell("正在启动官方安装向导并退出当前程序…");
    } catch (err) {
      const msg = String(err);
      setUpdateError(msg);
      tell(`启动安装程序失败：${msg}`, true);
    }
  };

  const handleSkipUpdateVersion = async () => {
    const ver = updateCheck?.release?.version;
    if (!ver) return;
    try {
      const updated = await setUpdateSettings({ skippedVersion: ver });
      setUpdateSettingsState(updated);
      setUpdateCheck((prev) => (prev ? { ...prev, skipped: true } : prev));
      setUpdateModalOpen(false);
      tell(`已忽略 v${ver} 提醒，后续发布更新版本时仍会通知你`);
    } catch (err) {
      tell(`保存更新偏好失败：${String(err)}`, true);
    }
  };

  const hasVisibleUpdate = Boolean(
    updateCheck?.available && updateCheck.release && !updateCheck.skipped
  );

  const pendingSetup = useMemo(() => {
    // Unknown permissions or unloaded library MUST remain incomplete/pending so neither the
    // sidebar badge nor manual Finish ever falsely marks setup completed (R6-19)!
    if (!library) return { count: 1, firstStep: 0, complete: false };
    const r = evaluateOnboardingReadiness({
      isMac,
      isWin,
      permissions,
      status,
      receiver: receiverState,
      remotes: library.remotes,
      activeRemote,
    });
    return {
      count: r.pendingCount,
      firstStep: r.firstPendingStep ?? 0,
      complete: r.complete,
    };
  }, [library, permissions, status, receiverState, isMac, isWin, activeRemote]);

  const pollOnboardingStatus = useCallback(async () => {
    const [st, perms, devs] = await Promise.all([
      fetchSourceStatus(),
      getPermissionsStatus(),
      listDetectedDevices(),
    ]);
    setStatus(st);
    setPermissions(perms);
    setDetectedDevices(devs);
    void getUsbReceiverState().then(setReceiverState, () => undefined);
  }, []);

  const handleInstallVirtualMic = useCallback(async () => {
    setVirtualMicBusy(true);
    tell("正在安装内置虚拟麦克风（VB-CABLE，来自 www.vb-cable.com 捐赠软件），请确认系统授权弹窗…");
    try {
      const msg = await installVirtualMic();
      tell(msg);
      await refresh();
    } catch (err) {
      tell(String(err), true);
    } finally {
      setVirtualMicBusy(false);
    }
  }, [refresh, tell]);

  const handleOpenPermission = useCallback(
    async (kind: string) => {
      try {
        await openPermissionSettings(kind);
        if (kind === "vbcable") {
          tell("已在浏览器打开 VB-CABLE 官网（www.vb-cable.com，捐赠软件）");
        } else if (kind === "reset_accessibility") {
          tell("已清除旧版辅助功能记录并打开系统设置，请重新勾选 10RemoteHub 开关即可生效");
        } else if (kind === "reset_input_monitoring") {
          tell("已清除旧版输入监控记录并打开系统设置，请重新勾选 10RemoteHub 开关（若系统提示重启请允许）");
        } else if (kind === "reveal_app") {
          tell("已在访达中定位当前运行的 10RemoteHub，可直接拖入系统设置权限列表");
        }
      } catch (err) {
        tell(String(err), true);
      }
    },
    [tell]
  );

  const closeOnboarding = useCallback(
    (targetTab?: NavTabId, markCompleted = true) => {
      setOnboardingOpen(false);
      // Only persist completion when EVERY platform prerequisite is genuinely satisfied (R5-22).
      if (markCompleted && pendingSetup.complete && !configLoadError) {
        void setOnboardingCompleted(true);
      }
      if (targetTab) {
        setTab(targetTab);
      }
    },
    [configLoadError, pendingSetup.complete]
  );

  const usbDetectedDevices = useMemo(
    () => detectedDevices.filter((d) => d.transport === "USB"),
    [detectedDevices]
  );

  // Single source of truth for the selected Windows USB takeover device so the dropdown display,
  // Settings switch, and Onboarding button ALWAYS target the exact same concrete device instance!
  const effectiveTakeoverDevice = useMemo<DetectedDevice | null>(() => {
    if (selectedTakeoverDevId) {
      const explicit = usbDetectedDevices.find((d) => d.id === selectedTakeoverDevId);
      if (explicit) return explicit;
    }
    const activeUsbConn = activeRemote?.connections.find((c) => c.transport === "USB");
    if (activeUsbConn) {
      const matched = usbDetectedDevices.find(
        (d) => d.vendor === activeUsbConn.vendor && d.product === activeUsbConn.product
      );
      if (matched) return matched;
    }
    return (
      usbDetectedDevices.find(
        (d) => d.needs_takeover || (d.vendor === 0x0416 && d.product === 0x0602)
      ) ??
      usbDetectedDevices[0] ??
      null
    );
  }, [selectedTakeoverDevId, usbDetectedDevices, activeRemote]);

  const btDongleKey = (d: DiscoveredBtDongle, idx: number) =>
    d.instance_id || `${d.vendor.toString(16)}:${d.product.toString(16)}:${idx}`;

  const effectiveBtDongle = useMemo<DiscoveredBtDongle | null>(() => {
    if (btDongles.length === 0) return null;
    if (selectedBtDongleKey) {
      const idxMatch = btDongles.find((d, idx) => btDongleKey(d, idx) === selectedBtDongleKey);
      if (idxMatch) return idxMatch;
    }
    return btDongles[0];
  }, [btDongles, selectedBtDongleKey]);

  const resolveActiveTakeoverTarget = useCallback((): {
    vendor: number;
    product: number;
    instanceId?: string | null;
    label: string;
  } | null => {
    if (effectiveTakeoverDevice) {
      return {
        vendor: effectiveTakeoverDevice.vendor,
        product: effectiveTakeoverDevice.product,
        instanceId: effectiveTakeoverDevice.instance_id ?? null,
        label: effectiveTakeoverDevice.name,
      };
    }
    const activeUsbConn = activeRemote?.connections.find((c) => c.transport === "USB");
    if (activeUsbConn) {
      return {
        vendor: activeUsbConn.vendor,
        product: activeUsbConn.product,
        instanceId: null,
        label: activeRemote?.name ?? "当前遥控器",
      };
    }
    return null;
  }, [effectiveTakeoverDevice, activeRemote]);

  const keyView = status
    ? channelView(status.keys, "keys")
    : { tone: "neutral" as Tone, text: STATUS_COPY.keysWaiting, detail: "" };
  const voiceView = status
    ? channelView(status.voice, "voice", activeRemote?.voice.mic_source)
    : { tone: "neutral" as Tone, text: STATUS_COPY.voiceComputerMode, detail: "" };

  const hasRemote = Boolean(library && library.remotes.length > 0);
  const configurableList = useMemo(
    () => (activeProfile ? activeProfile.buttons.filter((b) => isButtonConfigurable(b)) : []),
    [activeProfile]
  );
  const assignedCount = useMemo(() => {
    if (!activeProfile) return 0;
    if (editingLayer) {
      return configurableList.filter(
        (b) => editingLayer.overrides[b.id] && Object.keys(editingLayer.overrides[b.id]).length > 0
      ).length;
    }
    return configurableList.filter((b) => buttonHasAnyAction(b)).length;
  }, [activeProfile, configurableList, editingLayer]);

  const headerInfo = PAGE_HEADERS[tab];
  const modSymbol = isMac ? "⌘" : "Ctrl+";

  const voiceFlowSummary = useMemo(() => {
    if (!activeRemote) return "";
    const v = activeRemote.voice;
    const start = v.record_mode === "hold" ? "按住遥控器语音键" : "按一次遥控器语音键开始";
    const chord = keyLabel(v.trigger_keys, platform);
    const trigger =
      v.trigger_mode === "manual"
        ? "不发送快捷键（手动控制识别软件）"
        : v.trigger_mode === "hold"
          ? `电脑按住 ${chord}`
          : `电脑发送一次 ${chord}`;
    const end = v.record_mode === "hold" ? "松开后结束" : "再按一次结束";
    return `操作顺序：${start} → ${trigger}；${end}。单次最长 60 秒，到点自动结束。`;
  }, [activeRemote, platform]);

  return (
    <div className="rh-shell">
      {!isTauriRuntime() && <HudOverlay hud={hud} />}
      <HoverTipLayer />

      {(addRemoteOpen || editingRemote) && (
        <AddRemoteModal
          lastLearnedKey={lastLearnedKey}
          keysDropped={keysDropped}
          editingRemote={editingRemote}
          onClose={() => {
            setAddRemoteOpen(false);
            setEditingRemote(null);
          }}
          onCreated={async (remote) => {
            if (!library) return false;
            const next: RemoteLibraryData = {
              ...library,
              active: remote.id,
              remotes: [...library.remotes, remote],
            };
            const ok = await persistLibrary(next, `已添加遥控器「${remote.name}」`);
            if (ok) {
              setAddRemoteOpen(false);
              setTab("mapping");
            }
            return ok;
          }}
          onUpdated={async (updatedRemote) => {
            if (!library) return false;
            const next: RemoteLibraryData = {
              ...library,
              remotes: library.remotes.map((r) =>
                r.id === updatedRemote.id ? updatedRemote : r
              ),
            };
            const ok = await persistLibrary(
              next,
              `已更新遥控器「${updatedRemote.name}」按键与布局`
            );
            if (ok) {
              setEditingRemote(null);
            }
            return ok;
          }}
        />
      )}

      {addLayerOpen && (
        <AddLayerModal
          platform={platform}
          onClose={() => setAddLayerOpen(false)}
          onCreate={(appId, name) => void handleCreateLayer(appId, name)}
        />
      )}

      {promptDialog && (
        <PromptModal
          title={promptDialog.title}
          description={promptDialog.description}
          initialValue={promptDialog.initialValue}
          placeholder={promptDialog.placeholder}
          confirmLabel={promptDialog.confirmLabel}
          checkboxLabel={promptDialog.checkboxLabel}
          checkboxDefault={promptDialog.checkboxDefault}
          onCancel={() => setPromptDialog(null)}
          onConfirm={promptDialog.onConfirm}
        />
      )}

      {confirmDialog && (
        <ConfirmModal
          title={confirmDialog.title}
          description={confirmDialog.description}
          confirmLabel={confirmDialog.confirmLabel}
          secondaryLabel={confirmDialog.secondaryLabel}
          danger={confirmDialog.danger}
          onCancel={() => setConfirmDialog(null)}
          onConfirm={confirmDialog.onConfirm}
          onSecondary={confirmDialog.onSecondary}
        />
      )}

      {updateModalOpen && updateCheck?.release && (
        <UpdateModal
          currentVersion={updateCheck.current_version}
          release={updateCheck.release}
          busy={updateDownloading}
          progress={updateProgress}
          downloaded={downloadedUpdate}
          errorText={updateError}
          onStartDownload={() => void handleStartUpdateDownload()}
          onCancelDownload={() => void cancelUpdateDownload()}
          onInstallNow={() => handleInstallDownloadedUpdate()}
          onSkipVersion={() => void handleSkipUpdateVersion()}
          onOpenReleasePage={(url) => void openExternalUrl(url)}
          onClose={() => {
            if (!updateDownloading) setUpdateModalOpen(false);
          }}
        />
      )}

      {takeoverConfirmSecs !== null && (
        <ConfirmModal
          title={takeoverConfirmSecs > 0 ? "请确认电脑键盘与鼠标是否正常" : "没有及时确认，正在还原"}
          actionsDisabled={takeoverConfirmSecs <= 0}
          description={
            takeoverConfirmSecs > 0
              ? `已接管这个 USB 接收器。\n请确认电脑键盘和鼠标还能正常用，然后点「保持接管」；不点的话 ${takeoverConfirmSecs} 秒后自动还原。`
              : "时间到了，正在把接收器还原成系统驱动，请稍候几秒；完成后可以再点一次「开启接管」。"
          }
          confirmLabel="保持接管"
          secondaryLabel="立即还原"
          onConfirm={() => {
            setTakeoverConfirmSecs(null);
            void confirmExclusiveTakeover(true);
          }}
          onSecondary={() => {
            setTakeoverConfirmSecs(null);
            void confirmExclusiveTakeover(false);
          }}
          onCancel={() => {
            setTakeoverConfirmSecs(null);
            void confirmExclusiveTakeover(false);
          }}
        />
      )}

      {onboardingOpen && (
        <OnboardingModal
          isMac={isMac}
          isWin={isWin}
          initialStep={onboardingInitialStep}
          permissions={permissions}
          status={status}
          receiver={receiverState}
          remotes={library?.remotes ?? []}
          activeRemote={activeRemote}
          lastPressedKey={lastPressedKey}
          exclusiveBusy={exclusiveBusy}
          virtualMicBusy={virtualMicBusy}
          usbDevices={usbDetectedDevices}
          selectedUsbDeviceId={effectiveTakeoverDevice?.id ?? ""}
          onSelectUsbDevice={setSelectedTakeoverDevId}
          onPollStatus={pollOnboardingStatus}
          onOpenPermission={(kind) => void handleOpenPermission(kind)}
          onInstallVirtualMic={handleInstallVirtualMic}
          onEnableExclusive={async () => {
            const target = resolveActiveTakeoverTarget();
            if (!target) {
              tell("未检测到可切换的 USB 接收器，请先插入遥控器接收器再试。", true);
              return;
            }
            setExclusiveBusy(true);
            try {
              const msg = await triggerExclusiveTakeover(
                true,
                target.vendor,
                target.product,
                target.instanceId
              );
              tell(msg);
              await pollOnboardingStatus();
            } catch (err) {
              tell(String(err), true);
            } finally {
              setExclusiveBusy(false);
            }
          }}
          onOpenAddRemote={() => {
            setOnboardingOpen(false);
            setAddRemoteOpen(true);
          }}
          onOpenImportBackup={() => {
            setOnboardingOpen(false);
            importProfileRef.current?.click();
          }}
          onFinishToMapping={() =>
            closeOnboarding(library && library.remotes.length > 0 ? "mapping" : "remotes", true)
          }
          onFinishToVoice={() =>
            closeOnboarding(library && library.remotes.length > 0 ? "voice" : "remotes", true)
          }
          onClose={() => closeOnboarding(undefined, false)}
        />
      )}

      <input
        ref={photoUploadRef}
        type="file"
        accept="image/png,image/jpeg,image/webp"
        style={{ display: "none" }}
        onChange={(e) => {
          const f = e.target.files?.[0];
          if (f) handleReplacePhoto(f);
          e.target.value = "";
        }}
      />
      <input
        ref={importProfileRef}
        type="file"
        accept="application/json"
        style={{ display: "none" }}
        onChange={(e) => void handleImportProfile(e)}
      />

      {/* =================================================================
       * Left Rail (224px Sidebar)
       * ================================================================= */}
      <aside className="rh-sidebar">
        <div className="rh-brand">
          <img src={appIconSvg} alt="10RemoteHub" className="rh-brand-icon" />
          <div>
            <div className="rh-brand-name">10RemoteHub</div>
            <div className="rh-brand-sub">{voiceLive ? "正在语音输入…" : "遥控器 · 按键 · 语音"}</div>
          </div>
        </div>

        <nav className="rh-nav" aria-label="主导航">
          {NAV_TABS.map((item, idx) => {
            const disabled = !hasRemote && (item.id === "mapping" || item.id === "voice");
            return (
              <button
                key={item.id}
                type="button"
                disabled={disabled}
                className={`rh-nav-btn ${tab === item.id ? "is-active" : ""}`}
                onClick={() => guardUnsavedText(() => setTab(item.id))}
              >
                <NavIcon kind={item.id} />
                <span>{item.label}</span>
                {item.id === "settings" && hasVisibleUpdate && (
                  <span className="rh-nav-dot" aria-label="有可用更新" />
                )}
                <span className="rh-nav-shortcut">{`${modSymbol}${idx + 1}`}</span>
              </button>
            );
          })}
        </nav>

        {/* Active Remote Status Card */}
        <div className="rh-side-section">
          <div className="rh-side-label-row">
            <span className="rh-side-caption">当前遥控器</span>
          </div>
          <div className="rh-side-card">
            {library && library.remotes.length > 1 ? (
              <select
                className="rh-select is-sm"
                aria-label="切换当前遥控器"
                value={activeRemote?.id ?? ""}
                onChange={(e) => {
                  const next = e.target.value;
                  guardUnsavedText(() => void persistLibrary({ ...library, active: next }, "已切换遥控器"));
                }}
              >
                {library.remotes.map((r) => (
                  <option key={r.id} value={r.id}>
                    {r.name}
                  </option>
                ))}
              </select>
            ) : (
              <div className="rh-side-remote-name" title={activeRemote?.name ?? ""}>
                {activeRemote?.name ?? "未添加遥控器"}
              </div>
            )}

            <div className="rh-side-status-stack">
              {activeRemote && batteries[activeRemote.id] != null && (
                <BatteryBadge percent={batteries[activeRemote.id]} />
              )}
              <StatusPill tone={keyView.tone} title={keyView.detail || keyView.text}>
                {keyView.text}
              </StatusPill>
              <StatusPill tone={voiceView.tone} title={voiceView.detail || voiceView.text}>
                {voiceView.text}
              </StatusPill>
            </div>

            {keyView.detail && <div className="rh-card-caption">{keyView.detail}</div>}

            <div className="rh-side-links">
              {tab !== "remotes" ? (
                <button
                  type="button"
                  className="rh-link-btn"
                  onClick={() => setAddRemoteOpen(true)}
                >
                  添加遥控器
                </button>
              ) : (
                <button type="button" className="rh-link-btn" onClick={() => setTab("settings")}>
                  通用设置
                </button>
              )}
              <button
                type="button"
                className="rh-link-btn"
                disabled={redetecting}
                onClick={() => {
                  setRedetecting(true);
                  tell("正在重新检测遥控器与组件状态…");
                  void retryConnection()
                    .then(
                      () => tell("已重新检测；接收器重新接管需要几秒，状态会自动更新"),
                      (e) => tell(`重新检测失败：${String(e)}`, true)
                    )
                    .then(() => refresh())
                    .finally(() => setRedetecting(false));
                }}
              >
                {redetecting ? "检测中…" : "重新检测"}
              </button>
            </div>
          </div>
        </div>

        {pendingSetup.count > 0 && (
          <div className="rh-side-section">
            <button
              type="button"
              className="rh-setup-banner-btn"
              onClick={() => {
                setOnboardingInitialStep(pendingSetup.firstStep);
                setOnboardingOpen(true);
              }}
            >
              <span>还差 {pendingSetup.count} 步设置</span>
              <span>去完成 →</span>
            </button>
          </div>
        )}

        {hasVisibleUpdate && updateCheck?.release && (
          <div className="rh-side-section">
            <button
              type="button"
              className="rh-update-banner-btn"
              onClick={() => setUpdateModalOpen(true)}
            >
              <span>发现新版本 v{updateCheck.release.version}</span>
              <span>查看 →</span>
            </button>
          </div>
        )}

        {/* Profile Scheme Card (shown on Mapping page when a remote exists, matching 0.3.2) */}
        {tab === "mapping" && activeRemote && activeProfile && (
          <div className="rh-side-section is-bottom">
            <div className="rh-side-label-row">
              <span className="rh-side-caption">配置方案</span>
              <div style={{ display: "inline-flex", gap: 4 }}>
                <button type="button" className="rh-link-btn" onClick={() => void handleCreateProfile()}>
                  新建…
                </button>
                <button type="button" className="rh-link-btn" onClick={() => void handleRenameProfile()}>
                  重命名
                </button>
              </div>
            </div>

            <div className="rh-side-card">
              {activeRemote.profiles.length > 1 ? (
                <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
                  <select
                    className="rh-select is-sm"
                    aria-label="切换配置方案"
                    value={activeProfile.id}
                    onChange={(e) => {
                      if (!library) return;
                      const nextProfile = e.target.value;
                      guardUnsavedText(
                        () =>
                          void persistLibrary(
                            {
                              ...library,
                              remotes: library.remotes.map((r) =>
                                r.id === activeRemote.id
                                  ? { ...r, active_profile_id: nextProfile }
                                  : r
                              ),
                            },
                            "已切换配置方案"
                          )
                      );
                    }}
                  >
                    {activeRemote.profiles.map((p) => (
                      <option key={p.id} value={p.id}>
                        {p.name}
                      </option>
                    ))}
                  </select>
                  <button
                    type="button"
                    className="rh-link-btn is-danger"
                    title="删除当前方案"
                    onClick={() => void handleDeleteProfile()}
                  >
                    删
                  </button>
                </div>
              ) : (
                <div className="rh-side-remote-name" title={activeProfile.name}>
                  {activeProfile.name}
                </div>
              )}

              <div className="rh-side-io-row">
                <button
                  type="button"
                  className="rh-btn is-sm is-quiet"
                  title="支持导入完整备份、旧版配置文件或单方案配置"
                  onClick={() => importProfileRef.current?.click()}
                >
                  导入备份…
                </button>
                <button
                  type="button"
                  className="rh-btn is-sm is-quiet"
                  title="导出遥控器照片、全部方案、语音设置与每颗按键初始报文"
                  onClick={() => void handleExportBackup(activeRemote)}
                >
                  导出备份…
                </button>
                <button
                  type="button"
                  className="rh-btn is-sm is-quiet"
                  title="只导出当前方案的按键映射与应用层（.json），可在其他遥控器或电脑上导入"
                  onClick={() => void handleExportProfile()}
                >
                  导出方案…
                </button>
              </div>
            </div>
          </div>
        )}
      </aside>

      {/* =================================================================
       * Right Workspace (Header + Active Page + Bottom Feedback Bar)
       * ================================================================= */}
      <main className="rh-workspace">
        {configLoadError && (
          <div className="rh-corrupt-banner" role="alert">
            <div style={{ flex: "1 1 320px" }}>
              <strong>现有配置文件读取失败（已阻止自动覆盖，原文件仍保留）</strong>
              <div className="rh-card-caption">{configLoadError}</div>
            </div>
            <div style={{ display: "inline-flex", gap: 8 }}>
              <button
                type="button"
                className="rh-btn is-sm"
                onClick={async () => {
                  try {
                    const backupPath = await recoverCorruptConfig();
                    setConfigLoadError(null);
                    await refresh();
                    tell(
                      backupPath
                        ? `已将损坏的原配置备份至 ${backupPath}，现在可重新配置或导入备份`
                        : "已解除只读保护，可重新配置或导入备份"
                    );
                  } catch (err) {
                    tell(`备份恢复失败：${String(err)}`, true);
                  }
                }}
              >
                备份原文件并重置
              </button>
            </div>
          </div>
        )}
        <header className="rh-page-header">
          <div>
            <h1 className="rh-page-title">{headerInfo.title}</h1>
            <p className="rh-page-subtitle">{headerInfo.subtitle}</p>
          </div>
          {tab === "remotes" && (
            <div style={{ display: "inline-flex", alignItems: "center", gap: 8 }}>
              <button
                type="button"
                className="rh-btn"
                onClick={() => importProfileRef.current?.click()}
              >
                导入备份…
              </button>
              <button
                type="button"
                className="rh-btn is-primary"
                onClick={() => setAddRemoteOpen(true)}
              >
                + 添加遥控器
              </button>
            </div>
          )}
        </header>

        {/* PAGE 1: 我的遥控器 */}
        {tab === "remotes" && (
          <div className="rh-page-scroll">
            {(!library || library.remotes.length === 0) && (
              <div className="rh-empty-box">
                <div>
                  还没有添加遥控器。插入接收器或连接蓝牙遥控器后点击「添加遥控器」，或直接导入之前保存的备份文件恢复配置与照片。
                </div>
                <div style={{ display: "inline-flex", gap: 8, flexWrap: "wrap" }}>
                  <button
                    type="button"
                    className="rh-btn is-primary"
                    onClick={() => setAddRemoteOpen(true)}
                  >
                    + 添加第一只遥控器
                  </button>
                  <button
                    type="button"
                    className="rh-btn"
                    onClick={() => importProfileRef.current?.click()}
                  >
                    从备份导入…
                  </button>
                </div>
              </div>
            )}

            {library?.remotes.map((remote) => {
              const profile =
                remote.profiles.find((p) => p.id === remote.active_profile_id) ??
                remote.profiles[0];
              const thumb = profile ? resolveProfilePhotoSrc(profile) : null;
              const isCurrent = remote.id === activeRemote?.id;
              const transports = remote.connections.map((c) => c.transport).join(" / ") || "USB";
              const keyCount = profile
                ? profile.buttons.filter((b) => isButtonConfigurable(b)).length
                : 0;
              const schemeText =
                remote.profiles.length > 1 ? ` · ${remote.profiles.length} 套配置方案` : "";

              return (
                <article
                  key={remote.id}
                  className={`rh-remote-card ${isCurrent ? "is-active" : ""}`}
                >
                  <div className="rh-remote-thumb">
                    {thumb ? (
                      <img src={thumb} alt={remote.name} />
                    ) : (
                      <span className="rh-card-caption">无照片</span>
                    )}
                  </div>
                  <div className="rh-remote-info">
                    <div className="rh-remote-title-row">
                      <span className="rh-remote-name">{remote.name}</span>
                      {isCurrent && <StatusPill tone="accent">正在使用</StatusPill>}
                    </div>
                    <div className="rh-remote-meta">
                      {transports} · {keyCount} 颗可配置按键{schemeText}
                    </div>
                    <div className="rh-remote-actions">
                      <button
                        type="button"
                        className={`rh-btn is-sm ${isCurrent ? "is-primary" : ""}`}
                        onClick={async () => {
                          if (!isCurrent) {
                            await persistLibrary({ ...library, active: remote.id });
                          }
                          setTab("mapping");
                        }}
                      >
                        打开按键映射
                      </button>
                      <button
                        type="button"
                        className="rh-link-btn"
                        title="补录更多按键、标出语音键或重新裁切照片"
                        onClick={() => setEditingRemote(remote)}
                      >
                        补录按键 / 照片
                      </button>
                      <button
                        type="button"
                        className="rh-link-btn"
                        title="导出此遥控器的完整配置、照片与按键初始报文"
                        onClick={() => void handleExportBackup(remote)}
                      >
                        导出备份
                      </button>
                      <button
                        type="button"
                        className="rh-link-btn"
                        onClick={() => {
                          setPromptDialog({
                            title: "重命名遥控器",
                            initialValue: remote.name,
                            placeholder: "输入新的遥控器名称",
                            confirmLabel: "保存名称",
                            onConfirm: (renamed) => {
                              setPromptDialog(null);
                              if (renamed === remote.name) return;
                              void persistLibrary(
                                {
                                  ...library,
                                  remotes: library.remotes.map((r) =>
                                    r.id === remote.id ? { ...r, name: renamed } : r
                                  ),
                                },
                                `已重命名为「${renamed}」`
                              );
                            },
                          });
                        }}
                      >
                        重命名
                      </button>
                      <button
                        type="button"
                        className="rh-link-btn is-danger"
                        onClick={() => {
                          setConfirmDialog({
                            title: "删除遥控器",
                            description: `确定删除「${remote.name}」及它的 ${remote.profiles.length} 套配置方案吗？此操作无法撤销。`,
                            confirmLabel: "删除遥控器",
                            danger: true,
                            onConfirm: () => {
                              setConfirmDialog(null);
                              const remaining = library.remotes.filter((r) => r.id !== remote.id);
                              void persistLibrary(
                                {
                                  ...library,
                                  active: remaining[0]?.id ?? "",
                                  remotes: remaining,
                                },
                                `已删除遥控器「${remote.name}」`
                              );
                            },
                          });
                        }}
                      >
                        删除
                      </button>
                    </div>
                  </div>
                </article>
              );
            })}

            <SettingCard title={COMPATIBILITY_COPY.heading} caption={COMPATIBILITY_COPY.intro}>
              <div className="rh-compat-list">
                {COMPATIBILITY_COPY.levels.map((lvl) => (
                  <div key={lvl.title} className="rh-compat-item">
                    <span className="rh-compat-tag">{lvl.title}</span>
                    <span>{lvl.detail}</span>
                  </div>
                ))}
              </div>
              <div className="rh-flow-box">{COMPATIBILITY_COPY.micNote}</div>
            </SettingCard>
          </div>
        )}

        {/* PAGE 2: 按键映射 (Visual RemoteCanvas + Integrated App Layer Bar + Right Inspector) */}
        {tab === "mapping" && activeRemote && activeProfile && (
          <div className="rh-page-fixed">
            <div className="rh-canvas-column">
              {/* Integrated App Layer Bar (0.3.2 signature design!) */}
              <div className="rh-layer-toolbar">
                <span className="rh-layer-label">编辑层</span>
                <select
                  className="rh-select is-sm rh-layer-select"
                  aria-label="选择当前编辑的按键层"
                  title="「全局默认」对所有应用生效；应用层只在指定应用处于前台时生效，没改的键继续用全局默认。"
                  value={editingLayerId}
                  onChange={(e) => {
                    const next = e.target.value;
                    guardUnsavedText(() => setEditingLayerId(next));
                  }}
                >
                  <option value="">全局默认</option>
                  {activeProfile.app_layers.map((l) => {
                    const count = Object.keys(l.overrides).length;
                    const suffix = !l.enabled ? "（已停用）" : count > 0 ? `（${count} 键）` : "";
                    return (
                      <option key={l.id} value={l.id}>
                        {l.name}
                        {suffix}
                      </option>
                    );
                  })}
                </select>

                <button
                  type="button"
                  className="rh-btn is-sm is-quiet"
                  title="为指定应用创建专属按键覆盖层；未设置的按键继续继承全局默认"
                  onClick={() => setAddLayerOpen(true)}
                >
                  + 应用层…
                </button>

                {editingLayer && (
                  <>
                    <button
                      type="button"
                      className="rh-btn is-sm is-quiet"
                      title={
                        editingLayer.enabled
                          ? "暂时不用这一层：那个应用在前台时也按全局默认执行，层里的设置保留。"
                          : "重新启用这一层：那个应用在前台时按这一层的设置执行。"
                      }
                      onClick={() =>
                        void updateActiveProfile(
                          (p) => ({
                            ...p,
                            app_layers: p.app_layers.map((l) =>
                              l.id === editingLayer.id ? { ...l, enabled: !l.enabled } : l
                            ),
                          }),
                          editingLayer.enabled
                            ? `已停用「${editingLayer.name}」层`
                            : `已启用「${editingLayer.name}」层`
                        )
                      }
                    >
                      {editingLayer.enabled ? "停用此层" : "启用此层"}
                    </button>
                    <button
                      type="button"
                      className="rh-link-btn is-danger"
                      title="删除这一层和它的全部按键设置；全局默认不受影响。"
                      onClick={() => void handleDeleteCurrentLayer()}
                    >
                      删除层
                    </button>
                  </>
                )}

                {activeProfile.app_layers.length > 0 && (
                  <div
                    className="rh-layer-auto"
                    title="根据当前前台应用自动切换按键层；关闭后固定使用全局默认层"
                  >
                    <span>自动切层</span>
                    <ToggleSwitch
                      checked={activeRemote.voice.app_layers_enabled}
                      ariaLabel="按前台应用自动切换按键层"
                      onChange={(enabled) => void handleUpdateVoice({ app_layers_enabled: enabled })}
                    />
                  </div>
                )}

                <span
                  className="rh-layer-count"
                  title={
                    editingLayer
                      ? "其余未覆盖的按键与手势自动继承全局默认层"
                      : "全局默认层已配置动作的按键数量"
                  }
                >
                  {editingLayer
                    ? `已覆盖 ${assignedCount} / ${configurableList.length}`
                    : `已分配 ${assignedCount} / ${configurableList.length}`}
                </span>
              </div>

              {editMode && (
                <div className="rh-edit-banner">
                  <span>框选模式：在遥控器照片上拖出该按键的新位置，松手即保存。</span>
                  <button
                    type="button"
                    className="rh-btn is-sm"
                    title="结束框选，回到正常的按键设置。"
                    onClick={() => setEditMode(false)}
                  >
                    完成框选
                  </button>
                </div>
              )}

              <RemoteCanvas
                profile={activeProfile}
                layer={editingLayer}
                selectedId={selectedBtn?.id ?? ""}
                pressedIds={pressedIds}
                editMode={editMode}
                commonMap={commonMap}
                platform={platform}
                onSelect={(id) =>
                  nineKeyEdit
                    ? setNineKeyPick((prev) => ({ id, seq: (prev?.seq ?? 0) + 1 }))
                    : mouseMoveEdit
                      ? setMouseMovePick((prev) => ({ id, seq: (prev?.seq ?? 0) + 1 }))
                      : guardUnsavedText(() => setSelectedBtnId(id))
                }
                onActivate={(id) =>
                  nineKeyEdit
                    ? setNineKeyPick((prev) => ({ id, seq: (prev?.seq ?? 0) + 1 }))
                    : mouseMoveEdit
                      ? setMouseMovePick((prev) => ({ id, seq: (prev?.seq ?? 0) + 1 }))
                      : guardUnsavedText(() => setSelectedBtnId(id))
                }
                onRegionDragged={(rect) => {
                  if (!selectedBtn) return;
                  void updateActiveProfile(
                    (p) => ({
                      ...p,
                      buttons: p.buttons.map((b) => (b.id === selectedBtn.id ? { ...b, rect } : b)),
                    }),
                    `已更新「${selectedBtn.name}」位置`
                  );
                }}
                onRequestPhotoUpload={() => photoUploadRef.current?.click()}
              />
            </div>

            {nineKeyEdit ? (
              <NineKeyEditor
                buttons={activeProfile.buttons}
                initial={nineKeyEdit.initial}
                pick={nineKeyPick}
                onCancel={() => setNineKeyEdit(null)}
                onSave={(bindings) => {
                  const gesture = nineKeyEdit.gesture;
                  setNineKeyEdit(null);
                  void handleSaveNineKey(gesture, bindings);
                }}
              />
            ) : mouseMoveEdit ? (
              <MouseMoveEditor
                buttons={activeProfile.buttons}
                openerId={mouseMoveEdit.openerId}
                openerName={mouseMoveEdit.openerName}
                initial={mouseMoveEdit.initial}
                pick={mouseMovePick}
                onCancel={() => setMouseMoveEdit(null)}
                onSave={(bindings) => {
                  const { gesture, openerId } = mouseMoveEdit;
                  setMouseMoveEdit(null);
                  void handleSaveMouseMove(gesture, openerId, bindings);
                }}
              />
            ) : (
            <Inspector
              remote={activeRemote}
              button={selectedBtn}
              layer={editingLayer}
              gesture={selectedGesture}
              editMode={editMode}
              commonActions={commonActions}
              commonMap={commonMap}
              macShortcuts={macShortcuts}
              platform={platform}
              onGestureChange={(g) => guardUnsavedText(() => setSelectedGesture(g))}
              onPendingTextChange={setPendingText}
              onOpenNineKey={() => {
                const current =
                  selectedBtn &&
                  (editingLayer
                    ? editingLayer.overrides[selectedBtn.id]?.[selectedGesture]
                    : selectedGesture === "single"
                      ? selectedBtn.action
                      : selectedGesture === "double"
                        ? selectedBtn.double_action
                        : selectedBtn.long_action);
                const saved =
                  current?.kind === "nine_key"
                    ? current.spec
                    : // Reuse bindings registered on any other key of this profile.
                      activeProfile.buttons
                        .flatMap((b) => [b.action, b.double_action, b.long_action])
                        .find((a) => a.kind === "nine_key" && a.spec)?.spec;
                setNineKeyPick(null);
                setNineKeyEdit({
                  gesture: selectedGesture,
                  initial: initialBindings(activeProfile.buttons, saved),
                });
              }}
              onOpenMouseMove={() => {
                if (!selectedBtn) return;
                const current = editingLayer
                  ? editingLayer.overrides[selectedBtn.id]?.[selectedGesture]
                  : selectedGesture === "single"
                    ? selectedBtn.action
                    : selectedGesture === "double"
                      ? selectedBtn.double_action
                      : selectedBtn.long_action;
                const saved =
                  current?.kind === "mouse_move"
                    ? current.spec
                    : activeProfile.buttons
                        .flatMap((b) => [b.action, b.double_action, b.long_action])
                        .find((a) => a.kind === "mouse_move" && a.spec)?.spec;
                setMouseMovePick(null);
                setMouseMoveEdit({
                  gesture: selectedGesture,
                  openerId: selectedBtn.id,
                  openerName: selectedBtn.name,
                  initial: initialMouseMoveBindings(activeProfile.buttons, saved, selectedBtn.id),
                });
              }}
              onAssignAction={(g, act) => void handleAssignAction(g, act)}
              onClearAction={(g) => void handleClearAction(g)}
              onMuteInLayer={(g) => void handleMuteInLayer(g)}
              onTestAction={(act) =>
                void testAction(act)
                  .then(() => tell("已执行一次测试动作"))
                  .catch((e) => tell(String(e), true))
              }
              onUpdateVoice={(patch) => void handleUpdateVoice(patch)}
              onGoVoiceSettings={() => setTab("voice")}
              onRenameButton={(name) => {
                if (!selectedBtn) return;
                void updateActiveProfile(
                  (p) => ({
                    ...p,
                    buttons: p.buttons.map((b) => (b.id === selectedBtn.id ? { ...b, name } : b)),
                  }),
                  `已将按键重命名为「${name}」`
                );
              }}
              onUpdateRect={(rect) => {
                if (!selectedBtn) return;
                void updateActiveProfile((p) => ({
                  ...p,
                  buttons: p.buttons.map((b) => (b.id === selectedBtn.id ? { ...b, rect } : b)),
                }));
              }}
              onToggleEditMode={setEditMode}
              onReplacePhoto={handleReplacePhoto}
              onRemoveButton={() => {
                if (!selectedBtn) return;
                const targetId = selectedBtn.id;
                const targetName = selectedBtn.name;
                setConfirmDialog({
                  title: "移除按键",
                  description: `确定移除按键「${targetName}」吗？移除后可点击底部「撤销上一步」恢复。`,
                  confirmLabel: "移除按键",
                  danger: true,
                  onConfirm: () => {
                    setConfirmDialog(null);
                    void updateActiveProfile(
                      (p) => ({
                        ...p,
                        buttons: p.buttons.filter((b) => b.id !== targetId),
                        app_layers: p.app_layers.map((layer) => {
                          if (!(targetId in layer.overrides)) return layer;
                          const nextOv = { ...layer.overrides };
                          delete nextOv[targetId];
                          return { ...layer, overrides: nextOv };
                        }),
                      }),
                      `已移除按键「${targetName}」`,
                      true
                    );
                  },
                });
              }}
            />
            )}
          </div>
        )}

        {/* PAGE 3: 语音设置 (5 Logical Step Cards + 1-Click Presets + Live Meter) */}
        {tab === "voice" && activeRemote && (
          <div className="rh-page-scroll">
            <SettingCard step={1} title="语音来源" caption="选择说话时由哪个麦克风收音">
              <div className="rh-choice-grid">
                <button
                  type="button"
                  className={`rh-choice-card ${activeRemote.voice.mic_source === "disabled" ? "is-selected" : ""}`}
                  onClick={() => void handleUpdateVoice({ mic_source: "disabled" })}
                >
                  <span className="rh-choice-title">未启用</span>
                  <span className="rh-choice-sub">暂不使用遥控器语音输入</span>
                </button>
                {VOICE_SOURCE_OPTIONS.map((opt) => {
                  const selected = activeRemote.voice.mic_source === opt.id;
                  const disabled = opt.id === "remote" && !activeRemote.voice_protocol;
                  return (
                    <button
                      key={opt.id}
                      type="button"
                      disabled={disabled}
                      className={`rh-choice-card ${selected ? "is-selected" : ""}`}
                      onClick={() =>
                        void handleUpdateVoice({ mic_source: opt.id as "computer" | "remote" })
                      }
                    >
                      <span className="rh-choice-title">{opt.title}</span>
                      <span className="rh-choice-sub">
                        {disabled ? "当前遥控器不支持自带麦克风，请用电脑麦克风" : opt.subtitle}
                      </span>
                    </button>
                  );
                })}
              </div>
              <div className="rh-voice-help-row">
                <span className="rh-card-caption">
                  听写不出字、找不到麦克风，或想让这只遥控器的麦克风也能用？
                </span>
                <button type="button" className="rh-btn is-sm is-quiet" onClick={() => void handleCopyVoiceHelp()}>
                  复制给 AI 的求助
                </button>
              </div>
            </SettingCard>

            {activeRemote.voice.mic_source !== "disabled" && (
              <>
                <SettingCard step={2} title="遥控器操作" caption="设置怎么按遥控器上的语音键">
                  <SettingRow
                    bordered={false}
                    title="语音键操作方式"
                    description="单次录音最长 60 秒，到点自动结束并释放快捷键。"
                    control={
                      <SegmentedControl
                        ariaLabel="遥控器语音键操作方式"
                        value={activeRemote.voice.record_mode}
                        options={[
                          { value: "hold", label: "按住说话，松开结束" },
                          { value: "toggle", label: "按一下开始，再按结束" },
                        ]}
                        onChange={(record_mode) => void handleUpdateVoice({ record_mode })}
                      />
                    }
                  />
                  {toggleLosesVoiceStart(activeRemote) && (
                    <p className="rh-card-caption rh-voice-mode-warn" role="note">
                      {SETTINGS_COPY.toggleLosesStart}
                    </p>
                  )}
                  <SettingRow
                    title={SETTINGS_COPY.autoFocusTitle}
                    description={SETTINGS_COPY.autoFocusDesc}
                    control={
                      <ToggleSwitch
                        checked={activeRemote.voice.auto_focus}
                        ariaLabel={SETTINGS_COPY.autoFocusTitle}
                        onChange={(auto_focus) => void handleUpdateVoice({ auto_focus })}
                      />
                    }
                  />
                </SettingCard>

                <SettingCard
                  step={3}
                  title={VOICE_ALIGNMENT_COPY.step3Title}
                  caption={VOICE_ALIGNMENT_COPY.step3Caption}
                >
                  <SettingRow
                    bordered={false}
                    title={VOICE_ALIGNMENT_COPY.shortcutLabel}
                    description={VOICE_ALIGNMENT_COPY.shortcutDesc}
                    control={
                      <ShortcutRecorder
                        ariaLabel="录制语音软件的唤起键"
                        keys={activeRemote.voice.trigger_keys}
                        platform={platform}
                        allowModifierOnly={true}
                        disabled={activeRemote.voice.trigger_mode === "manual"}
                        onRecorded={(chord, detailMessage) => {
                          void handleUpdateVoice({ trigger_keys: chord, preset: "custom" });
                          tell(detailMessage);
                        }}
                      />
                    }
                  />

                  <SettingRow
                    title={VOICE_ALIGNMENT_COPY.modeLabel}
                    description={VOICE_ALIGNMENT_COPY.modeDesc}
                    control={
                      <SegmentedControl
                        compact
                        ariaLabel="语音软件触发方式"
                        value={activeRemote.voice.trigger_mode}
                        options={[
                          { value: "hold", label: "按住快捷键" },
                          { value: "toggle", label: "按一次切换" },
                          ...(activeRemote.voice.mic_source === "remote"
                            ? [{ value: "manual" as const, label: "手动控制" }]
                            : []),
                        ]}
                        onChange={(trigger_mode) => void handleUpdateVoice({ trigger_mode })}
                      />
                    }
                  />

                  <div className="rh-voice-check-box">
                    <div className="rh-voice-check-title">{VOICE_ALIGNMENT_COPY.checkHeading}</div>
                    <div className="rh-voice-check-item">
                      1. <strong>快捷键一致</strong>：
                      {activeRemote.voice.trigger_mode === "manual"
                        ? "当前为手动控制模式，不会发送快捷键，你可自行在语音软件里点击开始与结束。"
                        : `打开你的语音输入法设置，确认它的语音快捷键也是「${formatChordReadable(activeRemote.voice.trigger_keys, platform)}」，触发方式为「${activeRemote.voice.trigger_mode === "hold" ? "按住快捷键说话" : "按一下开始、再按结束"}」（想用别的键也可以，两边设成一样的就行）。`}
                    </div>
                    <div className="rh-voice-check-item">
                      2. <strong>麦克风设备</strong>：
                      {activeRemote.voice.mic_source === "remote"
                        ? `把语音输入法的麦克风保持为「系统默认」（说话时会自动切换到 ${isMac ? "10RemoteHub Microphone" : isWin ? "CABLE Output" : "本应用虚拟麦克风"}，松手后自动恢复原麦克风），不要在语音软件里锁死其他麦克风。`
                        : "保持语音输入法使用你当前的电脑麦克风即可，不需要安装虚拟麦克风。"}
                    </div>
                  </div>

                  {isWin && (
                    <div className="rh-voice-warn-note">{VOICE_ALIGNMENT_COPY.winDoubaoNote}</div>
                  )}

                  <div className="rh-flow-box">{voiceFlowSummary}</div>
                </SettingCard>

                {activeRemote.voice.mic_source === "remote" && (() => {
                  const explicitOutput = activeRemote.voice.output_device?.trim() || "";
                  const routeReady = explicitOutput
                    ? (selectedRouteStatus?.ok ??
                      audioOutputDevices.some(
                        (d) =>
                          d.id.toLowerCase() === explicitOutput.toLowerCase() ||
                          d.name.toLowerCase() === explicitOutput.toLowerCase()
                      ))
                    : Boolean(permissions?.virtual_mic_installed);
                  const knownValue = audioOutputDevices.some(
                    (d) => d.id === explicitOutput || d.name === explicitOutput
                  );
                  return (
                  <>
                    <SettingCard
                      step={4}
                      title="遥控器麦克风与增益"
                      caption="将遥控器收到的声音自动送入虚拟麦克风或指定的播放端路由"
                      badge={
                        <StatusPill tone={routeReady ? "ok" : "warn"}>
                          {explicitOutput
                            ? routeReady
                              ? "所选输出设备已就绪"
                              : "所选输出设备未找到"
                            : permissions?.virtual_mic_installed
                              ? "虚拟麦克风已就绪"
                              : "虚拟麦克风待就绪"}
                        </StatusPill>
                      }
                    >
                      <SettingRow
                        bordered={false}
                        title="语音输出设备（播放端）"
                        description={
                          explicitOutput
                            ? routeReady
                              ? "当前已指定自定义音频路由，遥控器语音将直接写入该设备。"
                              : selectedRouteStatus?.error ||
                                `未找到指定设备「${explicitOutput}」，请重新选择或切回默认内置虚拟麦克风。`
                            : isWin
                              ? permissions?.virtual_mic_installed
                                ? "自动使用内置 VB-CABLE（www.vb-cable.com 捐赠软件）；也可在右侧改选其他虚拟声卡播放端。"
                                : "安装包已内置官方原版 VB-CABLE（来自 www.vb-cable.com 捐赠软件），点击下方可一键补装；也可直接改选已安装的虚拟声卡播放端。"
                              : "自动使用本应用内置虚拟麦克风，也可在右侧改选其他 CoreAudio 输出设备。"
                        }
                        control={
                          <select
                            className="rh-select"
                            aria-label="语音输出播放设备"
                            value={explicitOutput}
                            onChange={(e) => {
                              const nextDev = e.target.value;
                              probeSelectedAudioRoute(nextDev);
                              void handleUpdateVoice({ output_device: nextDev });
                            }}
                          >
                            <option value="">自动（内置虚拟麦克风）</option>
                            {explicitOutput && !knownValue && (
                              <option value={explicitOutput}>当前配置：{explicitOutput}（未检测到）</option>
                            )}
                            {audioOutputDevices.map((dev) => (
                              <option key={dev.id} value={dev.id}>
                                {dev.name}
                                {dev.is_virtual_mic ? "（虚拟麦克风）" : ""}
                              </option>
                            ))}
                          </select>
                        }
                      />
                      <SettingRow
                        title="虚拟麦克风状态"
                        description={
                          isWin
                            ? permissions?.virtual_mic_installed
                              ? "已就绪（由内置 VB-CABLE，www.vb-cable.com 捐赠软件提供）；请在语音输入法中选择「系统默认」或 CABLE Output。"
                              : "安装包已内置官方原版 VB-CABLE（来自 www.vb-cable.com 捐赠软件），点击右侧可一键补装并自动保留你原有的默认扬声器与麦克风；如刚安装过请重启一次电脑。"
                            : "请在语音输入法中选择「系统默认」或本应用的虚拟麦克风。"
                        }
                        control={
                          <>
                            <StatusPill tone={permissions?.virtual_mic_installed ? "ok" : "neutral"}>
                              {permissions?.virtual_mic_installed ? "已就绪" : "待安装"}
                            </StatusPill>
                            {isWin && !permissions?.virtual_mic_installed && (
                              <button
                                type="button"
                                className="rh-btn is-sm is-primary"
                                disabled={virtualMicBusy}
                                onClick={() => void handleInstallVirtualMic()}
                              >
                                {virtualMicBusy ? "正在安装…" : "一键安装内置虚拟麦克风"}
                              </button>
                            )}
                            {isWin && permissions?.virtual_mic_installed && (
                              <button
                                type="button"
                                className="rh-btn is-sm"
                                disabled={vmicChecking}
                                title="往 CABLE Input 播一段测试音，看 CABLE Output 能否收到"
                                onClick={() => void handleCheckVirtualMic()}
                              >
                                {vmicChecking ? "正在检查…" : "检查虚拟声卡"}
                              </button>
                            )}
                            {isWin && (
                              <button
                                type="button"
                                className="rh-link-btn"
                                onClick={() => {
                                  void openPermissionSettings("vbcable");
                                  tell("已在浏览器打开 VB-CABLE 官网（www.vb-cable.com，捐赠软件）");
                                }}
                              >
                                VB-CABLE 官网
                              </button>
                            )}
                            <button
                              type="button"
                              className="rh-btn is-sm"
                              onClick={() => {
                                void refresh();
                                tell("已重新检测虚拟麦克风状态");
                              }}
                            >
                              重新检测
                            </button>
                          </>
                        }
                      />
                      {isWin && (
                        <SettingRow
                          title="录下遥控器的声音（排查用）"
                          description="开启后每次用遥控器麦克风说话，会存两份录音：送进虚拟麦克风的声音，和从 CABLE Output 实际录到的声音（也就是输入法能听到的）。只保留最近 5 次、只存在本机，重启 App 后自动关闭。"
                          control={
                            <>
                              <ToggleSwitch
                                ariaLabel="录下遥控器的声音"
                                checked={takeRecording}
                                onChange={(on) =>
                                  void setVoiceTakeRecording(on)
                                    .then((now) => {
                                      setTakeRecording(now);
                                      tell(now ? "已开启：接下来每次说话都会存一份录音" : "已关闭录音");
                                    })
                                    .catch((e) => tell(String(e), true))
                                }
                              />
                              <button type="button" className="rh-btn is-sm is-quiet" onClick={() => void openVoiceTakesDir()}>
                                打开录音文件夹
                              </button>
                            </>
                          }
                        />
                      )}
                      <SettingRow
                        title="导出日志（排查用）"
                        description="语音有问题时导出一份日志发给开发者，和「通用设置 → 诊断与技术详情」里的是同一份：诊断状态和各日志的末尾，不含录音、输入或识别出的文字。"
                        control={
                          <button
                            type="button"
                            className="rh-btn is-sm"
                            onClick={() =>
                              void exportLogs()
                                .then((path) => tell(`日志已保存到桌面：${path}`))
                                .catch((e) => tell(String(e), true))
                            }
                          >
                            导出日志
                          </button>
                        }
                      />
                      <SettingRow
                        title="麦克风切换方式"
                        description="自动切换会在说话时临时切到虚拟麦克风并在结束后恢复原设备；若你已在语音软件里固定选择了虚拟麦克风，可选「固定不切换」。"
                        control={
                          <SegmentedControl<"auto" | "fixed">
                            compact
                            ariaLabel="虚拟麦克风路由方式"
                            value={activeRemote.voice.input_routing === "fixed" ? "fixed" : "auto"}
                            options={[
                              { value: "auto", label: "自动切换并恢复" },
                              { value: "fixed", label: "固定不切换" },
                            ]}
                            onChange={(input_routing) => void handleUpdateVoice({ input_routing })}
                          />
                        }
                      />
                      <SettingRow
                        title="语音增益"
                        description="若说话音量偏小，可适度调高软件增益（0–24 dB）。"
                        control={
                          <div className="rh-gain-control">
                            <input
                              type="range"
                              min={0}
                              max={24}
                              step={1}
                              aria-label="语音增益"
                              value={activeRemote.voice.gain_db}
                              onChange={(e) =>
                                void handleUpdateVoice({ gain_db: Number(e.target.value) })
                              }
                            />
                            <span className="rh-gain-val">{activeRemote.voice.gain_db} dB</span>
                          </div>
                        }
                      />
                    </SettingCard>

                    <SettingCard
                      step={5}
                      title="实时音频检测"
                      caption="按住遥控器语音键说话，观察下方实时电平变化"
                      badge={
                        <div style={{ display: "inline-flex", gap: 8, alignItems: "center" }}>
                          {voiceLive && (
                            <button
                              type="button"
                              className="rh-btn is-sm is-danger"
                              onClick={() => {
                                void emergencyStopVoice();
                                tell("已紧急停止当前语音并释放快捷键");
                              }}
                            >
                              紧急结束语音
                            </button>
                          )}
                          <StatusPill tone={voiceLive ? "ok" : "neutral"}>
                            {voiceLive ? "正在收音" : "等待语音键"}
                          </StatusPill>
                        </div>
                      }
                    >
                      <div className="rh-meter-row">
                        <div
                          className="rh-meter-track"
                          role="progressbar"
                          aria-label="遥控器音频输入电平"
                          aria-valuenow={voiceLevel}
                          aria-valuemin={0}
                          aria-valuemax={100}
                        >
                          <div
                            className={`rh-meter-fill ${voiceLive ? "is-live" : ""}`}
                            style={{ width: `${voiceLevel}%` }}
                          />
                        </div>
                        <span className="rh-meter-val">{voiceLevel}%</span>
                      </div>
                      <div className="rh-card-caption">
                        电平有变化不代表识别软件已经收到声音；请在识别软件里再确认一次。
                      </div>
                      <div className="rh-voice-help-row">
                        <label className={`rh-btn is-sm ${wavTesting || voiceLive ? "is-disabled" : ""}`}>
                          选择 WAV 录音测试…
                          <input
                            type="file"
                            accept=".wav,audio/wav,audio/x-wav"
                            style={{ display: "none" }}
                            disabled={wavTesting || voiceLive}
                            onChange={(e) => void handleWavTest(e)}
                          />
                        </label>
                        {wavTesting && (
                          <button
                            type="button"
                            className="rh-btn is-sm is-danger"
                            onClick={() => void stopWavTest().then(() => setWavTesting(false))}
                          >
                            停止测试
                          </button>
                        )}
                        <span className="rh-card-caption">
                          {wavTesting
                            ? "正在把录音送进虚拟麦克风…"
                            : "不方便说话时，用一段录音验证「虚拟麦克风 → 识别软件」这条通路。"}
                        </span>
                      </div>
                    </SettingCard>
                  </>
                  );
                })()}
              </>
            )}
          </div>
        )}

        {/* PAGE 4: 通用设置 (100% Uniform Horizontal Controls & SettingRows) */}
        {tab === "settings" && (
          <div className="rh-page-scroll">
            {(isWin || btDongles.length > 0 || keyTopUp?.supported) && (
              <SettingCard
                title={isWin ? "接收器与连接模式" : "遥控器连接"}
                caption={
                  isWin
                    ? "USB 接收器需要由 App 接管才能读到全部按键和麦克风。安装时插着会自动接管；后插入的在这里开启，卸载时自动还原。"
                    : "蓝牙遥控器的补键组件和外接蓝牙棒在这里；按键防冲突自动生效。"
                }
                badge={
                  isWin ? (
                    <StatusPill tone={receiverTakenOver ? "ok" : "accent"}>
                      {receiverTakenOver ? "已接管" : "未接管"}
                    </StatusPill>
                  ) : undefined
                }
              >
                {isWin && (
                  <SettingRow
                    bordered={false}
                    title={SETTINGS_COPY.exclusiveTitle}
                    description={SETTINGS_COPY.exclusiveDesc}
                    control={
                      <div style={{ display: "inline-flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
                        {usbDetectedDevices.length > 1 && (
                          <select
                            className="rh-select is-sm"
                            aria-label="选择目标 USB 接收器实例"
                            value={effectiveTakeoverDevice?.id ?? ""}
                            onChange={(e) => setSelectedTakeoverDevId(e.target.value)}
                          >
                            {usbDetectedDevices.map((d) => (
                              <option key={d.id} value={d.id}>
                                {d.name}
                              </option>
                            ))}
                          </select>
                        )}
                        <SegmentedControl
                          compact
                          disabled={exclusiveBusy}
                          ariaLabel="接收器读取模式"
                          value={receiverTakenOver ? "exclusive" : "shared"}
                          options={[
                            { value: "shared", label: "不接管" },
                            { value: "exclusive", label: "接管" },
                          ]}
                          onChange={async (mode) => {
                            const target = resolveActiveTakeoverTarget();
                            if (!target) {
                              tell("未检测到可切换的 USB 接收器，请先插入遥控器接收器或先添加对应遥控器。", true);
                              return;
                            }
                            setExclusiveBusy(true);
                            try {
                              const msg = await triggerExclusiveTakeover(
                                mode === "exclusive",
                                target.vendor,
                                target.product,
                                target.instanceId
                              );
                              tell(msg);
                              await refresh();
                            } catch (err) {
                              tell(String(err), true);
                            } finally {
                              setExclusiveBusy(false);
                            }
                          }}
                        />
                      </div>
                    }
                  />
                )}

                {btDongles.length > 0 && effectiveBtDongle && (
                  <SettingRow
                    bordered={isWin}
                    title="外接蓝牙接收棒"
                    description={
                      (isWin
                        ? `已检测到 ${btDongles.length} 个外接蓝牙棒（${effectiveBtDongle.label}）：${
                            effectiveBtDongle.mode ? DONGLE_MODE_COPY[effectiveBtDongle.mode].text : "可以直接扫描"
                          }。直连后可在「添加遥控器」里直接连蓝牙遥控器（包括带麦克风的），随时可以恢复原蓝牙驱动。`
                        : `已检测到 ${btDongles.length} 个外接蓝牙棒，可在「添加遥控器」中直接扫描配对蓝牙遥控器。`) +
                      (dongleNote ? ` 【${dongleNote.isError ? "切换失败：" : ""}${dongleNote.text}】` : "")
                    }
                    control={
                      <div style={{ display: "inline-flex", gap: 6, alignItems: "center", flexWrap: "wrap" }}>
                        {isWin && btDongles.length > 1 && (
                          <select
                            className="rh-select is-sm"
                            aria-label="选择目标外接蓝牙棒"
                            value={
                              selectedBtDongleKey ||
                              btDongleKey(effectiveBtDongle, Math.max(0, btDongles.indexOf(effectiveBtDongle)))
                            }
                            onChange={(e) => setSelectedBtDongleKey(e.target.value)}
                          >
                            {btDongles.map((d, idx) => (
                              <option key={btDongleKey(d, idx)} value={btDongleKey(d, idx)}>
                                {d.label}
                              </option>
                            ))}
                          </select>
                        )}
                        {isWin && (
                          <>
                            {effectiveBtDongle.mode !== "direct" && (
                              <button
                                type="button"
                                className="rh-btn is-sm is-primary"
                                disabled={exclusiveBusy}
                                onClick={async () => {
                                  const d = effectiveBtDongle;
                                  setExclusiveBusy(true);
                                  setDongleNote(null);
                                  try {
                                    const msg = await triggerExclusiveTakeover(
                                      true,
                                      d.vendor,
                                      d.product,
                                      d.instance_id ?? null
                                    );
                                    tell(msg);
                                    setDongleNote({ text: msg || "已切换为直连", isError: false });
                                    await refresh();
                                  } catch (err) {
                                    tell(String(err), true);
                                    setDongleNote({ text: String(err), isError: true });
                                  } finally {
                                    setExclusiveBusy(false);
                                  }
                                }}
                              >
                                切换蓝牙棒为直连
                              </button>
                            )}
                            {!dongleNeedsSwitch(effectiveBtDongle.mode) && (
                              <button
                                type="button"
                                className="rh-btn is-sm"
                                disabled={exclusiveBusy}
                                onClick={async () => {
                                  const d = effectiveBtDongle;
                                  setExclusiveBusy(true);
                                  try {
                                    setDongleNote(null);
                                    const msg = await triggerExclusiveTakeover(
                                      false,
                                      d.vendor,
                                      d.product,
                                      d.instance_id ?? null
                                    );
                                    tell(msg);
                                    setDongleNote({ text: msg || "已恢复原蓝牙驱动", isError: false });
                                    await refresh();
                                  } catch (err) {
                                    tell(String(err), true);
                                    setDongleNote({ text: String(err), isError: true });
                                  } finally {
                                    setExclusiveBusy(false);
                                  }
                                }}
                              >
                                恢复原蓝牙驱动
                              </button>
                            )}
                          </>
                        )}
                        <StatusPill
                          tone={
                            effectiveBtDongle.mode === "direct" || !effectiveBtDongle.mode
                              ? "ok"
                              : dongleNeedsSwitch(effectiveBtDongle.mode)
                                ? "accent"
                                : "neutral"
                          }
                        >
                          {effectiveBtDongle.mode ? DONGLE_MODE_COPY[effectiveBtDongle.mode].pill : "已发现"}
                        </StatusPill>
                      </div>
                    }
                  />
                )}

                {keyTopUp?.supported && (
                  <SettingRow
                    title="补键组件"
                    description={
                      isMac
                        ? "谷歌遥控器（含各种兼容款）等部分蓝牙遥控器，按键会被 macOS 丢掉，只有个别键有反应。装一次补键组件（系统描述文件，只打开蓝牙日志）就能补回，这台 Mac 上的遥控器共用；用不到可以不装，也可随时移除。"
                        : "谷歌遥控器（含各种兼容款）等部分蓝牙遥控器，返回、音量等键会被 Windows 丢掉，有的连方向键也收不到、只剩语音键有反应。装一次补键组件（需要管理员授权的后台服务，只读取正在使用的遥控器）就能补回，这台电脑上的遥控器共用；用不到可以不装，也可随时移除。" +
                          (keyTopUp.installed && keyTopUp.restart_needed
                            ? " 已装好，还差重启一次电脑才生效：请点「开始 → 电源 → 重启」（关机再开机不算）。"
                            : "")
                    }
                    control={
                      <>
                        <StatusPill
                          tone={!keyTopUp.installed ? "neutral" : keyTopUp.restart_needed ? "accent" : "ok"}
                        >
                          {!keyTopUp.installed ? "未安装" : keyTopUp.restart_needed ? "待重启" : "已生效"}
                        </StatusPill>
                        {!keyTopUp.installed && (
                          <button
                            type="button"
                            className="rh-btn is-sm"
                            onClick={() =>
                              void installKeyTopUp()
                                .then((h) => {
                                  tell(h);
                                  void keyTopUpStatus().then(setKeyTopUp);
                                })
                                .catch((e) => tell(String(e), true))
                            }
                          >
                            一键安装
                          </button>
                        )}
                        {keyTopUp.installed && (
                          <button
                            type="button"
                            className="rh-btn is-sm is-quiet"
                            onClick={() =>
                              void uninstallKeyTopUp()
                                .then((h) => {
                                  tell(h);
                                  void keyTopUpStatus().then(setKeyTopUp);
                                })
                                .catch((e) => tell(String(e), true))
                            }
                          >
                            移除
                          </button>
                        )}
                        <button
                          type="button"
                          className="rh-btn is-sm is-quiet"
                          onClick={() => void keyTopUpStatus().then(setKeyTopUp)}
                        >
                          重新检测
                        </button>
                      </>
                    }
                  />
                )}
              </SettingCard>
            )}

            {permissions && isMac && (
              <SettingCard title={SETTINGS_COPY.installHealthTitle} caption={ONBOARDING_COPY.macPermTip}>
                {isMac && (
                  <>
                    <SettingRow
                      bordered={false}
                      title="辅助功能权限"
                      description="用于替你执行快捷键、切换应用与输入文本。"
                      control={
                        <>
                          <StatusPill tone={permissions.accessibility_granted ? "ok" : "bad"}>
                            {permissions.accessibility_granted ? "已授权" : "未授权"}
                          </StatusPill>
                          {!permissions.accessibility_granted && (
                            <button
                              type="button"
                              className="rh-btn is-sm"
                              title="清除旧版本失效的辅助功能记录并重新添加当前版本"
                              onClick={() => void handleOpenPermission("reset_accessibility")}
                            >
                              已勾选仍未生效？
                            </button>
                          )}
                          <button
                            type="button"
                            className="rh-btn is-sm"
                            onClick={() => void handleOpenPermission("accessibility")}
                          >
                            前往授权
                          </button>
                        </>
                      }
                    />

                    <SettingRow
                      title="输入监控权限"
                      description="用于读取通用 USB 与蓝牙遥控器的按键信号（授权后若系统提示重启请允许）。"
                      control={
                        <>
                          <StatusPill tone={permissions.input_monitoring_granted ? "ok" : "bad"}>
                            {permissions.input_monitoring_granted ? "已授权" : "未授权"}
                          </StatusPill>
                          {!permissions.input_monitoring_granted && (
                            <button
                              type="button"
                              className="rh-btn is-sm"
                              title="清除旧版本失效的输入监控记录并重新添加当前版本"
                              onClick={() => void handleOpenPermission("reset_input_monitoring")}
                            >
                              已勾选仍未生效？
                            </button>
                          )}
                          <button
                            type="button"
                            className="rh-btn is-sm"
                            onClick={() => void handleOpenPermission("input_monitoring")}
                          >
                            前往授权
                          </button>
                          <button
                            type="button"
                            className="rh-btn is-sm is-quiet"
                            title="在访达中定位当前运行的 10RemoteHub，便于手动拖入系统设置"
                            onClick={() => void handleOpenPermission("reveal_app")}
                          >
                            在访达中显示
                          </button>
                        </>
                      }
                    />
                  </>
                )}
              </SettingCard>
            )}

            <SettingCard title="启动与默认行为" caption="控制登录自启、语音状态浮窗、前台自动切层与上手引导，修改后立即生效。">
              <SettingRow
                bordered={false}
                title="快速上手引导与按键实测"
                description="随时重新打开分步上手向导，检查本机准备状态并实测遥控器按键通路。"
                control={
                  <button
                    type="button"
                    className="rh-btn is-sm"
                    onClick={() => {
                      setOnboardingInitialStep(0);
                      setOnboardingOpen(true);
                    }}
                  >
                    打开上手引导
                  </button>
                }
              />

              <SettingRow
                title={SETTINGS_COPY.autostartTitle}
                description={SETTINGS_COPY.autostartDesc}
                control={
                  <ToggleSwitch
                    checked={autostart}
                    ariaLabel={SETTINGS_COPY.autostartTitle}
                    onChange={async (checked) => {
                      setAutostartState(checked);
                      try {
                        await setAutostart(checked);
                        tell(checked ? "已开启登录后自动启动" : "已关闭登录后自动启动");
                      } catch (err) {
                        setAutostartState(!checked);
                        tell(String(err), true);
                      }
                    }}
                  />
                }
              />

              <SettingRow
                title={SETTINGS_COPY.voiceHudTitle}
                description={
                  configLoadError
                    ? "当前配置文件处于损坏只读保护状态，请先备份恢复原配置后再修改界面设置。"
                    : SETTINGS_COPY.voiceHudDesc
                }
                control={
                  <ToggleSwitch
                    checked={library?.settings?.show_voice_hud !== false}
                    disabled={Boolean(configLoadError)}
                    ariaLabel={SETTINGS_COPY.voiceHudTitle}
                    onChange={async (checked) => {
                      try {
                        await setVoiceHudEnabled(checked);
                        setLibrary((prev) =>
                          prev
                            ? {
                                ...prev,
                                settings: { ...(prev.settings ?? {}), show_voice_hud: checked },
                              }
                            : prev
                        );
                        tell(checked ? "已开启语音输入状态浮窗" : "已关闭语音输入状态浮窗");
                      } catch (err) {
                        tell(`保存失败：${String(err)}`, true);
                      }
                    }}
                  />
                }
              />

              <SettingRow
                title="九键浮层位置"
                description="默认显示在正在输入的光标下方；读不到输入框时放到所选角落。"
                control={
                  <div style={{ display: "inline-flex", gap: 6 }}>
                    <select
                      className="rh-select is-sm"
                      aria-label="九键浮层位置"
                      value={String(overlayPref("nine_position", "input"))}
                      onChange={(e) => void updateOverlayPref("nine_position", e.target.value)}
                    >
                      {OVERLAY_POSITIONS.map(([v, label]) => (
                        <option key={v} value={v}>
                          {label}
                        </option>
                      ))}
                    </select>
                    <select
                      className="rh-select is-sm"
                      aria-label="九键浮层备用角落"
                      value={String(overlayPref("nine_fallback", "bottom_right"))}
                      onChange={(e) => void updateOverlayPref("nine_fallback", e.target.value)}
                    >
                      {OVERLAY_POSITIONS.slice(1).map(([v, label]) => (
                        <option key={v} value={v}>
                          备用：{label}
                        </option>
                      ))}
                    </select>
                  </div>
                }
              />

              <SettingRow
                title="精简候选条"
                description="九键浮层只显示一行候选字，占用更少屏幕。"
                control={
                  <ToggleSwitch
                    checked={overlayPref("nine_compact", false) === true}
                    ariaLabel="精简候选条"
                    onChange={(checked) => void updateOverlayPref("nine_compact", checked)}
                  />
                }
              />

              <SettingRow
                title="语音浮层位置"
                description="录音状态默认固定在屏幕右上角。"
                control={
                  <select
                    className="rh-select is-sm"
                    aria-label="语音浮层位置"
                    value={String(overlayPref("voice_position", "top_right"))}
                    onChange={(e) => void updateOverlayPref("voice_position", e.target.value)}
                  >
                    {OVERLAY_POSITIONS.map(([v, label]) => (
                      <option key={v} value={v}>
                        {label}
                      </option>
                    ))}
                  </select>
                }
              />

              <SettingRow
                title="浮层底板不透明度"
                description="九键、语音等浮层的底板透明程度（65%–100%）。"
                control={
                  <div style={{ display: "inline-flex", gap: 8, alignItems: "center" }}>
                    <input
                      type="range"
                      min={65}
                      max={100}
                      step={1}
                      aria-label="浮层底板不透明度"
                      defaultValue={Number(overlayPref("opacity", 88))}
                      key={String(overlayPref("opacity", 88))}
                      onPointerUp={(e) => void updateOverlayPref("opacity", Number(e.currentTarget.value))}
                      onKeyUp={(e) => void updateOverlayPref("opacity", Number(e.currentTarget.value))}
                    />
                    <span className="rh-card-caption">{String(overlayPref("opacity", 88))}%</span>
                  </div>
                }
              />

              {activeRemote && (
                <SettingRow
                  title={SETTINGS_COPY.appLayersTitle}
                  description={SETTINGS_COPY.appLayersDesc}
                  control={
                    <ToggleSwitch
                      checked={activeRemote.voice.app_layers_enabled}
                      ariaLabel={SETTINGS_COPY.appLayersTitle}
                      onChange={(enabled) =>
                        void handleUpdateVoice({ app_layers_enabled: enabled })
                      }
                    />
                  }
                />
              )}
            </SettingCard>

            <ChatFocusCard
              onTell={tell}
              onSyncVoiceAutoFocus={(auto_focus) => {
                if (activeRemote) {
                  void handleUpdateVoice({ auto_focus });
                }
              }}
            />

            <SettingCard
              title={SETTINGS_COPY.updateTitle}
              caption={SETTINGS_COPY.updateCaption}
              badge={
                // The version stays visible; the check result goes into the row below.
                <StatusPill tone={updateCheck?.available ? "accent" : "neutral"}>
                  v{updateSettings?.current_version ?? "1.0.0"}
                </StatusPill>
              }
            >
              <SettingRow
                bordered={false}
                title={`当前版本：10RemoteHub ${updateSettings?.current_version ?? "1.0.0"}`}
                description={
                  updateCheck?.available && updateCheck.release
                    ? `发现新版本 v${updateCheck.release.version}，点击右侧即可自动备份原配置并下载升级。`
                    : updateCheck
                      ? "已是最新版本。"
                      : "检查官方发布页或自定义更新源是否有新版本。"
                }
                control={
                  <>
                    {updateCheck?.available && updateCheck.release && (
                      <button
                        type="button"
                        className="rh-btn is-sm is-primary"
                        onClick={() => setUpdateModalOpen(true)}
                      >
                        下载并升级
                      </button>
                    )}
                    <button
                      type="button"
                      className="rh-btn is-sm"
                      disabled={updateChecking}
                      onClick={() => void handleCheckForUpdate(true)}
                    >
                      {updateChecking ? "正在检查…" : SETTINGS_COPY.updateCheckButton}
                    </button>
                  </>
                }
              />

              <SettingRow
                title={SETTINGS_COPY.updateAutoCheckTitle}
                description={
                  configLoadError
                    ? "当前配置文件处于损坏只读保护状态，请先备份恢复原配置后再修改更新设置。"
                    : SETTINGS_COPY.updateAutoCheckDesc
                }
                control={
                  <ToggleSwitch
                    checked={updateSettings?.auto_check ?? true}
                    disabled={Boolean(configLoadError)}
                    ariaLabel={SETTINGS_COPY.updateAutoCheckTitle}
                    onChange={async (checked) => {
                      try {
                        const updated = await setUpdateSettings({ autoCheck: checked });
                        setUpdateSettingsState(updated);
                        tell(checked ? "已开启启动时自动检查更新" : "已关闭启动时自动检查更新");
                      } catch (err) {
                        tell(`保存失败：${String(err)}`, true);
                      }
                    }}
                  />
                }
              />

              <Disclosure
                label="更新源与升级前自动备份"
                open={updateSourceOpen}
                onToggle={() => setUpdateSourceOpen((v) => !v)}
              >
                <div className="rh-field-stack">
                  <label className="rh-field-label" htmlFor="rh-update-feed">
                    自定义更新源地址（HTTPS，留空使用官方发布页）
                  </label>
                  <div style={{ display: "flex", gap: 8 }}>
                    <input
                      id="rh-update-feed"
                      className="rh-input is-sm"
                      type="url"
                      disabled={Boolean(configLoadError)}
                      placeholder={updateSettings?.default_feed_url ?? "https://..."}
                      value={updateFeedDraft}
                      onChange={(e) => setUpdateFeedDraft(e.target.value)}
                    />
                    <button
                      type="button"
                      className="rh-btn is-sm"
                      disabled={Boolean(configLoadError)}
                      onClick={async () => {
                        try {
                          const updated = await setUpdateSettings({
                            feedUrl: updateFeedDraft.trim(),
                            skippedVersion: "",
                          });
                          setUpdateSettingsState(updated);
                          setUpdateFeedDraft(updated.feed_url);
                          tell(
                            updated.feed_url
                              ? "已保存自定义更新源地址"
                              : "已恢复默认官方更新源"
                          );
                        } catch (err) {
                          tell(`保存失败：${String(err)}`, true);
                        }
                      }}
                    >
                      保存地址
                    </button>
                    {updateSettings?.feed_url && (
                      <button
                        type="button"
                        className="rh-btn is-sm is-quiet"
                        disabled={Boolean(configLoadError)}
                        onClick={async () => {
                          try {
                            const updated = await setUpdateSettings({
                              feedUrl: "",
                              skippedVersion: "",
                            });
                            setUpdateSettingsState(updated);
                            setUpdateFeedDraft("");
                            tell("已恢复默认官方更新源");
                          } catch (err) {
                            tell(`恢复失败：${String(err)}`, true);
                          }
                        }}
                      >
                        恢复默认
                      </button>
                    )}
                  </div>
                </div>

                <div className="rh-field-inline">
                  <span className="rh-card-caption">
                    升级前自动备份保存位置（保留最近 10 份）
                  </span>
                  <button
                    type="button"
                    className="rh-link-btn"
                    onClick={() => void openBackupsFolder()}
                  >
                    打开备份目录
                  </button>
                </div>
              </Disclosure>
            </SettingCard>

            <SettingCard title={SETTINGS_COPY.backupTitle} caption={SETTINGS_COPY.backupCaption}>
              <SettingRow
                bordered={false}
                title="导出完整配置备份"
                description="保存全部遥控器的设置、照片、语音配置以及每颗按键的原始报文，升级前建议留一份。"
                control={
                  <button
                    type="button"
                    className="rh-btn"
                    disabled={!library || Boolean(configLoadError)}
                    onClick={() => void handleExportBackup("all")}
                  >
                    {SETTINGS_COPY.backupExportAllButton}
                  </button>
                }
              />
              <SettingRow
                title="导入备份恢复配置"
                description="支持完整备份文件、旧版配置文件或单方案导出文件；重装或清空后也可直接恢复。"
                control={
                  <button
                    type="button"
                    className="rh-btn"
                    onClick={() => importProfileRef.current?.click()}
                  >
                    {SETTINGS_COPY.backupImportButton}
                  </button>
                }
              />
            </SettingCard>

            <SettingCard title={SETTINGS_COPY.diagnosticsTitle} caption={SETTINGS_COPY.diagnosticsHint}>
              <SettingRow
                bordered={false}
                title="一键复制脱敏诊断"
                description="遇到设备识别或语音异常时，复制诊断信息发给 AI 即可快速定位。"
                control={
                  <button
                    type="button"
                    className="rh-btn"
                    onClick={() => void handleCopyDiagnostics()}
                  >
                    {SETTINGS_COPY.diagnosticsButton}
                  </button>
                }
              />

              <SettingRow
                title="诊断日志"
                description="出问题时导出一份日志发给开发者：诊断状态和各日志的末尾，不含录音、输入或识别出的文字。"
                control={
                  <>
                    <button
                      type="button"
                      className="rh-btn is-sm"
                      onClick={() =>
                        void exportLogs()
                          .then((path) => tell(`日志已保存到桌面：${path}`))
                          .catch((e) => tell(String(e), true))
                      }
                    >
                      导出日志
                    </button>
                    <button type="button" className="rh-btn is-sm is-quiet" onClick={() => void openLogsDir()}>
                      打开日志位置
                    </button>
                  </>
                }
              />

              <Disclosure
                label="查看底层连接详情"
                open={techOpen}
                onToggle={() => setTechOpen((v) => !v)}
              >
                {status && (
                  <div className="rh-field-inline">
                    <span className="rh-card-caption">当前信号来源</span>
                    <code className="rh-mono">{status.source_id}</code>
                  </div>
                )}
                {diagPreview && <pre className="rh-diag-pre">{diagPreview}</pre>}
              </Disclosure>
            </SettingCard>
          </div>
        )}

        {floatFeedback && (
          <div
            key={floatFeedback.id}
            className={`rh-feedback-float ${floatFeedback.isError ? "is-error" : ""}`}
            role="status"
            onClick={() => setFloatFeedback(null)}
          >
            {floatFeedback.text}
          </div>
        )}

        {/* Bottom Truthful Feedback Bar + 1-Step Undo (0.3.2 signature polish) */}
        <footer
          className={`rh-feedback-bar ${feedback.isError ? "is-error" : ""}`}
          role="status"
          aria-live="polite"
        >
          <span className="rh-feedback-msg">
            {feedback.text === STATUS_COPY.mappingIdleHint && tab !== "mapping" ? "" : feedback.text}
          </span>
          {undoSnapshot && (
            <button type="button" className="rh-link-btn" onClick={() => void handleUndo()}>
              撤销上一步
            </button>
          )}
        </footer>
      </main>
    </div>
  );
}
