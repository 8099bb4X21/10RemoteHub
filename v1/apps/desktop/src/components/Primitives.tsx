/**
 * Canonical uniform UI primitives for 10RemoteHub with Apple Design craft:
 * - Horizontal ToggleSwitch with native active-press thumb squish
 * - SegmentedControl with fluid sliding active thumb indicator
 * - StatusPill (dot + text), SettingCard, SettingRow, Disclosure
 * - Frosted native-style PromptModal & ConfirmModal (zero browser prompt/confirm popups)
 */

import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";

export type Tone = "neutral" | "accent" | "ok" | "warn" | "bad";

export function ToggleSwitch({
  checked,
  disabled = false,
  onChange,
  ariaLabel,
}: {
  checked: boolean;
  disabled?: boolean;
  onChange: (checked: boolean) => void;
  ariaLabel: string;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={ariaLabel}
      disabled={disabled}
      className={`rh-switch ${checked ? "is-on" : ""}`}
      onClick={() => {
        if (!disabled) onChange(!checked);
      }}
    >
      <span className="rh-switch-thumb" aria-hidden="true" />
    </button>
  );
}

export function SegmentedControl<T extends string>({
  value,
  options,
  disabled = false,
  onChange,
  ariaLabel,
  compact = false,
}: {
  value: T;
  options: readonly { value: T; label: string; disabled?: boolean; tip?: string }[];
  disabled?: boolean;
  onChange: (val: T) => void;
  ariaLabel: string;
  compact?: boolean;
}) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const itemRefs = useRef<Record<string, HTMLButtonElement | null>>({});
  const [thumb, setThumb] = useState<{ left: number; width: number } | null>(null);

  useLayoutEffect(() => {
    const activeEl = itemRefs.current[value];
    const container = containerRef.current;
    if (!activeEl || !container) {
      setThumb(null);
      return;
    }
    setThumb({ left: activeEl.offsetLeft, width: activeEl.offsetWidth });
  }, [value, options.length, compact]);

  return (
    <div
      ref={containerRef}
      className={`rh-segment ${compact ? "is-compact" : ""}`}
      role="radiogroup"
      aria-label={ariaLabel}
    >
      {thumb && (
        <span
          className="rh-segment-thumb"
          aria-hidden="true"
          style={{
            width: thumb.width,
            transform: `translateX(${thumb.left - 2}px)`,
          }}
        />
      )}
      {options.map((opt) => {
        const active = value === opt.value;
        const itemDisabled = disabled || Boolean(opt.disabled);
        return (
          <button
            key={opt.value}
            ref={(el) => {
              itemRefs.current[opt.value] = el;
            }}
            type="button"
            role="radio"
            aria-checked={active}
            disabled={itemDisabled}
            className={`rh-segment-item ${active ? "is-active" : ""}`}
            title={opt.tip}
            onClick={() => {
              if (!itemDisabled && opt.value !== value) onChange(opt.value);
            }}
          >
            {opt.label}
          </button>
        );
      })}
    </div>
  );
}

export function StatusPill({
  tone = "neutral",
  children,
  title,
}: {
  tone?: Tone;
  children: ReactNode;
  title?: string;
}) {
  return (
    <span className={`rh-pill tone-${tone}`} title={title}>
      <span className="rh-pill-dot" aria-hidden="true" />
      <span className="rh-pill-text">{children}</span>
    </span>
  );
}

/** Matches `LOW_BATTERY_PERCENT` in the runtime engine. */
export const LOW_BATTERY_PERCENT = 20;

/** Battery glyph filled to `percent`, plus the number; low levels turn orange. */
export function BatteryBadge({ percent }: { percent: number }) {
  const level = Math.max(0, Math.min(100, Math.round(percent)));
  const low = level <= LOW_BATTERY_PERCENT;
  return (
    <span
      className={`rh-battery ${low ? "is-low" : ""}`}
      title={low ? `遥控器电量低（${level}%），请及时更换电池或充电` : `遥控器电量 ${level}%`}
    >
      <svg className="rh-battery-icon" viewBox="0 0 24 12" aria-hidden="true">
        <rect x="0.75" y="0.75" width="20" height="10.5" rx="2.5" className="rh-battery-shell" />
        <rect x="21.5" y="3.75" width="2" height="4.5" rx="1" className="rh-battery-cap" />
        <rect x="2.5" y="2.5" width={(16.5 * level) / 100} height="7" rx="1.25" className="rh-battery-fill" />
      </svg>
      <span className="rh-battery-text">{low ? `电量低 ${level}%` : `${level}%`}</span>
    </span>
  );
}

