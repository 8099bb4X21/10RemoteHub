/**
 * Standalone transparent floating HUD window (`index.html#hud`).
 * Always-on-top, non-focus-stealing, click-through OS overlay so Nine-Grid,
 * Nine-Key Pinyin, Cheat Sheet, and App Switcher remain visible over ANY foreground app.
 */

import { useEffect, useMemo, useRef, useState } from "react";
import {
  getHudSnapshot,
  hudReportSize,
  listCommonActions,
  loadLibrarySnapshot,
  subscribeRuntimeEvents,
} from "../api";
import type { CommonActionEntry, HudSnapshot, RemoteLibraryData } from "../types";
import { HudOverlay } from "./HudOverlay";

export function HudWindow() {
  const [hud, setHud] = useState<HudSnapshot>({ kind: "hidden" });
  const rootRef = useRef<HTMLDivElement | null>(null);
  // input_overlays preferences: 底板不透明度 (65–100) and 精简候选条.
  const [prefs, setPrefs] = useState<{ opacity: number; compact: boolean }>({ opacity: 88, compact: false });
  // The cheat sheet draws the remote photo with callouts from the saved library.
  const [library, setLibrary] = useState<RemoteLibraryData | null>(null);
  const [commonActions, setCommonActions] = useState<CommonActionEntry[]>([]);
  const commonMap = useMemo(() => new Map(commonActions.map((c) => [c.target, c.name])), [commonActions]);
  const platform = useMemo(() => {
    const ua = typeof navigator !== "undefined" ? navigator.userAgent : "";
    return /Windows/i.test(ua) ? "win32" : /Mac/i.test(ua) ? "darwin" : "linux";
  }, []);
  const loadPrefs = () => {
    void loadLibrarySnapshot()
      .then(({ library }) => {
        setLibrary(library);
        const p = (library.settings?.input_overlays ?? {}) as Record<string, unknown>;
        const op = typeof p.opacity === "number" ? Math.min(100, Math.max(65, p.opacity)) : 88;
        setPrefs({ opacity: op, compact: p.nine_compact === true });
      })
      .catch(() => undefined);
  };

  // Report the content's real size; the backend sizes and places the window from it.
  useEffect(() => {
    const el = rootRef.current;
    if (!el || hud.kind === "hidden") return;
    let raf = 0;
    const report = () => {
      cancelAnimationFrame(raf);
      raf = requestAnimationFrame(() => {
        const r = el.getBoundingClientRect();
        if (r.width > 0 && r.height > 0) void hudReportSize(hud.kind, r.width, r.height);
      });
    };
    report();
    const ro = new ResizeObserver(report);
    ro.observe(el);
    return () => {
      cancelAnimationFrame(raf);
      ro.disconnect();
    };
  }, [hud.kind]);

  useEffect(() => {
    document.documentElement.classList.add("rh-hud-window");
    document.body.classList.add("rh-hud-window");

    void getHudSnapshot().then(setHud);
    loadPrefs();
    void listCommonActions().then(setCommonActions);
    let unlisten: (() => void) | undefined;
    void subscribeRuntimeEvents((note) => {
      if (note.type === "hud_changed") {
        setHud(note as unknown as HudSnapshot);
      } else if (note.type === "library_changed") {
        loadPrefs();
      }
    }).then((fn) => {
      unlisten = fn;
    });

    return () => {
      unlisten?.();
      document.documentElement.classList.remove("rh-hud-window");
      document.body.classList.remove("rh-hud-window");
    };
  }, []);

  return (
    <div
      className={`rh-hud-window-root ${prefs.compact ? "is-compact" : ""}`}
      ref={rootRef}
      style={{ ["--hud-alpha" as string]: String(prefs.opacity / 100) }}
    >
      <HudOverlay
        hud={hud}
        compact={prefs.compact}
        library={library}
        commonMap={commonMap}
        platform={platform}
      />
    </div>
  );
}
