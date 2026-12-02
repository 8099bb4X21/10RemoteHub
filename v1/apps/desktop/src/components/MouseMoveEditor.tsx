/**
 * Mouse Move Mode key registration panel: mirrors `NineKeyEditor` with an intuitive cross D-pad
 * layout. Enforces that the opener button cannot be assigned to any of the 5 control slots.
 */
import { useEffect, useMemo, useState } from "react";
import {
  MOUSE_MOVE_OPTIONAL_SLOTS,
  MOUSE_MOVE_REQUIRED_SLOTS,
  MOUSE_MOVE_SLOT_LABELS,
  MOUSE_MOVE_SLOT_NAMES,
  type MouseMoveBindings,
  type MouseMoveSlot,
  bindMouseMoveSlot,
  defaultMouseMoveBindings,
  missingMouseMoveSlots,
  usableMouseMoveButtons,
} from "../mouseMove";
import type { ButtonData } from "../types";

export function MouseMoveEditor({
  buttons,
  openerId,
  openerName,
  initial,
  pick,
  onSave,
  onCancel,
}: {
  buttons: ButtonData[];
  openerId: string;
  openerName: string;
  initial: MouseMoveBindings;
  /** Latest key clicked on the remote photo (seq increments per click). */
  pick: { id: string; seq: number } | null;
  onSave: (bindings: MouseMoveBindings) => void;
  onCancel: () => void;
}) {
  const defaults = useMemo(() => defaultMouseMoveBindings(buttons, openerId), [buttons, openerId]);
  const usableIds = useMemo(
    () => new Set(usableMouseMoveButtons(buttons).map((b) => b.id)),
    [buttons]
  );
  const nameOf = (id?: string) => buttons.find((b) => b.id === id)?.name ?? "";
  const [bindings, setBindings] = useState<MouseMoveBindings>(initial);
  const firstMissing = (b: MouseMoveBindings): MouseMoveSlot | "" =>
    missingMouseMoveSlots(b)[0] ?? "";
  const [selected, setSelected] = useState<MouseMoveSlot | "">(() => firstMissing(initial));
  const [message, setMessage] = useState("");
  const [consumed, setConsumed] = useState(pick?.seq ?? 0);

  useEffect(() => {
    if (!pick || pick.seq === consumed) return;
    setConsumed(pick.seq);
    if (!selected) {
      setMessage("先在右侧点选一个要修改的键位，再点左侧遥控器图上的对应键。");
      return;
    }
    if (!usableIds.has(pick.id)) {
      setMessage("图上的这个键还没学到实体键码（或是语音键），不能用于鼠标移动控制。");
      return;
    }
    const { bindings: next, conflict, isOpener } = bindMouseMoveSlot(
      bindings,
      selected,
      pick.id,
      openerId
    );
    if (isOpener) {
      if (selected === "back") {
        setMessage(
          `「${openerName || "触发键"}」本身已支持再按退出鼠标移动模式；返回退出键请点其他按键或留空。`
        );
      } else {
        setMessage(
          `「${openerName || "触发键"}」是进入鼠标移动模式的触发键，不能同时指定为「${MOUSE_MOVE_SLOT_NAMES[selected]}」，否则进入后将无法退出。请点其他按键。`
        );
      }
      return;
    }
    if (conflict) {
      setMessage(
        `「${nameOf(pick.id)}」已指定为「${MOUSE_MOVE_SLOT_NAMES[conflict]}」。请在左侧图上另选「${MOUSE_MOVE_SLOT_NAMES[selected]}」键。`
      );
      return;
    }
    const replacing = Boolean(bindings[selected]);
    setBindings(next);
    setMessage("");
    setSelected(replacing ? "" : firstMissing(next));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pick]);

  const missing = missingMouseMoveSlots(bindings);
  const done = MOUSE_MOVE_REQUIRED_SLOTS.length - missing.length;
  const prompt =
    message ||
    (selected
      ? `请在左侧遥控器图上点「${MOUSE_MOVE_SLOT_NAMES[selected]}」键（不能选触发键「${openerName || "当前键"}」）。`
      : missing.length === 0
        ? "5 个必选控制键都已就绪。核对无误后点「保存键位」；要调整某个键位，先点它再点左侧图上的键。"
        : "选择要修改的键位，再点左侧遥控器图上的对应键。");

  const slotButton = (slot: MouseMoveSlot) => {
    const bound = bindings[slot];
    const optional = MOUSE_MOVE_OPTIONAL_SLOTS.includes(slot);
    const status = bound ? nameOf(bound) || "已指定" : optional ? "可选 · 自动识别" : "待指定";
    return (
      <button
        key={slot}
        type="button"
        className={`rh-ninekey-slot ${selected === slot ? "is-selected" : ""} ${
          bound ? "is-bound" : optional ? "is-optional" : "is-missing"
        }`}
        aria-pressed={selected === slot}
        aria-label={`${MOUSE_MOVE_SLOT_LABELS[slot]}，${status}`}
        onClick={() => {
          setSelected(slot);
          setMessage("");
        }}
      >
        <span className="rh-ninekey-slot-label">{MOUSE_MOVE_SLOT_LABELS[slot]}</span>
        <span className="rh-ninekey-slot-status">{status}</span>
      </button>
    );
  };

  return (
    <aside className="rh-inspector rh-ninekey-editor">
      <div className="rh-inspector-head">
        <h3 className="rh-inspector-key-title">设置鼠标移动键位</h3>
        <div className="rh-inspector-summary">
          已指定 {done} / {MOUSE_MOVE_REQUIRED_SLOTS.length}
        </div>
      </div>
      <div className="rh-inspector-body rh-ninekey-body">
        <div className="rh-ninekey-prompt" role="status" aria-live="polite">
          {prompt}
        </div>

        <div className="rh-mousemove-dpad">
          <div className="rh-mousemove-spacer" aria-hidden="true" />
          {slotButton("up")}
          <div className="rh-mousemove-spacer" aria-hidden="true" />
          {slotButton("left")}
          {slotButton("ok")}
          {slotButton("right")}
          <div className="rh-mousemove-spacer" aria-hidden="true" />
          {slotButton("down")}
          <div className="rh-mousemove-spacer" aria-hidden="true" />
        </div>

        <div className="rh-ninekey-grid is-single">{slotButton("back")}</div>

        <div className="rh-card-caption">
          进入鼠标移动模式后：方向键点按微移、按住持续加速移动（支持斜向）；确定键点按左击、按住不放可拖拽、快速连按双击，且点击后仍保持在移动模式中；再按触发键「{openerName || "当前键"}」或返回键退出，其他按键照常可用。
        </div>

        <div className="rh-ninekey-actions">
          <button
            type="button"
            className="rh-btn is-sm is-quiet"
            disabled={!selected || !bindings[selected]}
            onClick={() => {
              if (!selected) return;
              const next = { ...bindings };
              delete next[selected];
              setBindings(next);
              setMessage("");
            }}
          >
            清除所选
          </button>
          {Object.keys(defaults).length > 0 && (
            <button
              type="button"
              className="rh-btn is-sm is-quiet"
              onClick={() => {
                setBindings(defaults);
                setSelected(firstMissing(defaults));
                setMessage("");
              }}
            >
              恢复自动识别
            </button>
          )}
        </div>

        <div className="rh-ninekey-actions">
          <button type="button" className="rh-btn" onClick={onCancel}>
            取消
          </button>
          <button
            type="button"
            className="rh-btn is-primary"
            disabled={missing.length > 0}
            title={
              missing.length > 0
                ? `还缺：${missing.map((s) => MOUSE_MOVE_SLOT_NAMES[s]).join("、")}`
                : ""
            }
            onClick={() => onSave(bindings)}
          >
            保存键位
          </button>
        </div>
      </div>
    </aside>
  );
}