export function SettingCard({
  step,
  title,
  caption,
  badge,
  children,
  className = "",
}: {
  step?: number;
  title: string;
  caption?: string;
  badge?: ReactNode;
  children: ReactNode;
  className?: string;
}) {
  return (
    <section className={`rh-card ${className}`.trim()}>
      <header className="rh-card-head">
        <div className="rh-card-head-left">
          {step !== undefined && (
            <span className="rh-step-num" aria-hidden="true">
              {step}
            </span>
          )}
          <div className="rh-card-titles">
            <h2 className="rh-card-title">{title}</h2>
            {caption && <p className="rh-card-caption">{caption}</p>}
          </div>
        </div>
        {badge && <div className="rh-card-badge">{badge}</div>}
      </header>
      <div className="rh-card-body">{children}</div>
    </section>
  );
}

export function SettingRow({
  title,
  description,
  control,
  bordered = true,
}: {
  title: string;
  description?: string;
  control: ReactNode;
  bordered?: boolean;
}) {
  return (
    <div className={`rh-setting-row ${bordered ? "has-border" : ""}`}>
      <div className="rh-setting-meta">
        <div className="rh-setting-title">{title}</div>
        {description && <div className="rh-setting-desc">{description}</div>}
      </div>
      <div className="rh-setting-control">{control}</div>
    </div>
  );
}

export function Disclosure({
  label,
  open,
  onToggle,
  children,
}: {
  label: string;
  open: boolean;
  onToggle: () => void;
  children: ReactNode;
}) {
  return (
    <div className="rh-disclosure">
      <button
        type="button"
        className="rh-disclosure-trigger"
        aria-expanded={open}
        onClick={onToggle}
      >
        <svg
          className={`rh-chevron ${open ? "is-open" : ""}`}
          width="14"
          height="14"
          viewBox="0 0 16 16"
          fill="none"
          aria-hidden="true"
        >
          <path
            d="M6 3.5L10.5 8L6 12.5"
            stroke="currentColor"
            strokeWidth="1.75"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </svg>
        <span>{label}</span>
      </button>
      {open && <div className="rh-disclosure-panel">{children}</div>}
    </div>
  );
}

/**
 * Escape for a dialog that sits above every other modal (confirm / prompt). Listens in the
 * capture phase and stops the event, so a wizard or editor underneath does not also close on
 * the same key press.
 */
function useTopEscape(onEscape: () => void, enabled = true) {
  const ref = useRef(onEscape);
  ref.current = onEscape;
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.stopPropagation();
      e.preventDefault();
      if (enabled) ref.current();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [enabled]);
}

export function PromptModal({
  title,
  description,
  initialValue,
  placeholder,
  confirmLabel = "确定",
  checkboxLabel,
  checkboxDefault = false,
  onCancel,
  onConfirm,
}: {
  title: string;
  description?: string;
  initialValue: string;
  placeholder?: string;
  confirmLabel?: string;
  /** Optional option shown under the input (e.g. 「复制当前方案的按键映射与应用层」). */
  checkboxLabel?: string;
  checkboxDefault?: boolean;
  onCancel: () => void;
  onConfirm: (value: string, checked: boolean) => void;
}) {
  const [val, setVal] = useState(initialValue);
  const [checked, setChecked] = useState(checkboxDefault);
  const inputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    inputRef.current?.focus();
    inputRef.current?.select();
  }, []);
  useTopEscape(onCancel);

  return (
    <div className="rh-modal-backdrop is-top" role="dialog" aria-modal="true" aria-label={title}>
      <form
        className="rh-modal-card rh-modal-compact"
        onSubmit={(e) => {
          e.preventDefault();
          const trimmed = val.trim();
          if (trimmed) onConfirm(trimmed, checked);
        }}
      >
        <div className="rh-modal-head">
          <h3 className="rh-modal-title">{title}</h3>
        </div>
        {description && <p className="rh-card-caption">{description}</p>}
        <input
          ref={inputRef}
          className="rh-input"
          type="text"
          maxLength={100}
          placeholder={placeholder}
          value={val}
          onChange={(e) => setVal(e.target.value)}
        />
        {checkboxLabel && (
          <label className="rh-check-row">
            <input
              type="checkbox"
              checked={checked}
              onChange={(e) => setChecked(e.target.checked)}
            />
            <span>{checkboxLabel}</span>
          </label>
        )}
        <div className="rh-modal-footer">
          <span />
          <div className="rh-modal-footer-right">
            <button type="button" className="rh-btn" onClick={onCancel}>
              取消
            </button>
            <button type="submit" className="rh-btn is-primary" disabled={!val.trim()}>
              {confirmLabel}
            </button>
          </div>
        </div>
      </form>
    </div>
  );
}

