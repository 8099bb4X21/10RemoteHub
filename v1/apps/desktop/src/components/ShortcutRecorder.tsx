/**
 * Tactile, unmistakable keyboard shortcut recorder shared by Mapping Inspector & Voice Settings:
 * - Uses physical `event.code` first so macOS Option-combos (`Option+A` -> `KeyA`, not `å`),
 *   Shift-combos, and active Chinese IME never break recording.
 * - Supports both single modifiers (committed on release if no main key was pressed) AND full
 *   modifier+main combos (committed immediately on main key press) without racing on keydown.
 * - Shows live held keycaps with Left/Right modifier detection, unmistakable green "录制成功"
 *   confirmation (even when re-recording the same key), and explicit warnings for unsupported keys.
 */

import { useEffect, useRef, useState } from "react";
import { isMacPlatform, isWinPlatform } from "../presentation";

export type ModifierToken = "ctrl" | "alt" | "shift" | "cmd";
export type KeySide = "left" | "right" | "";

export interface KeyEventLike {
  code?: string;
  key: string;
  location?: number;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
}

export type ParsedKeyResult =
  | {
      kind: "modifier";
      token: ModifierToken;
      side: KeySide;
      heldModifiers: ModifierToken[];
    }
  | {
      kind: "chord";
      keys: string[];
      lastSide: KeySide;
    }
  | {
      kind: "unsupported";
      reason: string;
    };

const CODE_TO_TOKEN: Record<string, string> = {
  Space: "space",
  Enter: "enter",
  NumpadEnter: "enter",
  Escape: "esc",
  Tab: "tab",
  Backspace: "backspace",
  Delete: "delete",
  Insert: "insert",
  Home: "home",
  End: "end",
  PageUp: "pageup",
  PageDown: "pagedown",
  ArrowUp: "up",
  ArrowDown: "down",
  ArrowLeft: "left",
  ArrowRight: "right",
  PrintScreen: "print_screen",
  ContextMenu: "menu",
  Minus: "-",
  Equal: "=",
  BracketLeft: "[",
  BracketRight: "]",
  Backslash: "\\",
  Semicolon: ";",
  Quote: "'",
  Comma: ",",
  Period: ".",
  Slash: "/",
  Backquote: "`",
};

const KEY_FALLBACK_MAP: Record<string, string> = {
  " ": "space",
  enter: "enter",
  escape: "esc",
  tab: "tab",
  backspace: "backspace",
  delete: "delete",
  insert: "insert",
  home: "home",
  end: "end",
  pageup: "pageup",
  pagedown: "pagedown",
  arrowup: "up",
  arrowdown: "down",
  arrowleft: "left",
  arrowright: "right",
  printscreen: "print_screen",
  contextmenu: "menu",
};

const MOD_ORDER: readonly ModifierToken[] = ["ctrl", "alt", "shift", "cmd"];

function collectModifiers(e: KeyEventLike): ModifierToken[] {
  const mods: ModifierToken[] = [];
  if (e.ctrlKey) mods.push("ctrl");
  if (e.altKey) mods.push("alt");
  if (e.shiftKey) mods.push("shift");
  if (e.metaKey) mods.push("cmd");
  return mods;
}

function detectSide(code: string | undefined, location: number | undefined): KeySide {
  if (code?.endsWith("Left") || location === 1) return "left";
  if (code?.endsWith("Right") || location === 2) return "right";
  return "";
}

function modifierFromCodeOrKey(code: string | undefined, rawKey: string): ModifierToken | null {
  if (code === "ControlLeft" || code === "ControlRight" || rawKey === "control") return "ctrl";
  if (code === "AltLeft" || code === "AltRight" || rawKey === "alt") return "alt";
  if (code === "ShiftLeft" || code === "ShiftRight" || rawKey === "shift") return "shift";
  if (code === "MetaLeft" || code === "MetaRight" || rawKey === "meta") return "cmd";
  return null;
}

