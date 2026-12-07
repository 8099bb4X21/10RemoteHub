/**
 * Right-hand 328px Inspector modeled directly on 0.3.2 `ui/inspector.py`:
 * - Frozen top header: Segmented gesture selector (单击/双击/长按), key title & summary,
 *   contextual inline value editor, plain-language hint, clear/mute/test controls.
 * - Scrollable lower body: Dedicated Voice Key editor OR 2-column categorized 1-click Palette
 *   + collapsible 「名称与位置」 disclosure.
 */

import { useEffect, useMemo, useState } from "react";
import { mouseMoveStatus } from "../mouseMove";
import { nineKeyStatus } from "../nineKey";
import { listLaunchableApps, pickPathDialog, subscribeFileDrop } from "../api";
import {
  actionText,
  buildPalette,
  canRepeatSingleAction,
  chipHint,
  chipId,
  defaultActionForChip,
  effectiveButton,
  isMacPlatform,
  isVoiceButton,
  needsInlineEditor,
  platformUnsupported,
} from "../presentation";
import type {
  ActionData,
  AppLayerData,
  ButtonData,
  CommonActionEntry,
  GestureSlot,
  LaunchableAppInfo,
  RemoteData,
} from "../types";
import { AppMenuPickerModal, UiControlPickerModal } from "./AxPickerModals";
import { GridEditorModal, MacroEditorModal } from "./GridMacroModals";
import { Disclosure, SegmentedControl, ToggleSwitch } from "./Primitives";
import { formatChordReadable, ShortcutRecorder } from "./ShortcutRecorder";

interface InspectorProps {
  remote: RemoteData;
  button: ButtonData | null;
  layer: AppLayerData | null;
  gesture: GestureSlot;
  editMode: boolean;
  commonActions: CommonActionEntry[];
  commonMap: ReadonlyMap<string, string>;
  macShortcuts: string[];
  platform: string;
  onGestureChange: (g: GestureSlot) => void;
  onAssignAction: (gesture: GestureSlot, action: ActionData) => void;
  onClearAction: (gesture: GestureSlot) => void;
  onMuteInLayer: (gesture: GestureSlot) => void;
  onTestAction: (action: ActionData) => void;
  onUpdateVoice?: (patch: Partial<RemoteData["voice"]>) => void;
  onGoVoiceSettings: () => void;
  onRenameButton: (name: string) => void;
  onUpdateRect: (rect: [number, number, number, number]) => void;
  onToggleEditMode: (on: boolean) => void;
  onReplacePhoto: (file: File) => void;
  onRemoveButton: () => void;
  /** Reports an unsaved text draft (with its save callback) so the app can ask before leaving. */
  onPendingTextChange?: (pending: { save: () => void } | null) => void;
  /** Open the nine-key key registration panel for the current gesture. */
  onOpenNineKey?: () => void;
  /** Open the mouse-move key registration panel for the current gesture. */
  onOpenMouseMove?: () => void;
}

