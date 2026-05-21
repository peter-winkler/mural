import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogFooter,
} from "@/components/ui/dialog";
import { cn } from "@/lib/utils";
import { type LayerType } from "@/types/tauri";
import { type LayerPresetOptions, GLSL_PRESETS } from "./glsl-presets";

export type { LayerPresetOptions };

// ── Helpers ────────────────────────────────────────────────────────────────

function nameToId(name: string): string {
  const id = name
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
  return id || "layer";
}

const LAYER_TYPES: {
  value: LayerType;
  label: string;
  description: string;
}[] = [
  { value: "shader", label: "GLSL Shader", description: "Programmatic effect" },
  { value: "video",  label: "Video",        description: "MP4 / WebM loop" },
  { value: "image",  label: "Image",        description: "Static image" },
  { value: "color",  label: "Color",        description: "Solid color tint" },
  { value: "text",   label: "Text",         description: "Dynamic label" },
];

// ── AddLayerDialog ─────────────────────────────────────────────────────────

interface AddLayerDialogProps {
  open: boolean;
  existingIds: string[];
  onClose: () => void;
  /** Called when the user confirms. `id` is the derived layer ID. */
  onAdd: (name: string, layerType: LayerType, id: string, color?: string, preset?: LayerPresetOptions) => void;
}

export function AddLayerDialog({
  open,
  existingIds,
  onClose,
  onAdd,
}: AddLayerDialogProps) {
  const [name, setName] = useState("");
  const [layerType, setLayerType] = useState<LayerType>("shader");
  const [color, setColor] = useState("#1a3a5c");
  const [selectedPreset, setSelectedPreset] = useState<number | null>(null);

  const id = nameToId(name);
  const idConflict = name.trim() !== "" && existingIds.includes(id);

  const handleTypeChange = (t: LayerType) => {
    setLayerType(t);
    setSelectedPreset(null);
  };

  const handlePresetClick = (idx: number) => {
    if (selectedPreset === idx) {
      setSelectedPreset(null);
    } else {
      setSelectedPreset(idx);
      if (!name.trim()) {
        setName(GLSL_PRESETS[idx].label);
      }
    }
  };

  const handleAdd = () => {
    if (!name.trim() || idConflict) return;
    const preset =
      layerType === "shader" && selectedPreset !== null
        ? {
            glsl: GLSL_PRESETS[selectedPreset].glsl,
            blendMode: GLSL_PRESETS[selectedPreset].blendMode,
            opacity: GLSL_PRESETS[selectedPreset].opacity,
            properties: GLSL_PRESETS[selectedPreset].properties,
          }
        : undefined;
    onAdd(name.trim(), layerType, id, layerType === "color" ? color : undefined, preset);
    setName("");
    setLayerType("shader");
    setSelectedPreset(null);
    onClose();
  };

  return (
    <Dialog open={open} onOpenChange={(v) => !v && onClose()}>
      <DialogContent className="sm:max-w-sm">
        <DialogHeader>
          <DialogTitle>Add Layer</DialogTitle>
        </DialogHeader>

        <div className="space-y-4 py-2">
          {/* Name */}
          <div className="space-y-1">
            <label className="text-xs text-foreground-secondary">Name</label>
            <Input
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="Rain Overlay"
              onKeyDown={(e) => e.key === "Enter" && handleAdd()}
              autoFocus
            />
            {name.trim() !== "" && (
              <p className={cn("text-xs", idConflict ? "text-destructive" : "text-foreground-muted")}>
                ID: <code className="font-mono">{id}</code>
                {idConflict && " — already exists"}
              </p>
            )}
          </div>

          {/* Type selector */}
          <div className="space-y-1">
            <label className="text-xs text-foreground-secondary">Type</label>
            <div className="grid grid-cols-2 gap-2">
              {LAYER_TYPES.map(({ value, label, description }) => (
                <button
                  key={value}
                  onClick={() => handleTypeChange(value)}
                  className={cn(
                    "rounded-md border px-3 py-2 text-left transition-colors",
                    layerType === value
                      ? "border-accent bg-accent/10"
                      : "border-border bg-surface hover:border-accent/50"
                  )}
                >
                  <p className={cn("text-sm", layerType === value ? "text-accent" : "text-foreground")}>
                    {label}
                  </p>
                  <p className="text-xs text-foreground-muted">{description}</p>
                </button>
              ))}
            </div>
          </div>

          {/* Effect presets — shader only */}
          {layerType === "shader" && (
            <div className="space-y-1">
              <label className="text-xs text-foreground-secondary">
                Start from preset{" "}
                <span className="text-foreground-muted">(optional)</span>
              </label>
              <div className="max-h-52 overflow-y-auto space-y-2 pr-0.5">
                {(["Overlay", "Distortion", "Particles"] as const).map((cat) => {
                  const items = GLSL_PRESETS.filter((p) => p.category === cat);
                  return (
                    <div key={cat}>
                      <p className="mb-1 text-[10px] font-semibold uppercase tracking-wider text-foreground-muted">
                        {cat}
                      </p>
                      <div className="grid grid-cols-2 gap-1.5">
                        {items.map((p) => {
                          const idx = GLSL_PRESETS.indexOf(p);
                          return (
                            <button
                              key={p.label}
                              onClick={() => handlePresetClick(idx)}
                              className={cn(
                                "rounded border px-2.5 py-1.5 text-left transition-colors",
                                selectedPreset === idx
                                  ? "border-accent bg-accent/10"
                                  : "border-border bg-surface hover:border-accent/40"
                              )}
                            >
                              <p className={cn("text-xs font-medium", selectedPreset === idx ? "text-accent" : "text-foreground-secondary")}>
                                {p.label}
                              </p>
                              <p className="text-[10px] text-foreground-muted">{p.description}</p>
                            </button>
                          );
                        })}
                      </div>
                    </div>
                  );
                })}
              </div>
            </div>
          )}

          {/* Color picker for color layers */}
          {layerType === "color" && (
            <div className="space-y-1">
              <label className="text-xs text-foreground-secondary">Initial Color</label>
              <div className="flex items-center gap-2">
                <input
                  type="color"
                  value={color}
                  onChange={(e) => setColor(e.target.value)}
                  className="h-8 w-12 cursor-pointer rounded border border-border bg-transparent p-0.5"
                />
                <Input
                  value={color}
                  onChange={(e) => setColor(e.target.value)}
                  className="font-mono text-sm"
                  placeholder="#1a3a5c"
                />
              </div>
            </div>
          )}
        </div>

        <DialogFooter>
          <Button variant="ghost" onClick={onClose}>Cancel</Button>
          <Button onClick={handleAdd} disabled={!name.trim() || idConflict}>
            Add Layer
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