function mainTokenFromEvent(code: string | undefined, rawKey: string): string | null {
  if (code) {
    if (CODE_TO_TOKEN[code]) return CODE_TO_TOKEN[code];
    if (/^Key[A-Z]$/.test(code)) return code.slice(3).toLowerCase();
    if (/^Digit[0-9]$/.test(code)) return code.slice(5);
    if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) return code.toLowerCase();
  }
  if (KEY_FALLBACK_MAP[rawKey]) return KEY_FALLBACK_MAP[rawKey];
  if (/^f([1-9]|1[0-9]|2[0-4])$/.test(rawKey)) return rawKey;
  if (
    rawKey.length === 1 &&
    /^[a-z0-9\-=[\]\\;',./`]$/.test(rawKey)
  ) {
    return rawKey;
  }
  return null;
}

export function parseShortcutKeyEvent(e: KeyEventLike, platform: string): ParsedKeyResult {
  const rawKey = (e.key || "").toLowerCase();
  const code = e.code || "";
  const isMac = isMacPlatform(platform);

  const modToken = modifierFromCodeOrKey(code, rawKey);
  if (modToken) {
    const held = collectModifiers(e);
    if (!held.includes(modToken)) held.push(modToken);
    const ordered = MOD_ORDER.filter((m) => held.includes(m));
    return {
      kind: "modifier",
      token: modToken,
      side: detectSide(code, e.location),
      heldModifiers: ordered,
    };
  }

  if (
    code === "CapsLock" ||
    rawKey === "capslock" ||
    code === "Fn" ||
    rawKey === "fn" ||
    rawKey === "fnlock"
  ) {
    return {
      kind: "unsupported",
      reason: isMac
        ? "系统不支持录制「大写锁定 / Fn 键」，请改按 Option / Control / F 键或其他组合键。"
        : "系统不支持录制「大写锁定 / Fn 键」，请改按 Alt / Ctrl / F 键或其他组合键。",
    };
  }

  const main = mainTokenFromEvent(code, rawKey);
  if (!main) {
    const label = e.key && e.key !== "Unidentified" && e.key !== "Process" ? `「${e.key}」` : "该按键";
    return {
      kind: "unsupported",
      reason: `暂不支持录制${label}，请改按字母、数字、方向键、F1–F20 或修饰键组合。`,
    };
  }

  if (isMac && (main === "print_screen" || /^f2[1-4]$/.test(main))) {
    return {
      kind: "unsupported",
      reason: "macOS 不支持这个按键，请改按 F1–F20 或其他按键。",
    };
  }

  const mods = collectModifiers(e);
  const orderedMods = MOD_ORDER.filter((m) => mods.includes(m));
  return {
    kind: "chord",
    keys: [...orderedMods, main],
    lastSide: detectSide(code, e.location),
  };
}

/** Right-hand variants of the modifiers (`ralt` = right Option/Alt) sent with their own key code. */
const RIGHT_MODIFIERS: Record<string, ModifierToken> = {
  rctrl: "ctrl",
  ralt: "alt",
  rshift: "shift",
  rcmd: "cmd",
};

/**
 * Keys stored for a modifier-only recording: a single modifier pressed on the right side keeps
 * that side (`ralt`), since some input methods only listen to e.g. right Option.
 */
export function modifierOnlyKeys(mods: ModifierToken[], side: KeySide): string[] {
  if (mods.length === 1 && side === "right") return [`r${mods[0]}`];
  return [...mods];
}

export function formatKeycapToken(token: string, platform: string, side: KeySide = ""): string {
  if (RIGHT_MODIFIERS[token]) return formatKeycapToken(RIGHT_MODIFIERS[token], platform, "right");
  const isMac = isMacPlatform(platform);
  const sidePrefix = side === "left" ? "左 " : side === "right" ? "右 " : "";
  switch (token) {
    case "ctrl":
      return isMac ? `${sidePrefix}⌃ Control` : `${sidePrefix}Ctrl`;
    case "alt":
      return isMac ? `${sidePrefix}⌥ Option` : `${sidePrefix}Alt`;
    case "shift":
      return isMac ? `${sidePrefix}⇧ Shift` : `${sidePrefix}Shift`;
    case "cmd":
      return isMac ? `${sidePrefix}⌘ Command` : `${sidePrefix}Win`;
    case "space":
      return "空格 Space";
    case "enter":
      return isMac ? "↩ 回车" : "Enter";
    case "esc":
      return "Esc";
    case "tab":
      return "Tab";
    case "backspace":
      return isMac ? "⌫ 退格" : "Backspace";
    case "delete":
      return "Delete";
    case "insert":
      return "Insert";
    case "home":
      return "Home";
    case "end":
      return "End";
    case "pageup":
      return "PgUp";
    case "pagedown":
      return "PgDn";
    case "up":
      return "↑";
    case "down":
      return "↓";
    case "left":
      return "←";
    case "right":
      return "→";
    case "print_screen":
      return "PrtSc";
    case "menu":
      return "Menu";
    default:
      return token.toUpperCase();
  }
}

