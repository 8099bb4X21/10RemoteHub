/**
 * Interactive V0.3.2-parity native pickers for:
 * 1. `UiControlPickerModal`: 20-second live hover probe (auto-locks after ~1s steady hover)
 *    with running-app selector, press/focus mode toggle, live candidate preview, and custom label.
 * 2. `AppMenuPickerModal`: live OS menu bar enumerator with running-app selector,
 *    instant search filter, foreground-only guard, and 1-click/double-click command selection.
 */

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  listAppMenus,
  listRunningApps,
  type PickedUiElementData,
  probeUiElement,
} from "../api";
import type { AppMenuEntry, RunningAppInfo } from "../types";
import { Disclosure, SegmentedControl, StatusPill, ToggleSwitch } from "./Primitives";

const CAPTURE_SECONDS = 20;

/** `composer` / `history`: a chat app's input box (by structure) / message area. */
type PickerOp = "press" | "focus" | "composer" | "history";

function defaultPickLabel(op: PickerOp): string {
  return op === "focus"
    ? "输入框 / 区域"
    : op === "composer"
      ? "聊天输入框"
      : op === "history"
        ? "聊天记录区域"
        : "界面按钮";
}
const LOCK_STABLE_TICKS = 5; // 5 * 200ms = ~1.0s steady hover

interface UiControlPickerModalProps {
  title?: string;
  initialAppId?: string;
  initialOp?: PickerOp;
  lockOp?: boolean;
  lockApp?: boolean;
  initialSpec?: {
    app_name?: string;
    role?: string;
    label?: string;
    signature?: string;
  } | null;
  onClose: () => void;
  onConfirm: (result: {
    application: string;
    op: PickerOp;
    spec: {
      app_name: string;
      role: string;
      label: string;
      signature: string;
    };
  }) => void;
}

