/**
 * Dedicated V0.3.2-parity Chat-Input Auto-Focus Settings Card:
 * - Global toggle: auto-focus when switching back to enabled chat apps
 * - Voice toggle: auto-focus right before starting voice dictation
 * - Explicit app whitelist selectable from running apps, with per-app manual
 *   「学习输入框」 / 「学习聊天记录区域」 hover pickers, 「翻页键滚动聊天记录」 and the latest
 *   focus outcome per app.
 */

import { useCallback, useEffect, useRef, useState } from "react";
import {
  getChatFocusSnapshot,
  getChatFocusStatus,
  listRunningApps,
  reloadChatFocusSnapshot,
  saveChatFocusConfig,
} from "../api";
import type { ChatFocusConfigData, ChatFocusStatusEntry, RunningAppInfo } from "../types";
import { UiControlPickerModal } from "./AxPickerModals";
import { SettingCard, SettingRow, StatusPill, ToggleSwitch } from "./Primitives";

interface ChatFocusCardProps {
  onTell: (msg: string, isError?: boolean) => void;
  onSyncVoiceAutoFocus?: (enabled: boolean) => void;
}

export function ChatFocusCard({ onTell }: ChatFocusCardProps) {
  const [config, setConfig] = useState<ChatFocusConfigData>({
    enabled: false,
    voice_auto_focus: true,
    apps: {},
  });
  const [configLoaded, setConfigLoaded] = useState(false);
  const [configLoadError, setConfigLoadError] = useState<string | null>(null);
  const [appsLoadWarn, setAppsLoadWarn] = useState<string | null>(null);
  const [runningApps, setRunningApps] = useState<RunningAppInfo[]>([]);
  const [selectedAddApp, setSelectedAddApp] = useState("");
  const [pickingForApp, setPickingForApp] = useState<{
    appId: string;
    name: string;
    kind: "composer" | "history";
  } | null>(null);
  const [statuses, setStatuses] = useState<Record<string, ChatFocusStatusEntry>>({});

  // What chat focus last did in each listed app, refreshed while this page is open.
  useEffect(() => {
    let alive = true;
    const poll = async () => {
      const list = await getChatFocusStatus();
      if (alive) setStatuses(Object.fromEntries(list.map((e) => [e.app, e])));
    };
    void poll();
    const timer = window.setInterval(() => void poll(), 1500);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, []);

  const latestConfigRef = useRef<ChatFocusConfigData>(config);
  latestConfigRef.current = config;
  const ackedConfigRef = useRef<ChatFocusConfigData>(config);
  const chatRevisionRef = useRef<string | null>(null);
  const editRevRef = useRef(0);
  const saveChainRef = useRef<Promise<void>>(Promise.resolve());

  const loadInitial = useCallback(async (forceReload = false) => {
    setConfigLoadError(null);
    setAppsLoadWarn(null);
    const [cfgRes, appsRes] = await Promise.allSettled([
      forceReload ? reloadChatFocusSnapshot() : getChatFocusSnapshot(),
      listRunningApps(),
    ]);

    let loadedCfg: ChatFocusConfigData | null = null;
    if (cfgRes.status === "fulfilled") {
      loadedCfg = cfgRes.value.config;
      chatRevisionRef.current = cfgRes.value.revision;
      latestConfigRef.current = cfgRes.value.config;
      ackedConfigRef.current = cfgRes.value.config;
      setConfig(cfgRes.value.config);
      setConfigLoaded(true);
    } else {
      chatRevisionRef.current = null;
      setConfigLoaded(false);
      setConfigLoadError(
        `读取聊天输入框配置失败，已锁定编辑以保护原配置：${String(cfgRes.reason)}`
      );
    }

    if (appsRes.status === "fulfilled") {
      const apps = appsRes.value;
      setRunningApps(apps);
      if (apps.length > 0) {
        const refApps = loadedCfg?.apps ?? latestConfigRef.current.apps;
        const firstUnadded = apps.find((a) => !refApps[a.app_id]);
        setSelectedAddApp((cur) =>
          cur && apps.some((a) => a.app_id === cur) ? cur : firstUnadded?.app_id ?? apps[0].app_id
        );
      }
    } else {
      setAppsLoadWarn(`未能枚举运行中的应用（不影响已保存的白名单）：${String(appsRes.reason)}`);
    }
  }, []);

  useEffect(() => {
    void loadInitial();
  }, [loadInitial]);

  const persist = (
    updater: (cur: ChatFocusConfigData) => ChatFocusConfigData,
    successMsg: string
  ) => {
    if (!configLoaded) {
      onTell("配置尚未加载完成，已阻止覆盖原文件，请先重试加载。", true);
      return;
    }
    const rev = ++editRevRef.current;
    const prev = latestConfigRef.current;
    const next = updater(prev);
    latestConfigRef.current = next;
    setConfig(next);

    // Serialize saves strictly in order; an older failed save MUST NEVER roll back a newer
    // queued or already-committed edit (`rev < editRevRef.current`)!
    saveChainRef.current = saveChainRef.current
      .catch(() => {})
      .then(async () => {
        try {
          const nextRev = await saveChatFocusConfig(next, chatRevisionRef.current);
          if (nextRev !== null) {
            chatRevisionRef.current = nextRev;
          }
          ackedConfigRef.current = next;
          if (rev === editRevRef.current) {
            latestConfigRef.current = next;
            setConfig(next);
          }
          onTell(successMsg);
        } catch (err) {
          if (rev === editRevRef.current) {
            const fallback = ackedConfigRef.current;
            latestConfigRef.current = fallback;
            setConfig(fallback);
          }
          onTell(String(err), true);
        }
      });
  };

  const configuredEntries = Object.entries(config.apps);
  const addableApps = runningApps.filter((a) => !config.apps[a.app_id]);

  return (
    <>
      {pickingForApp && (
        <UiControlPickerModal
          title={
            pickingForApp.kind === "history"
              ? `学习「${pickingForApp.name}」的聊天记录区域`
              : `学习「${pickingForApp.name}」的聊天输入框`
          }
          initialAppId={pickingForApp.appId}
          initialOp={pickingForApp.kind === "history" ? "history" : "composer"}
          lockOp
          lockApp
          initialSpec={
            pickingForApp.kind === "history"
              ? config.apps[pickingForApp.appId]?.history_spec ?? null
              : config.apps[pickingForApp.appId]?.spec ?? null
          }
          onClose={() => setPickingForApp(null)}
          onConfirm={(picked) => {
            const { appId: targetId, name: targetName, kind } = pickingForApp;
            setPickingForApp(null);
            persist(
              (cur) => {
                const prevEntry = cur.apps[targetId];
                const base = prevEntry ?? { name: targetName, mode: "auto", enabled: true };
                const nextEntry =
                  kind === "history"
                    ? { ...base, history_spec: picked.spec }
                    : { ...base, mode: "manual", enabled: true, spec: picked.spec, locator: undefined };
                return { ...cur, apps: { ...cur.apps, [targetId]: nextEntry } };
              },
              kind === "history"
                ? `已学会「${targetName}」的聊天记录区域`
                : `已学会「${targetName}」的聊天输入框`
            );
          }}
        />
      )}

      <SettingCard
        title="聊天输入框自动聚焦"
        caption="在微信、飞书、Slack 等桌面聊天软件里自动把光标放回输入框，避免切回窗口或按语音键时打字漏字。"
        badge={
          <StatusPill tone={config.enabled || config.voice_auto_focus ? "ok" : "neutral"}>
            {config.enabled
              ? `已启用（${configuredEntries.filter(([, e]) => e.enabled).length || "自动"}）`
              : config.voice_auto_focus
                ? "仅语音前聚焦"
                : "未开启"}
          </StatusPill>
        }
      >
        {configLoadError && (
          <div className="rh-field-inline" style={{ marginBottom: 10, color: "var(--bad)" }}>
            <span className="rh-card-caption" style={{ color: "var(--bad)" }}>
              {configLoadError}
            </span>
            <button type="button" className="rh-btn is-sm" onClick={() => void loadInitial(true)}>
              重试加载
            </button>
          </div>
        )}
        {appsLoadWarn && !configLoadError && (
          <div className="rh-card-caption" style={{ color: "var(--warn)", marginBottom: 8 }}>
            {appsLoadWarn}
          </div>
        )}
        <SettingRow
          bordered={false}
          title="切换回聊天应用时自动聚焦输入框"
          description="从其他窗口切回下方勾选的聊天软件时，自动将光标放回消息输入框（正在弹窗或编辑其他内容时会自动让位）。"
          control={
            <ToggleSwitch
              checked={config.enabled}
              disabled={!configLoaded}
              ariaLabel="切换回聊天应用时自动聚焦输入框"
              onChange={(enabled) =>
                persist(
                  (cur) => ({ ...cur, enabled }),
                  enabled ? "已开启切回聊天软件自动聚焦" : "已关闭切回聊天软件自动聚焦"
                )
              }
            />
          }
        />

        <SettingRow
          title="按语音键前自动聚焦聊天输入框"
          description="按下遥控器语音键准备说话时，先自动把光标放回聊天输入框再开始听写。"
          control={
            <ToggleSwitch
              checked={config.voice_auto_focus}
              disabled={!configLoaded}
              ariaLabel="按语音键前自动聚焦聊天输入框"
              onChange={(voice_auto_focus) => {
                if (!configLoaded) return;
                // `save_chat_focus_config` transactionally commits BOTH `chat-focus.json` and
                // `remotes.json` and emits `LibraryChanged`, avoiding dual-save CAS races (R10-06).
                persist(
                  (cur) => ({ ...cur, voice_auto_focus }),
                  voice_auto_focus ? "已开启语音前自动聚焦输入框" : "已关闭语音前自动聚焦输入框"
                );
              }}
            />
          }
        />

        <div className="rh-chat-focus-whitelist">
          <div className="rh-field-inline" style={{ marginBottom: 8 }}>
            <span className="rh-field-label">生效应用白名单（可选，可为指定软件手动框定聊天输入框）</span>
            <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
              <select
                className="rh-select is-sm"
                aria-label="选择要加入白名单的运行中应用"
                value={selectedAddApp}
                disabled={!configLoaded}
                onChange={(e) => setSelectedAddApp(e.target.value)}
              >
                {addableApps.length === 0 ? (
                  <option value="">暂无更多运行中的应用</option>
                ) : (
                  addableApps.map((a) => (
                    <option key={a.app_id} value={a.app_id}>
                      {a.name}
                    </option>
                  ))
                )}
              </select>
              <button
                type="button"
                className="rh-btn is-sm is-primary"
                disabled={!configLoaded || !selectedAddApp || !addableApps.some((a) => a.app_id === selectedAddApp)}
                onClick={() => {
                  const chosen = runningApps.find((a) => a.app_id === selectedAddApp);
                  if (!chosen) return;
                  const remaining = addableApps.filter((a) => a.app_id !== chosen.app_id);
                  setSelectedAddApp(remaining[0]?.app_id ?? "");
                  persist(
                    (cur) => ({
                      ...cur,
                      apps: {
                        ...cur.apps,
                        [chosen.app_id]: {
                          name: chosen.name,
                          mode: "auto",
                          enabled: true,
                          spec: null,
                        },
                      },
                    }),
                    `已将「${chosen.name}」加入聊天输入框聚焦列表`
                  );
                }}
              >
                + 添加应用
              </button>
              <button
                type="button"
                className="rh-btn is-sm"
                onClick={async () => {
                  try {
                    const list = await listRunningApps();
                    setRunningApps(list);
                    setAppsLoadWarn(null);
                    const nextAdd = list.find((a) => !latestConfigRef.current.apps[a.app_id]);
                    if (nextAdd) setSelectedAddApp(nextAdd.app_id);
                    onTell(`已刷新运行中的应用（共 ${list.length} 个）`);
                  } catch (err) {
                    setAppsLoadWarn(String(err));
                    onTell(String(err), true);
                  }
                }}
              >
                刷新
              </button>
            </div>
          </div>

          {configuredEntries.length === 0 ? (
            <div className="rh-card-caption">
              当前未指定特定应用；开启上方开关时将自动适配常见聊天软件（微信、飞书、钉钉、Slack、Telegram 等）。若某款软件未能自动识别，点上方「+ 添加应用」后即可手动指定它的聊天输入框。
            </div>
          ) : (
            <div className="rh-chat-focus-list">
              {configuredEntries.map(([appId, entry]) => (
                <div key={appId} className="rh-chat-focus-row">
                  <div className="rh-chat-focus-info">
                    <ToggleSwitch
                      checked={entry.enabled}
                      disabled={!configLoaded}
                      ariaLabel={`启用 ${entry.name} 自动聚焦`}
                      onChange={(enabled) => {
                        persist(
                          (cur) => ({
                            ...cur,
                            apps: {
                              ...cur.apps,
                              [appId]: { ...(cur.apps[appId] ?? entry), enabled },
                            },
                          }),
                          `${enabled ? "已启用" : "已暂停"}「${entry.name}」自动聚焦`
                        );
                      }}
                    />
                    <div>
                      <div style={{ fontWeight: 600, fontSize: 13 }}>{entry.name}</div>
                      <div className="rh-card-caption">
                        {entry.spec?.signature && !entry.spec.signature.startsWith("struct:")
                          ? "输入框：旧版学习记录，容易失效，请点「重新学习输入框」学一次"
                          : entry.spec?.signature
                          ? `输入框：已学习（${entry.spec.label || entry.spec.role}）`
                          : entry.mode === "manual" && entry.locator
                            ? "检测到旧版手动定位规则，请点「重新学习输入框」完成升级"
                            : "输入框：自动识别"}
                        {" · "}
                        {entry.history_spec?.signature ? "聊天记录区域：已学习" : "聊天记录区域：自动识别"}
                      </div>
                      {statuses[appId] && (
                        <div
                          className="rh-card-caption"
                          style={{
                            color: ["restored", "already"].includes(statuses[appId].code)
                              ? "var(--good)"
                              : ["manual_needed", "rebind", "unavailable"].includes(statuses[appId].code)
                                ? "var(--warn)"
                                : undefined,
                          }}
                        >
                          最近一次：{statuses[appId].message}
                        </div>
                      )}
                      <label
                        className="rh-card-caption"
                        style={{ display: "flex", alignItems: "center", gap: 6, marginTop: 4 }}
                      >
                        <ToggleSwitch
                          checked={Boolean(entry.page_scroll)}
                          disabled={!configLoaded}
                          ariaLabel={`${entry.name} 翻页键滚动聊天记录`}
                          onChange={(page_scroll) =>
                            persist(
                              (cur) => ({
                                ...cur,
                                apps: {
                                  ...cur.apps,
                                  [appId]: { ...(cur.apps[appId] ?? entry), page_scroll },
                                },
                              }),
                              page_scroll
                                ? `「${entry.name}」在前台时，向上/向下翻页改为滚动聊天记录`
                                : `「${entry.name}」的翻页键恢复为普通翻页`
                            )
                          }
                        />
                        翻页键滚动聊天记录（输入框保持光标，看完直接说话）
                      </label>
                    </div>
                  </div>
                  <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
                    <button
                      type="button"
                      className="rh-btn is-sm"
                      disabled={!configLoaded}
                      onClick={() => setPickingForApp({ appId, name: entry.name, kind: "composer" })}
                    >
                      {entry.spec?.signature || entry.locator ? "重新学习输入框…" : "学习输入框…"}
                    </button>
                    <button
                      type="button"
                      className="rh-btn is-sm"
                      disabled={!configLoaded}
                      onClick={() => setPickingForApp({ appId, name: entry.name, kind: "history" })}
                    >
                      {entry.history_spec?.signature ? "重新学习聊天记录区域…" : "学习聊天记录区域…"}
                    </button>
                    {Boolean(entry.history_spec?.signature) && (
                      <button
                        type="button"
                        className="rh-btn is-sm is-quiet"
                        disabled={!configLoaded}
                        onClick={() =>
                          persist(
                            (cur) => ({
                              ...cur,
                              apps: {
                                ...cur.apps,
                                [appId]: { ...(cur.apps[appId] ?? entry), history_spec: null },
                              },
                            }),
                            `「${entry.name}」的聊天记录区域恢复为自动识别`
                          )
                        }
                      >
                        记录区自动
                      </button>
                    )}
                    {Boolean(entry.spec?.signature || entry.locator) && (
                      <button
                        type="button"
                        className="rh-btn is-sm is-quiet"
                        disabled={!configLoaded}
                        onClick={() => {
                          persist(
                            (cur) => ({
                              ...cur,
                              apps: {
                                ...cur.apps,
                                [appId]: {
                                  ...(cur.apps[appId] ?? entry),
                                  mode: "auto",
                                  spec: null,
                                  locator: undefined,
                                },
                              },
                            }),
                            `已恢复「${entry.name}」为自动识别模式`
                          );
                        }}
                      >
                        输入框自动
                      </button>
                    )}
                    <button
                      type="button"
                      className="rh-link-btn is-danger"
                      disabled={!configLoaded}
                      onClick={() => {
                        persist(
                          (cur) => {
                            const nextApps = { ...cur.apps };
                            delete nextApps[appId];
                            return { ...cur, apps: nextApps };
                          },
                          `已移出「${entry.name}」`
                        );
                      }}
                    >
                      移除
                    </button>
                  </div>
                </div>
              ))}
            </div>
          )}
        </div>
      </SettingCard>
    </>
  );
}