export function formatChordReadable(keys: string[], platform: string): string {
  if (!keys.length) return "未设置";
  return keys.map((k) => formatKeycapToken(k, platform)).join(" + ");
}

interface ShortcutRecorderProps {
  keys: string[];
  platform: string;
  allowModifierOnly: boolean;
  disabled?: boolean;
  compact?: boolean;
  ariaLabel?: string;
  onRecorded: (keys: string[], detailMessage: string) => void;
}

export function ShortcutRecorder({
  keys,
  platform,
  allowModifierOnly,
  disabled = false,
  compact = false,
  ariaLabel = "录制快捷键",
  onRecorded,
}: ShortcutRecorderProps) {
  const [recording, setRecording] = useState(false);
  const [liveMods, setLiveMods] = useState<ModifierToken[]>([]);
  const [liveSide, setLiveSide] = useState<KeySide>("");
  const [feedback, setFeedback] = useState<{
    kind: "ok" | "warn";
    text: string;
    seq: number;
  } | null>(null);

  const pendingModsRef = useRef<ModifierToken[]>([]);
  const pendingSideRef = useRef<KeySide>("");
  const committedInSessionRef = useRef(false);
  const seqRef = useRef(0);
  const boxRef = useRef<HTMLDivElement | null>(null);

  const stopRecording = () => {
    setRecording(false);
    setLiveMods([]);
    setLiveSide("");
    pendingModsRef.current = [];
    pendingSideRef.current = "";
    committedInSessionRef.current = false;
  };

  useEffect(() => {
    if (!recording) return;

    const commit = (recorded: string[], side: KeySide, isModOnly: boolean) => {
      committedInSessionRef.current = true;
      const readable = formatChordReadable(recorded, platform);
      let note = `已录制：${readable}`;
      if (isModOnly && recorded.length === 1 && side === "left") {
        note = `已录制：${formatKeycapToken(recorded[0], platform, side)}`;
      }
      seqRef.current += 1;
      setFeedback({ kind: "ok", text: note, seq: seqRef.current });
      stopRecording();
      onRecorded(recorded, note);
    };

    const onKeyDown = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      e.stopImmediatePropagation();
      if (e.repeat) return;

      const parsed = parseShortcutKeyEvent(e, platform);
      if (parsed.kind === "unsupported") {
        seqRef.current += 1;
        setFeedback({ kind: "warn", text: parsed.reason, seq: seqRef.current });
        return;
      }

      if (parsed.kind === "modifier") {
        pendingModsRef.current = parsed.heldModifiers;
        pendingSideRef.current = parsed.side;
        setLiveMods(parsed.heldModifiers);
        setLiveSide(parsed.side);
        return;
      }

      commit(parsed.keys, parsed.lastSide, false);
    };

    const onKeyUp = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      e.stopImmediatePropagation();
      if (committedInSessionRef.current) return;
      if (pendingModsRef.current.length === 0) return;

      if (allowModifierOnly) {
        commit(
          modifierOnlyKeys(pendingModsRef.current, pendingSideRef.current),
          pendingSideRef.current,
          true
        );
      } else {
        const remaining = collectModifiers(e);
        pendingModsRef.current = MOD_ORDER.filter((m) => remaining.includes(m));
        setLiveMods(pendingModsRef.current);
        if (pendingModsRef.current.length === 0) {
          seqRef.current += 1;
          setFeedback({
            kind: "warn",
            text: "此位置需要包含一个主键（如字母、数字、方向键或 F1–F20），不能单独录制修饰键。",
            seq: seqRef.current,
          });
        }
      }
    };

    const onPointerDown = (e: MouseEvent) => {
      if (boxRef.current && !boxRef.current.contains(e.target as Node)) {
        stopRecording();
      }
    };

    const onBlur = () => {
      stopRecording();
    };

    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("keyup", onKeyUp, true);
    window.addEventListener("mousedown", onPointerDown, true);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("keyup", onKeyUp, true);
      window.removeEventListener("mousedown", onPointerDown, true);
      window.removeEventListener("blur", onBlur);
    };
  }, [recording, allowModifierOnly, platform, onRecorded]);

  const displayTokens = recording && liveMods.length > 0 ? liveMods : keys;

  return (
    <div ref={boxRef} className={`rh-sr-wrap ${compact ? "is-compact" : ""}`}>
      <div
        className={`rh-sr-box ${recording ? "is-recording" : ""} ${disabled ? "is-disabled" : ""}`}
        role="group"
        aria-label={ariaLabel}
      >
        <div className="rh-sr-caps">
          {recording && liveMods.length === 0 ? (
            <span className="rh-sr-prompt">
              {allowModifierOnly
                ? "请直接按下任意单键、修饰键或组合键…"
                : "请直接按下快捷键或组合键…"}
            </span>
          ) : displayTokens.length > 0 ? (
            displayTokens.map((tok, idx) => {
              const showSide =
                recording && displayTokens.length === 1 ? liveSide : "";
              return (
                <span key={`${tok}-${idx}`} className="rh-sr-cap-item">
                  {idx > 0 && <span className="rh-sr-plus">+</span>}
                  <kbd className={`rh-kbd ${recording ? "is-live" : ""}`}>
                    {formatKeycapToken(tok, platform, showSide)}
                  </kbd>
                </span>
              );
            })
          ) : (
            <span className="rh-sr-placeholder">未设置快捷键</span>
          )}
        </div>

        <div className="rh-sr-actions">
          {recording ? (
            <button
              type="button"
              className="rh-btn is-sm is-quiet"
              onClick={stopRecording}
            >
              取消
            </button>
          ) : (
            <button
              type="button"
              className="rh-btn is-sm"
              disabled={disabled}
              onClick={() => {
                setFeedback(null);
                setLiveMods([]);
                setLiveSide("");
                pendingModsRef.current = [];
                pendingSideRef.current = "";
                committedInSessionRef.current = false;
                setRecording(true);
              }}
            >
              {keys.length > 0 ? "重新录制" : "点击录制"}
            </button>
          )}
        </div>
      </div>

      {recording && liveMods.length > 0 && (
        <div className="rh-sr-live-hint">
          {allowModifierOnly
            ? `已按住「${liveMods
                .map((m, i) => formatKeycapToken(m, platform, i === 0 ? liveSide : ""))
                .join(" + ")}」· 继续按其他键可组成组合键，直接松开即保存`
            : "继续按一个主键（字母 / 数字 / 方向键 / F 键）即可完成录制"}
        </div>
      )}

      {recording && (
        <div className="rh-sr-live-hint">
          {isWinPlatform(platform)
            ? allowModifierOnly
              ? "Esc 可正常录制，取消请点右侧按钮。系统保留的快捷键可能先由 Windows 执行，请换用语音软件支持的其他键。"
              : "Esc 可正常录制，取消请点右侧按钮。Win+L 等系统快捷键请直接选下方「系统 → 锁屏」等现成动作。"
            : isMacPlatform(platform)
              ? allowModifierOnly
                ? "Esc 可正常录制，取消请点右侧按钮。系统保留的快捷键可能先由 macOS 执行，请换用语音软件支持的其他键。"
                : "Esc 可正常录制，取消请点右侧按钮。⌘Tab、⌘Space、⌃⌘Q 等系统快捷键请优先选下方现成动作。"
              : "Esc 可正常录制，取消请点右侧按钮。系统已占用的快捷键可能先由系统执行，请优先选择现成动作。"}
        </div>
      )}

      {!recording && feedback && (
        <div
          key={feedback.seq}
          className={`rh-sr-feedback ${feedback.kind === "ok" ? "is-ok" : "is-warn"}`}
          role="status"
          aria-live="polite"
        >
          <span>{feedback.kind === "ok" ? "✓" : "!"}</span>
          <span>{feedback.text}</span>
        </div>
      )}
    </div>
  );
}
