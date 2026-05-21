import { useRef, useState } from "react";
import { type LayerDef, type LayerTransform, DEFAULT_TRANSFORM } from "@/types/tauri";

// ── Types ──────────────────────────────────────────────────────────────────

type Corner = "nw" | "ne" | "se" | "sw";

type DragState =
  | { kind: "move";   id: string; t0: LayerTransform; mx0: number; my0: number }
  | { kind: "resize"; id: string; t0: LayerTransform; corner: Corner; mx0: number; my0: number };

interface Props {
  layers: LayerDef[];
  selectedId: string | null;
  onSelect: (id: string) => void;
  /** Called on every pointer-move during drag — update state for live feedback. */
  onTransformChange: (id: string, t: LayerTransform) => void;
  /** Called on pointer-up — commit the final transform to disk. */
  onTransformCommit: (id: string, t: LayerTransform) => void;
  /** CSS aspect-ratio string, e.g. "16 / 9". Defaults to "16 / 9". */
  aspectRatio?: string;
}

// ── Helpers ────────────────────────────────────────────────────────────────

function borderColor(type: string): string {
  switch (type) {
    case "shader": return "#3b82f6";
    case "image":  return "#22c55e";
    case "video":  return "#f97316";
    default:       return "#a855f7";
  }
}

function cursorForCorner(corner: Corner): string {
  return corner === "nw" || corner === "se" ? "nwse-resize" : "nesw-resize";
}

// ── SceneVisualEditor ──────────────────────────────────────────────────────

