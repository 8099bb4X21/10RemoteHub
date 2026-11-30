/**
 * Clean dedicated modals for 3x3 Grid Panel, Multi-Step Macro Builder, and App Layer creation.
 * Full 0.3.2 parity: platform-filtered common actions, macOS Shortcuts (#6), custom shortcuts,
 * text typing, app toggle, preserved imported actions, step reordering, single-step test, and Escape close.
 */

import { useEffect, useMemo, useRef, useState } from "react";
import { getForegroundApp, testAction } from "../api";
import {
  actionText,
  filterCommonActionsForPlatform,
  isMacPlatform,
} from "../presentation";
import type { ActionData, CommonActionEntry, GridCellData, MacroStepData } from "../types";

type SubActionMode =
  | "none"
  | "common"
  | "minimize_window"
  | "close_window"
  | "quit_app"
  | "shortcut"
  | "text"
  | "toggle_app"
  | "mac_shortcut"
  | "preserved";

function classifyAction(action: ActionData, allowNone: boolean): SubActionMode {
  if (action.kind === "none") return allowNone ? "none" : "common";
  if (action.kind === "common") return "common";
  if (
    action.kind === "minimize_window" ||
    action.kind === "close_window" ||
    action.kind === "quit_app" ||
    action.kind === "shortcut" ||
    action.kind === "text" ||
    action.kind === "toggle_app" ||
    action.kind === "mac_shortcut"
  ) {
    return action.kind;
  }
  return "preserved";
}

function SubActionInlineFields({
  action,
  platform,
  filteredCommons,
  commonMap,
  macShortcuts,
  allowNone,
  onChange,
}: {
  action: ActionData;
  platform: string;
  filteredCommons: CommonActionEntry[];
  commonMap: Map<string, string>;
  macShortcuts: string[];
  allowNone: boolean;
  onChange: (next: ActionData, suggestedTitle?: string) => void;
}) {
  const isMac = isMacPlatform(platform);
  const mode = classifyAction(action, allowNone);

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 6, flex: 1 }}>
      <select
        className="rh-select is-sm"
        value={mode}
        onChange={(e) => {
          const nextMode = e.target.value as SubActionMode;
          if (nextMode === "none") {
            onChange({ kind: "none" });
          } else if (nextMode === "common") {
            const first = filteredCommons[0];
            onChange(
              { kind: "common", target: first?.target ?? "copy" },
              first?.name ?? "复制"
            );
          } else if (
            nextMode === "minimize_window" ||
            nextMode === "close_window" ||
            nextMode === "quit_app"
          ) {
            const label =
              nextMode === "minimize_window"
                ? "收起窗口"
                : nextMode === "close_window"
                  ? "关闭窗口"
                  : "退出应用";
            onChange({ kind: nextMode }, label);
          } else if (nextMode === "shortcut") {
            onChange(
              { kind: "shortcut", keys: isMac ? ["cmd", "c"] : ["ctrl", "c"] },
              "快捷键"
            );
          } else if (nextMode === "text") {
            onChange({ kind: "text", text: "", enter: false }, "输入文本");
          } else if (nextMode === "toggle_app") {
            onChange({ kind: "toggle_app", target: "" }, "打开应用");
          } else if (nextMode === "mac_shortcut") {
            const firstSc = macShortcuts[0] ?? "";
            onChange({ kind: "mac_shortcut", target: firstSc }, firstSc || "快捷指令");
          }
        }}
      >
        {allowNone && <option value="none">空槽位</option>}
        <option value="common">常用操作</option>
        <option value="shortcut">按键 / 组合键</option>
        <option value="text">输入文本</option>
        <option value="toggle_app">打开 / 切换应用</option>
        {isMac && <option value="mac_shortcut">运行快捷指令</option>}
        <option value="minimize_window">收起当前窗口</option>
        <option value="close_window">关闭当前窗口</option>
        <option value="quit_app">退出当前应用</option>
        {mode === "preserved" && (
          <option value="preserved">
            保留原动作（{actionText(action, commonMap, platform)}）
          </option>
        )}
      </select>

      {mode === "common" && (
        <select
          className="rh-select is-sm"
          value={action.target ?? filteredCommons[0]?.target ?? "copy"}
          onChange={(e) => {
            const target = e.target.value;
            const matched = filteredCommons.find((c) => c.target === target);
            onChange({ kind: "common", target }, matched?.name);
          }}
        >
          {action.target && !filteredCommons.some((c) => c.target === action.target) && (
            <option value={action.target}>
              {commonMap.get(action.target) ?? action.target}（当前系统不支持）
            </option>
          )}
          {filteredCommons.map((c) => (
            <option key={c.target} value={c.target}>
              {c.name}
            </option>
          ))}
        </select>
      )}

      {mode === "shortcut" && (
        <input
          className="rh-input is-sm"
          type="text"
          placeholder={isMac ? "用 + 分隔，如 cmd+s 或 alt+space" : "用 + 分隔，如 ctrl+s"}
          value={(action.keys ?? []).join("+")}
          onChange={(e) => {
            const keys = e.target.value
              .split("+")
              .map((s) => s.trim().toLowerCase())
              .filter(Boolean);
            onChange({ kind: "shortcut", keys });
          }}
        />
      )}

      {mode === "text" && (
        <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
          <input
            className="rh-input is-sm"
            style={{ flex: 1 }}
            type="text"
            placeholder="输入要自动发送的文字"
            value={action.text ?? ""}
            onChange={(e) =>
              onChange({ kind: "text", text: e.target.value, enter: Boolean(action.enter) })
            }
          />
          <label className="rh-card-caption" style={{ whiteSpace: "nowrap" }}>
            <input
              type="checkbox"
              checked={Boolean(action.enter)}
              onChange={(e) =>
                onChange({ kind: "text", text: action.text ?? "", enter: e.target.checked })
              }
            />{" "}
            回车
          </label>
        </div>
      )}

      {mode === "toggle_app" && (
        <input
          className="rh-input is-sm"
          type="text"
          placeholder={isMac ? "如 /Applications/Safari.app" : "如 C:\\Program Files\\...\\app.exe"}
          value={action.target ?? ""}
          onChange={(e) => onChange({ kind: "toggle_app", target: e.target.value })}
        />
      )}

      {mode === "mac_shortcut" && (
        <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
          {macShortcuts.length > 0 && (
            <select
              className="rh-select is-sm"
              value={macShortcuts.includes(action.target ?? "") ? (action.target ?? "") : ""}
              onChange={(e) => {
                if (e.target.value) {
                  onChange({ kind: "mac_shortcut", target: e.target.value }, e.target.value);
                }
              }}
            >
              <option value="">从系统快捷指令选择…</option>
              {macShortcuts.map((sc) => (
                <option key={sc} value={sc}>
                  {sc}
                </option>
              ))}
            </select>
          )}
          <input
            className="rh-input is-sm"
            type="text"
            placeholder="快捷指令精确名称"
            value={action.target ?? ""}
            onChange={(e) =>
              onChange({ kind: "mac_shortcut", target: e.target.value }, e.target.value)
            }
          />
        </div>
      )}
    </div>
  );
}

