import { useState, useEffect, useRef } from "react";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Button } from "@/components/ui/button";
import { FolderOpen } from "lucide-react";
import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import {
  type LayerDef,
  type MuralManifest,
  type BlendMode,
  type VideoFit,
  type LayerTransform,
  type SpriteSheet,
  type TextConfig,
  type TextAlign,
  type PropertyDef,
  DEFAULT_TRANSFORM,
  saveCreatorManifest,
  importCreatorFile,
} from "@/types/tauri";
import { useAutoSave } from "@/hooks/useAutoSave";
import { NumericInput } from "./numeric-input";
import { cn } from "@/lib/utils";
import { isTauriContext } from "@/utils/env";
import { toast } from "sonner";

// ── Constants ──────────────────────────────────────────────────────────────

const BLEND_MODES: { value: BlendMode; label: string }[] = [
  { value: "normal",       label: "Normal" },
  { value: "add",          label: "Add" },
  { value: "multiply",     label: "Multiply" },
  { value: "screen",       label: "Screen" },
  { value: "overlay",      label: "Overlay" },
  { value: "soft_light",   label: "Soft Light" },
  { value: "hard_light",   label: "Hard Light" },
  { value: "difference",   label: "Difference" },
  { value: "exclusion",    label: "Exclusion" },
  { value: "color_dodge",  label: "Color Dodge" },
  { value: "color_burn",   label: "Color Burn" },
  { value: "lighten",      label: "Lighten" },
  { value: "darken",       label: "Darken" },
  { value: "subtract",     label: "Subtract" },
  { value: "vivid_light",  label: "Vivid Light" },
  { value: "linear_light", label: "Linear Light" },
  { value: "pin_light",    label: "Pin Light" },
  { value: "hue",          label: "Hue" },
  { value: "saturation",   label: "Saturation" },
  { value: "color",        label: "Color" },
  { value: "luminosity",   label: "Luminosity" },
];

const FIT_MODES: { value: VideoFit; label: string }[] = [
  { value: "cover",   label: "Cover (fill, crop)" },
  { value: "contain", label: "Contain (fit, letterbox)" },
  { value: "stretch", label: "Stretch" },
];

const DEFAULT_TEXT_CONFIG: TextConfig = {
  content: "Hello World",
  font_family: "sans-serif",
  font_size: 48,
  color: "#ffffff",
  align: "center",
  dynamic: false,
};

// ── SaveDot ────────────────────────────────────────────────────────────────

function SaveDot({ isDirty, isSaving }: { isDirty: boolean; isSaving: boolean }) {
  if (isSaving) return <span className="inline-block size-2 rounded-full bg-yellow-400 animate-pulse" title="Saving…" />;
  if (isDirty)  return <span className="inline-block size-2 rounded-full bg-yellow-400" title="Unsaved changes" />;
  return <span className="inline-block size-2 rounded-full bg-green-500" title="Saved" />;
}

// ── LayerSettings ──────────────────────────────────────────────────────────

type LayerTab = "style" | "layout" | "connections";

interface LayerSettingsProps {
  layer: LayerDef;
  wallpaperPath: string;
  manifest: MuralManifest;
  /** All layers in the scene, for iChannel / mask dropdowns. */
  allLayers: LayerDef[];
  onManifestUpdated: (manifest: MuralManifest) => void;
  onDeleteLayer: () => void;
  /** Called after each successful auto-save so the preview can reload. */
  onSaved?: () => void;
  /** Called before each auto-save so the caller can snapshot state for undo. */
  onBeforeSave?: () => void;
}

