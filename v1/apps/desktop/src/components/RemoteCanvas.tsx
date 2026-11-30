/**
 * Visual RemoteCanvas: centered remote photograph with inter-row gutter elbow leaders,
 * restrained Apple-craft hierarchy (dark remote stays hero), live green press glow,
 * and 1:1 pointer-captured drag-to-reposition support.
 */

import { useEffect, useMemo, useRef, useState } from "react";
import builtInRemoteIllustration from "../assets/remote-tv.png";
import { computeCanvasLayout } from "../canvasLayout";
import { buttonHasAnyAction, calloutMeta, isButtonConfigurable } from "../presentation";
import type { AppLayerData, ButtonData, ProfileData } from "../types";

interface RemoteCanvasProps {
  profile: ProfileData;
  layer: AppLayerData | null;
  selectedId: string;
  pressedIds: ReadonlySet<string>;
  editMode: boolean;
  commonMap: ReadonlyMap<string, string>;
  platform: string;
  onSelect: (id: string) => void;
  onActivate: (id: string) => void;
  onRegionDragged: (rect: [number, number, number, number]) => void;
  onRequestPhotoUpload?: () => void;
}

export function resolveProfilePhotoSrc(profile: ProfileData): string | null {
  if (profile.image && profile.image.trim().length > 0) {
    const raw = profile.image.trim();
    if (raw.startsWith("data:")) return raw;
    const isJpeg = raw.startsWith("/9j/");
    return `data:image/${isJpeg ? "jpeg" : "png"};base64,${raw}`;
  }
  if (profile.vendor === 0x0416 && profile.product === 0x0602) {
    return builtInRemoteIllustration;
  }
  return null;
}

function splitCalloutLabel(text: string): { keyPart: string; actionPart: string } {
  const idx = text.indexOf("  ");
  if (idx > 0) {
    return { keyPart: text.slice(0, idx), actionPart: text.slice(idx + 2) };
  }
  return { keyPart: text, actionPart: "" };
}

