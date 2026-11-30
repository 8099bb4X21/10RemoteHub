/**
 * Nine-key input key registration — ported from v0.3.1 `nine_key.py` / `nine_key_editor.py`.
 *
 * Slots are stored in the nine_key action as `spec.bindings` (slot → button id) and shared by
 * every nine_key action of the remote. They only apply while the nine-key overlay is open — the
 * keys keep their normal actions otherwise — so any learned key may fill any slot, and keys'
 * own roles are never changed. All 16 slots are required: without `#` the overlay cannot switch
 * 拼音 / ABC / 数字 and without 返回 it cannot delete or exit.
 */
import { resolveButtonRole } from "./keyRoles";
import type { ButtonData } from "./types";

export type NineKeySlot =
  | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"
  | "symbols" | "0" | "mode" | "left" | "confirm" | "right" | "back";

export const KEYPAD_ROWS: NineKeySlot[][] = [
  ["1", "2", "3"],
  ["4", "5", "6"],
  ["7", "8", "9"],
  ["symbols", "0", "mode"],
];
export const CONTROL_ROW: NineKeySlot[] = ["left", "confirm", "right"];
export const OPTIONAL_SLOTS: NineKeySlot[] = [];
export const ALL_SLOTS: NineKeySlot[] = [...KEYPAD_ROWS.flat(), ...CONTROL_ROW, "back"];
export const REQUIRED_SLOTS: NineKeySlot[] = ALL_SLOTS.filter((s) => !OPTIONAL_SLOTS.includes(s));

/** Short name used in prompts (「请点『左』键」). */
export const SLOT_KEY_NAMES: Record<NineKeySlot, string> = {
  ...(Object.fromEntries("0123456789".split("").map((d) => [d, d])) as Record<string, string>),
  symbols: "*",
  mode: "#",
  left: "左",
  right: "右",
  confirm: "确定",
  back: "返回",
} as Record<NineKeySlot, string>;

/** Slot label with its function in the overlay. */
export const SLOT_LABELS: Record<NineKeySlot, string> = {
  ...(Object.fromEntries("0123456789".split("").map((d) => [d, d])) as Record<string, string>),
  symbols: "* 标点",
  mode: "# 切换",
  left: "左选词",
  confirm: "确定上屏",
  right: "右选词",
  back: "退格 / 退出",
} as Record<NineKeySlot, string>;

const ROLE_TO_SLOT: Record<string, NineKeySlot> = {
  ...(Object.fromEntries("0123456789".split("").map((d) => [d, d])) as Record<string, NineKeySlot>),
  star: "symbols",
  hash: "mode",
  left: "left",
  right: "right",
  ok: "confirm",
  back: "back",
};
export type NineKeyBindings = Partial<Record<NineKeySlot, string>>;

/** Learned keys that can be registered (have a physical trigger, are not the voice key). */
export function usableButtons(buttons: ButtonData[]): ButtonData[] {
  return buttons.filter((b) => b.trigger && b.role !== "voice");
}

/** Auto-identified bindings from each key's role / standard HID code. */
export function defaultBindings(buttons: ButtonData[]): NineKeyBindings {
  const out: NineKeyBindings = {};
  for (const b of usableButtons(buttons)) {
    const slot = ROLE_TO_SLOT[resolveButtonRole(b)];
    if (slot && !out[slot]) out[slot] = b.id;
  }
  return out;
}

/** Saved bindings (still pointing at existing keys) layered over the auto-identified ones. */
export function initialBindings(buttons: ButtonData[], saved: unknown): NineKeyBindings {
  const ids = new Set(usableButtons(buttons).map((b) => b.id));
  const result: NineKeyBindings = { ...defaultBindings(buttons) };
  const savedMap =
    saved && typeof saved === "object" ? ((saved as { bindings?: unknown }).bindings ?? null) : null;
  if (savedMap && typeof savedMap === "object") {
    for (const [slot, id] of Object.entries(savedMap as Record<string, unknown>)) {
      if ((ALL_SLOTS as string[]).includes(slot) && typeof id === "string" && ids.has(id)) {
        // A saved binding wins; drop any auto slot that pointed at the same key.
        for (const [s, other] of Object.entries(result)) if (other === id) delete result[s as NineKeySlot];
        result[slot as NineKeySlot] = id;
      }
    }
  }
  return result;
}

export function missingSlots(bindings: NineKeyBindings, slots: NineKeySlot[] = REQUIRED_SLOTS) {
  return slots.filter((s) => !bindings[s]);
}

/** Bind `slot` to `id`; refuse when the key already holds another slot. */
export function bindSlot(
  bindings: NineKeyBindings,
  slot: NineKeySlot,
  id: string
): { bindings: NineKeyBindings; conflict?: NineKeySlot } {
  const conflict = (Object.entries(bindings) as [NineKeySlot, string][]).find(
    ([s, other]) => other === id && s !== slot
  )?.[0];
  if (conflict) return { bindings, conflict };
  return { bindings: { ...bindings, [slot]: id } };
}

/** Set `bindings` on every nine_key action of these buttons (all gestures). */
export function shareBindings(buttons: ButtonData[], bindings: NineKeyBindings): ButtonData[] {
  const apply = (a: ButtonData["action"]) =>
    a.kind === "nine_key" ? { ...a, spec: { ...(a.spec ?? {}), bindings } } : a;
  return buttons.map((b) => ({
    ...b,
    action: apply(b.action),
    double_action: apply(b.double_action),
    long_action: apply(b.long_action),
  }));
}

/** Inspector status line for a nine_key action (v0.3.1 _nine_key_page texts). */
export function nineKeyStatus(buttons: ButtonData[], saved: unknown): string {
  const usable = usableButtons(buttons).length;
  if (usable < REQUIRED_SLOTS.length) {
    return `这只遥控器当前只学了 ${usable} 个键，九键输入需要 ${REQUIRED_SLOTS.length} 个键位（0–9、*、#、左/确定/右、返回，可以用任意已学的键来指定）。请先「补录按键」。`;
  }
  const bindings = initialBindings(buttons, saved);
  const missing = missingSlots(bindings);
  const hasSaved = Boolean(saved && typeof saved === "object" && (saved as { bindings?: unknown }).bindings);
  if (missing.length === 0) {
    return hasSaved
      ? "九键键位已登记，可点下方按钮调整。"
      : "已自动识别全部九键键位，请点下方按钮确认一次。";
  }
  return `已自动识别 ${REQUIRED_SLOTS.length - missing.length} 个键位，点下方按钮补选缺少的 ${missing.length} 个键（${missing
    .map((s) => SLOT_KEY_NAMES[s])
    .join("、")}）。`;
}