export function LayerSettings({
  layer,
  wallpaperPath,
  manifest,
  allLayers,
  onManifestUpdated,
  onDeleteLayer: _onDeleteLayer,
  onSaved,
  onBeforeSave,
}: LayerSettingsProps) {
  const [blendMode, setBlendMode] = useState<BlendMode>(layer.blend_mode);
  const [opacity, setOpacity]     = useState(Math.round(layer.opacity * 100));
  const [visible, setVisible]     = useState(layer.visible);
  const [color, setColor]         = useState(layer.color ?? "#000000");
  const [fit, setFit]             = useState<VideoFit>(layer.fit ?? "cover");
  const [parallax, setParallax]   = useState(layer.parallax ?? 0);
  const [transform, setTransform] = useState<LayerTransform>(
    layer.transform ?? { ...DEFAULT_TRANSFORM }
  );
  const [inputs, setInputs]           = useState<Record<number, string>>(layer.inputs ?? {});
  const [maskId, setMaskId]           = useState<string>(layer.mask_id ?? "__none__");
  const [spriteSheet, setSpriteSheet] = useState<SpriteSheet | null>(layer.sprite_sheet ?? null);
  const [textConfig, setTextConfig]   = useState<TextConfig>(
    layer.text_config ?? DEFAULT_TEXT_CONFIG
  );
  const [properties, setProperties]   = useState<Record<string, PropertyDef>>(
    layer.properties ?? {}
  );
  const [activeTab, setActiveTab] = useState<LayerTab>("style");

  // Always-current refs so saveFn doesn't go stale
  const blendModeRef   = useRef(blendMode);
  const opacityRef     = useRef(opacity);
  const visibleRef     = useRef(visible);
  const colorRef       = useRef(color);
  const fitRef         = useRef(fit);
  const parallaxRef    = useRef(parallax);
  const transformRef   = useRef(transform);
  const inputsRef      = useRef(inputs);
  const maskIdRef      = useRef(maskId);
  const spriteSheetRef  = useRef(spriteSheet);
  const textConfigRef   = useRef(textConfig);
  const propertiesRef   = useRef(properties);
  blendModeRef.current   = blendMode;
  opacityRef.current     = opacity;
  visibleRef.current     = visible;
  colorRef.current       = color;
  fitRef.current         = fit;
  parallaxRef.current    = parallax;
  transformRef.current   = transform;
  inputsRef.current      = inputs;
  maskIdRef.current      = maskId;
  spriteSheetRef.current  = spriteSheet;
  textConfigRef.current   = textConfig;
  propertiesRef.current   = properties;

  const layerRef    = useRef(layer);
  const manifestRef = useRef(manifest);
  const pathRef     = useRef(wallpaperPath);
  layerRef.current    = layer;
  manifestRef.current = manifest;
  pathRef.current     = wallpaperPath;

  const saveFn = async () => {
    onBeforeSave?.();
    const l = layerRef.current;
    const m = manifestRef.current;
    const updatedLayer: LayerDef = {
      ...l,
      blend_mode: blendModeRef.current,
      opacity: opacityRef.current / 100,
      visible: visibleRef.current,
      transform: transformRef.current,
      parallax: parallaxRef.current,
      inputs: Object.keys(inputsRef.current).length > 0 ? inputsRef.current : undefined,
      mask_id: maskIdRef.current === "__none__" ? undefined : maskIdRef.current,
      properties: Object.keys(propertiesRef.current).length > 0 ? propertiesRef.current : undefined,
      ...(l.type === "color" ? { color: colorRef.current } : {}),
      ...(l.type === "video" || l.type === "image" ? { fit: fitRef.current } : {}),
      ...(l.type === "image" ? { sprite_sheet: spriteSheetRef.current ?? undefined } : {}),
      ...(l.type === "text" ? { text_config: textConfigRef.current } : {}),
    };
    const updatedLayers = (m.layers ?? []).map((lyr) =>
      lyr.id === l.id ? updatedLayer : lyr
    );
    const updatedManifest: MuralManifest = { ...m, layers: updatedLayers };
    try {
      await saveCreatorManifest(pathRef.current, updatedManifest);
      onManifestUpdated(updatedManifest);
      onSaved?.();
    } catch (err) {
      toast.error(`Failed to save: ${err}`);
      throw err;
    }
  };

  const { isDirty, isSaving, markDirty, reset } = useAutoSave(saveFn);

  // Sync all state when the selected layer changes; cancel pending saves
  useEffect(() => {
    setBlendMode(layer.blend_mode);
    setOpacity(Math.round(layer.opacity * 100));
    setVisible(layer.visible);
    setColor(layer.color ?? "#000000");
    setFit(layer.fit ?? "cover");
    setParallax(layer.parallax ?? 0);
    setTransform(layer.transform ?? { ...DEFAULT_TRANSFORM });
    setInputs(layer.inputs ?? {});
    setMaskId(layer.mask_id ?? "__none__");
    setSpriteSheet(layer.sprite_sheet ?? null);
    setTextConfig(layer.text_config ?? DEFAULT_TEXT_CONFIG);
    setProperties(layer.properties ?? {});
    setActiveTab("style");
    reset();
  }, [layer.id]); // eslint-disable-line react-hooks/exhaustive-deps

  const updateProp = (key: string, def: PropertyDef) => {
    setProperties((prev) => ({ ...prev, [key]: def }));
    markDirty();
  };

  const updateTransform = (patch: Partial<LayerTransform>) =>
    setTransform((prev) => ({ ...prev, ...patch }));

  const handlePickSource = async () => {
    const isVideo = layer.type === "video";
    const picked = await openFileDialog({
      filters: [isVideo
        ? { name: "Video", extensions: ["mp4", "webm", "mkv", "mov", "avi"] }
        : { name: "Image", extensions: ["png", "jpg", "jpeg", "gif", "webp", "avif"] }],
      multiple: false,
    });
    if (!picked || typeof picked !== "string") return;
    try {
      const filename = await importCreatorFile(wallpaperPath, picked);
      const updatedLayer: LayerDef = { ...layerRef.current, src: filename };
      const updatedLayers = (manifestRef.current.layers ?? []).map((l) =>
        l.id === layer.id ? updatedLayer : l
      );
      const updatedManifest: MuralManifest = { ...manifestRef.current, layers: updatedLayers };
      await saveCreatorManifest(wallpaperPath, updatedManifest);
      onManifestUpdated(updatedManifest);
      toast.success(`Imported: ${filename}`);
    } catch (err) {
      toast.error(`Failed to import: ${err}`);
    }
  };

  const isMedia = layer.type === "video" || layer.type === "image";

  return (
    <div className="flex flex-col h-full overflow-hidden">
      {/* Header with save status */}
      <div className="flex items-center justify-between border-b border-border px-4 py-2 shrink-0">
        <span className="text-xs font-medium text-foreground-secondary truncate">{layer.name}</span>
        <SaveDot isDirty={isDirty} isSaving={isSaving} />
      </div>

      {/* Tab bar */}
      <div className="flex border-b border-border shrink-0">
        {(["style", "layout", "connections"] as LayerTab[]).map((tab) => (
          <button
            key={tab}
            onClick={() => setActiveTab(tab)}
            className={cn(
              "flex-1 py-1.5 text-xs capitalize transition-colors",
              activeTab === tab
                ? "border-b-2 border-accent text-accent"
                : "text-foreground-muted hover:text-foreground"
            )}
          >
            {tab}
          </button>
        ))}
      </div>

      {/* Tab content */}
      <div className="flex-1 overflow-y-auto">

        {/* ── Style tab ─────────────────────────────────────────────── */}
        {activeTab === "style" && (
          <div className="p-4 space-y-4">

            {/* Appearance */}
            <div className="space-y-3">
              <div className="space-y-1">
                <label className="text-xs text-foreground-muted">Blend Mode</label>
                <Select
                  value={blendMode}
                  onValueChange={(v) => { setBlendMode(v as BlendMode); markDirty(); }}
                >
                  <SelectTrigger className="h-8 text-xs">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {BLEND_MODES.map((m) => (
                      <SelectItem key={m.value} value={m.value}>{m.label}</SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>

              <div className="space-y-1">
                <label className="text-xs text-foreground-muted">Opacity: {opacity}%</label>
                <input
                  type="range"
                  min={0}
                  max={100}
                  value={opacity}
                  onChange={(e) => { setOpacity(parseInt(e.target.value)); markDirty(); }}
                  className="w-full accent-accent"
                />
              </div>

              <div className="flex items-center gap-2">
                <input
                  type="checkbox"
                  id="layer-visible"
                  checked={visible}
                  onChange={(e) => { setVisible(e.target.checked); markDirty(); }}
                  className="accent-accent"
                />
                <label htmlFor="layer-visible" className="cursor-pointer text-xs text-foreground-secondary">
                  Visible
                </label>
              </div>
            </div>

            {/* Color (color layers only) */}
            {layer.type === "color" && (
              <div className="border-t border-border/50 pt-4 space-y-1">
                <label className="text-xs text-foreground-muted">Color</label>
                <div className="flex items-center gap-2">
                  <input
                    type="color"
                    value={color}
                    onChange={(e) => { setColor(e.target.value); markDirty(); }}
                    className="h-8 w-12 cursor-pointer rounded border border-border bg-transparent p-0.5"
                  />
                  <span className="font-mono text-xs text-foreground-secondary">{color}</span>
                </div>
              </div>
            )}

            {/* Parameters (shader/particle layers with properties) */}
            {(layer.type === "shader" || layer.type === "particle") && Object.keys(properties).length > 0 && (
              <div className="border-t border-border/50 pt-4 space-y-3">
                <p className="text-xs font-medium text-foreground-muted uppercase tracking-wide">Parameters</p>
                {Object.entries(properties).map(([key, def]) => {
                  if (def.type === "slider") {
                    const step = def.step ?? Math.max(0.001, (def.max - def.min) / 200);
                    return (
                      <div key={key} className="space-y-1">
                        <label className="flex justify-between text-xs text-foreground-muted">
                          <span>{def.label || key}</span>
                          <span className="font-mono">{(def.default as number).toFixed(3)}</span>
                        </label>
                        <input
                          type="range"
                          min={def.min}
                          max={def.max}
                          step={step}
                          value={def.default as number}
                          onChange={(e) => updateProp(key, { ...def, default: parseFloat(e.target.value) })}
                          className="w-full accent-accent"
                        />
                      </div>
                    );
                  }
                  if (def.type === "color") {
                    return (
                      <div key={key} className="flex items-center gap-2">
                        <input
                          type="color"
                          value={def.default as string}
                          onChange={(e) => updateProp(key, { ...def, default: e.target.value })}
                          className="h-8 w-10 cursor-pointer rounded border border-border bg-transparent p-0.5"
                        />
                        <span className="text-xs text-foreground-secondary">{def.label || key}</span>
                      </div>
                    );
                  }
                  if (def.type === "toggle") {
                    return (
                      <label key={key} className="flex items-center gap-2 text-xs text-foreground-secondary cursor-pointer">
                        <input
                          type="checkbox"
                          checked={def.default as boolean}
                          onChange={(e) => updateProp(key, { ...def, default: e.target.checked })}
                          className="accent-accent"
                        />
                        {def.label || key}
                      </label>
                    );
                  }
                  if (def.type === "select") {
                    return (
                      <div key={key} className="space-y-1">
                        <label className="text-xs text-foreground-muted">{def.label || key}</label>
                        <Select
                          value={def.default as string}
                          onValueChange={(v) => updateProp(key, { ...def, default: v })}
                        >
                          <SelectTrigger className="h-8 text-xs">
                            <SelectValue />
                          </SelectTrigger>
                          <SelectContent>
                            {def.options.map((o) => (
                              <SelectItem key={o.value} value={o.value}>{o.label}</SelectItem>
                            ))}
                          </SelectContent>
                        </Select>
                      </div>
                    );
                  }
                  if (def.type === "text") {
                    return (
                      <div key={key} className="space-y-1">
                        <label className="text-xs text-foreground-muted">{def.label || key}</label>
                        <input
                          type="text"
                          value={def.default as string}
                          onChange={(e) => updateProp(key, { ...def, default: e.target.value })}
                          className="w-full h-8 rounded border border-border bg-transparent px-2 text-xs"
                        />
                      </div>
                    );
                  }
                  return null;
                })}
              </div>
            )}

          </div>
        )}

        {/* ── Layout tab ────────────────────────────────────────────── */}
        {activeTab === "layout" && (
          <div className="p-4 space-y-4">

            {/* Transform */}
            <div className="space-y-3">
              <p className="text-xs font-medium text-foreground-muted uppercase tracking-wide">Transform</p>
              <div className="grid grid-cols-2 gap-x-3 gap-y-2">
                <div className="space-y-1">
                  <label className="text-xs text-foreground-muted">Origin X</label>
                  <NumericInput value={transform.origin[0]} onChange={(v) => { updateTransform({ origin: [v, transform.origin[1]] }); markDirty(); }} min={0} max={1} />
                </div>
                <div className="space-y-1">
                  <label className="text-xs text-foreground-muted">Origin Y</label>
                  <NumericInput value={transform.origin[1]} onChange={(v) => { updateTransform({ origin: [transform.origin[0], v] }); markDirty(); }} min={0} max={1} />
                </div>
                <div className="space-y-1">
                  <label className="text-xs text-foreground-muted">Scale X</label>
                  <NumericInput value={transform.scale[0]} onChange={(v) => { updateTransform({ scale: [v, transform.scale[1]] }); markDirty(); }} min={0.01} max={10} step={0.05} />
                </div>
                <div className="space-y-1">
                  <label className="text-xs text-foreground-muted">Scale Y</label>
                  <NumericInput value={transform.scale[1]} onChange={(v) => { updateTransform({ scale: [transform.scale[0], v] }); markDirty(); }} min={0.01} max={10} step={0.05} />
                </div>
                <div className="space-y-1">
                  <label className="text-xs text-foreground-muted">Anchor X</label>
                  <NumericInput value={transform.anchor[0]} onChange={(v) => { updateTransform({ anchor: [v, transform.anchor[1]] }); markDirty(); }} min={0} max={1} />
                </div>
                <div className="space-y-1">
                  <label className="text-xs text-foreground-muted">Anchor Y</label>
                  <NumericInput value={transform.anchor[1]} onChange={(v) => { updateTransform({ anchor: [transform.anchor[0], v] }); markDirty(); }} min={0} max={1} />
                </div>
              </div>

              <div className="space-y-1">
                <label className="text-xs text-foreground-muted">
                  Rotation: {transform.rotation.toFixed(1)}°
                </label>
                <input
                  type="range"
                  min={-360} max={360} step={1}
                  value={transform.rotation}
                  onChange={(e) => { updateTransform({ rotation: parseFloat(e.target.value) }); markDirty(); }}
                  className="w-full accent-accent"
                />
              </div>

              <Button
                variant="ghost"
                size="sm"
                className="h-6 text-xs text-foreground-muted"
                onClick={() => { setTransform({ ...DEFAULT_TRANSFORM }); markDirty(); }}
              >
                Reset to identity
              </Button>
            </div>

            {/* Parallax */}
            <div className="border-t border-border/50 pt-4 space-y-3">
              <p className="text-xs font-medium text-foreground-muted uppercase tracking-wide">Parallax</p>
              <div className="space-y-1">
                <label className="text-xs text-foreground-muted">
                  Strength: {parallax.toFixed(2)}
                </label>
                <input
                  type="range"
                  min={-2} max={2} step={0.05}
                  value={parallax}
                  onChange={(e) => { setParallax(parseFloat(e.target.value)); markDirty(); }}
                  className="w-full accent-accent"
                />
                <p className="text-xs text-foreground-muted opacity-60">
                  Layer shifts with mouse movement. 0 = static.
                </p>
              </div>
            </div>

          </div>
        )}

        {/* ── Connections tab ────────────────────────────────────────── */}
        {activeTab === "connections" && (
          <div className="p-4 space-y-4">

            {/* Media — video/image */}
            {isMedia && (
              <div className="space-y-3">
                <p className="text-xs font-medium text-foreground-muted uppercase tracking-wide">Media</p>
                <div className="space-y-1">
                  <label className="text-xs text-foreground-muted">Source</label>
                  <div className="flex items-center gap-2">
                    <span
                      className="flex-1 truncate font-mono text-xs text-foreground-secondary"
                      title={layer.src}
                    >
                      {layer.src || "(not set)"}
                    </span>
                    {isTauriContext() && (
                      <Button
                        size="sm"
                        variant="outline"
                        className="h-7 shrink-0 gap-1.5 px-2 text-xs"
                        onClick={handlePickSource}
                      >
                        <FolderOpen className="size-3" />
                        Browse
                      </Button>
                    )}
                  </div>
                </div>

                <div className="space-y-1">
                  <label className="text-xs text-foreground-muted">Fit</label>
                  <Select value={fit} onValueChange={(v) => { setFit(v as VideoFit); markDirty(); }}>
                    <SelectTrigger className="h-8 text-xs">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      {FIT_MODES.map((m) => (
                        <SelectItem key={m.value} value={m.value}>{m.label}</SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </div>
              </div>
            )}

            {/* Sprite Sheet — image only */}
            {layer.type === "image" && (
              <div className={cn("space-y-3", isMedia && "border-t border-border/50 pt-4")}>
                <div className="flex items-center justify-between">
                  <p className="text-xs font-medium text-foreground-muted uppercase tracking-wide">Sprite Sheet</p>
                  <input
                    type="checkbox"
                    checked={spriteSheet !== null}
                    onChange={(e) => {
                      setSpriteSheet(e.target.checked ? { cols: 4, rows: 4, fps: 12, frame_count: 0 } : null);
                      markDirty();
                    }}
                    className="accent-accent"
                  />
                </div>
                {spriteSheet !== null && (
                  <div className="grid grid-cols-2 gap-x-3 gap-y-2">
                    <div className="space-y-1">
                      <label className="text-xs text-foreground-muted">Columns</label>
                      <NumericInput
                        value={spriteSheet.cols}
                        onChange={(v) => { setSpriteSheet((s) => s ? { ...s, cols: Math.max(1, Math.round(v)) } : s); markDirty(); }}
                        min={1} max={64} step={1}
                      />
                    </div>
                    <div className="space-y-1">
                      <label className="text-xs text-foreground-muted">Rows</label>
                      <NumericInput
                        value={spriteSheet.rows}
                        onChange={(v) => { setSpriteSheet((s) => s ? { ...s, rows: Math.max(1, Math.round(v)) } : s); markDirty(); }}
                        min={1} max={64} step={1}
                      />
                    </div>
                    <div className="space-y-1">
                      <label className="text-xs text-foreground-muted">FPS</label>
                      <NumericInput
                        value={spriteSheet.fps}
                        onChange={(v) => { setSpriteSheet((s) => s ? { ...s, fps: Math.max(0.1, v) } : s); markDirty(); }}
                        min={0.1} max={120} step={0.5}
                      />
                    </div>
                    <div className="space-y-1">
                      <label className="text-xs text-foreground-muted">Frames <span className="opacity-60">(0=all)</span></label>
                      <NumericInput
                        value={spriteSheet.frame_count ?? 0}
                        onChange={(v) => { setSpriteSheet((s) => s ? { ...s, frame_count: Math.max(0, Math.round(v)) } : s); markDirty(); }}
                        min={0} max={4096} step={1}
                      />
                    </div>
                  </div>
                )}
              </div>
            )}

            {/* iChannel Inputs — shader only */}
            {layer.type === "shader" && (
              <div className={cn("space-y-3", isMedia && "border-t border-border/50 pt-4")}>
                <p className="text-xs font-medium text-foreground-muted uppercase tracking-wide">Inputs</p>
                <p className="text-xs text-foreground-muted opacity-60">
                  Sample another layer&apos;s output as a texture in your shader.
                </p>
                {([0, 1, 2, 3] as const).map((ch) => {
                  const otherLayers = allLayers.filter((l) => l.id !== layer.id);
                  const currentVal = inputs[ch];
                  const isFile = currentVal?.includes(".");
                  return (
                    <div key={ch} className="flex items-center gap-2">
                      <span className="w-20 shrink-0 font-mono text-xs text-foreground-muted">
                        iChannel{ch}
                      </span>
                      <Select
                        value={currentVal ?? "__none__"}
                        onValueChange={(v) => {
                          setInputs((prev) => {
                            const next = { ...prev };
                            if (v && v !== "__none__") next[ch] = v;
                            else delete next[ch];
                            return next;
                          });
                          markDirty();
                        }}
                      >
                        <SelectTrigger className="h-7 flex-1 text-xs">
                          <SelectValue placeholder="— none —" />
                        </SelectTrigger>
                        <SelectContent>
                          <SelectItem value="__none__">— none —</SelectItem>
                          {isFile && (
                            <SelectItem value={currentVal!}>📄 {currentVal}</SelectItem>
                          )}
                          {otherLayers.map((l) => (
                            <SelectItem key={l.id} value={l.id}>{l.name}</SelectItem>
                          ))}
                        </SelectContent>
                      </Select>
                    </div>
                  );
                })}
              </div>
            )}

            {/* Mask — all layers */}
            <div className={cn(
              "space-y-1",
              (isMedia || layer.type === "shader") && "border-t border-border/50 pt-4"
            )}>
              <p className="text-xs font-medium text-foreground-muted uppercase tracking-wide mb-2">Mask</p>
              <label className="text-xs text-foreground-muted">Alpha Mask</label>
              <Select value={maskId} onValueChange={(v) => { setMaskId(v); markDirty(); }}>
                <SelectTrigger className="h-8 text-xs">
                  <SelectValue placeholder="— none —" />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="__none__">— none —</SelectItem>
                  {allLayers
                    .filter((l) => l.id !== layer.id)
                    .map((l) => (
                      <SelectItem key={l.id} value={l.id}>{l.name}</SelectItem>
                    ))}
                </SelectContent>
              </Select>
              <p className="text-xs text-foreground-muted opacity-60">
                Bright areas pass through; dark areas are transparent.
              </p>
            </div>

            {/* Text Config — text layers only */}
            {layer.type === "text" && (
              <div className="border-t border-border/50 pt-4 space-y-3">
                <p className="text-xs font-medium text-foreground-muted uppercase tracking-wide">Text</p>

                <div className="space-y-1">
                  <label className="text-xs text-foreground-muted">Content</label>
                  <textarea
                    rows={3}
                    value={textConfig.content}
                    onChange={(e) => { setTextConfig((tc) => ({ ...tc, content: e.target.value })); markDirty(); }}
                    className="w-full rounded border border-border bg-transparent px-2 py-1 text-xs resize-y"
                    placeholder="Hello World"
                  />
                  <p className="text-xs text-foreground-muted opacity-60">
                    Tokens: &#123;time&#125;, &#123;date&#125;, &#123;weekday&#125;. Use \n for line breaks.
                  </p>
                </div>

                <div className="grid grid-cols-2 gap-x-3 gap-y-2">
                  <div className="space-y-1 col-span-2">
                    <label className="text-xs text-foreground-muted">Font Family</label>
                    <input
                      type="text"
                      value={textConfig.font_family}
                      onChange={(e) => { setTextConfig((tc) => ({ ...tc, font_family: e.target.value })); markDirty(); }}
                      className="w-full rounded border border-border bg-transparent px-2 py-1 text-xs"
                      placeholder="sans-serif"
                    />
                  </div>

                  <div className="space-y-1">
                    <label className="text-xs text-foreground-muted">Font Size (px)</label>
                    <NumericInput
                      value={textConfig.font_size}
                      onChange={(v) => { setTextConfig((tc) => ({ ...tc, font_size: Math.max(8, Math.min(400, v)) })); markDirty(); }}
                      min={8} max={400} step={1}
                    />
                  </div>

                  <div className="space-y-1">
                    <label className="text-xs text-foreground-muted">Color</label>
                    <div className="flex items-center gap-1.5">
                      <input
                        type="color"
                        value={textConfig.color}
                        onChange={(e) => { setTextConfig((tc) => ({ ...tc, color: e.target.value })); markDirty(); }}
                        className="h-8 w-10 cursor-pointer rounded border border-border bg-transparent p-0.5"
                      />
                      <span className="font-mono text-xs text-foreground-secondary">{textConfig.color}</span>
                    </div>
                  </div>
                </div>

                <div className="space-y-1">
                  <label className="text-xs text-foreground-muted">Alignment</label>
                  <Select
                    value={textConfig.align}
                    onValueChange={(v) => { setTextConfig((tc) => ({ ...tc, align: v as TextAlign })); markDirty(); }}
                  >
                    <SelectTrigger className="h-8 text-xs">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value="left">Left</SelectItem>
                      <SelectItem value="center">Center</SelectItem>
                      <SelectItem value="right">Right</SelectItem>
                    </SelectContent>
                  </Select>
                </div>

                <div className="flex items-center gap-2">
                  <input
                    type="checkbox"
                    id="text-dynamic"
                    checked={textConfig.dynamic}
                    onChange={(e) => { setTextConfig((tc) => ({ ...tc, dynamic: e.target.checked })); markDirty(); }}
                    className="accent-accent"
                  />
                  <label htmlFor="text-dynamic" className="cursor-pointer text-xs text-foreground-secondary">
                    Dynamic (re-render tokens every frame)
                  </label>
                </div>
              </div>
            )}

          </div>
        )}

      </div>
    </div>
  );
}
