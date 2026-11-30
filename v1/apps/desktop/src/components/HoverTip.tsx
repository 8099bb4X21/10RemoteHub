/**
 * Hover explanations (v0.3.1 tooltips). The system web view does not show native `title`
 * tooltips, so every element with a `title` (or `data-tip`) gets this bubble after resting the
 * pointer on it briefly. The `title` is moved to `data-tip` on first hover so the browser never
 * shows a second, native tooltip in a regular browser preview.
 */

import { useEffect, useRef, useState } from "react";

const SHOW_DELAY_MS = 800;
const EDGE = 12;

interface TipState {
  text: string;
  x: number;
  y: number;
  below: boolean;
}

function tipText(el: HTMLElement): string {
  const title = el.getAttribute("title");
  if (title) {
    el.setAttribute("data-tip", title);
    el.removeAttribute("title");
    if (!el.getAttribute("aria-label") && !el.textContent?.trim()) el.setAttribute("aria-label", title);
  }
  return (el.getAttribute("data-tip") ?? "").trim();
}

export function HoverTipLayer() {
  const [tip, setTip] = useState<TipState | null>(null);
  const [left, setLeft] = useState<number | null>(null);
  const bubbleRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    let timer = 0;
    let current: HTMLElement | null = null;
    const hide = () => {
      window.clearTimeout(timer);
      timer = 0;
      current = null;
      setTip(null);
    };
    const onOver = (e: PointerEvent | FocusEvent) => {
      const target = e.target instanceof Element ? e.target : null;
      // Keyboard users get the same explanation when Tab lands on the control.
      if (e.type === "focusin" && !target?.matches(":focus-visible")) return;
      const el = target?.closest<HTMLElement>("[title],[data-tip]") ?? null;
      if (el === current) return;
      hide();
      if (!el) return;
      const text = tipText(el);
      if (!text) return;
      current = el;
      timer = window.setTimeout(() => {
        if (!current || !current.isConnected) return;
        const r = current.getBoundingClientRect();
        const below = r.bottom + 90 < window.innerHeight;
        setLeft(null);
        setTip({ text, x: r.left + r.width / 2, y: below ? r.bottom + 8 : r.top - 8, below });
      }, SHOW_DELAY_MS);
    };
    const onLeaveWindow = (e: PointerEvent) => {
      if (!e.relatedTarget) hide();
    };
    window.addEventListener("pointerover", onOver, true);
    window.addEventListener("focusin", onOver, true);
    window.addEventListener("pointerout", onLeaveWindow, true);
    window.addEventListener("pointerdown", hide, true);
    window.addEventListener("keydown", hide, true);
    window.addEventListener("scroll", hide, true);
    window.addEventListener("blur", hide);
    return () => {
      window.clearTimeout(timer);
      window.removeEventListener("pointerover", onOver, true);
      window.removeEventListener("focusin", onOver, true);
      window.removeEventListener("pointerout", onLeaveWindow, true);
      window.removeEventListener("pointerdown", hide, true);
      window.removeEventListener("keydown", hide, true);
      window.removeEventListener("scroll", hide, true);
      window.removeEventListener("blur", hide);
    };
  }, []);

  // Keep the bubble inside the window horizontally once its width is known.
  useEffect(() => {
    if (!tip || !bubbleRef.current) return;
    const w = bubbleRef.current.offsetWidth;
    const max = window.innerWidth - EDGE - w;
    setLeft(Math.max(EDGE, Math.min(max, tip.x - w / 2)));
  }, [tip]);

  if (!tip) return null;
  return (
    <div
      ref={bubbleRef}
      className="rh-hover-tip"
      role="tooltip"
      style={{
        left: left ?? tip.x,
        top: tip.y,
        transform: tip.below ? "none" : "translateY(-100%)",
        visibility: left === null ? "hidden" : "visible",
      }}
    >
      {tip.text}
    </div>
  );
}
