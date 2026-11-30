/**
 * Light-workbench Add / Edit Remote modal:
 * - Three steps for a new remote: choose device → 「测通信」press once → photo key learning
 * - Discover connected USB & Bluetooth HID remotes
 * - Upload photo + optional 4-corner perspective crop/rectify (`rectify_remote_photo`)
 * - Click photo to mark button, pick role (including Voice key!), and press physical key to learn
 * - Supports both creating a new remote and learning extra keys / adding dual-mode connections on an existing remote
 */

import { useEffect, useRef, useState } from "react";
import {
  type BleDiscoveredPeerData,
  connectBleRemote,
  listBtDongles,
  listDetectedDevices,
  rectifyRemotePhoto,
  scanBleRemotes,
  setLearnMode,
  openPermissionSettings,
  triggerExclusiveTakeover,
} from "../api";
import { DONGLE_MODE_COPY, dongleNeedsSwitch } from "../copy";
import { DeviceProbe, type KeysDroppedEvent, RejectedBluetoothRemotes, UnlistedDevices } from "./DeviceProbe";
import {
  RECEIVER_VS_DONGLE,
  REMOTE_KINDS,
  REMOTE_KIND_GUIDE,
  REMOTE_MIC_NOTE,
  UNSUPPORTED_REMOTES,
} from "../enrollment";
import {
  ROLE_GROUPS,
  ROLE_NAMES,
  ZONE_ORDER,
  assignRoleUnique,
  friendlyNameFromTrigger,
  inferRoleFromTrigger,
  zoneForRole,
} from "../keyRoles";
import type {
  ButtonData,
  DetectedDevice,
  DiscoveredBtDongle,
  RawKeyPacketData,
  RemoteData,
} from "../types";

export interface LearnedKeyEvent {
  trigger: string;
  /** Press (true) or release (false); photo learning only consumes presses. */
  down: boolean;
  rawPacket?: RawKeyPacketData | null;
  seq: number;
}

interface AddRemoteModalProps {
  lastLearnedKey: LearnedKeyEvent | null;
  /** Latest sign that a remote's keys were dropped by the OS (seen below its HID stack). */
  keysDropped?: KeysDroppedEvent | null;
  editingRemote?: RemoteData | null;
  onClose: () => void;
  onCreated: (remote: RemoteData) => Promise<boolean> | boolean | void;
  onUpdated?: (remote: RemoteData) => Promise<boolean> | boolean | void;
}

/** Per-key 区位 picker grouped by zone (v0.3.1「分区 → 键位」). */
function RolePicker({ value, onChange }: { value: string; onChange: (role: string) => void }) {
  return (
    <select
      className="rh-select is-sm"
      aria-label="按键区位"
      value={value}
      onChange={(e) => onChange(e.target.value)}
    >
      {ROLE_GROUPS.map((g) => (
        <optgroup key={g.zone} label={g.zone}>
          {g.options.map((opt) => (
            <option key={opt.value || "fn"} value={opt.value}>
              {opt.label}
            </option>
          ))}
        </optgroup>
      ))}
    </select>
  );
}

/** Default hotspot circle radius as a fraction of the photo's shorter side. */
const DEFAULT_KEY_RADIUS = 0.06;

const RECEIVER_0416_VOICE_TRIGGER = "hid:7:62";

function bindProtocolVoiceTrigger(list: ButtonData[], isReceiver0416: boolean): ButtonData[] {
  if (!isReceiver0416) return list;
  const alreadyBound = list.some(
    (b) =>
      b.trigger === RECEIVER_0416_VOICE_TRIGGER ||
      (b.extra_triggers ?? []).includes(RECEIVER_0416_VOICE_TRIGGER)
  );
  if (alreadyBound) return list;
  let boundOnce = false;
  return list.map((b) => {
    if (!boundOnce && b.role === "voice" && !b.trigger) {
      boundOnce = true;
      return { ...b, trigger: RECEIVER_0416_VOICE_TRIGGER };
    }
    return b;
  });
}

type Corner = [number, number]; // normalized [x, y] in [0..1]
const DEFAULT_CORNERS: Corner[] = [
  [0.12, 0.08],
  [0.88, 0.08],
  [0.88, 0.92],
  [0.12, 0.92],
];

function dataUrlFromBase64(b64: string): string {
  if (!b64) return "";
  if (b64.startsWith("data:")) return b64;
  return `data:image/png;base64,${b64}`;
}

/**
 * Solve 3x3 forward projective homography mapping source normalized quadrilateral `src`
 * ([TL, TR, BR, BL] in [0..1]^2) -> rectified unit square [0..1]^2, matching `remotehub_core::photo`.
 */
function solveQuadToUnitHomography(src: Corner[]): number[] | null {
  const dst: Corner[] = [
    [0, 0],
    [1, 0],
    [1, 1],
    [0, 1],
  ];
  const a: number[][] = [];
  for (let i = 0; i < 4; i++) {
    const [sx, sy] = src[i];
    const [u, v] = dst[i];
    a.push([sx, sy, 1, 0, 0, 0, -u * sx, -u * sy, u]);
    a.push([0, 0, 0, sx, sy, 1, -v * sx, -v * sy, v]);
  }
  for (let col = 0; col < 8; col++) {
    let pivot = col;
    let best = Math.abs(a[col][col]);
    for (let row = col + 1; row < 8; row++) {
      const cand = Math.abs(a[row][col]);
      if (cand > best) {
        best = cand;
        pivot = row;
      }
    }
    if (best < 1e-12) return null;
    if (pivot !== col) {
      const tmp = a[col];
      a[col] = a[pivot];
      a[pivot] = tmp;
    }
    const piv = a[col][col];
    for (let j = col; j < 9; j++) a[col][j] /= piv;
    for (let row = 0; row < 8; row++) {
      if (row === col) continue;
      const factor = a[row][col];
      for (let j = col; j < 9; j++) a[row][j] -= factor * a[col][j];
    }
  }
  return [a[0][8], a[1][8], a[2][8], a[3][8], a[4][8], a[5][8], a[6][8], a[7][8], 1];
}

function projectRectThroughHomography(
  rect: [number, number, number, number],
  h: number[]
): [number, number, number, number] {
  const [x, y, w, bh] = rect;
  const pts: Corner[] = [
    [x, y],
    [x + w, y],
    [x + w, y + bh],
    [x, y + bh],
  ];
  let minU = 1;
  let maxU = 0;
  let minV = 1;
  let maxV = 0;
  for (const [px, py] of pts) {
    const denom = h[6] * px + h[7] * py + h[8];
    if (Math.abs(denom) < 1e-9) continue;
    const u = Math.max(0, Math.min(1, (h[0] * px + h[1] * py + h[2]) / denom));
    const v = Math.max(0, Math.min(1, (h[3] * px + h[4] * py + h[5]) / denom));
    minU = Math.min(minU, u);
    maxU = Math.max(maxU, u);
    minV = Math.min(minV, v);
    maxV = Math.max(maxV, v);
  }
  const outW = Math.max(0.03, Math.min(1, maxU - minU));
  const outH = Math.max(0.025, Math.min(1, maxV - minV));
  const outX = Math.max(0, Math.min(1 - outW, minU));
  const outY = Math.max(0, Math.min(1 - outH, minV));
  return [
    Number(outX.toFixed(4)),
    Number(outY.toFixed(4)),
    Number(outW.toFixed(4)),
    Number(outH.toFixed(4)),
  ];
}