export function ConfirmModal({
  title,
  description,
  confirmLabel = "确定",
  secondaryLabel,
  danger = false,
  actionsDisabled = false,
  onCancel,
  onConfirm,
  onSecondary,
}: {
  title: string;
  description: string;
  confirmLabel?: string;
  secondaryLabel?: string;
  danger?: boolean;
  /** Grey out every button (e.g. the answer window has closed and the app is acting on it). */
  actionsDisabled?: boolean;
  onCancel: () => void;
  onConfirm: () => void;
  onSecondary?: () => void;
}) {
  useTopEscape(onCancel, !actionsDisabled);

  return (
    <div className="rh-modal-backdrop is-top" role="dialog" aria-modal="true" aria-label={title}>
      <div className="rh-modal-card rh-modal-compact">
        <div className="rh-modal-head">
          <h3 className="rh-modal-title">{title}</h3>
        </div>
        <p className="rh-setting-desc" style={{ margin: 0, lineHeight: 1.55 }}>
          {description}
        </p>
        <div className="rh-modal-footer">
          <button type="button" className="rh-btn" disabled={actionsDisabled} onClick={onCancel}>
            取消
          </button>
          <div className="rh-modal-footer-right">
            {secondaryLabel && onSecondary && (
              <button type="button" className="rh-btn" disabled={actionsDisabled} onClick={onSecondary}>
                {secondaryLabel}
              </button>
            )}
            <button
              type="button"
              className={`rh-btn ${danger ? "is-danger-solid" : "is-primary"}`}
              disabled={actionsDisabled}
              onClick={onConfirm}
            >
              {confirmLabel}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}

export function NavIcon({ kind }: { kind: "remotes" | "mapping" | "voice" | "settings" }) {
  switch (kind) {
    case "remotes":
      return (
        <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <rect x="4.5" y="1.5" width="7" height="13" rx="3.2" stroke="currentColor" strokeWidth="1.4" />
          <circle cx="8" cy="5.5" r="1.4" stroke="currentColor" strokeWidth="1.3" />
          <circle cx="6.8" cy="10.2" r="0.7" fill="currentColor" />
          <circle cx="9.2" cy="10.2" r="0.7" fill="currentColor" />
        </svg>
      );
    case "mapping":
      return (
        <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <rect x="2" y="2.5" width="4.5" height="4.5" rx="1.2" stroke="currentColor" strokeWidth="1.35" />
          <rect x="9.5" y="2.5" width="4.5" height="4.5" rx="1.2" stroke="currentColor" strokeWidth="1.35" />
          <rect x="2" y="9" width="4.5" height="4.5" rx="1.2" stroke="currentColor" strokeWidth="1.35" />
          <path d="M9.5 11.25H14M11.75 9V13.5" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
        </svg>
      );
    case "voice":
      return (
        <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <rect x="5.75" y="1.75" width="4.5" height="7.5" rx="2.25" stroke="currentColor" strokeWidth="1.4" />
          <path
            d="M3.5 7.5a4.5 4.5 0 0 0 9 0M8 12v2.25M5.75 14.25h4.5"
            stroke="currentColor"
            strokeWidth="1.4"
            strokeLinecap="round"
          />
        </svg>
      );
    case "settings":
      return (
        <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <path
            d="M2.5 4.5h11M2.5 8h11M2.5 11.5h11"
            stroke="currentColor"
            strokeWidth="1.4"
            strokeLinecap="round"
          />
          <circle cx="5.5" cy="4.5" r="1.5" fill="var(--panel)" stroke="currentColor" strokeWidth="1.35" />
          <circle cx="10.5" cy="8" r="1.5" fill="var(--panel)" stroke="currentColor" strokeWidth="1.35" />
          <circle cx="6.5" cy="11.5" r="1.5" fill="var(--panel)" stroke="currentColor" strokeWidth="1.35" />
        </svg>
      );
  }
}