export function SceneVisualEditor({
  layers,
  selectedId,
  onSelect,
  onTransformChange,
  onTransformCommit,
  aspectRatio = "16 / 9",
}: Props) {
  const canvasRef  = useRef<HTMLDivElement>(null);
  const [drag, setDrag] = useState<DragState | null>(null);
  const pendingRef = useRef<{ id: string; t: LayerTransform } | null>(null);

  function canvasSize() {
    const r = canvasRef.current?.getBoundingClientRect();
    return r ? { W: r.width, H: r.height } : null;
  }

  // ── Drag handlers ──

  function startMove(e: React.PointerEvent, layer: LayerDef) {
    e.stopPropagation();
    if (selectedId !== layer.id) onSelect(layer.id);
    const t0 = layer.transform ?? { ...DEFAULT_TRANSFORM };
    setDrag({ kind: "move", id: layer.id, t0, mx0: e.clientX, my0: e.clientY });
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
  }

  function startResize(e: React.PointerEvent, layer: LayerDef, corner: Corner) {
    e.stopPropagation();
    const t0 = layer.transform ?? { ...DEFAULT_TRANSFORM };
    setDrag({ kind: "resize", id: layer.id, t0, corner, mx0: e.clientX, my0: e.clientY });
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
  }

  function onPointerMove(e: React.PointerEvent) {
    if (!drag) return;
    const cs = canvasSize();
    if (!cs) return;
    const { W, H } = cs;
    const dx = (e.clientX - drag.mx0) / W;
    const dy = (e.clientY - drag.my0) / H;

    let newT: LayerTransform;

    if (drag.kind === "move") {
      newT = {
        ...drag.t0,
        origin: [
          Math.max(0, Math.min(1, drag.t0.origin[0] + dx)),
          // CSS dy is positive-downward; WebGL y is positive-upward, so invert.
          Math.max(0, Math.min(1, drag.t0.origin[1] - dy)),
        ],
      };
    } else {
      // Resize: move the dragged corner, keep opposite corner fixed.
      // Work in CSS-y space (y=0=top) so corner directions match mouse movement,
      // then convert back to WebGL y (y=0=bottom) for the output transform.
      const { t0, corner } = drag;
      const hw = t0.scale[0] / 2;
      const hh = t0.scale[1] / 2;
      const cyCss = 1 - t0.origin[1]; // WebGL y → CSS y
      let left   = t0.origin[0] - hw;
      let top    = cyCss - hh;
      let right  = t0.origin[0] + hw;
      let bottom = cyCss + hh;

      if      (corner === "se") { right += dx; bottom += dy; }
      else if (corner === "sw") { left  += dx; bottom += dy; }
      else if (corner === "ne") { right += dx; top    += dy; }
      else                      { left  += dx; top    += dy; } // nw

      if (right  - left   < 0.02) right  = left + 0.02;
      if (bottom - top    < 0.02) bottom = top  + 0.02;

      newT = {
        ...t0,
        origin: [(left + right) / 2, 1 - (top + bottom) / 2], // CSS y → WebGL y
        scale:  [right - left, bottom - top],
      };
    }

    pendingRef.current = { id: drag.id, t: newT };
    onTransformChange(drag.id, newT);
  }

  function onPointerUp() {
    if (pendingRef.current) {
      onTransformCommit(pendingRef.current.id, pendingRef.current.t);
      pendingRef.current = null;
    }
    setDrag(null);
  }

  const visibleLayers = layers.filter((l) => l.visible);

  return (
    <div
      ref={canvasRef}
      className="relative w-full bg-neutral-950 overflow-hidden select-none"
      style={{ aspectRatio }}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onPointerLeave={onPointerUp}
    >
      {/* Subtle grid */}
      <div
        className="absolute inset-0 pointer-events-none opacity-[0.06]"
        style={{
          backgroundImage:
            "linear-gradient(#fff 1px, transparent 1px), linear-gradient(90deg, #fff 1px, transparent 1px)",
          backgroundSize: "10% 10%",
        }}
      />

      {/* Render layers bottom → top */}
      {visibleLayers.map((layer, idx) => {
        const t = layer.transform ?? DEFAULT_TRANSFORM;
        const selected = layer.id === selectedId;
        const color =
          layer.type === "color" ? (layer.color ?? "#888888") : borderColor(layer.type);

        const leftPct  = (t.origin[0] - t.scale[0] / 2) * 100;
        // origin[1] is in WebGL space (y=0 = bottom), CSS top needs y=0 = top, so invert.
        const topPct   = (1 - t.origin[1] - t.scale[1] / 2) * 100;
        const widthPct = t.scale[0] * 100;
        const heightPct = t.scale[1] * 100;

        return (
          <div
            key={layer.id}
            onPointerDown={(e) => startMove(e, layer)}
            style={{
              position: "absolute",
              left: `${leftPct}%`,
              top: `${topPct}%`,
              width: `${widthPct}%`,
              height: `${heightPct}%`,
              transform: `rotate(${t.rotation}deg)`,
              border: `2px solid ${color}${selected ? "ff" : "88"}`,
              backgroundColor:
                layer.type === "color" ? `${color}40` : `${color}18`,
              zIndex: idx + 1,
              cursor:
                drag?.kind === "move" && drag.id === layer.id
                  ? "grabbing"
                  : "grab",
              boxSizing: "border-box",
              transition: drag ? undefined : "border-color 0.15s",
            }}
          >
            {/* Layer label */}
            <span
              style={{
                position: "absolute",
                bottom: 4,
                left: 4,
                color,
                fontSize: 10,
                fontWeight: 600,
                textShadow: "0 1px 4px #000, 0 1px 4px #000",
                pointerEvents: "none",
                whiteSpace: "nowrap",
                maxWidth: "calc(100% - 8px)",
                overflow: "hidden",
                textOverflow: "ellipsis",
              }}
            >
              {layer.name}
            </span>

            {/* Corner resize handles — only for selected layer */}
            {selected &&
              (["nw", "ne", "se", "sw"] as Corner[]).map((corner) => {
                const handleStyle: React.CSSProperties = {
                  position: "absolute",
                  width: 10,
                  height: 10,
                  background: color,
                  border: "2px solid #fff",
                  borderRadius: 2,
                  zIndex: 10,
                  cursor: cursorForCorner(corner),
                };
                if (corner === "nw") { handleStyle.top = -5; handleStyle.left = -5; }
                else if (corner === "ne") { handleStyle.top = -5; handleStyle.right = -5; }
                else if (corner === "se") { handleStyle.bottom = -5; handleStyle.right = -5; }
                else { handleStyle.bottom = -5; handleStyle.left = -5; }

                return (
                  <div
                    key={corner}
                    style={handleStyle}
                    onPointerDown={(e) => startResize(e, layer, corner)}
                  />
                );
              })}
          </div>
        );
      })}

      {/* Empty state */}
      {visibleLayers.length === 0 && (
        <div className="absolute inset-0 flex items-center justify-center">
          <p className="text-xs text-foreground-muted">No visible layers</p>
        </div>
      )}

      {/* Type legend */}
      <div className="absolute bottom-2 right-2 flex items-center gap-2 pointer-events-none">
        {(["shader", "image", "video", "color"] as const).map((t) =>
          visibleLayers.some((l) => l.type === t) ? (
            <span
              key={t}
              className="text-[9px] font-mono px-1 rounded"
              style={{
                color: borderColor(t),
                border: `1px solid ${borderColor(t)}88`,
                background: `${borderColor(t)}18`,
              }}
            >
              {t}
            </span>
          ) : null
        )}
      </div>
    </div>
  );
}