export function AddRemoteModal({
  lastLearnedKey,
  keysDropped = null,
  editingRemote = null,
  onClose,
  onCreated,
  onUpdated,
}: AddRemoteModalProps) {
  const isEditing = Boolean(editingRemote);
  const initialProfile = editingRemote
    ? editingRemote.profiles.find((p) => p.id === editingRemote.active_profile_id) ??
      editingRemote.profiles[0]
    : null;

  const [step, setStep] = useState<"device" | "probe" | "photo">(isEditing ? "photo" : "device");
  const [devices, setDevices] = useState<DetectedDevice[]>([]);
  const [deviceScanError, setDeviceScanError] = useState("");
  const [btDongles, setBtDongles] = useState<DiscoveredBtDongle[]>([]);
  const [blePeers, setBlePeers] = useState<BleDiscoveredPeerData[]>([]);
  const [bleBusy, setBleBusy] = useState(false);
  const [bleStatus, setBleStatus] = useState("");
  const [selected, setSelected] = useState<DetectedDevice | null>(null);
  const [remoteName, setRemoteName] = useState(editingRemote?.name ?? "我的遥控器");
  const [photoBase64, setPhotoBase64] = useState<string>(initialProfile?.image ?? "");
  const [buttons, setButtons] = useState<ButtonData[]>(
    initialProfile ? structuredClone(initialProfile.buttons) : []
  );
  const [connections, setConnections] = useState(
    editingRemote ? structuredClone(editingRemote.connections) : []
  );
  const [pendingRect, setPendingRect] = useState<[number, number, number, number] | null>(null);
  // Circle being dragged out on the photo (center fixed at pointer-down).
  const [drawRect, setDrawRect] = useState<[number, number, number, number] | null>(null);
  const drawStartRef = useRef<{ x: number; y: number; w: number; h: number; moved: boolean } | null>(null);
  const [focusBtnId, setFocusBtnId] = useState<string | null>(null);
  const [learnFeedback, setLearnFeedback] = useState<{ text: string; tone: "good" | "warn" } | null>(
    null
  );
  const [pendingName, setPendingName] = useState("");
  const [pendingRole, setPendingRole] = useState("");
  const [appendTriggerBtnId, setAppendTriggerBtnId] = useState<string | null>(null);
  const [voicePromptStage, setVoicePromptStage] = useState<
    "none" | "ask_has_voice" | "mark_voice_pos" | "voice_marked_next" | "no_voice_next"
  >("none");
  const [consumedSeq, setConsumedSeq] = useState(lastLearnedKey?.seq ?? 0);
  // 「测通信」must confirm a press/release pair from the selected device before photo learning.
  const [probeConfirmed, setProbeConfirmed] = useState(false);

  // 4-corner photo perspective crop state
  const [cropMode, setCropMode] = useState(false);
  const [cropBusy, setCropBusy] = useState(false);
  const [cropError, setCropError] = useState("");
  const [saveError, setSaveError] = useState("");
  const [saving, setSaving] = useState(false);
  const [corners, setCorners] = useState<Corner[]>(DEFAULT_CORNERS);
  const [dragCorner, setDragCorner] = useState<number | null>(null);
  const modalCardRef = useRef<HTMLDivElement | null>(null);
  const nestedDialogRef = useRef<HTMLDivElement | null>(null);
  const photoBoxRef = useRef<HTMLDivElement | null>(null);

  // v0.3.1 device_probe `_needs_close_confirmation`: closing with learned keys or a new photo
  // that are not saved yet asks before throwing them away.
  const [confirmDiscard, setConfirmDiscard] = useState(false);
  const initialPhotoRef = useRef(initialProfile?.image ?? "");
  const initialButtonsRef = useRef(JSON.stringify(initialProfile?.buttons ?? []));
  const hasUnsavedWork =
    step === "photo" &&
    !saving &&
    (pendingRect !== null ||
      photoBase64 !== initialPhotoRef.current ||
      JSON.stringify(buttons) !== initialButtonsRef.current);
  const requestClose = () => {
    if (hasUnsavedWork) setConfirmDiscard(true);
    else onClose();
  };
  const requestCloseRef = useRef(requestClose);
  requestCloseRef.current = requestClose;

  const isNestedAlertOpen =
    confirmDiscard ||
    voicePromptStage === "ask_has_voice" ||
    voicePromptStage === "voice_marked_next" ||
    voicePromptStage === "no_voice_next";

  const isReceiver0416 = Boolean(
    (selected &&
      ((selected.vendor === 0x0416 && selected.product === 0x0602) ||
        selected.voice_protocol === "usb-0416-0602")) ||
      connections.some((c) => c.vendor === 0x0416 && c.product === 0x0602) ||
      editingRemote?.voice_protocol === "usb-0416-0602" ||
      editingRemote?.connections.some((c) => c.vendor === 0x0416 && c.product === 0x0602)
  );

  // Focus main dialog once on mount (never steal focus back when nested alertdialog opens!)
  useEffect(() => {
    const prevFocus = document.activeElement as HTMLElement | null;
    modalCardRef.current?.focus();
    return () => {
      prevFocus?.focus?.();
    };
  }, []);

  // Move focus directly into the nested alertdialog's primary button when it opens
  useEffect(() => {
    if (!isNestedAlertOpen) return;
    const raf = window.requestAnimationFrame(() => {
      const root = nestedDialogRef.current;
      if (!root) return;
      const preferred =
        root.querySelector<HTMLElement>("button.is-primary:not([disabled])") ??
        root.querySelector<HTMLElement>('button:not([disabled]), [tabindex]:not([tabindex="-1"])') ??
        root;
      preferred.focus();
    });
    return () => window.cancelAnimationFrame(raf);
  }, [isNestedAlertOpen, voicePromptStage, confirmDiscard]);

  // Modal keyboard accessibility: trap Tab (scoped to nested alertdialog when open), close on Escape
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        if (confirmDiscard) {
          setConfirmDiscard(false);
        } else if (isNestedAlertOpen) {
          setVoicePromptStage("none");
        } else {
          requestCloseRef.current();
        }
        return;
      }
      const trapRoot = isNestedAlertOpen ? nestedDialogRef.current : modalCardRef.current;
      if (e.key === "Tab" && trapRoot) {
        const focusables = trapRoot.querySelectorAll<HTMLElement>(
          'button:not([disabled]), input:not([disabled]), select:not([disabled]), [tabindex]:not([tabindex="-1"])'
        );
        if (focusables.length === 0) return;
        const first = focusables[0];
        const last = focusables[focusables.length - 1];
        const active = document.activeElement as HTMLElement | null;
        if (!active || !trapRoot.contains(active)) {
          e.preventDefault();
          (e.shiftKey ? last : first).focus();
        } else if (e.shiftKey && active === first) {
          e.preventDefault();
          last.focus();
        } else if (!e.shiftKey && active === last) {
          e.preventDefault();
          first.focus();
        }
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
    };
  }, [isNestedAlertOpen, confirmDiscard]);

  const refreshDetectedDevices = (selectFirstIfNew: boolean) => {
    setDeviceScanError("");
    void listDetectedDevices()
      .then((list) => {
        setDevices(list);
        if (selectFirstIfNew && list.length > 0) {
          setSelected(list[0]);
          setRemoteName(list[0].name || "我的遥控器");
        }
      })
      .catch((err) => {
        setDeviceScanError(`扫描本机设备失败：${String(err)}`);
      });
    void listBtDongles()
      .then(setBtDongles)
      .catch(() => {
        // External BT dongle scan is optional
      });
  };

  useEffect(() => {
    refreshDetectedDevices(!isEditing);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [isEditing]);

  // Enable learn mode in HAL ONLY while actively learning normal keys (paused during crop or voice-position step!)
  useEffect(() => {
    // The 「测通信」step (DeviceProbe) owns learn mode there; the device step never listens.
    if (step !== "photo") return;
    const active = !cropMode && voicePromptStage === "none";
    const latestConn = connections.length > 0 ? connections[connections.length - 1] : null;
    const findBleMac = (units?: string[]) =>
      units?.find((u) => u.trim().length === 17 && u.split(":").length === 6)?.trim().toUpperCase();
    const target = selected
      ? {
          vendor: selected.vendor,
          product: selected.product,
          bleAddress: selected.id.startsWith("ble:") ? selected.id.slice(4).toUpperCase() : undefined,
          transport:
            selected.id.startsWith("ble:") ||
            selected.transport === "蓝牙" ||
            selected.transport.toLowerCase().includes("bluetooth")
              ? "ble"
              : "usb",
          sourceId: selected.id.startsWith("ble:") || selected.id === "usb:0416:0602" ? selected.id : undefined,
        }
      : latestConn
        ? {
            vendor: latestConn.vendor,
            product: latestConn.product,
            bleAddress: findBleMac(latestConn.units),
            transport: latestConn.transport === "蓝牙" ? "ble" : "usb",
          }
        : editingRemote?.connections[0]
          ? {
              vendor: editingRemote.connections[0].vendor,
              product: editingRemote.connections[0].product,
              bleAddress: findBleMac(editingRemote.connections[0].units),
              transport: editingRemote.connections[0].transport === "蓝牙" ? "ble" : "usb",
            }
          : null;
    void setLearnMode(active, active ? target : null);
    return () => {
      void setLearnMode(false, null);
    };
  }, [step, cropMode, voicePromptStage, selected, connections, editingRemote]);

  useEffect(() => {
    if (
      step === "photo" &&
      !cropMode &&
      lastLearnedKey &&
      lastLearnedKey.down &&
      lastLearnedKey.trigger &&
      lastLearnedKey.seq !== consumedSeq
    ) {
      if (appendTriggerBtnId) {
        setConsumedSeq(lastLearnedKey.seq);
        const learnedCode = lastLearnedKey.trigger;
        setButtons((prev) =>
          prev.map((item) => {
            if (item.id !== appendTriggerBtnId) return item;
            if (!item.trigger) {
              return {
                ...item,
                trigger: learnedCode,
                ...(lastLearnedKey.rawPacket && !item.raw_packet
                  ? { raw_packet: lastLearnedKey.rawPacket }
                  : {}),
              };
            }
            if (item.trigger === learnedCode) return item;
            const extras = item.extra_triggers ?? [];
            if (extras.includes(learnedCode)) return item;
            return { ...item, extra_triggers: [...extras, learnedCode] };
          })
        );
        setAppendTriggerBtnId(null);
        return;
      }

      if (pendingRect) {
        setConsumedSeq(lastLearnedKey.seq);
        const code = lastLearnedKey.trigger;
        const owner = buttons.find((b) => b.trigger === code || (b.extra_triggers ?? []).includes(code));
        if (owner) {
          // v0.3.1 duplicate_key: the signal is already bound; keep the circle and ask again.
          setLearnFeedback({
            text: `这个信号已绑定到「${owner.name}」。若按的是另一颗实体键，请换一颗再按；若就是这颗键，可删除旧的再学。`,
            tone: "warn",
          });
          return;
        }
        const id = `btn-${Date.now()}-${buttons.length + 1}`;
        const inferred = inferRoleFromTrigger(code);
        const roleTaken = (r: string) => Boolean(r) && buttons.some((b) => b.role === r);
        const role = pendingRole || (inferred && !roleTaken(inferred) ? inferred : "");
        const isVoice = role === "voice";
        const name =
          pendingName.trim() ||
          (role ? ROLE_NAMES[role] : "") ||
          friendlyNameFromTrigger(code) ||
          `按键 ${buttons.length + 1}`;
        setButtons((prev) => {
          const added: ButtonData[] = [
            ...prev,
            {
              id,
              name,
              trigger: code,
              rect: pendingRect,
              action: isVoice ? { kind: "voice" } : { kind: "none" },
              double_action: { kind: "none" },
              long_action: { kind: "none" },
              ...(lastLearnedKey.rawPacket ? { raw_packet: lastLearnedKey.rawPacket } : {}),
            },
          ];
          return role ? assignRoleUnique(added, id, role) : added;
        });
        setLearnFeedback({
          text: role
            ? `已学会「${name}」，自动归入${zoneForRole(role)}。不对可以在下方改。`
            : `已学会「${name}」（功能区）。可以在下方改名或指定区位。`,
          tone: "good",
        });
        setPendingRect(null);
        setPendingName("");
        setPendingRole("");
      }
    }
  }, [
    lastLearnedKey,
    consumedSeq,
    pendingRect,
    pendingName,
    pendingRole,
    appendTriggerBtnId,
    step,
    cropMode,
    buttons.length,
  ]);

  const handlePhotoUpload = (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (!file) return;
    const reader = new FileReader();
    reader.onload = () => {
      const result = typeof reader.result === "string" ? reader.result : "";
      const base64 = result.includes(",") ? result.split(",")[1] : result;
      setPhotoBase64(base64);
      setCorners(DEFAULT_CORNERS);
      setCropError("");
      setPendingRect(null);
      setAppendTriggerBtnId(null);
      // After importing a photo on a new remote (or when no voice key is marked yet),
      // guide the user with an explicit modal question about whether this remote has a voice key.
      if (!isEditing && !buttons.some((b) => b.role === "voice")) {
        setVoicePromptStage("ask_has_voice");
      }
    };
    reader.readAsDataURL(file);
  };

  /** Bounding box (normalized) of a pixel-true circle centered at (cx, cy) px. */
  const circleRect = (
    cx: number,
    cy: number,
    radiusPx: number,
    w: number,
    h: number
  ): [number, number, number, number] => {
    const r = Math.max(8, radiusPx);
    const x0 = Math.max(0, (cx - r) / w);
    const y0 = Math.max(0, (cy - r) / h);
    const x1 = Math.min(1, (cx + r) / w);
    const y1 = Math.min(1, (cy + r) / h);
    return [
      Number(x0.toFixed(4)),
      Number(y0.toFixed(4)),
      Number((x1 - x0).toFixed(4)),
      Number((y1 - y0).toFixed(4)),
    ];
  };

  const handlePhotoPointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (cropMode || !photoBase64 || e.button !== 0) return;
    const bounds = (photoBoxRef.current ?? e.currentTarget).getBoundingClientRect();
    if (bounds.width <= 0 || bounds.height <= 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    const x = e.clientX - bounds.left;
    const y = e.clientY - bounds.top;
    drawStartRef.current = { x, y, w: bounds.width, h: bounds.height, moved: false };
    const r0 = DEFAULT_KEY_RADIUS * Math.min(bounds.width, bounds.height);
    setDrawRect(circleRect(x, y, r0, bounds.width, bounds.height));
  };

  const handlePhotoPointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    const start = drawStartRef.current;
    if (!start) return;
    const bounds = (photoBoxRef.current ?? e.currentTarget).getBoundingClientRect();
    const dist = Math.hypot(e.clientX - bounds.left - start.x, e.clientY - bounds.top - start.y);
    if (dist > 6) start.moved = true;
    if (start.moved) setDrawRect(circleRect(start.x, start.y, dist, start.w, start.h));
  };

  const handlePhotoPointerUp = () => {
    const rect = drawRect;
    drawStartRef.current = null;
    setDrawRect(null);
    if (rect) placeRect(rect);
  };

  const placeRect = (rect: [number, number, number, number]) => {
    if (cropMode) return;
    setLearnFeedback(null);

    // Voice-key position-only marking: save hotspot immediately without requiring physical key press!
    // For the 0416:0602 USB receiver, automatically populate its protocol-fixed voice trigger (`hid:7:62`)
    // matching V0.3.2 `photo_template.py:bind_protocol_voice_key`.
    if (voicePromptStage === "mark_voice_pos") {
      setButtons((prev) => {
        const existingIdx = prev.findIndex((b) => b.role === "voice");
        const nextList: ButtonData[] =
          existingIdx >= 0
            ? prev.map((b, i) => (i === existingIdx ? { ...b, rect } : b))
            : [
                ...prev,
                {
                  id: `btn-voice-${Date.now()}`,
                  name: "语音",
                  trigger: "",
                  role: "voice",
                  rect,
                  action: { kind: "voice" },
                  double_action: { kind: "none" },
                  long_action: { kind: "none" },
                },
              ];
        return bindProtocolVoiceTrigger(nextList, isReceiver0416);
      });
      setPendingRect(null);
      setVoicePromptStage("voice_marked_next");
      return;
    }

    if (voicePromptStage !== "none") return;

    setAppendTriggerBtnId(null);
    setPendingRect(rect);
    setPendingName("");
    setPendingRole("");
  };

  const handleStagePointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!cropMode || dragCorner === null || !photoBoxRef.current) return;
    const rect = photoBoxRef.current.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return;
    const nx = Math.max(0.01, Math.min(0.99, (e.clientX - rect.left) / rect.width));
    const ny = Math.max(0.01, Math.min(0.99, (e.clientY - rect.top) / rect.height));
    setCorners((prev) => prev.map((pt, idx) => (idx === dragCorner ? [nx, ny] : pt)));
  };

  const handleApplyRectify = async () => {
    if (!photoBase64) return;
    setCropBusy(true);
    setCropError("");
    try {
      const img = new Image();
      img.src = dataUrlFromBase64(photoBase64);
      await new Promise<void>((resolve, reject) => {
        img.onload = () => resolve();
        img.onerror = () => reject(new Error("无法读取照片像素"));
      });
      // Cap working resolution so perspective rectification stays instant (<150ms)
      const maxDim = 960;
      const scale = Math.min(1, maxDim / Math.max(img.naturalWidth, img.naturalHeight));
      const w = Math.max(32, Math.round(img.naturalWidth * scale));
      const h = Math.max(32, Math.round(img.naturalHeight * scale));
      const srcCanvas = document.createElement("canvas");
      srcCanvas.width = w;
      srcCanvas.height = h;
      const ctx = srcCanvas.getContext("2d");
      if (!ctx) throw new Error("无法创建画布上下文");
      ctx.drawImage(img, 0, 0, w, h);
      const imageData = ctx.getImageData(0, 0, w, h);
      const pixelCorners: [number, number][] = corners.map(([nx, ny]) => [nx * w, ny * h]);
      const res = await rectifyRemotePhoto(Array.from(imageData.data), w, h, pixelCorners);
      const outCanvas = document.createElement("canvas");
      outCanvas.width = res.width;
      outCanvas.height = res.height;
      const outCtx = outCanvas.getContext("2d");
      if (!outCtx) throw new Error("无法输出裁切后的图像");
      const outImg = new ImageData(new Uint8ClampedArray(res.rgba), res.width, res.height);
      outCtx.putImageData(outImg, 0, 0);
      const dataUrl = outCanvas.toDataURL("image/png");
      const homography = solveQuadToUnitHomography(corners);
      if (homography) {
        setButtons((prev) =>
          prev.map((btn) => ({
            ...btn,
            rect: projectRectThroughHomography(btn.rect, homography),
          }))
        );
      }
      setPhotoBase64(dataUrl.includes(",") ? dataUrl.split(",")[1] : dataUrl);
      setCorners(DEFAULT_CORNERS);
      setCropMode(false);
    } catch (err) {
      setCropError(`裁切拉正失败：${String(err)}`);
    } finally {
      setCropBusy(false);
    }
  };

  const handleManualAdd = () => {
    if (!pendingRect) return;
    const id = `btn-${Date.now()}-${buttons.length + 1}`;
    const isVoice = pendingRole === "voice";
    const name = pendingName.trim() || (isVoice ? "语音" : `按键 ${buttons.length + 1}`);
    // Placeholder buttons store empty trigger ("") unless this is a 0416:0602 protocol voice key!
    setButtons((prev) => {
      const added: ButtonData[] = [
        ...prev,
        {
          id,
          name: pendingName.trim() || (pendingRole ? ROLE_NAMES[pendingRole] : "") || name,
          trigger: "",
          rect: pendingRect,
          action: isVoice ? { kind: "voice" } : { kind: "none" },
          double_action: { kind: "none" },
          long_action: { kind: "none" },
        },
      ];
      return bindProtocolVoiceTrigger(
        pendingRole ? assignRoleUnique(added, id, pendingRole) : added,
        isReceiver0416
      );
    });
    setPendingRect(null);
    setPendingName("");
    setPendingRole("");
  };

  const handleToggleExtraConnection = (dev: DetectedDevice) => {
    const tr = dev.transport === "蓝牙" ? "蓝牙" : "USB";
    setConnections((prev) => {
      const exists = prev.some(
        (c) => c.vendor === dev.vendor && c.product === dev.product && c.transport === tr
      );
      if (exists) {
        return prev.length > 1
          ? prev.filter(
              (c) => !(c.vendor === dev.vendor && c.product === dev.product && c.transport === tr)
            )
          : prev;
      }
      return [
        ...prev,
        {
          transport: tr,
          vendor: dev.vendor,
          product: dev.product,
          vendor_id_source: dev.vendor_id_source ?? null,
        },
      ];
    });
  };

  const handleFinish = async () => {
    setSaveError("");
    setSaving(true);
    try {
      const normalizedButtons = bindProtocolVoiceTrigger(buttons, isReceiver0416);
      if (isEditing && editingRemote && onUpdated) {
        const survivingIds = new Set(normalizedButtons.map((b) => b.id));
        const updatedProfiles = editingRemote.profiles.map((p) => {
          if (p.id !== (initialProfile?.id ?? editingRemote.active_profile_id)) return p;
          // Clean up any app_layer overrides referencing deleted buttons so validation never fails!
          const cleanedLayers = p.app_layers.map((layer) => {
            const nextOverrides: typeof layer.overrides = {};
            for (const [btnId, ov] of Object.entries(layer.overrides)) {
              if (survivingIds.has(btnId)) {
                nextOverrides[btnId] = ov;
              }
            }
            return { ...layer, overrides: nextOverrides };
          });
          return {
            ...p,
            image: photoBase64,
            buttons: normalizedButtons,
            app_layers: cleanedLayers,
          };
        });
        const ok = await onUpdated({
          ...editingRemote,
          name: remoteName.trim() || editingRemote.name,
          connections: connections.length > 0 ? connections : editingRemote.connections,
          profiles: updatedProfiles,
        });
        if (ok === false) {
          setSaveError("保存失败，具体原因见窗口底部的错误提示。");
        }
        return;
      }

      if (!selected) {
        setSaveError("请先返回第 1 步选择一个已接入的遥控器设备，并在第 2 步确认通信，再完成创建。");
        return;
      }
      const dev = selected;
      const bleUnits = dev.id.startsWith("ble:") ? [dev.id.slice(4).toUpperCase()] : [];
      const remoteId = `remote-${Date.now()}`;
      const profileId = `prof-${Date.now()}`;
      const ok = await onCreated({
        id: remoteId,
        name: remoteName.trim() || "我的遥控器",
        connections: [
          {
            transport: dev.transport === "蓝牙" ? "蓝牙" : "USB",
            vendor: dev.vendor,
            product: dev.product,
            ...(bleUnits.length > 0 ? { units: bleUnits } : {}),
            vendor_id_source: dev.vendor_id_source ?? null,
          },
        ],
        voice_protocol: dev.voice_protocol ?? null,
        active_profile_id: profileId,
        voice: {
          mic_source: dev.voice_protocol ? "remote" : "computer",
          preset: "wechat",
          trigger_keys: ["alt"],
          trigger_mode: "hold",
          record_mode: "hold",
          gain_db: 12,
          auto_focus: false,
          app_layers_enabled: true,
        },
        profiles: [
          {
            id: profileId,
            name: "默认方案",
            vendor: dev.vendor,
            product: dev.product,
            image: photoBase64,
            version: 1,
            buttons: normalizedButtons,
            app_layers: [],
          },
        ],
      });
      if (ok === false) {
        setSaveError("创建遥控器失败，具体原因见窗口底部的错误提示。");
      }
    } finally {
      setSaving(false);
    }
  };

  return (
    <div
      className="rh-modal-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label={isEditing ? "补录按键与编辑布局" : "添加遥控器"}
    >
      <div ref={modalCardRef} tabIndex={-1} className="rh-modal-card is-wide">
        <div className="rh-modal-head">
          <h3 className="rh-modal-title">
            {isEditing
              ? `补录按键与照片 · ${editingRemote?.name}`
              : step === "device"
                ? "1. 选择已连接的遥控器"
                : step === "probe"
                  ? "2. 测试通信"
                  : "3. 导入照片并点选学习按键"}
          </h3>
          <button type="button" className="rh-btn is-sm" onClick={requestClose}>
            关闭
          </button>
        </div>

        {step === "device" ? (
          <div className="rh-card-body">
            <p className="rh-card-caption">
              插入 USB 接收器，或先在系统蓝牙设置里配对蓝牙遥控器，从下方选中它，再点「下一步」测试通信。{" "}
              <button type="button" className="rh-link-btn" onClick={() => void openPermissionSettings("bluetooth")}>
                打开系统蓝牙设置
              </button>
            </p>
            <div className="rh-field-stack">
              <span className="rh-field-label">能接哪些遥控器（四类，从简单到麻烦）</span>
              <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
                {REMOTE_KIND_GUIDE.map((g) => (
                  <div key={g.kind}>
                    <div className="rh-choice-title">
                      {REMOTE_KINDS[g.kind].n}. {REMOTE_KINDS[g.kind].title}
                    </div>
                    <div className="rh-card-caption">
                      {g.recognize}
                      {g.setup}
                    </div>
                  </div>
                ))}
                <div className="rh-card-caption">{RECEIVER_VS_DONGLE}</div>
                <div className="rh-card-caption">{UNSUPPORTED_REMOTES}</div>
                <div className="rh-card-caption">{REMOTE_MIC_NOTE}</div>
              </div>
            </div>
            <RejectedBluetoothRemotes />
            <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
              {deviceScanError && (
                <div className="rh-card-caption" style={{ color: "var(--bad)" }} role="alert">
                  {deviceScanError}
                </div>
              )}
              {devices.length === 0 && !deviceScanError && (
                <div className="rh-empty-box">暂未发现已接入的 USB 或蓝牙遥控器。</div>
              )}
              {devices.map((dev) => (
                <button
                  key={dev.id}
                  type="button"
                  className={`rh-choice-card ${selected?.id === dev.id ? "is-selected" : ""}`}
                  onClick={() => {
                    setSelected(dev);
                    setRemoteName(dev.name || "我的遥控器");
                  }}
                >
                  <span className="rh-choice-title">{dev.name}</span>
                  <span className="rh-choice-sub">
                    {dev.transport} · {dev.exclusive_ready ? "支持完整按键与语音" : "标准按键模式"}
                  </span>
                </button>
              ))}
            </div>

            <div className="rh-field-stack">
              <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8 }}>
                <span className="rh-field-label">
                  外接 USB 蓝牙棒直连（适用于部分系统蓝牙不兼容或带麦克风的纯蓝牙遥控器）
                </span>
                <button
                  type="button"
                  className="rh-btn is-sm"
                  disabled={bleBusy}
                  onClick={async () => {
                    const dongle = btDongles[0];
                    if (!dongle) {
                      // Plugged in after the dialog opened: look again before scanning.
                      setBleBusy(true);
                      try {
                        const list = await listBtDongles();
                        setBtDongles(list);
                        setBleStatus(
                          list.length > 0
                            ? `已检测到${list[0].label}：${list[0].mode ? DONGLE_MODE_COPY[list[0].mode].text : "可以扫描蓝牙遥控器"}`
                            : "没检测到外接蓝牙棒：插上后再点一次"
                        );
                      } catch (err) {
                        setBleStatus(String(err));
                      } finally {
                        setBleBusy(false);
                      }
                      return;
                    }
                    if (dongleNeedsSwitch(dongle.mode)) {
                      // Windows: hand the dongle to the app right here (asks for admin once).
                      setBleBusy(true);
                      setBleStatus("正在把蓝牙棒切换为直连（Windows 会请求管理员确认）…");
                      try {
                        const msg = await triggerExclusiveTakeover(
                          true,
                          dongle.vendor,
                          dongle.product,
                          dongle.instance_id ?? null
                        );
                        const list = await listBtDongles();
                        setBtDongles(list);
                        const now = list.find((d) => d.instance_id === dongle.instance_id) ?? list[0];
                        setBleStatus(
                          now?.mode === "direct"
                            ? "已切换为直连。让遥控器进入配对模式，再点「扫描蓝牙遥控器」"
                            : `切换没有完成：${msg || "蓝牙棒仍由系统使用"}。可以拔下蓝牙棒重新插上后再试`
                        );
                      } catch (err) {
                        setBleStatus(`切换失败：${String(err)}`);
                      } finally {
                        setBleBusy(false);
                      }
                      return;
                    }
                    setBleBusy(true);
                    setBleStatus("正在通过外接蓝牙棒扫描附近的蓝牙遥控器（请按一下遥控器唤醒）…");
                    try {
                      const found = await scanBleRemotes(5000);
                      setBlePeers(found);
                      setBleStatus(
                        found.length > 0
                          ? `已发现 ${found.length} 个蓝牙设备，点击即可直连`
                          : "没扫到可配对的蓝牙遥控器：请让遥控器进入配对模式（多数是长按配对键或指定组合键）后重试"
                      );
                    } catch (err) {
                      setBleStatus(String(err));
                    } finally {
                      setBleBusy(false);
                    }
                  }}
                >
                  {bleBusy
                    ? "请稍候…"
                    : btDongles.length === 0
                      ? "检测外接蓝牙棒"
                      : dongleNeedsSwitch(btDongles[0].mode)
                        ? "切换为直连"
                        : "扫描蓝牙遥控器"}
                </button>
              </div>
              <div className="rh-card-caption">
                {btDongles.length === 0
                  ? "没检测到外接蓝牙棒。"
                  : `当前蓝牙棒：${btDongles[0].label}，${
                      btDongles[0].mode ? DONGLE_MODE_COPY[btDongles[0].mode].text : "可以扫描蓝牙遥控器"
                    }。`}
              </div>
              {bleStatus && <div className="rh-card-caption">{bleStatus}</div>}
              {blePeers.length > 0 && (
                <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
                  {blePeers.map((peer) => (
                    <button
                      key={peer.address}
                      type="button"
                      className="rh-choice-card"
                      disabled={bleBusy}
                      onClick={async () => {
                        setBleBusy(true);
                        setBleStatus(`正在直连 ${peer.name}…`);
                        try {
                          const bond = await connectBleRemote(
                            peer.address,
                            peer.address_type,
                            peer.name
                          );
                          const dev: DetectedDevice = {
                            id: `ble:${bond.address}`,
                            name: `${bond.name}（蓝牙棒直连）`,
                            transport: "蓝牙",
                            vendor: bond.vendor || 0xf1be,
                            product: bond.product || 1,
                            voice_protocol: bond.voice_protocol ?? null,
                            exclusive_ready: true,
                            needs_takeover: false,
                          };
                          setDevices((prev) => [dev, ...prev.filter((d) => d.id !== dev.id)]);
                          setSelected(dev);
                          setRemoteName(bond.name || "蓝牙遥控器");
                          setBleStatus(
                            bond.voice_protocol
                              ? `已通过外接蓝牙棒直连 ${bond.name}（支持语音通道）`
                              : `已通过外接蓝牙棒直连 ${bond.name}`
                          );
                        } catch (err) {
                          setBleStatus(`直连失败：${String(err)}`);
                        } finally {
                          setBleBusy(false);
                        }
                      }}
                    >
                      <span className="rh-choice-title">{peer.name}</span>
                      <span className="rh-choice-sub">
                        信号 {peer.rssi} dBm{peer.has_hid_uuid ? " · 有按键服务" : ""}
                      </span>
                    </button>
                  ))}
                </div>
              )}
            </div>

            <div className="rh-field-stack">
              <label className="rh-field-label" htmlFor="rh-new-remote-name">
                遥控器名称
              </label>
              <input
                id="rh-new-remote-name"
                className="rh-input"
                type="text"
                value={remoteName}
                onChange={(e) => setRemoteName(e.target.value)}
              />
            </div>

            <UnlistedDevices />

            <div className="rh-modal-footer">
              <button
                type="button"
                className="rh-btn is-sm"
                onClick={() => refreshDetectedDevices(false)}
              >
                重新扫描
              </button>
              <div className="rh-modal-footer-right">
                <button type="button" className="rh-btn" onClick={requestClose}>
                  取消
                </button>
                <button
                  type="button"
                  className="rh-btn is-primary"
                  disabled={!selected}
                  title={selected ? "" : "先在上方选中一只遥控器"}
                  onClick={() => {
                    setProbeConfirmed(false);
                    setStep("probe");
                  }}
                >
                  下一步
                </button>
              </div>
            </div>
          </div>
        ) : step === "probe" && selected ? (
          <div className="rh-card-body">
            <DeviceProbe
              device={selected}
              lastLearnedKey={lastLearnedKey}
              keysDropped={keysDropped}
              onConfirmedChange={setProbeConfirmed}
            />
            <div className="rh-modal-footer">
              <button type="button" className="rh-btn is-sm" onClick={() => setStep("device")}>
                上一步：换设备
              </button>
              <div className="rh-modal-footer-right">
                <button type="button" className="rh-btn" onClick={requestClose}>
                  取消
                </button>
                <button
                  type="button"
                  className="rh-btn is-primary"
                  disabled={!probeConfirmed}
                  title={probeConfirmed ? "" : "先按一下遥控器上的任意键并松开，确认能读到再继续"}
                  onClick={() => setStep("photo")}
                >
                  下一步：照片学键
                </button>
              </div>
            </div>
          </div>
        ) : (
          <div className="rh-card-body">
            <div className="rh-learn-layout">
              <div className="rh-learn-photo">
                <div className="rh-learn-toolbar">
                  <label className="rh-btn is-sm" style={{ cursor: "pointer" }}>
                    {photoBase64 ? "更换照片…" : "选择遥控器照片…"}
                    <input
                      type="file"
                      accept="image/png,image/jpeg,image/webp"
                      style={{ display: "none" }}
                      onChange={handlePhotoUpload}
                    />
                  </label>
                  {photoBase64 && (
                    <button
                      type="button"
                      className={`rh-btn is-sm ${cropMode ? "is-primary" : ""}`}
                      onClick={() => {
                        setCropMode((v) => !v);
                        setCropError("");
                        setPendingRect(null);
                        setVoicePromptStage("none");
                      }}
                    >
                      {cropMode ? "退出四角摆正" : "四角摆正照片"}
                    </button>
                  )}
                  {photoBase64 && !cropMode && (
                    <button
                      type="button"
                      className={`rh-btn is-sm ${voicePromptStage === "mark_voice_pos" ? "is-primary" : ""}`}
                      onClick={() => {
                        setPendingRect(null);
                        setAppendTriggerBtnId(null);
                        setVoicePromptStage((st) => (st === "mark_voice_pos" ? "none" : "mark_voice_pos"));
                      }}
                    >
                      {voicePromptStage === "mark_voice_pos" ? "取消标语音键" : "标出语音键"}
                    </button>
                  )}
                </div>

                <div
                  className="rh-photo-stage is-large"
                  onPointerMove={handleStagePointerMove}
                  onPointerUp={() => setDragCorner(null)}
                  onPointerLeave={() => setDragCorner(null)}
                >
                  <div
                    ref={photoBoxRef}
                    className={`rh-photo-inner ${photoBase64 ? "" : "is-empty"}`}
                    onPointerDown={handlePhotoPointerDown}
                    onPointerMove={handlePhotoPointerMove}
                    onPointerUp={handlePhotoPointerUp}
                  >
                    {photoBase64 ? (
                      <img src={dataUrlFromBase64(photoBase64)} alt="遥控器预览" draggable={false} />
                    ) : (
                      <div className="rh-card-caption" style={{ padding: 24, textAlign: "center" }}>
                        请先选择一张遥控器正面照片
                      </div>
                    )}

                    {!cropMode &&
                      buttons.map((b) => (
                        <div
                          key={b.id}
                          className={`rh-photo-hotspot ${b.role === "voice" ? "is-voice" : ""} ${
                            focusBtnId === b.id ? "is-focus" : ""
                          }`}
                          style={{
                            left: `${b.rect[0] * 100}%`,
                            top: `${b.rect[1] * 100}%`,
                            width: `${b.rect[2] * 100}%`,
                            height: `${b.rect[3] * 100}%`,
                          }}
                        >
                          <span className="rh-photo-hotspot-label">
                            {b.role === "voice" ? `🎤 ${b.name}` : b.name}
                          </span>
                        </div>
                      ))}

                    {!cropMode && (drawRect ?? pendingRect) && (
                      <div
                        className="rh-photo-hotspot is-learning"
                        style={{
                          left: `${(drawRect ?? pendingRect)![0] * 100}%`,
                          top: `${(drawRect ?? pendingRect)![1] * 100}%`,
                          width: `${(drawRect ?? pendingRect)![2] * 100}%`,
                          height: `${(drawRect ?? pendingRect)![3] * 100}%`,
                        }}
                      />
                    )}

                    {cropMode && photoBase64 && (
                      <>
                        <svg className="rh-crop-svg" viewBox="0 0 100 100" preserveAspectRatio="none">
                          <polygon
                            points={corners.map(([x, y]) => `${x * 100},${y * 100}`).join(" ")}
                            fill="rgba(0, 122, 255, 0.14)"
                            stroke="#007aff"
                            strokeWidth="0.7"
                          />
                        </svg>
                        {corners.map(([x, y], idx) => (
                          <div
                            key={idx}
                            className="rh-crop-handle"
                            style={{ left: `${x * 100}%`, top: `${y * 100}%` }}
                            onPointerDown={(e) => {
                              e.stopPropagation();
                              (e.currentTarget as HTMLDivElement).setPointerCapture(e.pointerId);
                              setDragCorner(idx);
                            }}
                          >
                            {idx + 1}
                          </div>
                        ))}
                      </>
                    )}
                  </div>
                </div>
              </div>

              <aside className="rh-learn-panel">
                <div className="rh-learn-step" role="status" aria-live="polite">
                  {!photoBase64 ? (
                    <>
                      <div className="rh-learn-step-title">① 选择遥控器正面照片</div>
                      <div className="rh-card-caption">拍正面、尽量填满画面；歪了可以用「四角摆正照片」拉正。</div>
                    </>
                  ) : cropMode ? (
                    <>
                      <div className="rh-learn-step-title">四角摆正</div>
                      <div className="rh-card-caption" style={{ color: cropError ? "var(--bad)" : undefined }}>
                        {cropError || "拖动 4 个蓝色角点贴合遥控器四角，再点「应用摆正」。"}
                      </div>
                      <div className="rh-learn-step-actions">
                        <button type="button" className="rh-btn is-sm" onClick={() => setCorners(DEFAULT_CORNERS)}>
                          重置角点
                        </button>
                        <button
                          type="button"
                          className="rh-btn is-sm is-primary"
                          disabled={cropBusy}
                          onClick={() => void handleApplyRectify()}
                        >
                          {cropBusy ? "正在摆正…" : "应用摆正"}
                        </button>
                      </div>
                    </>
                  ) : voicePromptStage === "mark_voice_pos" ? (
                    <>
                      <div className="rh-learn-step-title">标出语音键</div>
                      <div className="rh-card-caption">
                        在照片上点一下语音键的位置即可，<strong>不需要按手里的语音键</strong>。
                      </div>
                      <div className="rh-learn-step-actions">
                        <button
                          type="button"
                          className="rh-btn is-sm is-quiet"
                          onClick={() => setVoicePromptStage("no_voice_next")}
                        >
                          没有语音键
                        </button>
                      </div>
                    </>
                  ) : appendTriggerBtnId ? (
                    <>
                      <div className="rh-learn-step-title">
                        补录「{buttons.find((b) => b.id === appendTriggerBtnId)?.name ?? "当前按键"}」的第二个键码
                      </div>
                      <div className="rh-card-caption">
                        用另一种连接方式（蓝牙 / USB）按一下同一颗实体键。
                      </div>
                      <div className="rh-learn-step-actions">
                        <button type="button" className="rh-btn is-sm is-quiet" onClick={() => setAppendTriggerBtnId(null)}>
                          取消补录
                        </button>
                      </div>
                    </>
                  ) : pendingRect ? (
                    <>
                      <div className="rh-learn-step-title is-active">② 按一下遥控器上的这颗键</div>
                      <div className="rh-card-caption">
                        按下就会自动识别：方向键、确定、返回、数字键会自动命名并归区；其他键可在下方改名。
                      </div>
                      <details className="rh-learn-manual">
                        <summary>手动命名或指定区位</summary>
                        <input
                          className="rh-input is-sm"
                          type="text"
                          placeholder="留空则按键码自动命名"
                          value={pendingName}
                          onChange={(e) => setPendingName(e.target.value)}
                        />
                        <RolePicker value={pendingRole} onChange={setPendingRole} />
                      </details>
                      <div className="rh-learn-step-actions">
                        <button type="button" className="rh-btn is-sm" onClick={handleManualAdd}>
                          暂不按键，先占位
                        </button>
                        <button type="button" className="rh-btn is-sm is-quiet" onClick={() => setPendingRect(null)}>
                          取消这个位置
                        </button>
                      </div>
                    </>
                  ) : (
                    <>
                      <div className="rh-learn-step-title">① 在照片上点出下一颗键的位置</div>
                      <div className="rh-card-caption">
                        点击处会画一个圆；按住拖动可以调整圆的大小。
                      </div>
                    </>
                  )}
                  {learnFeedback && !cropMode && (
                    <div className={`rh-learn-feedback ${learnFeedback.tone === "warn" ? "is-warn" : ""}`}>
                      {learnFeedback.text}
                    </div>
                  )}
                </div>

                <div className="rh-learn-list">
                  <div className="rh-field-label">已学 {buttons.length} 颗按键</div>
                  {buttons.length === 0 && (
                    <div className="rh-card-caption">还没有学习按键。</div>
                  )}
                  {ZONE_ORDER.map((zone) => {
                    const inZone = buttons.filter((b) => zoneForRole(b.role) === zone);
                    if (inZone.length === 0) return null;
                    return (
                      <div key={zone} className="rh-learn-zone">
                        <div className="rh-learn-zone-title">
                          {zone} · {inZone.length}
                        </div>
                        {inZone.map((b) => {
                          const extraCount = b.extra_triggers?.length ?? 0;
                          return (
                            <div
                              key={b.id}
                              className={`rh-learn-row ${focusBtnId === b.id ? "is-focus" : ""}`}
                              onMouseEnter={() => setFocusBtnId(b.id)}
                              onMouseLeave={() => setFocusBtnId(null)}
                            >
                              <input
                                className="rh-input is-sm rh-learn-row-name"
                                type="text"
                                aria-label="按键名称"
                                value={b.name}
                                onChange={(e) => {
                                  const name = e.target.value;
                                  setButtons((prev) => prev.map((it) => (it.id === b.id ? { ...it, name } : it)));
                                }}
                              />
                              <RolePicker
                                value={b.role ?? ""}
                                onChange={(role) =>
                                  setButtons((prev) =>
                                    bindProtocolVoiceTrigger(assignRoleUnique(prev, b.id, role), isReceiver0416)
                                  )
                                }
                              />
                              <span className="rh-learn-row-code" title={b.trigger || "未绑定实体键"}>
                                {b.trigger ? (extraCount > 0 ? `+${extraCount}` : "✓") : "占位"}
                              </span>
                              <button
                                type="button"
                                className="rh-chip-mini-btn"
                                title="补录第二个键码（同一颗键的 USB + 蓝牙）"
                                onClick={() => {
                                  setPendingRect(null);
                                  setAppendTriggerBtnId(appendTriggerBtnId === b.id ? null : b.id);
                                }}
                              >
                                副码
                              </button>
                              <button
                                type="button"
                                className="rh-chip-mini-btn is-del"
                                title="删除此按键"
                                onClick={() => {
                                  if (appendTriggerBtnId === b.id) setAppendTriggerBtnId(null);
                                  setButtons((prev) => prev.filter((item) => item.id !== b.id));
                                }}
                              >
                                ×
                              </button>
                            </div>
                          );
                        })}
                      </div>
                    );
                  })}
                </div>

                {isEditing && devices.length > 0 && (
                  <div className="rh-field-stack">
                    <span className="rh-field-label">连接方式（可同时勾选 USB 与蓝牙）</span>
                    <div style={{ display: "flex", flexWrap: "wrap", gap: 6 }}>
                      {devices.map((dev) => {
                        const tr = dev.transport === "蓝牙" ? "蓝牙" : "USB";
                        const linked = connections.some(
                          (c) => c.vendor === dev.vendor && c.product === dev.product && c.transport === tr
                        );
                        return (
                          <button
                            key={dev.id}
                            type="button"
                            className={`rh-chip ${linked ? "is-active" : ""}`}
                            onClick={() => handleToggleExtraConnection(dev)}
                          >
                            {linked ? "✓ " : "+ "}
                            {dev.name}（{dev.transport}）
                          </button>
                        );
                      })}
                    </div>
                  </div>
                )}
              </aside>
            </div>

            {saveError && (
              <div className="rh-card-caption" style={{ color: "var(--bad)" }} role="alert">
                {saveError}
              </div>
            )}

            <div className="rh-modal-footer">
              {!isEditing ? (
                <button
                  type="button"
                  className="rh-btn is-sm"
                  onClick={() => {
                    setProbeConfirmed(false);
                    setStep("probe");
                  }}
                >
                  上一步：测通信
                </button>
              ) : (
                <span className="rh-card-caption">当前共 {buttons.length} 颗按键</span>
              )}
              <div className="rh-modal-footer-right">
                <button type="button" className="rh-btn" onClick={requestClose}>
                  取消
                </button>
                <button
                  type="button"
                  className="rh-btn is-primary"
                  disabled={saving}
                  onClick={() => void handleFinish()}
                >
                  {saving
                    ? "正在保存…"
                    : isEditing
                      ? "保存修改"
                      : `完成创建（已录入 ${buttons.length} 键）`}
                </button>
              </div>
            </div>
          </div>
        )}
      </div>

      {confirmDiscard && (
        <div className="rh-nested-dialog-backdrop" role="alertdialog" aria-modal="true" aria-label="放弃未保存的改动">
          <div ref={nestedDialogRef} tabIndex={-1} className="rh-nested-dialog-card">
            <h4 className="rh-nested-dialog-title">放弃未保存的改动？</h4>
            <p className="rh-nested-dialog-body">
              {isEditing
                ? "补录的按键或照片还没有保存，关闭后这些改动会丢失。"
                : "已学的按键和照片还没有保存，关闭后这只遥控器不会被添加，需要从头再学。"}
            </p>
            <div className="rh-nested-dialog-actions">
              <button
                type="button"
                className="rh-btn is-danger"
                onClick={() => {
                  setConfirmDiscard(false);
                  onClose();
                }}
              >
                放弃并关闭
              </button>
              <button type="button" className="rh-btn is-primary" onClick={() => setConfirmDiscard(false)}>
                继续编辑
              </button>
            </div>
          </div>
        </div>
      )}

      {voicePromptStage === "ask_has_voice" && (
        <div className="rh-nested-dialog-backdrop" role="alertdialog" aria-modal="true" aria-label="确认是否有语音键">
          <div ref={nestedDialogRef} tabIndex={-1} className="rh-nested-dialog-card">
            <h4 className="rh-nested-dialog-title">这只遥控器上有语音键吗？</h4>
            <p className="rh-nested-dialog-body">
              {"• 有语音键：只需先在照片上点一下标出语音键的位置（不需要按手里的语音键），避免误触发脱离添加流程。\n• 没有语音键：直接开始录入其他按键。"}
            </p>
            <div className="rh-nested-dialog-actions">
              <button
                type="button"
                className="rh-btn"
                onClick={() => setVoicePromptStage("no_voice_next")}
              >
                没有语音键
              </button>
              <button
                type="button"
                className="rh-btn is-primary"
                onClick={() => setVoicePromptStage("mark_voice_pos")}
              >
                有语音键，先标位置
              </button>
            </div>
          </div>
        </div>
      )}

      {voicePromptStage === "voice_marked_next" && (
        <div className="rh-nested-dialog-backdrop" role="alertdialog" aria-modal="true" aria-label="已标定语音键位置">
          <div ref={nestedDialogRef} tabIndex={-1} className="rh-nested-dialog-card">
            <h4 className="rh-nested-dialog-title">已标定语音键位置</h4>
            <p className="rh-nested-dialog-body">
              {"语音键位置已记录，无需按手里遥控器的语音键。\n如需启用语音输入功能，完成添加后请前往左侧「语音设置」页面进行配置。\n\n下一步请绑定其他普通按键：先在照片上点击按键位置，再按一下手里遥控器对应的实体键即可。"}
            </p>
            <div className="rh-nested-dialog-actions">
              <button
                type="button"
                className="rh-btn is-primary"
                onClick={() => setVoicePromptStage("none")}
              >
                继续，开始录入其他按键
              </button>
            </div>
          </div>
        </div>
      )}

      {voicePromptStage === "no_voice_next" && (
        <div className="rh-nested-dialog-backdrop" role="alertdialog" aria-modal="true" aria-label="开始录入按键">
          <div ref={nestedDialogRef} tabIndex={-1} className="rh-nested-dialog-card">
            <h4 className="rh-nested-dialog-title">开始录入遥控器按键</h4>
            <p className="rh-nested-dialog-body">
              {"接下来请逐个绑定遥控器按键：\n1. 先在照片上点击要录入的按键位置；\n2. 再按一下手里遥控器上对应的实体按键，即可完成该键录入。"}
            </p>
            <div className="rh-nested-dialog-actions">
              <button
                type="button"
                className="rh-btn is-primary"
                onClick={() => setVoicePromptStage("none")}
              >
                继续，开始录入
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