export function UiControlPickerModal({
  title = "指定界面控件",
  initialAppId = "",
  initialOp = "press",
  lockOp = false,
  lockApp = false,
  initialSpec = null,
  onClose,
  onConfirm,
}: UiControlPickerModalProps) {
  const [apps, setApps] = useState<RunningAppInfo[]>([]);
  const [selectedApp, setSelectedApp] = useState(initialAppId);
  const [op, setOp] = useState<PickerOp>(initialOp);
  const [capturing, setCapturing] = useState(false);
  const [secondsLeft, setSecondsLeft] = useState(CAPTURE_SECONDS);
  const [hoverCandidate, setHoverCandidate] = useState<PickedUiElementData | null>(null);
  const [lockedCandidate, setLockedCandidate] = useState<PickedUiElementData | null>(() =>
    initialSpec?.signature
      ? {
          application: initialAppId,
          spec: {
            app_name: initialSpec.app_name ?? "",
            role: initialSpec.role ?? "",
            label: initialSpec.label ?? "",
            signature: initialSpec.signature ?? "",
          },
        }
      : null
  );
  const [labelDraft, setLabelDraft] = useState(initialSpec?.label ?? "");
  const [statusMsg, setStatusMsg] = useState("");
  const [errorMsg, setErrorMsg] = useState("");
  const stableRef = useRef<{ sig: string; count: number }>({ sig: "", count: 0 });
  const probingRef = useRef(false);

  const refreshApps = useCallback(async () => {
    try {
      const list = await listRunningApps();
      setApps(list);
    } catch {
      // ignore non-fatal list errors
    }
  }, []);

  useEffect(() => {
    void refreshApps();
  }, [refreshApps]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (capturing) {
          setCapturing(false);
        } else {
          onClose();
        }
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [capturing, onClose]);

  useEffect(() => {
    if (!capturing) return;
    setErrorMsg("");
    setStatusMsg("把鼠标移到目标应用的按钮或输入框上停住约 1 秒，系统会自动锁定…");
    setSecondsLeft(CAPTURE_SECONDS);
    stableRef.current = { sig: "", count: 0 };
    const startedAt = Date.now();
    let cancelled = false;

    const timer = window.setInterval(async () => {
      if (cancelled) return;
      const elapsed = Math.floor((Date.now() - startedAt) / 1000);
      const left = Math.max(0, CAPTURE_SECONDS - elapsed);
      setSecondsLeft(left);
      if (left <= 0) {
        setCapturing(false);
        setStatusMsg("悬停捕捉已超时，可点击下方按钮重新开始。");
        return;
      }
      if (probingRef.current) return;
      probingRef.current = true;
      try {
        const hit = await probeUiElement(selectedApp || null, op);
        if (cancelled) return;
        if (!hit) {
          setHoverCandidate(null);
          stableRef.current = { sig: "", count: 0 };
          return;
        }
        setHoverCandidate(hit);
        const sigKey = `${hit.application}|${hit.spec.signature}`;
        if (stableRef.current.sig === sigKey) {
          stableRef.current.count += 1;
        } else {
          stableRef.current = { sig: sigKey, count: 1 };
        }
        if (stableRef.current.count >= LOCK_STABLE_TICKS) {
          setLockedCandidate(hit);
          setLabelDraft(hit.spec.label || defaultPickLabel(op));
          setCapturing(false);
          setStatusMsg("已自动锁定控件，确认名称无误后点右下角保存即可。");
        }
      } catch (err) {
        if (!cancelled) {
          setErrorMsg(String(err));
          setCapturing(false);
        }
      } finally {
        probingRef.current = false;
      }
    }, 200);

    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [capturing, selectedApp, op]);

  const activeCandidate = lockedCandidate ?? hoverCandidate;
  const resolvedAppName = useMemo(() => {
    const appId = activeCandidate?.application || selectedApp;
    if (!appId) return "前台任意应用";
    const found = apps.find((a) => a.app_id.toLowerCase() === appId.toLowerCase());
    return activeCandidate?.spec.app_name || found?.name || appId;
  }, [activeCandidate, selectedApp, apps]);

  const handleSave = () => {
    if (!lockedCandidate) return;
    onConfirm({
      application: lockedCandidate.application || selectedApp,
      op,
      spec: {
        app_name: lockedCandidate.spec.app_name || resolvedAppName,
        role: lockedCandidate.spec.role,
        label: labelDraft.trim() || lockedCandidate.spec.label || defaultPickLabel(op),
        signature: lockedCandidate.spec.signature,
      },
    });
  };

  return (
    <div
      className="rh-modal-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label={title}
      onClick={(e) => {
        if (e.target === e.currentTarget && !capturing) onClose();
      }}
    >
      <div className="rh-modal-card" style={{ maxWidth: 540 }}>
        <div className="rh-modal-head">
          <div>
            <h3 className="rh-modal-title">{title}</h3>
            <div className="rh-card-caption">
              {op === "history"
                ? "点击下方按钮后，把鼠标停在目标窗口的聊天记录（消息列表）上约 1 秒即自动锁定。"
                : "点击下方按钮后，将鼠标悬停到目标窗口里的按钮或输入框上约 1 秒即自动锁定。"}
            </div>
          </div>
          <button type="button" className="rh-btn is-sm is-quiet" onClick={onClose}>
            关闭
          </button>
        </div>

        <div className="rh-card-body">
          {!lockOp && (
            <div className="rh-field-inline">
              <span className="rh-field-label">动作类型</span>
              <SegmentedControl<"press" | "focus">
                compact
                ariaLabel="控件动作类型"
                value={op === "press" ? "press" : "focus"}
                disabled={capturing}
                options={[
                  { value: "press", label: "点击按钮" },
                  { value: "focus", label: "聚焦输入框 / 区域" },
                ]}
                onChange={setOp}
              />
            </div>
          )}

          {!lockApp && (
            <div className="rh-field-stack">
              <label className="rh-field-label" htmlFor="rh-picker-app">
                目标应用（可选，留空则自动识别鼠标所在窗口）
              </label>
              <div style={{ display: "flex", gap: 8 }}>
                <select
                  id="rh-picker-app"
                  className="rh-select is-sm"
                  style={{ flex: 1 }}
                  disabled={capturing}
                  value={selectedApp}
                  onChange={(e) => setSelectedApp(e.target.value)}
                >
                  <option value="">自动识别鼠标所在应用</option>
                  {apps.map((a) => (
                    <option key={a.app_id} value={a.app_id}>
                      {a.name}（{a.app_id}）
                    </option>
                  ))}
                  {selectedApp && !apps.some((a) => a.app_id === selectedApp) && (
                    <option value={selectedApp}>{selectedApp}</option>
                  )}
                </select>
                <button
                  type="button"
                  className="rh-btn is-sm"
                  disabled={capturing}
                  onClick={() => void refreshApps()}
                >
                  刷新
                </button>
              </div>
            </div>
          )}

          <div className="rh-picker-stage">
            <div className="rh-field-inline">
              <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                <StatusPill tone={capturing ? "accent" : lockedCandidate ? "ok" : "neutral"}>
                  {capturing
                    ? `正在悬停捕捉 · 剩余 ${secondsLeft} 秒`
                    : lockedCandidate
                      ? "已锁定目标控件"
                      : "等待捕捉"}
                </StatusPill>
              </div>
              <button
                type="button"
                className={`rh-btn is-sm ${capturing ? "is-danger" : "is-primary"}`}
                onClick={() => {
                  if (capturing) {
                    setCapturing(false);
                    setStatusMsg("已停止捕捉。");
                  } else {
                    setLockedCandidate(null);
                    setHoverCandidate(null);
                    setCapturing(true);
                  }
                }}
              >
                {capturing ? "停止捕捉" : lockedCandidate ? "重新悬停捕捉（20 秒）" : "开始悬停捕捉（20 秒）"}
              </button>
            </div>

            {statusMsg && <div className="rh-card-caption">{statusMsg}</div>}
            {errorMsg && (
              <div className="rh-card-caption" style={{ color: "var(--bad)" }}>
                {errorMsg}
              </div>
            )}

            {activeCandidate && (
              <div className="rh-picker-preview">
                <div className="rh-picker-preview-row">
                  <span className="rh-field-label">所属应用</span>
                  <strong>{resolvedAppName}</strong>
                </div>
                <div className="rh-picker-preview-row">
                  <span className="rh-field-label">控件名称</span>
                  <strong>{activeCandidate.spec.label || "未命名控件"}</strong>
                </div>
                <div className="rh-picker-preview-row">
                  <span className="rh-field-label">控件类型</span>
                  <code className="rh-mono">{activeCandidate.spec.role || "unknown"}</code>
                </div>
              </div>
            )}

            {capturing && hoverCandidate && !lockedCandidate && (
              <div style={{ display: "flex", justifyContent: "flex-end" }}>
                <button
                  type="button"
                  className="rh-btn is-sm"
                  onClick={() => {
                    setLockedCandidate(hoverCandidate);
                    setLabelDraft(hoverCandidate.spec.label || "界面控件");
                    setCapturing(false);
                    setStatusMsg("已手动锁定当前悬停控件。");
                  }}
                >
                  立即锁定当前悬停控件
                </button>
              </div>
            )}
          </div>

          {lockedCandidate && (
            <div className="rh-field-stack">
              <label className="rh-field-label" htmlFor="rh-picker-label">
                控件显示名称（方便日后识别）
              </label>
              <input
                id="rh-picker-label"
                className="rh-input is-sm"
                type="text"
                value={labelDraft}
                placeholder="例如：发送按钮、侧边栏切换、聊天输入框"
                onChange={(e) => setLabelDraft(e.target.value)}
              />
            </div>
          )}
        </div>

        <div className="rh-modal-footer">
          <span className="rh-card-caption">
            提示：如需拾取其他窗口里的按钮，开始捕捉后直接移过去悬停即可，无需先切走本窗口。
          </span>
          <div className="rh-modal-footer-right">
            <button type="button" className="rh-btn" onClick={onClose}>
              取消
            </button>
            <button
              type="button"
              className="rh-btn is-primary"
              disabled={!lockedCandidate}
              onClick={handleSave}
            >
              保存控件动作
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}

interface AppMenuPickerModalProps {
  initialAppId?: string;
  initialPath?: string[];
  onClose: () => void;
  onConfirm: (result: { application: string; path: string[] }) => void;
}

export function AppMenuPickerModal({
  initialAppId = "",
  initialPath = [],
  onClose,
  onConfirm,
}: AppMenuPickerModalProps) {
  const [apps, setApps] = useState<RunningAppInfo[]>([]);
  const [selectedApp, setSelectedApp] = useState(initialAppId);
  const [onlyThisApp, setOnlyThisApp] = useState<boolean>(true);
  const [menus, setMenus] = useState<AppMenuEntry[]>([]);
  const [loading, setLoading] = useState(false);
  const [errorMsg, setErrorMsg] = useState("");
  const [query, setQuery] = useState("");
  const [selectedPath, setSelectedPath] = useState<string[]>(initialPath);
  const [selectedPathApp, setSelectedPathApp] = useState<string>(initialAppId);
  const [manualOpen, setManualOpen] = useState(false);
  const [manualDraft, setManualDraft] = useState(initialPath.join(" / "));
  const menuReqIdRef = useRef(0);

  const loadMenusForApp = useCallback(async (appId: string) => {
    const reqId = ++menuReqIdRef.current;
    if (!appId) {
      setMenus([]);
      setLoading(false);
      return;
    }
    setLoading(true);
    setErrorMsg("");
    try {
      const items = await listAppMenus(appId);
      if (reqId !== menuReqIdRef.current) return;
      setMenus(items);
      if (items.length === 0) {
        setErrorMsg("未读取到该应用的菜单命令，请确认该应用已打开窗口，且已开启辅助功能权限。");
      }
    } catch (err) {
      if (reqId !== menuReqIdRef.current) return;
      setMenus([]);
      setErrorMsg(String(err));
    } finally {
      if (reqId === menuReqIdRef.current) {
        setLoading(false);
      }
    }
  }, []);

  const refreshApps = useCallback(async () => {
    try {
      const list = await listRunningApps();
      setApps(list);
      const nextApp =
        selectedApp && list.some((a) => a.app_id === selectedApp)
          ? selectedApp
          : list[0]?.app_id ?? "";
      if (nextApp) {
        if (nextApp !== selectedApp) {
          setSelectedPath([]);
          setManualDraft("");
          setSelectedPathApp(nextApp);
        }
        setSelectedApp(nextApp);
        void loadMenusForApp(nextApp);
      }
    } catch (err) {
      setErrorMsg(String(err));
    }
  }, [selectedApp, loadMenusForApp]);

  useEffect(() => {
    void refreshApps();
    // Load once on modal open
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const filteredMenus = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return menus;
    return menus.filter(
      (m) =>
        m.display.toLowerCase().includes(q) ||
        (m.shortcut && m.shortcut.toLowerCase().includes(q))
    );
  }, [menus, query]);

  const hasValidSelectionForCurrentApp =
    !loading &&
    selectedPath.length >= 2 &&
    (!onlyThisApp || !selectedApp || selectedPathApp === selectedApp);

  const commitPath = (path: string[]) => {
    if (path.length < 2) return;
    if (onlyThisApp && selectedApp && selectedPathApp && selectedPathApp !== selectedApp) {
      return;
    }
    onConfirm({
      application: onlyThisApp ? selectedApp : "",
      path,
    });
  };

  return (
    <div
      className="rh-modal-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label="选择应用菜单命令"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="rh-modal-card" style={{ maxWidth: 580 }}>
        <div className="rh-modal-head">
          <div>
            <h3 className="rh-modal-title">选择应用菜单命令</h3>
            <div className="rh-card-caption">
              选择一个正在运行的应用，直接点选它的顶部菜单命令，无需手动输入路径。
            </div>
          </div>
          <button type="button" className="rh-btn is-sm is-quiet" onClick={onClose}>
            关闭
          </button>
        </div>

        <div className="rh-card-body">
          <div className="rh-field-stack">
            <label className="rh-field-label" htmlFor="rh-menu-app-select">
              目标运行中的应用
            </label>
            <div style={{ display: "flex", gap: 8 }}>
              <select
                id="rh-menu-app-select"
                className="rh-select is-sm"
                style={{ flex: 1 }}
                value={selectedApp}
                onChange={(e) => {
                  const id = e.target.value;
                  setSelectedApp(id);
                  setSelectedPath([]);
                  setSelectedPathApp(id);
                  setManualDraft("");
                  setMenus([]);
                  setErrorMsg("");
                  void loadMenusForApp(id);
                }}
              >
                {apps.length === 0 && <option value="">未检测到运行中的应用</option>}
                {apps.map((a) => (
                  <option key={a.app_id} value={a.app_id}>
                    {a.name}
                  </option>
                ))}
                {selectedApp && !apps.some((a) => a.app_id === selectedApp) && (
                  <option value={selectedApp}>{selectedApp}</option>
                )}
              </select>
              <button
                type="button"
                className="rh-btn is-sm"
                disabled={loading}
                onClick={() => void refreshApps()}
              >
                {loading ? "读取中…" : "刷新菜单"}
              </button>
            </div>
          </div>

          <div className="rh-field-inline">
            <span className="rh-card-caption">仅在此应用在前台时执行（推荐，防止误触其他软件菜单）</span>
            <ToggleSwitch
              checked={onlyThisApp}
              ariaLabel="仅在此应用在前台时执行"
              onChange={setOnlyThisApp}
            />
          </div>

          <input
            className="rh-input is-sm"
            type="search"
            placeholder="搜索菜单命令（如：隐藏侧边栏、新建、导出、全屏…）"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />

          {errorMsg && (
            <div className="rh-card-caption" style={{ color: "var(--bad)" }}>
              {errorMsg}
            </div>
          )}

          <div className="rh-menu-picker-list" role="listbox" aria-label="可用菜单命令">
            {loading ? (
              <div className="rh-menu-picker-empty">正在读取应用菜单栏…</div>
            ) : filteredMenus.length === 0 ? (
              <div className="rh-menu-picker-empty">
                {menus.length === 0 ? "请选择一个正在运行的应用并点「刷新菜单」。" : "没有匹配的菜单命令。"}
              </div>
            ) : (
              filteredMenus.map((entry) => {
                const isSelected =
                  selectedPath.length === entry.path.length &&
                  selectedPath.every((p, i) => p === entry.path[i]);
                return (
                  <button
                    key={entry.display}
                    type="button"
                    role="option"
                    aria-selected={isSelected}
                    className={`rh-menu-picker-item ${isSelected ? "is-selected" : ""}`}
                    onClick={() => {
                      setSelectedPath(entry.path);
                      setSelectedPathApp(selectedApp);
                      setManualDraft(entry.path.join(" / "));
                    }}
                    onDoubleClick={() => {
                      setSelectedPath(entry.path);
                      setSelectedPathApp(selectedApp);
                      onConfirm({
                        application: onlyThisApp ? selectedApp : "",
                        path: entry.path,
                      });
                    }}
                  >
                    <span className="rh-menu-picker-path">{entry.display}</span>
                    {entry.shortcut && (
                      <span className="rh-menu-picker-shortcut">{entry.shortcut}</span>
                    )}
                  </button>
                );
              })
            )}
          </div>

          <Disclosure
            label="高级：手动输入菜单路径（可选）"
            open={manualOpen}
            onToggle={() => setManualOpen((v) => !v)}
          >
            <div style={{ display: "flex", gap: 8 }}>
              <input
                className="rh-input is-sm"
                type="text"
                placeholder="用 / 分隔，例如：显示 / 隐藏侧边栏"
                value={manualDraft}
                onChange={(e) => {
                  setManualDraft(e.target.value);
                  const parts = e.target.value
                    .split("/")
                    .map((s) => s.trim())
                    .filter(Boolean);
                  setSelectedPath(parts);
                  setSelectedPathApp(selectedApp);
                }}
              />
            </div>
          </Disclosure>
        </div>

        <div className="rh-modal-footer">
          <span className="rh-card-caption">
            {hasValidSelectionForCurrentApp
              ? `已选：${selectedPath.join(" → ")}`
              : "双击任意菜单项可直接保存"}
          </span>
          <div className="rh-modal-footer-right">
            <button type="button" className="rh-btn" onClick={onClose}>
              取消
            </button>
            <button
              type="button"
              className="rh-btn is-primary"
              disabled={!hasValidSelectionForCurrentApp}
              onClick={() => commitPath(selectedPath)}
            >
              保存菜单命令
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