/** Closing an editor with unsaved edits (Escape, 关闭, 取消) asks first instead of dropping them. */
function useDiscardGuard(snapshot: string, onClose: () => void) {
  const initial = useRef(snapshot);
  const [asking, setAsking] = useState(false);
  const dirty = snapshot !== initial.current;
  const latest = useRef({ dirty, asking, onClose });
  latest.current = { dirty, asking, onClose };
  const requestClose = () => {
    if (latest.current.dirty) setAsking(true);
    else latest.current.onClose();
  };
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      if (latest.current.asking) setAsking(false);
      else if (latest.current.dirty) setAsking(true);
      else latest.current.onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  return { asking, setAsking, requestClose };
}

function DiscardBar({ onDiscard, onKeep }: { onDiscard: () => void; onKeep: () => void }) {
  return (
    <div className="rh-modal-footer-right" role="alert">
      <span className="rh-card-caption">改动还没保存，关闭会丢失。</span>
      <button type="button" className="rh-btn is-danger" onClick={onDiscard}>
        放弃改动
      </button>
      <button type="button" className="rh-btn is-primary" autoFocus onClick={onKeep}>
        继续编辑
      </button>
    </div>
  );
}

export function GridEditorModal({
  buttonName,
  initialAction,
  commonActions,
  macShortcuts = [],
  platform = "darwin",
  onClose,
  onSave,
}: {
  buttonName: string;
  initialAction: ActionData;
  commonActions: CommonActionEntry[];
  macShortcuts?: string[];
  platform?: string;
  onClose: () => void;
  onSave: (action: ActionData) => void;
}) {
  const [title, setTitle] = useState(initialAction.target ?? "");
  const [cells, setCells] = useState<GridCellData[]>(() => {
    const src = initialAction.cells ?? [];
    return Array.from({ length: 9 }, (_, i) => src[i] ?? { title: "", action: { kind: "none" } });
  });
  const guard = useDiscardGuard(JSON.stringify({ title, cells }), onClose);

  const filteredCommons = useMemo(
    () =>
      filterCommonActionsForPlatform(commonActions, platform).filter(
        (c) => c.target !== "app_switcher"
      ),
    [commonActions, platform]
  );
  const commonMap = useMemo(
    () => new Map(commonActions.map((c) => [c.target, c.name])),
    [commonActions]
  );

  const configured = cells.filter((c) => c.action.kind !== "none").length;

  return (
    <div className="rh-modal-backdrop" role="dialog" aria-modal="true" aria-label="配置九宫格面板">
      <div className="rh-modal-card is-wide">
        <div className="rh-modal-head">
          <h3 className="rh-modal-title">配置九宫格面板 · {buttonName}</h3>
          <button type="button" className="rh-btn is-sm" onClick={guard.requestClose}>
            关闭
          </button>
        </div>

        <div className="rh-field-stack">
          <label className="rh-field-label" htmlFor="rh-grid-title">
            面板标题（可选）
          </label>
          <input
            id="rh-grid-title"
            className="rh-input"
            type="text"
            maxLength={60}
            placeholder="例如：剪辑常用、办公快捷"
            value={title}
            onChange={(e) => setTitle(e.target.value)}
          />
        </div>

        <div className="rh-grid-editor-cells">
          {cells.map((cell, idx) => (
            <div key={idx} className="rh-grid-editor-cell">
              <div className="rh-field-label">格位 {idx + 1}</div>
              <input
                className="rh-input is-sm"
                type="text"
                placeholder={`显示名称 ${idx + 1}`}
                value={cell.title}
                onChange={(e) => {
                  const next = [...cells];
                  next[idx] = { ...cell, title: e.target.value };
                  setCells(next);
                }}
              />
              <SubActionInlineFields
                action={cell.action}
                platform={platform}
                filteredCommons={filteredCommons}
                commonMap={commonMap}
                macShortcuts={macShortcuts}
                allowNone={true}
                onChange={(nextAct, suggestedTitle) => {
                  const next = [...cells];
                  next[idx] = {
                    title: cell.title || suggestedTitle || "",
                    action: nextAct,
                  };
                  setCells(next);
                }}
              />
            </div>
          ))}
        </div>

        <div className="rh-modal-footer">
          <span className="rh-card-caption">
            已配置 {configured} / 9 格（至少设置 1 格即可保存）
          </span>
          {guard.asking ? (
            <DiscardBar onDiscard={onClose} onKeep={() => guard.setAsking(false)} />
          ) : (
            <div className="rh-modal-footer-right">
              <button type="button" className="rh-btn" onClick={guard.requestClose}>
                取消
              </button>
              <button
                type="button"
                className="rh-btn is-primary"
                disabled={configured === 0}
                onClick={() => onSave({ kind: "grid", target: title.trim(), cells })}
              >
                保存九宫格
              </button>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

export function MacroEditorModal({
  buttonName,
  initialAction,
  commonActions,
  macShortcuts = [],
  platform = "darwin",
  onClose,
  onSave,
}: {
  buttonName: string;
  initialAction: ActionData;
  commonActions: CommonActionEntry[];
  macShortcuts?: string[];
  platform?: string;
  onClose: () => void;
  onSave: (action: ActionData) => void;
}) {
  const [title, setTitle] = useState(initialAction.target ?? "");
  const [steps, setSteps] = useState<MacroStepData[]>(() =>
    initialAction.steps && initialAction.steps.length > 0
      ? initialAction.steps
      : [{ action: { kind: "common", target: "copy" }, delay_ms: 120 }]
  );
  const [stepMsg, setStepMsg] = useState("");
  const guard = useDiscardGuard(JSON.stringify({ title, steps }), onClose);

  const filteredCommons = useMemo(
    () =>
      filterCommonActionsForPlatform(commonActions, platform).filter(
        (c) => c.target !== "app_switcher"
      ),
    [commonActions, platform]
  );
  const commonMap = useMemo(
    () => new Map(commonActions.map((c) => [c.target, c.name])),
    [commonActions]
  );

  // v0.3.1 macro_editor.apply_template: keep any text / app already entered.
  const applyTemplate = (name: "paste_enter" | "app_paste") => {
    const text = steps.find((st) => st.action.kind === "text" && st.action.text)?.action.text ?? "";
    const app =
      steps.find((st) => (st.action.kind === "toggle_app" || st.action.kind === "app") && st.action.target)
        ?.action.target ?? "";
    setSteps(
      name === "paste_enter"
        ? [
            { action: { kind: "text", text, enter: false }, delay_ms: 120 },
            { action: { kind: "shortcut", keys: ["enter"] }, delay_ms: 120 },
          ]
        : [
            { action: { kind: "toggle_app", target: app }, delay_ms: 450 },
            { action: { kind: "text", text, enter: false }, delay_ms: 120 },
          ]
    );
    setStepMsg(
      name === "paste_enter"
        ? "已套用模板：粘贴后按回车建议间隔 120 ms。"
        : "已套用模板：启动应用后建议等待 450 ms 再粘贴。"
    );
  };

  const moveStep = (idx: number, dir: -1 | 1) => {
    const to = idx + dir;
    if (to < 0 || to >= steps.length) return;
    const next = [...steps];
    [next[idx], next[to]] = [next[to], next[idx]];
    setSteps(next);
  };

  return (
    <div className="rh-modal-backdrop" role="dialog" aria-modal="true" aria-label="配置多步动作链">
      <div className="rh-modal-card is-wide">
        <div className="rh-modal-head">
          <h3 className="rh-modal-title">配置多步动作链 · {buttonName}</h3>
          <button type="button" className="rh-btn is-sm" onClick={guard.requestClose}>
            关闭
          </button>
        </div>

        <div className="rh-field-stack">
          <label className="rh-field-label" htmlFor="rh-macro-title">
            动作链名称（可选；运行中按遥控器返回键可随时中止）
          </label>
          <input
            id="rh-macro-title"
            className="rh-input"
            type="text"
            maxLength={60}
            placeholder="例如：复制并切换应用"
            value={title}
            onChange={(e) => setTitle(e.target.value)}
          />
        </div>

        <div className="rh-macro-templates">
          <span className="rh-card-caption">常用模板（会替换下方步骤，已填的文字和应用会保留）：</span>
          <button type="button" className="rh-btn is-sm is-quiet" onClick={() => applyTemplate("paste_enter")}>
            模板：粘贴文本并回车
          </button>
          <button type="button" className="rh-btn is-sm is-quiet" onClick={() => applyTemplate("app_paste")}>
            模板：打开应用并粘贴
          </button>
        </div>

        <div className="rh-card-body">
          {steps.map((step, idx) => (
            <div key={idx} className="rh-macro-step-row" style={{ alignItems: "flex-start" }}>
              <span className="rh-macro-index">{idx + 1}</span>
              <SubActionInlineFields
                action={step.action}
                platform={platform}
                filteredCommons={filteredCommons}
                commonMap={commonMap}
                macShortcuts={macShortcuts}
                allowNone={false}
                onChange={(nextAct) => {
                  const next = [...steps];
                  next[idx] = { ...step, action: nextAct };
                  setSteps(next);
                }}
              />
              <span className="rh-field-label" style={{ paddingTop: 6 }}>等待</span>
              <input
                className="rh-input is-sm"
                type="number"
                min={0}
                max={10000}
                style={{ width: 72 }}
                value={step.delay_ms}
                onChange={(e) => {
                  const next = [...steps];
                  next[idx] = {
                    ...step,
                    delay_ms: Math.max(0, Math.min(10000, Number(e.target.value) || 0)),
                  };
                  setSteps(next);
                }}
              />
              <span className="rh-field-label" style={{ paddingTop: 6 }}>ms</span>
              <div style={{ display: "inline-flex", gap: 4, paddingTop: 2 }}>
                <button
                  type="button"
                  className="rh-btn is-sm is-quiet"
                  disabled={idx === 0}
                  title="上移"
                  onClick={() => moveStep(idx, -1)}
                >
                  ↑
                </button>
                <button
                  type="button"
                  className="rh-btn is-sm is-quiet"
                  disabled={idx === steps.length - 1}
                  title="下移"
                  onClick={() => moveStep(idx, 1)}
                >
                  ↓
                </button>
                <button
                  type="button"
                  className="rh-btn is-sm"
                  title="测试此步骤"
                  onClick={async () => {
                    setStepMsg("");
                    try {
                      await testAction(step.action);
                      setStepMsg(`步骤 ${idx + 1} 测试已执行`);
                    } catch (err) {
                      setStepMsg(`步骤 ${idx + 1} 失败：${String(err)}`);
                    }
                  }}
                >
                  测
                </button>
                <button
                  type="button"
                  className="rh-link-btn is-danger"
                  disabled={steps.length <= 1}
                  onClick={() => setSteps(steps.filter((_, i) => i !== idx))}
                >
                  移除
                </button>
              </div>
            </div>
          ))}
          {stepMsg && <div className="rh-card-caption">{stepMsg}</div>}
          <div className="rh-card-caption">
            安全提示：任一步骤出错会自动停止后续步骤；等待期间按遥控器返回键可立即中止。
          </div>
        </div>

        <div className="rh-modal-footer">
          <button
            type="button"
            className="rh-btn is-sm"
            disabled={steps.length >= 8}
            onClick={() =>
              setSteps([...steps, { action: { kind: "common", target: "paste" }, delay_ms: 120 }])
            }
          >
            + 添加步骤（{steps.length}/8）
          </button>
          {guard.asking ? (
            <DiscardBar onDiscard={onClose} onKeep={() => guard.setAsking(false)} />
          ) : (
            <div className="rh-modal-footer-right">
              <button type="button" className="rh-btn" onClick={guard.requestClose}>
                取消
              </button>
              <button
                type="button"
                className="rh-btn is-primary"
                onClick={() => onSave({ kind: "macro", target: title.trim(), steps })}
              >
                保存动作链
              </button>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

export function AddLayerModal({
  platform,
  onClose,
  onCreate,
}: {
  platform: string;
  onClose: () => void;
  onCreate: (appId: string, name: string) => void;
}) {
  const [appId, setAppId] = useState("");
  const [name, setName] = useState("");
  const [probing, setProbing] = useState(false);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const handleCaptureForeground = async () => {
    setProbing(true);
    try {
      // Wait 2.5 seconds so the user can switch to the target app window!
      await new Promise((r) => window.setTimeout(r, 2500));
      const fg = await getForegroundApp();
      if (fg) {
        setAppId(fg);
        if (!name.trim()) {
          const pretty = fg.replace(/^exe:/i, "").replace(/\.exe$/i, "").split(".").pop() ?? fg;
          setName(pretty);
        }
      }
    } finally {
      setProbing(false);
    }
  };

  return (
    <div className="rh-modal-backdrop" role="dialog" aria-modal="true" aria-label="新建应用覆盖层">
      <div className="rh-modal-card" style={{ width: "min(460px, 92vw)" }}>
        <div className="rh-modal-head">
          <h3 className="rh-modal-title">新建应用覆盖层</h3>
          <button type="button" className="rh-btn is-sm" onClick={onClose}>
            关闭
          </button>
        </div>

        <p className="rh-card-caption">
          为指定软件创建专属按键覆盖层；未重定义的按键自动继承全局默认。点「2.5 秒后抓取」后切到目标软件窗口即可自动读取。
        </p>

        <div className="rh-field-stack">
          <label className="rh-field-label" htmlFor="rh-layer-appid">
            应用标识
          </label>
          <div style={{ display: "flex", gap: 8 }}>
            <input
              id="rh-layer-appid"
              className="rh-input"
              type="text"
              placeholder={isMacPlatform(platform) ? "例如 com.microsoft.VSCode" : "例如 exe:code.exe"}
              value={appId}
              onChange={(e) => setAppId(e.target.value)}
            />
            <button
              type="button"
              className="rh-btn"
              disabled={probing}
              onClick={() => void handleCaptureForeground()}
            >
              {probing ? "请切到目标窗口…" : "2.5 秒后抓取"}
            </button>
          </div>
        </div>

        <div className="rh-field-stack">
          <label className="rh-field-label" htmlFor="rh-layer-name">
            显示名称
          </label>
          <input
            id="rh-layer-name"
            className="rh-input"
            type="text"
            placeholder="例如：VS Code、剪映、浏览器"
            value={name}
            onChange={(e) => setName(e.target.value)}
          />
        </div>

        <div className="rh-modal-footer">
          <span />
          <div className="rh-modal-footer-right">
            <button type="button" className="rh-btn" onClick={onClose}>
              取消
            </button>
            <button
              type="button"
              className="rh-btn is-primary"
              disabled={!appId.trim()}
              onClick={() => onCreate(appId.trim(), name.trim() || appId.trim())}
            >
              创建应用层
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