export function RemoteCanvas({
  profile,
  layer,
  selectedId,
  pressedIds,
  editMode,
  commonMap,
  platform,
  onSelect,
  onActivate,
  onRegionDragged,
  onRequestPhotoUpload,
}: RemoteCanvasProps) {
  const stageRef = useRef<HTMLDivElement | null>(null);
  const [size, setSize] = useState({ width: 640, height: 560 });
  const [aspect, setAspect] = useState(0.38);
  const [hoveredId, setHoveredId] = useState("");
  const [dragOrigin, setDragOrigin] = useState<[number, number] | null>(null);
  const [dragEnd, setDragEnd] = useState<[number, number] | null>(null);

  const photoSrc = useMemo(() => resolveProfilePhotoSrc(profile), [profile]);

  useEffect(() => {
    const el = stageRef.current;
    if (!el) return;
    const update = () => {
      const rect = el.getBoundingClientRect();
      if (rect.width > 0 && rect.height > 0) {
        setSize({ width: rect.width, height: rect.height });
      }
    };
    update();
    const ro = new ResizeObserver(update);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const metaById = useMemo(() => {
    const map = new Map<
      string,
      { text: string; state: "empty" | "assigned" | "blocked"; overridden: boolean; button: ButtonData }
    >();
    for (const btn of profile.buttons) {
      map.set(btn.id, { ...calloutMeta(btn, layer, commonMap, platform), button: btn });
    }
    return map;
  }, [profile.buttons, layer, commonMap, platform]);

  const layout = useMemo(
    () =>
      computeCanvasLayout(
        size.width,
        size.height,
        aspect,
        profile.buttons,
        (btn) => metaById.get(btn.id)?.text ?? btn.name
      ),
    [size.width, size.height, aspect, profile.buttons, metaById]
  );

  const configurableButtons = useMemo(
    () => profile.buttons.filter((b) => isButtonConfigurable(b)),
    [profile.buttons]
  );

  const isHighlighted = (btn: ButtonData): boolean => {
    if (!isButtonConfigurable(btn)) return false;
    if (layer) {
      return Boolean(layer.overrides[btn.id] && Object.keys(layer.overrides[btn.id]).length > 0);
    }
    return buttonHasAnyAction(btn);
  };

  const toNormalized = (clientX: number, clientY: number): [number, number] | null => {
    const el = stageRef.current;
    if (!el) return null;
    const bounds = el.getBoundingClientRect();
    const px = clientX - bounds.left;
    const py = clientY - bounds.top;
    const { imageRect } = layout;
    if (imageRect.width <= 0 || imageRect.height <= 0) return null;
    return [
      Math.max(0, Math.min(1, (px - imageRect.x) / imageRect.width)),
      Math.max(0, Math.min(1, (py - imageRect.y) / imageRect.height)),
    ];
  };

  const handleStageKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (configurableButtons.length === 0) return;
    if (e.key === "ArrowDown" || e.key === "ArrowRight") {
      e.preventDefault();
      const idx = configurableButtons.findIndex((b) => b.id === selectedId);
      const next = configurableButtons[(idx + 1) % configurableButtons.length];
      if (next) onSelect(next.id);
    } else if (e.key === "ArrowUp" || e.key === "ArrowLeft") {
      e.preventDefault();
      const idx = configurableButtons.findIndex((b) => b.id === selectedId);
      const next =
        configurableButtons[(idx - 1 + configurableButtons.length) % configurableButtons.length];
      if (next) onSelect(next.id);
    } else if (e.key === "Enter" && selectedId) {
      e.preventDefault();
      onActivate(selectedId);
    }
  };

  const handlePointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!editMode || e.button !== 0) return;
    const norm = toNormalized(e.clientX, e.clientY);
    if (!norm) return;
    setDragOrigin(norm);
    setDragEnd(norm);
    e.currentTarget.setPointerCapture(e.pointerId);
  };

  const handlePointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!editMode || !dragOrigin) return;
    const norm = toNormalized(e.clientX, e.clientY);
    if (norm) setDragEnd(norm);
  };

  const handlePointerUp = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!editMode || !dragOrigin || !dragEnd) return;
    const x = Math.min(dragOrigin[0], dragEnd[0]);
    const y = Math.min(dragOrigin[1], dragEnd[1]);
    const w = Math.abs(dragOrigin[0] - dragEnd[0]);
    const h = Math.abs(dragOrigin[1] - dragEnd[1]);
    setDragOrigin(null);
    setDragEnd(null);
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
    if (w > 0.015 && h > 0.015) {
      onRegionDragged([
        Number(x.toFixed(4)),
        Number(y.toFixed(4)),
        Number(w.toFixed(4)),
        Number(h.toFixed(4)),
      ]);
    }
  };

  const sortedItems = useMemo(() => {
    return [...layout.items].sort((a, b) => {
      const rankA = pressedIds.has(a.id) ? 3 : a.id === selectedId ? 2 : a.id === hoveredId ? 1 : 0;
      const rankB = pressedIds.has(b.id) ? 3 : b.id === selectedId ? 2 : b.id === hoveredId ? 1 : 0;
      return rankA - rankB;
    });
  }, [layout.items, selectedId, hoveredId, pressedIds]);

  const dragRectPx = useMemo(() => {
    if (!dragOrigin || !dragEnd) return null;
    const { imageRect } = layout;
    return {
      x: imageRect.x + Math.min(dragOrigin[0], dragEnd[0]) * imageRect.width,
      y: imageRect.y + Math.min(dragOrigin[1], dragEnd[1]) * imageRect.height,
      width: Math.abs(dragOrigin[0] - dragEnd[0]) * imageRect.width,
      height: Math.abs(dragOrigin[1] - dragEnd[1]) * imageRect.height,
    };
  }, [dragOrigin, dragEnd, layout]);

  return (
    <div
      ref={stageRef}
      tabIndex={0}
      role="region"
      aria-label="遥控器按键图；方向键切换按键，Enter 编辑动作"
      className={`rh-canvas-stage ${editMode ? "is-edit" : ""}`}
      onKeyDown={handleStageKeyDown}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={handlePointerUp}
      onMouseLeave={() => setHoveredId("")}
    >
      {/* 1. Centered Remote Photo */}
      {photoSrc ? (
        <img
          src={photoSrc}
          alt="遥控器照片"
          className="rh-canvas-photo"
          style={{
            left: layout.imageRect.x,
            top: layout.imageRect.y,
            width: layout.imageRect.width,
            height: layout.imageRect.height,
          }}
          onLoad={(ev) => {
            const img = ev.currentTarget;
            if (img.naturalWidth > 0 && img.naturalHeight > 0) {
              setAspect(img.naturalWidth / img.naturalHeight);
            }
          }}
        />
      ) : (
        <div
          className="rh-canvas-placeholder"
          style={{
            left: layout.imageRect.x,
            top: layout.imageRect.y,
            width: layout.imageRect.width,
            height: layout.imageRect.height,
          }}
        >
          <span>还没有遥控器照片</span>
          {onRequestPhotoUpload && (
            <button type="button" className="rh-btn is-sm" onClick={onRequestPhotoUpload}>
              导入照片…
            </button>
          )}
        </div>
      )}

      {/* 2. SVG Layer: Inter-row Gutter Leaders + Restrained Hotspots + Anchor Dots */}
      <svg className="rh-canvas-svg" aria-hidden="true">
        {/* Leaders */}
        {sortedItems.map((item) => {
          const meta = metaById.get(item.id);
          if (!meta) return null;
          const configurable = isButtonConfigurable(meta.button);
          const pressed = pressedIds.has(item.id);
          const strong = item.id === selectedId || item.id === hoveredId;
          const assigned = isHighlighted(meta.button);
          const stroke = pressed
            ? "#1E7E34"
            : strong
              ? "#0A84FF"
              : assigned
                ? "rgba(10, 132, 255, 0.42)"
                : "rgba(98, 98, 104, 0.30)";
          const strokeWidth = pressed ? 2.2 : strong ? 1.85 : 1;
          const pts = item.points.map((p) => `${p.x.toFixed(1)},${p.y.toFixed(1)}`).join(" ");

          return (
            <g key={`line-${item.id}`}>
              {configurable && !editMode && (
                <polyline
                  points={pts}
                  fill="none"
                  stroke="transparent"
                  strokeWidth={12}
                  className="rh-leader-hit"
                  onMouseEnter={() => setHoveredId(item.id)}
                  onMouseLeave={() => setHoveredId((cur) => (cur === item.id ? "" : cur))}
                  onClick={() => onSelect(item.id)}
                  onDoubleClick={() => onActivate(item.id)}
                />
              )}
              <polyline
                points={pts}
                fill="none"
                stroke={stroke}
                strokeWidth={strokeWidth}
                strokeLinecap="round"
                strokeLinejoin="round"
                strokeDasharray={configurable ? undefined : "3 3"}
              />
            </g>
          );
        })}

        {/* Hotspots (Apple restraint: quiet outline on idle assigned keys so dark remote stays crisp) */}
        {layout.items.map((item) => {
          const meta = metaById.get(item.id);
          if (!meta) return null;
          const configurable = isButtonConfigurable(meta.button);
          const selected = item.id === selectedId;
          const hovered = item.id === hoveredId;
          const pressed = pressedIds.has(item.id);
          const assigned = isHighlighted(meta.button);
          const { x, y, width, height } = item.hotspot;

          if (!configurable) {
            return (
              <rect
                key={`hot-${item.id}`}
                x={x}
                y={y}
                width={width}
                height={height}
                rx={7}
                fill="rgba(28, 28, 30, 0.18)"
                stroke="rgba(168, 168, 174, 0.7)"
                strokeWidth={1}
                strokeDasharray="3 3"
                className="rh-hotspot-hit is-blocked"
              />
            );
          }

          return (
            <g
              key={`hot-${item.id}`}
              className={editMode ? undefined : "rh-hotspot-hit"}
              onMouseEnter={() => {
                if (!editMode) setHoveredId(item.id);
              }}
              onMouseLeave={() => setHoveredId((cur) => (cur === item.id ? "" : cur))}
              onClick={() => {
                if (!editMode) onSelect(item.id);
              }}
              onDoubleClick={() => {
                if (!editMode) onActivate(item.id);
              }}
            >
              {pressed && (
                <rect
                  x={x - 5}
                  y={y - 5}
                  width={width + 10}
                  height={height + 10}
                  rx={11}
                  fill="rgba(30, 126, 52, 0.34)"
                />
              )}
              {!pressed && selected && (
                <rect
                  x={x - 4}
                  y={y - 4}
                  width={width + 8}
                  height={height + 8}
                  rx={10}
                  fill="rgba(10, 132, 255, 0.22)"
                />
              )}
              <rect
                x={x}
                y={y}
                width={width}
                height={height}
                rx={7}
                fill={
                  pressed
                    ? "rgba(30, 126, 52, 0.50)"
                    : selected
                      ? "rgba(10, 132, 255, 0.28)"
                      : hovered
                        ? "rgba(255, 255, 255, 0.16)"
                        : assigned
                          ? "rgba(10, 132, 255, 0.08)"
                          : editMode
                            ? "rgba(28, 28, 30, 0.24)"
                            : "transparent"
                }
                stroke={
                  pressed
                    ? "#1E7E34"
                    : selected
                      ? "#0A84FF"
                      : hovered
                        ? "rgba(255, 255, 255, 0.9)"
                        : assigned
                          ? "rgba(10, 132, 255, 0.52)"
                          : "rgba(168, 168, 174, 0.35)"
                }
                strokeWidth={pressed ? 2.3 : selected || hovered ? 1.8 : 1.1}
              />
            </g>
          );
        })}

        {/* Anchor dots */}
        {sortedItems.map((item) => {
          const meta = metaById.get(item.id);
          if (!meta || !isButtonConfigurable(meta.button)) return null;
          const pressed = pressedIds.has(item.id);
          const strong = item.id === selectedId || item.id === hoveredId;
          const assigned = isHighlighted(meta.button);
          return (
            <circle
              key={`dot-${item.id}`}
              cx={item.anchor.x}
              cy={item.anchor.y}
              r={pressed || strong ? 3.1 : 2.1}
              fill={
                pressed
                  ? "#1E7E34"
                  : strong
                    ? "#0A84FF"
                    : assigned
                      ? "rgba(10, 132, 255, 0.72)"
                      : "rgba(98, 98, 104, 0.55)"
              }
            />
          );
        })}

        {/* Edit drag preview box */}
        {dragRectPx && (
          <rect
            x={dragRectPx.x}
            y={dragRectPx.y}
            width={dragRectPx.width}
            height={dragRectPx.height}
            rx={6}
            fill="rgba(10, 132, 255, 0.16)"
            stroke="#0A84FF"
            strokeWidth={1.6}
            strokeDasharray="4 3"
          />
        )}
      </svg>

      {/* 3. Clickable Callout Pills (Restrained two-tone typography: dark key + accent action) */}
      {layout.items.map((item) => {
        const meta = metaById.get(item.id);
        if (!meta) return null;
        const configurable = isButtonConfigurable(meta.button);
        const selected = item.id === selectedId;
        const hovered = item.id === hoveredId;
        const pressed = pressedIds.has(item.id);
        const { keyPart, actionPart } = splitCalloutLabel(meta.text);

        const tipSuffix = !configurable
          ? "此键不能设置"
          : layer
            ? meta.overridden
              ? `「${layer.name}」专属覆盖 · 点击编辑或恢复继承`
              : "继承全局默认 · 点击可设为此应用专属动作"
            : "点击选择此键，在右侧分配动作";

        return (
          <button
            key={`pill-${item.id}`}
            type="button"
            disabled={!configurable}
            title={`${meta.text}\n${tipSuffix}`}
            aria-pressed={selected}
            className={[
              "rh-callout-btn",
              item.side === 0 ? "side-left" : "side-right",
              `state-${meta.state}`,
              meta.overridden ? "is-override" : "",
              selected ? "is-selected" : "",
              hovered ? "is-hovered" : "",
              pressed ? "is-pressed" : "",
            ]
              .filter(Boolean)
              .join(" ")}
            style={{
              left: Math.round(item.labelRect.x),
              top: Math.round(item.labelRect.y),
              width: Math.round(item.labelRect.width),
            }}
            onMouseEnter={() => setHoveredId(item.id)}
            onMouseLeave={() => setHoveredId((cur) => (cur === item.id ? "" : cur))}
            onClick={() => onSelect(item.id)}
            onDoubleClick={() => onActivate(item.id)}
          >
            <span className="rh-callout-key">{keyPart}</span>
            {actionPart && <span className="rh-callout-action">{actionPart}</span>}
          </button>
        );
      })}
    </div>
  );
}