export function Inspector({
  remote,
  button,
  layer,
  gesture,
  editMode,
  commonActions,
  commonMap,
  macShortcuts,
  platform,
  onGestureChange,
  onAssignAction,
  onClearAction,
  onMuteInLayer,
  onTestAction,
  onUpdateVoice: _onUpdateVoice,
  onGoVoiceSettings,
  onRenameButton,
  onUpdateRect,
  onToggleEditMode,
  onReplacePhoto,
  onRemoveButton,
  onPendingTextChange,
  onOpenNineKey,
  onOpenMouseMove,
}: InspectorProps) {
  const [draftChip, setDraftChip] = useState<string | null>(null);

  const [textDraft, setTextDraft] = useState("");
  const [textEnter, setTextEnter] = useState(false);
  const [targetDraft, setTargetDraft] = useState("");
  const [appDraft, setAppDraft] = useState("");
  const [menuPathDraft, setMenuPathDraft] = useState("");
  const [nameDraft, setNameDraft] = useState("");
  const [detailsOpen, setDetailsOpen] = useState(false);
  const [gridModalOpen, setGridModalOpen] = useState(false);
  const [macroModalOpen, setMacroModalOpen] = useState(false);
  const [uiPickerOpen, setUiPickerOpen] = useState(false);
  const [menuPickerOpen, setMenuPickerOpen] = useState(false);
  const [browseError, setBrowseError] = useState("");
  const [launchableApps, setLaunchableApps] = useState<LaunchableAppInfo[]>([]);
  const [launchableLoading, setLaunchableLoading] = useState(false);
  const [appPickerOpen, setAppPickerOpen] = useState(false);
  const [appFilter, setAppFilter] = useState("");
  const [dropHover, setDropHover] = useState(false);

  const profileButtons =
    (remote?.profiles.find((p) => p.id === remote.active_profile_id) ?? remote?.profiles[0])?.buttons ?? [];
  const voiceKey = isVoiceButton(button);
  const effBtn = useMemo(() => (button ? effectiveButton(button, layer) : null), [button, layer]);

  const savedAction: ActionData = useMemo(() => {
    if (!button) return { kind: "none" };
    if (layer) {
      const ov = layer.overrides[button.id]?.[gesture];
      if (ov) return ov;
      return { kind: "none" };
    }
    return gesture === "single"
      ? button.action
      : gesture === "double"
        ? button.double_action
        : button.long_action;
  }, [button, layer, gesture]);

  const inheritedAction: ActionData | null = useMemo(() => {
    if (!button || !layer) return null;
    if (layer.overrides[button.id]?.[gesture]) return null;
    return gesture === "single"
      ? button.action
      : gesture === "double"
        ? button.double_action
        : button.long_action;
  }, [button, layer, gesture]);

  const activeChip = draftChip ?? chipId(savedAction);
  const unsupportedWhy = draftChip ? null : platformUnsupported(savedAction, platform);
  const mouseExclusive = Boolean(effBtn && effBtn.action.kind === "mouse");

  // Sync local field drafts when key / layer / gesture / savedAction changes
  useEffect(() => {
    setDraftChip(null);
    setTextDraft(savedAction.kind === "text" ? (savedAction.text ?? "") : "");
    setTextEnter(savedAction.kind === "text" ? Boolean(savedAction.enter) : false);
    setTargetDraft(savedAction.target ?? "");
    setAppDraft(savedAction.application ?? "");
    setMenuPathDraft(
      savedAction.kind === "app_menu"
        ? (((savedAction.spec as Record<string, unknown> | undefined)?.path as string[] | undefined) ?? []).join("/")
        : ""
    );
    setNameDraft(button?.name ?? "");
    setAppPickerOpen(false);
    setAppFilter("");
    setDropHover(false);
  }, [button?.id, layer?.id, gesture, savedAction]);

  const pathEditorOpen = !voiceKey && (activeChip === "toggle_app" || activeChip === "file");

  const loadLaunchableApps = async () => {
    setLaunchableLoading(true);
    setBrowseError("");
    try {
      const list = await listLaunchableApps();
      setLaunchableApps(list);
    } catch (err) {
      setBrowseError(String(err));
    } finally {
      setLaunchableLoading(false);
    }
  };

  useEffect(() => {
    if (!pathEditorOpen || !button) {
      setDropHover(false);
      return;
    }
    let alive = true;
    let unlisten: (() => void) | null = null;
    void subscribeFileDrop((ev) => {
      if (!alive) return;
      if (ev.type === "hover") {
        setDropHover(true);
      } else if (ev.type === "leave") {
        setDropHover(false);
      } else if (ev.type === "drop") {
        setDropHover(false);
        const first = ev.paths.find((p) => p.trim().length > 0)?.trim();
        if (!first) return;
        setBrowseError("");
        setTargetDraft(first);
        setDraftChip(null);
        setAppPickerOpen(false);
        onAssignAction(
          gesture,
          activeChip === "file"
            ? { kind: "file", target: first, application: appDraft.trim() }
            : { kind: "toggle_app", target: first }
        );
      }
    }).then((fn) => {
      if (alive) {
        unlisten = fn;
      } else {
        fn();
      }
    });
    return () => {
      alive = false;
      unlisten?.();
    };
  }, [pathEditorOpen, activeChip, button?.id, gesture, appDraft, onAssignAction]);

  const filteredLaunchableApps = useMemo(() => {
    const q = appFilter.trim().toLowerCase();
    if (!q) return launchableApps;
    return launchableApps.filter(
      (a) => a.name.toLowerCase().includes(q) || a.path.toLowerCase().includes(q)
    );
  }, [launchableApps, appFilter]);

  const textDirty =
    activeChip === "text" &&
    (textDraft !== (savedAction.kind === "text" ? (savedAction.text ?? "") : "") ||
      textEnter !== (savedAction.kind === "text" ? Boolean(savedAction.enter) : false));

  useEffect(() => {
    if (!onPendingTextChange) return;
    onPendingTextChange(
      textDirty && textDraft.length > 0
        ? { save: () => onAssignAction(gesture, { kind: "text", text: textDraft, enter: textEnter }) }
        : null
    );
  }, [textDirty, textDraft, textEnter, gesture, onAssignAction, onPendingTextChange]);
  useEffect(() => () => onPendingTextChange?.(null), [onPendingTextChange]);

  const palette = useMemo(
    () => buildPalette(commonActions, platform, gesture),
    [commonActions, platform, gesture]
  );

  const hasLayerOverride = Boolean(button && layer?.overrides[button.id]?.[gesture]);
  const canClear = layer ? hasLayerOverride : savedAction.kind !== "none";

  const handleChooseChip = (ident: string) => {
    if (!button || voiceKey) return;
    if (needsInlineEditor(ident)) {
      setDraftChip(ident);
      if (ident === "hold" || ident === "latch") {
        const mod = savedAction.kind === "hold" && savedAction.keys?.[0] ? savedAction.keys[0] : ident === "latch" ? "cmd" : "shift";
        onAssignAction(gesture, { kind: "hold", target: ident, keys: [mod] });
      } else if (ident === "nine_key") {
        // v0.3.1: register (or confirm auto-identified) keys first; the action is saved from there.
        setDraftChip(null);
        onOpenNineKey?.();
      } else if (ident === "mouse_move") {
        setDraftChip(null);
        onOpenMouseMove?.();
      }
      return;
    }
    setDraftChip(null);
    onAssignAction(gesture, defaultActionForChip(ident));
  };

  if (!button) {
    return (
      <aside className="rh-inspector">
        <div className="rh-inspector-head">
          <h3 className="rh-inspector-key-title">选择一个按键</h3>
          <div className="rh-inspector-summary">在左侧遥控器照片上点任意按键或引线。</div>
        </div>
      </aside>
    );
  }

  const gestureLabel = gesture === "single" ? "单击" : gesture === "double" ? "双击" : "长按";
  const baseGestureAction = button
    ? gesture === "single"
      ? button.action
      : gesture === "double"
        ? button.double_action
        : button.long_action
    : undefined;
  const baseGestureText =
    !baseGestureAction || baseGestureAction.kind === "none"
      ? "未设置"
      : actionText(baseGestureAction, commonMap, platform);
  const summaryText = textDirty
    ? `未保存 · 原动作保留：${actionText(savedAction, commonMap, platform)}`
    : layer && !hasLayerOverride
      ? `继承全局默认：${actionText(inheritedAction ?? { kind: "none" }, commonMap, platform)}`
      : `${gestureLabel}动作：${actionText(savedAction, commonMap, platform)}`;

  const modifierChoices = isMacPlatform(platform)
    ? [
        { id: "cmd", label: "⌘ Command" },
        { id: "ctrl", label: "⌃ Control" },
        { id: "alt", label: "⌥ Option" },
        { id: "shift", label: "⇧ Shift" },
      ]
    : [
        { id: "ctrl", label: "Ctrl" },
        { id: "alt", label: "Alt" },
        { id: "shift", label: "Shift" },
        { id: "cmd", label: "Win" },
      ];

  return (
    <aside className="rh-inspector" aria-label="按键动作检查器">
      {gridModalOpen && (
        <GridEditorModal
          buttonName={button.name}
          initialAction={savedAction.kind === "grid" ? savedAction : defaultActionForChip("grid")}
          commonActions={commonActions}
          macShortcuts={macShortcuts}
          platform={platform}
          onClose={() => setGridModalOpen(false)}
          onSave={(act) => {
            setGridModalOpen(false);
            setDraftChip(null);
            onAssignAction(gesture, act);
          }}
        />
      )}

      {macroModalOpen && (
        <MacroEditorModal
          buttonName={button.name}
          initialAction={savedAction.kind === "macro" ? savedAction : defaultActionForChip("macro")}
          commonActions={commonActions}
          macShortcuts={macShortcuts}
          platform={platform}
          onClose={() => setMacroModalOpen(false)}
          onSave={(act) => {
            setMacroModalOpen(false);
            setDraftChip(null);
            onAssignAction(gesture, act);
          }}
        />
      )}

      {uiPickerOpen && (
        <UiControlPickerModal
          initialAppId={
            savedAction.kind === "ui_element"
              ? (savedAction.application ?? layer?.app_id ?? "")
              : (layer?.app_id ?? "")
          }
          initialOp={
            savedAction.kind === "ui_element" && savedAction.target === "focus"
              ? "focus"
              : "press"
          }
          initialSpec={
            savedAction.kind === "ui_element"
              ? (savedAction.spec as {
                  app_name?: string;
                  role?: string;
                  label?: string;
                  signature?: string;
                } | null)
              : null
          }
          onClose={() => setUiPickerOpen(false)}
          onConfirm={(picked) => {
            setUiPickerOpen(false);
            setDraftChip(null);
            onAssignAction(gesture, {
              kind: "ui_element",
              application: picked.application || layer?.app_id || "",
              target: picked.op,
              spec: picked.spec,
            });
          }}
        />
      )}

      {menuPickerOpen && (
        <AppMenuPickerModal
          initialAppId={
            savedAction.kind === "app_menu"
              ? (savedAction.application ?? layer?.app_id ?? "")
              : (layer?.app_id ?? "")
          }
          initialPath={
            savedAction.kind === "app_menu"
              ? (((savedAction.spec as Record<string, unknown> | undefined)?.path as string[] | undefined) ?? [])
              : []
          }
          onClose={() => setMenuPickerOpen(false)}
          onConfirm={(picked) => {
            setMenuPickerOpen(false);
            setDraftChip(null);
            setMenuPathDraft(picked.path.join("/"));
            onAssignAction(gesture, {
              kind: "app_menu",
              application: picked.application,
              spec: { path: picked.path },
            });
          }}
        />
      )}

      {/* Frozen Top Header */}
      <div className="rh-inspector-head">
        <SegmentedControl
          compact
          ariaLabel="选择按键手势"
          value={voiceKey || mouseExclusive ? "single" : gesture}
          options={[
            {
              value: "single",
              label: "单击",
              tip: "轻按一下就执行。这个键若也设了「双击」，会稍等 0.28 秒确认没有第二下再执行。",
            },
            {
              value: "double",
              label: "双击",
              disabled: voiceKey || mouseExclusive,
              tip: voiceKey
                ? "语音键固定为按住说话，不能设置双击。"
                : mouseExclusive
                  ? "模拟鼠标会独占整颗按键，不能再设置双击。"
                  : "0.28 秒内连按两下时执行；不设置则这个键没有双击。",
            },
            {
              value: "long",
              label: "长按",
              disabled: voiceKey || mouseExclusive,
              tip: voiceKey
                ? "语音键固定为按住说话，不能设置长按。"
                : mouseExclusive
                  ? "模拟鼠标会独占整颗按键，不能再设置长按。"
                  : "按住超过 0.55 秒时执行，不用等松手；不设置则这个键没有长按。",
            },
          ]}
          onChange={(g) => onGestureChange(g)}
        />

        <div className="rh-inspector-key-row">
          <h3 className="rh-inspector-key-title">{button.name}</h3>
          {layer && (
            <span className="rh-card-caption">
              {hasLayerOverride ? `★ ${layer.name}` : "继承全局"}
            </span>
          )}
        </div>

        <div className={`rh-inspector-summary ${textDirty ? "is-dirty" : ""}`}>{summaryText}</div>

        {/* Inline Value Editor (only when selected action kind needs parameters) */}
        {!voiceKey && activeChip === "shortcut" && (
          <div className="rh-inline-editor">
            <ShortcutRecorder
              compact
              ariaLabel="录制按键或组合键"
              keys={savedAction.kind === "shortcut" ? (savedAction.keys ?? []) : []}
              platform={platform}
              allowModifierOnly={true}
              onRecorded={(chord) => {
                setDraftChip(null);
                onAssignAction(gesture, { kind: "shortcut", keys: chord });
              }}
            />
            <div className="rh-card-caption">
              支持只按修饰键的组合，例如 Ctrl + Shift 切换输入法。
            </div>
          </div>
        )}

        {!voiceKey && activeChip === "text" && (
          <div className="rh-inline-editor">
            <textarea
              className="rh-textarea"
              placeholder="输入按下此键时自动粘贴的文本（支持中文与多行）"
              value={textDraft}
              onChange={(e) => setTextDraft(e.target.value)}
            />
            <div className="rh-field-inline">
              <span className="rh-card-caption">输入后自动按回车发送</span>
              <ToggleSwitch
                checked={textEnter}
                ariaLabel="输入后自动按回车发送"
                onChange={setTextEnter}
              />
            </div>
            <div style={{ display: "flex", justifyContent: "flex-end" }}>
              <button
                type="button"
                className="rh-btn is-sm is-primary"
                title="保存后按键就把这段文字粘贴到当前光标处。"
                disabled={!textDraft.length}
                onClick={() => {
                  setDraftChip(null);
                  onAssignAction(gesture, { kind: "text", text: textDraft, enter: textEnter });
                }}
              >
                保存文本
              </button>
            </div>
          </div>
        )}

        {!voiceKey && (activeChip === "hold" || activeChip === "latch") && (
          <div className="rh-inline-editor">
            <label className="rh-field-label" htmlFor="rh-mod-select">
              选择要{activeChip === "hold" ? "按住" : "保持"}的修饰键
            </label>
            <select
              id="rh-mod-select"
              className="rh-select is-sm"
              value={savedAction.kind === "hold" ? (savedAction.keys?.[0] ?? "shift") : "shift"}
              onChange={(e) => {
                setDraftChip(null);
                onAssignAction(gesture, {
                  kind: "hold",
                  target: activeChip,
                  keys: [e.target.value],
                });
              }}
            >
              {modifierChoices.map((m) => (
                <option key={m.id} value={m.id}>
                  {m.label}
                </option>
              ))}
            </select>
          </div>
        )}

        {!voiceKey && (activeChip === "toggle_app" || activeChip === "file") && (
          <div className="rh-inline-editor">
            <div
              className={`rh-drop-zone${dropHover ? " is-over" : ""}`}
              role="button"
              tabIndex={0}
              onClick={async () => {
                if (activeChip === "toggle_app") {
                  const next = !appPickerOpen;
                  setAppPickerOpen(next);
                  if (next && launchableApps.length === 0) {
                    await loadLaunchableApps();
                  }
                } else {
                  setBrowseError("");
                  try {
                    const picked = await pickPathDialog("file");
                    if (picked) {
                      setTargetDraft(picked);
                      setDraftChip(null);
                      onAssignAction(gesture, {
                        kind: "file",
                        target: picked,
                        application: appDraft.trim(),
                      });
                    }
                  } catch (err) {
                    setBrowseError(String(err));
                  }
                }
              }}
              onKeyDown={(e) => {
                if (e.key === "Enter" || e.key === " ") {
                  e.preventDefault();
                  e.currentTarget.click();
                }
              }}
            >
              <div className="rh-drop-zone-title">
                {dropHover
                  ? "松手即可绑定此路径"
                  : activeChip === "toggle_app"
                    ? "把桌面应用图标拖到这里，或点此从列表选"
                    : "把要打开的文件拖到这里，或点此浏览"}
              </div>
              <div className="rh-drop-zone-sub">
                {activeChip === "toggle_app"
                  ? isMacPlatform(platform)
                    ? "支持直接拖入 .app，或从本机「应用程序」列表搜索"
                    : "支持直接拖入桌面快捷方式 / .exe，或从本机列表（含公用桌面）搜索"
                  : "支持任意文件或文件夹，拖入即自动保存"}
              </div>
            </div>

            {activeChip === "toggle_app" && (
              <div style={{ display: "flex", gap: 6 }}>
                <button
                  type="button"
                  className="rh-btn is-sm"
                  style={{ flex: 1 }}
                  onClick={async () => {
                    const next = !appPickerOpen;
                    setAppPickerOpen(next);
                    if (next && launchableApps.length === 0) {
                      await loadLaunchableApps();
                    }
                  }}
                >
                  {appPickerOpen ? "收起应用列表" : "从本机应用列表选…"}
                </button>
                <button
                  type="button"
                  className="rh-btn is-sm"
                  title="从磁盘浏览 .exe / .lnk / .app。"
                  onClick={async () => {
                    setBrowseError("");
                    try {
                      const picked = await pickPathDialog("app");
                      if (picked) {
                        setTargetDraft(picked);
                        setDraftChip(null);
                        setAppPickerOpen(false);
                        onAssignAction(gesture, { kind: "toggle_app", target: picked });
                      }
                    } catch (err) {
                      setBrowseError(String(err));
                    }
                  }}
                >
                  浏览磁盘…
                </button>
              </div>
            )}

            {activeChip === "toggle_app" && appPickerOpen && (
              <div className="rh-app-picker-panel">
                <div style={{ display: "flex", gap: 6 }}>
                  <input
                    className="rh-input is-sm"
                    style={{ flex: 1 }}
                    type="text"
                    placeholder="搜索应用名（如 微信、QQ、WorkBuddy）…"
                    value={appFilter}
                    onChange={(e) => setAppFilter(e.target.value)}
                    autoFocus
                  />
                  <button
                    type="button"
                    className="rh-btn is-sm"
                    disabled={launchableLoading}
                    onClick={() => void loadLaunchableApps()}
                  >
                    {launchableLoading ? "读取中…" : "刷新"}
                  </button>
                </div>
                <div className="rh-app-picker-list">
                  {launchableLoading && launchableApps.length === 0 ? (
                    <div className="rh-card-caption">正在扫描桌面、开始菜单与运行中应用…</div>
                  ) : filteredLaunchableApps.length === 0 ? (
                    <div className="rh-card-caption">未找到匹配的应用，可直接把桌面图标拖到上方虚线框内。</div>
                  ) : (
                    filteredLaunchableApps.map((item) => {
                      const tag =
                        item.source === "running"
                          ? "运行中"
                          : item.source === "desktop"
                            ? "桌面"
                            : item.source === "start_menu"
                              ? "开始菜单"
                              : item.source === "applications"
                                ? "应用程序"
                                : "";
                      return (
                        <button
                          key={`${item.name}-${item.path}`}
                          type="button"
                          className="rh-app-picker-item"
                          title={item.path}
                          onClick={() => {
                            setTargetDraft(item.path);
                            setDraftChip(null);
                            setAppPickerOpen(false);
                            setBrowseError("");
                            onAssignAction(gesture, { kind: "toggle_app", target: item.path });
                          }}
                        >
                          <span className="rh-app-picker-name">{item.name}</span>
                          {tag && (
                            <span
                              className={`rh-app-picker-tag${item.source === "running" ? " is-running" : ""}`}
                            >
                              {tag}
                            </span>
                          )}
                        </button>
                      );
                    })
                  )}
                </div>
              </div>
            )}

            <label className="rh-field-label" htmlFor="rh-target-path">
              {activeChip === "toggle_app" ? "应用程序路径（也可直接粘贴）" : "目标文件路径"}
            </label>
            <div style={{ display: "flex", gap: 6 }}>
              <input
                id="rh-target-path"
                className="rh-input is-sm"
                style={{ flex: 1 }}
                type="text"
                placeholder={
                  activeChip === "toggle_app"
                    ? isMacPlatform(platform)
                      ? "/Applications/Notes.app"
                      : "C:\\Program Files\\...\\app.exe"
                    : "选择、拖入或输入文件路径"
                }
                value={targetDraft}
                onChange={(e) => setTargetDraft(e.target.value)}
              />
              {activeChip === "file" && (
                <button
                  type="button"
                  className="rh-btn is-sm"
                  title="从磁盘上选择要打开的文件。"
                  onClick={async () => {
                    setBrowseError("");
                    try {
                      const picked = await pickPathDialog("file");
                      if (picked) {
                        setTargetDraft(picked);
                        setDraftChip(null);
                        onAssignAction(gesture, {
                          kind: "file",
                          target: picked,
                          application: appDraft.trim(),
                        });
                      }
                    } catch (err) {
                      setBrowseError(String(err));
                    }
                  }}
                >
                  浏览…
                </button>
              )}
            </div>
            {activeChip === "file" && (
              <div style={{ display: "flex", gap: 6 }}>
                <input
                  className="rh-input is-sm"
                  style={{ flex: 1 }}
                  type="text"
                  placeholder="打开方式（留空使用系统默认）"
                  value={appDraft}
                  onChange={(e) => setAppDraft(e.target.value)}
                />
                <button
                  type="button"
                  className="rh-btn is-sm"
                  title="从「应用程序」里选择要打开的 App。"
                  onClick={async () => {
                    setBrowseError("");
                    try {
                      const picked = await pickPathDialog("app");
                      if (picked) setAppDraft(picked);
                    } catch (err) {
                      setBrowseError(String(err));
                    }
                  }}
                >
                  选择 App…
                </button>
              </div>
            )}
            {browseError && (
              <div className="rh-card-caption" style={{ color: "var(--bad)" }}>
                {browseError}
              </div>
            )}
            <div style={{ display: "flex", justifyContent: "flex-end" }}>
              <button
                type="button"
                className="rh-btn is-sm is-primary"
                title="保存后按键就用上面的方式打开这个文件或 App。"
                disabled={!targetDraft.trim()}
                onClick={() => {
                  setDraftChip(null);
                  setAppPickerOpen(false);
                  onAssignAction(
                    gesture,
                    activeChip === "file"
                      ? { kind: "file", target: targetDraft.trim(), application: appDraft.trim() }
                      : { kind: "toggle_app", target: targetDraft.trim() }
                  );
                }}
              >
                保存路径
              </button>
            </div>
          </div>
        )}

        {!voiceKey && activeChip === "mac_shortcut" && (
          <div className="rh-inline-editor">
            <label className="rh-field-label" htmlFor="rh-mac-sc">
              选择或输入快捷指令名称
            </label>
            <input
              id="rh-mac-sc"
              className="rh-input is-sm"
              list="rh-mac-shortcuts-list"
              placeholder="例如：专注模式"
              value={targetDraft}
              onChange={(e) => setTargetDraft(e.target.value)}
            />
            <datalist id="rh-mac-shortcuts-list">
              {macShortcuts.map((s) => (
                <option key={s} value={s} />
              ))}
            </datalist>
            <div style={{ display: "flex", justifyContent: "flex-end" }}>
              <button
                type="button"
                className="rh-btn is-sm is-primary"
                title="保存后按键就运行这个快捷指令。"
                disabled={!targetDraft.trim()}
                onClick={() => {
                  setDraftChip(null);
                  onAssignAction(gesture, { kind: "mac_shortcut", target: targetDraft.trim() });
                }}
              >
                保存快捷指令
              </button>
            </div>
          </div>
        )}

        {!voiceKey && activeChip === "nine_key" && savedAction.kind === "nine_key" && (
          <div className="rh-inline-editor">
            <div className="rh-card-caption">{nineKeyStatus(profileButtons, savedAction.spec)}</div>
            <button
              type="button"
              className="rh-btn is-sm is-primary"
              title="重新指定遥控器上哪颗键对应九键的数字 0–9、方向、确定、退格和切换。"
              onClick={() => onOpenNineKey?.()}
            >
              调整九键键位…
            </button>
          </div>
        )}

        {!voiceKey && activeChip === "mouse_move" && savedAction.kind === "mouse_move" && (
          <div className="rh-inline-editor">
            <div className="rh-card-caption">
              {mouseMoveStatus(profileButtons, savedAction.spec, button.id)}
            </div>
            <button
              type="button"
              className="rh-btn is-sm is-primary"
              title="重新指定鼠标移动模式的上、下、左、右、确定及可选返回键（触发键不可与 5 个控制键重合）。"
              onClick={() => onOpenMouseMove?.()}
            >
              调整鼠标控制键…
            </button>
          </div>
        )}

        {!voiceKey && activeChip === "grid" && (
          <div className="rh-inline-editor">
            <div className="rh-mini-grid-3x3">
              {Array.from({ length: 9 }, (_, i) => {
                const cell = savedAction.kind === "grid" ? savedAction.cells?.[i] : undefined;
                const empty = !cell || cell.action.kind === "none";
                const label = empty ? `${i + 1} · 空` : `${i + 1} · ${cell.title || "已设"}`;
                return (
                  <button
                    key={i}
                    type="button"
                    className={`rh-mini-grid-tile ${empty ? "is-empty" : ""}`}
                    title={empty ? `第 ${i + 1} 格还没有动作，点击设置` : `第 ${i + 1} 格：${cell.title || "已设置动作"}，点击修改`}
                    onClick={() => setGridModalOpen(true)}
                  >
                    {label}
                  </button>
                );
              })}
            </div>
            <button
              type="button"
              className="rh-btn is-sm is-primary"
              title="设置 3×3 面板每一格的名字和动作；按遥控器数字 1–9 直接执行对应格。"
              onClick={() => setGridModalOpen(true)}
            >
              配置九宫格…
            </button>
          </div>
        )}

        {!voiceKey && activeChip === "macro" && (
          <div className="rh-inline-editor">
            <div className="rh-card-caption">
              {savedAction.kind === "macro" && savedAction.steps?.length
                ? `已编排 ${savedAction.steps.length} 步连续动作`
                : "点击下方按钮编排 1–8 步连续动作"}
            </div>
            <button
              type="button"
              className="rh-btn is-sm is-primary"
              title="按顺序编排最多 8 步操作（按键、文本、等待等）；执行中按返回键可随时中止。"
              onClick={() => setMacroModalOpen(true)}
            >
              配置动作链…
            </button>
          </div>
        )}

        {!voiceKey && activeChip === "ui_element" && (
          <div className="rh-inline-editor">
            {savedAction.kind === "ui_element" && savedAction.spec ? (
              <div className="rh-card-caption">
                已绑定{savedAction.target === "focus" ? "聚焦" : "点击"}控件：
                <strong>
                  {String((savedAction.spec as Record<string, unknown>).label ?? "界面控件")}
                </strong>
                {String((savedAction.spec as Record<string, unknown>).app_name ?? "") ||
                savedAction.application
                  ? `（${String((savedAction.spec as Record<string, unknown>).app_name ?? "") || savedAction.application}）`
                  : ""}
              </div>
            ) : (
              <div className="rh-card-caption">
                支持悬停自动捕捉目标软件中的任意按钮或输入框（无需手动输入）。
              </div>
            )}
            <button
              type="button"
              className="rh-btn is-sm is-primary"
              title="在屏幕上指定一个按钮或区域：按键时直接点击它，或把焦点移到它（如滚动区、输入框）。"
              onClick={() => setUiPickerOpen(true)}
            >
              {savedAction.kind === "ui_element" ? "重新指定界面控件…" : "指定界面控件…"}
            </button>
          </div>
        )}

        {!voiceKey && activeChip === "app_menu" && (
          <div className="rh-inline-editor">
            {savedAction.kind === "app_menu" &&
            (((savedAction.spec as Record<string, unknown> | undefined)?.path as string[] | undefined)
              ?.length ?? 0) >= 2 ? (
              <div className="rh-card-caption">
                已选菜单：
                <strong>
                  {(
                    ((savedAction.spec as Record<string, unknown> | undefined)?.path as
                      | string[]
                      | undefined) ?? []
                  ).join(" → ")}
                </strong>
                {savedAction.application ? `（仅限 ${savedAction.application}）` : "（前台任意应用）"}
              </div>
            ) : (
              <div className="rh-card-caption">
                从运行中的应用顶部菜单栏里直接点选命令，支持任意层级子菜单。
              </div>
            )}
            <div style={{ display: "flex", gap: 6 }}>
              <button
                type="button"
                className="rh-btn is-sm is-primary"
                title="从目标应用顶部菜单栏里点选一个命令；以后按键就直接执行它，不占用快捷键。"
                style={{ flex: 1 }}
                onClick={() => setMenuPickerOpen(true)}
              >
                {menuPathDraft ? "重新选择菜单命令…" : "选择菜单命令…"}
              </button>
            </div>
          </div>
        )}

        {unsupportedWhy && (
          <div className="rh-inspector-hint is-warn" role="note">
            当前系统无法执行这个动作：{unsupportedWhy}。配置已保留，可以改选其他动作。
          </div>
        )}
        <div className="rh-inspector-hint">
          {voiceKey ? (
            "语音键固定负责开始与结束语音输入（单次最长 60 秒），不会与其他按键冲突。"
          ) : activeChip === "repeat_single" && effBtn ? (
            effBtn.action.kind === "none" ? (
              "当前尚未设置「单击」动作；请先切回「单击」选一个动作，按住就会连续触发它。"
            ) : !canRepeatSingleAction(effBtn.action) ? (
              `当前单击动作（${actionText(effBtn.action, commonMap, platform)}）不支持连续重复。可以连发的是按键/组合键、文本，以及滚动、翻页、音量、切歌、标签页、窗口、桌面切换和撤销这类常见操作。`
            ) : (
              `按住不放将每隔 80ms 连续触发单击动作「${actionText(effBtn.action, commonMap, platform)}」，松手即停（可与双击共存）。`
            )
          ) : (
            chipHint(activeChip, platform)
          )}
        </div>

        {!voiceKey && (
          <div className="rh-inspector-actions">
            {canClear && (
              <button
                type="button"
                className="rh-btn is-sm is-danger"
                title={layer ? `移除此应用对${gestureLabel}的覆盖，恢复全局默认（${baseGestureText}）` : "只清除当前手势；另外两种手势的设置保留"}
                onClick={() => {
                  setDraftChip(null);
                  onClearAction(gesture);
                }}
              >
                {layer ? "恢复继承全局" : `清除${gestureLabel}`}
              </button>
            )}
            {layer && (
              <button
                type="button"
                className="rh-btn is-sm is-quiet"
                title="只在此应用中屏蔽当前手势，不影响全局默认"
                onClick={() => {
                  setDraftChip(null);
                  onMuteInLayer(gesture);
                }}
              >
                此应用无操作
              </button>
            )}
            <span className="rh-spacer" />
            {savedAction.kind !== "none" &&
              savedAction.kind !== "voice" &&
              savedAction.kind !== "repeat_single" && (
                <button
                  type="button"
                  className="rh-btn is-sm"
                  title="立刻执行一次当前动作，看看效果；不用拿起遥控器。"
                  onClick={() => onTestAction(savedAction)}
                >
                  测试
                </button>
              )}
          </div>
        )}
      </div>

      {/* Scrollable Lower Body */}
      <div className="rh-inspector-body">
        {voiceKey ? (
          <div className="rh-card-body">
            <div className="rh-voice-summary-card">
              <div className="rh-voice-summary-row">
                <span className="rh-field-label">麦克风来源</span>
                <strong>
                  {remote.voice.mic_source === "remote"
                    ? "用遥控器麦克风"
                    : remote.voice.mic_source === "computer"
                      ? "用电脑麦克风"
                      : "未启用"}
                </strong>
              </div>
              {remote.voice.mic_source !== "disabled" && (
                <>
                  <div className="rh-voice-summary-row">
                    <span className="rh-field-label">语音软件唤起键</span>
                    <strong>
                      {remote.voice.trigger_mode === "manual"
                        ? "手动控制识别软件"
                        : formatChordReadable(remote.voice.trigger_keys, platform)}
                    </strong>
                  </div>
                  <div className="rh-voice-summary-row">
                    <span className="rh-field-label">怎么说话</span>
                    <strong>
                      {remote.voice.record_mode === "hold" ? "按住说话" : "按一下切换"}
                    </strong>
                  </div>
                </>
              )}
            </div>

            <div className="rh-card-caption">
              所有语音麦克风、唤起快捷键和识别软件对齐设置统一在「语音设置」页面管理，避免多处修改产生混淆。
            </div>

            <button
              type="button"
              className="rh-btn is-primary"
              title="麦克风来源、识别软件的唤起键和录音方式（按住说话或按一下开始/再按结束）都在「语音设置」页调整。"
              onClick={onGoVoiceSettings}
            >
              前往「语音设置」配置 →
            </button>
          </div>
        ) : (
          <>
            <div className="rh-side-caption">选择当前手势要执行的动作</div>
            {palette.map((group) => (
              <div key={group.group} className="rh-palette-group">
                <div className="rh-palette-group-title">{group.group}</div>
                <div className="rh-palette-grid">
                  {group.items.map((item) => (
                    <button
                      key={item.id}
                      type="button"
                      title={chipHint(item.id, platform)}
                      className={`rh-chip ${activeChip === item.id ? "is-active" : ""}`}
                      onClick={() => handleChooseChip(item.id)}
                    >
                      {item.title}
                    </button>
                  ))}
                </div>
              </div>
            ))}
          </>
        )}

        {/* Collapsible 「名称与位置」 (hidden while editing an App Layer, per DESIGN.md) */}
        {!layer && (
          <div style={{ borderTop: "1px solid var(--line)", paddingTop: 10 }}>
            <Disclosure
              label="名称与位置"
              open={detailsOpen}
              onToggle={() => setDetailsOpen((v) => !v)}
            >
              <div className="rh-field-stack">
                <label className="rh-field-label" htmlFor="rh-btn-name">
                  按键名称
                </label>
                <input
                  id="rh-btn-name"
                  className="rh-input is-sm"
                  type="text"
                  value={nameDraft}
                  onChange={(e) => setNameDraft(e.target.value)}
                  onBlur={() => {
                    const trimmed = nameDraft.trim();
                    if (trimmed && trimmed !== button.name) onRenameButton(trimmed);
                  }}
                />
              </div>

              <div className="rh-field-inline">
                <span className="rh-field-label">在照片上框选位置</span>
                <ToggleSwitch
                  checked={editMode}
                  ariaLabel="在照片上框选位置"
                  onChange={onToggleEditMode}
                />
              </div>

              <div className="rh-rect-grid">
                {(["X", "Y", "宽", "高"] as const).map((axis, idx) => (
                  <label key={axis} className="rh-rect-input">
                    <span>{axis}</span>
                    <input
                      type="number"
                      step={0.5}
                      min={0}
                      max={100}
                      value={Number((button.rect[idx] * 100).toFixed(1))}
                      onChange={(e) => {
                        const pct = Math.max(0, Math.min(100, Number(e.target.value) || 0));
                        const next: [number, number, number, number] = [...button.rect];
                        next[idx] = Number((pct / 100).toFixed(4));
                        onUpdateRect(next);
                      }}
                    />
                    <span>%</span>
                  </label>
                ))}
              </div>

              <div className="rh-field-stack">
                <div className="rh-field-inline">
                  <span className="rh-field-label">初始按键报文</span>
                  <span className="rh-card-caption">
                    {button.raw_packet?.source === "captured"
                      ? "已实测记录"
                      : button.raw_packet?.press_hex
                        ? "已记录（导出时保留）"
                        : "首次按下后自动记录"}
                  </span>
                </div>
                {button.raw_packet?.press_hex && (
                  <code className="rh-mono" style={{ fontSize: 11, wordBreak: "break-all" }}>
                    {button.raw_packet.press_hex}
                    {button.raw_packet.release_hex ? ` / ${button.raw_packet.release_hex}` : ""}
                  </code>
                )}
              </div>

              <div className="rh-field-inline">
                <label className="rh-btn is-sm" style={{ cursor: "pointer" }}>
                  更换照片…
                  <input
                    type="file"
                    accept="image/png,image/jpeg,image/webp"
                    style={{ display: "none" }}
                    onChange={(e) => {
                      const f = e.target.files?.[0];
                      if (f) onReplacePhoto(f);
                      e.target.value = "";
                    }}
                  />
                </label>
                <button
                  type="button"
                  className="rh-link-btn is-danger"
                  onClick={onRemoveButton}
                >
                  移除这个键
                </button>
              </div>
            </Disclosure>
          </div>
        )}
      </div>
    </aside>
  );
}
