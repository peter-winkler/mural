import { useState, useEffect, useCallback } from "react";
import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogFooter,
} from "@/components/ui/dialog";
import { Plus, Trash2, GripVertical, FolderOpen } from "lucide-react";
import { type CreatorWallpaper, type MuralManifest, type PropertyDef, saveCreatorManifest, importCreatorFile } from "@/types/tauri";
import { isTauriContext } from "@/utils/env";
import { toast } from "sonner";

// ── Types ──────────────────────────────────────────────────────────────────

type PropType = PropertyDef["type"];

const PROP_TYPES: { value: PropType; label: string }[] = [
  { value: "slider", label: "Slider (float)" },
  { value: "color", label: "Color (vec3)" },
  { value: "toggle", label: "Toggle (bool)" },
  { value: "select", label: "Select (enum)" },
  { value: "text", label: "Text (string)" },
];

function defaultForType(type: PropType): PropertyDef {
  switch (type) {
    case "slider":
      return { type: "slider", label: "Speed", default: 1.0, min: 0.0, max: 2.0 };
    case "color":
      return { type: "color", label: "Color", default: "#ffffff" };
    case "toggle":
      return { type: "toggle", label: "Enable", default: false };
    case "select":
      return { type: "select", label: "Mode", default: "a", options: [{ value: "a", label: "Option A" }, { value: "b", label: "Option B" }] };
    case "text":
      return { type: "text", label: "Text", default: "" };
  }
}

// ── AddPropertyDialog ──────────────────────────────────────────────────────

interface AddPropertyDialogProps {
  open: boolean;
  existingKeys: string[];
  onClose: () => void;
  onAdd: (key: string, def: PropertyDef) => void;
}

function AddPropertyDialog({ open, existingKeys, onClose, onAdd }: AddPropertyDialogProps) {
  const [key, setKey] = useState("");
  const [type, setType] = useState<PropType>("slider");

  const handleAdd = () => {
    const trimmed = key.trim().replace(/\s+/g, "_");
    if (!trimmed) { toast.error("Key cannot be empty"); return; }
    if (existingKeys.includes(trimmed)) { toast.error(`Key "${trimmed}" already exists`); return; }
    onAdd(trimmed, defaultForType(type));
    setKey("");
    setType("slider");
    onClose();
  };

  return (
    <Dialog open={open} onOpenChange={(v) => !v && onClose()}>
      <DialogContent className="sm:max-w-xs">
        <DialogHeader>
          <DialogTitle>Add Property</DialogTitle>
        </DialogHeader>
        <div className="space-y-3 py-2">
          <div className="space-y-1">
            <label className="text-xs text-foreground-secondary">Key (camelCase)</label>
            <Input
              value={key}
              onChange={(e) => setKey(e.target.value)}
              placeholder="myProperty"
              onKeyDown={(e) => e.key === "Enter" && handleAdd()}
              autoFocus
            />
          </div>
          <div className="space-y-1">
            <label className="text-xs text-foreground-secondary">Type</label>
            <Select value={type} onValueChange={(v) => setType(v as PropType)}>
              <SelectTrigger>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {PROP_TYPES.map((t) => (
                  <SelectItem key={t.value} value={t.value}>{t.label}</SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
        </div>
        <DialogFooter>
          <Button variant="ghost" onClick={onClose}>Cancel</Button>
          <Button onClick={handleAdd}>Add</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

// ── PropertyRow ────────────────────────────────────────────────────────────

interface PropertyRowProps {
  propKey: string;
  def: PropertyDef;
  onChange: (def: PropertyDef) => void;
  onRemove: () => void;
}

function PropertyRow({ propKey, def, onChange, onRemove }: PropertyRowProps) {
  return (
    <div className="group flex items-start gap-2 rounded-md border border-border bg-surface p-2">
      <GripVertical className="mt-0.5 size-4 shrink-0 text-foreground-muted/30 cursor-grab" />
      <div className="flex-1 space-y-1.5 min-w-0">
        <div className="flex items-center gap-2">
          <code className="text-xs font-mono text-accent">{propKey}</code>
          <span className="text-xs text-foreground-muted">({def.type})</span>
        </div>
        <Input
          value={def.label}
          onChange={(e) => onChange({ ...def, label: e.target.value } as PropertyDef)}
          placeholder="Display label"
          className="h-7 text-xs"
        />
        {def.type === "slider" && (
          <div className="flex gap-1.5">
            <Input
              type="number"
              value={def.min}
              onChange={(e) => onChange({ ...def, min: parseFloat(e.target.value) || 0 })}
              className="h-7 text-xs"
              placeholder="min"
            />
            <Input
              type="number"
              value={def.max}
              onChange={(e) => onChange({ ...def, max: parseFloat(e.target.value) || 1 })}
              className="h-7 text-xs"
              placeholder="max"
            />
            <Input
              type="number"
              value={def.default as number}
              onChange={(e) => onChange({ ...def, default: parseFloat(e.target.value) || 0 })}
              className="h-7 text-xs"
              placeholder="default"
            />
          </div>
        )}
        {def.type === "color" && (
          <div className="flex items-center gap-2">
            <input
              type="color"
              value={def.default as string}
              onChange={(e) => onChange({ ...def, default: e.target.value })}
              className="h-7 w-10 cursor-pointer rounded border-0 bg-transparent p-0"
            />
            <Input
              value={def.default as string}
              onChange={(e) => onChange({ ...def, default: e.target.value })}
              className="h-7 text-xs font-mono"
              placeholder="#ffffff"
            />
          </div>
        )}
        {def.type === "toggle" && (
          <label className="flex items-center gap-2 text-xs text-foreground-secondary">
            <input
              type="checkbox"
              checked={def.default as boolean}
              onChange={(e) => onChange({ ...def, default: e.target.checked })}
            />
            Default: {def.default ? "on" : "off"}
          </label>
        )}
        {def.type === "text" && (
          <Input
            value={def.default as string}
            onChange={(e) => onChange({ ...def, default: e.target.value })}
            className="h-7 text-xs"
            placeholder="Default text"
          />
        )}
      </div>
      <Button
        variant="ghost"
        size="icon"
        className="mt-0.5 size-6 opacity-0 group-hover:opacity-100 text-destructive"
        onClick={onRemove}
      >
        <Trash2 className="size-3" />
      </Button>
    </div>
  );
}

// ── PropertiesPanel ────────────────────────────────────────────────────────

function getLayerProperties(
  manifest: MuralManifest,
  layerId?: string
): Record<string, PropertyDef> {
  if (layerId) {
    const layer = manifest.layers?.find((l) => l.id === layerId);
    return layer?.properties ?? {};
  }
  return manifest.properties ?? {};
}

interface PropertiesPanelProps {
  wallpaper: CreatorWallpaper;
  /**
   * When set, edit the properties of the specified scene layer instead of
   * the top-level manifest properties.
   */
  layerId?: string;
  onManifestUpdated: (manifest: MuralManifest) => void;
}

export function PropertiesPanel({ wallpaper, layerId, onManifestUpdated }: PropertiesPanelProps) {
  const [properties, setProperties] = useState<Record<string, PropertyDef>>(
    () => getLayerProperties(wallpaper.manifest, layerId)
  );
  const [showAdd, setShowAdd] = useState(false);
  const [saving, setSaving] = useState(false);

  // File picker for non-scene video wallpaper (top-level entry)
  const isFileWallpaper = !layerId && wallpaper.manifest.type === "video";

  // File picker for scene image/video layers
  const sceneMediaLayer = layerId
    ? wallpaper.manifest.layers?.find((l) => l.id === layerId && (l.type === "video" || l.type === "image"))
    : undefined;

  const handlePickEntryFile = async () => {
    const filters = [{ name: "Video", extensions: ["mp4", "webm", "mkv", "mov", "avi"] }];
    const picked = await openFileDialog({ filters, multiple: false });
    if (!picked || typeof picked !== "string") return;
    try {
      const filename = await importCreatorFile(wallpaper.path, picked);
      const updated: MuralManifest = { ...wallpaper.manifest, entry: filename };
      await saveCreatorManifest(wallpaper.path, updated);
      onManifestUpdated(updated);
      toast.success(`Imported: ${filename}`);
    } catch (err) {
      toast.error(`Failed to import: ${err}`);
    }
  };

  const handlePickLayerFile = async () => {
    if (!sceneMediaLayer) return;
    const filters = sceneMediaLayer.type === "video"
      ? [{ name: "Video", extensions: ["mp4", "webm", "mkv", "mov", "avi"] }]
      : [{ name: "Image", extensions: ["png", "jpg", "jpeg", "gif", "webp", "avif"] }];
    const picked = await openFileDialog({ filters, multiple: false });
    if (!picked || typeof picked !== "string") return;
    try {
      const filename = await importCreatorFile(wallpaper.path, picked);
      const updatedLayers = (wallpaper.manifest.layers ?? []).map((l) =>
        l.id === sceneMediaLayer.id ? { ...l, src: filename } : l
      );
      const updated: MuralManifest = { ...wallpaper.manifest, layers: updatedLayers };
      await saveCreatorManifest(wallpaper.path, updated);
      onManifestUpdated(updated);
      toast.success(`Imported: ${filename}`);
    } catch (err) {
      toast.error(`Failed to import: ${err}`);
    }
  };

  // Reset when switching wallpapers or layers
  useEffect(() => {
    setProperties(getLayerProperties(wallpaper.manifest, layerId));
  }, [wallpaper.path, layerId]); // eslint-disable-line react-hooks/exhaustive-deps

  const propertyKeys = Object.keys(properties);

  const handleAddProperty = useCallback((key: string, def: PropertyDef) => {
    setProperties((prev) => ({ ...prev, [key]: def }));
  }, []);

  const handleRemoveProperty = useCallback((key: string) => {
    setProperties((prev) => {
      const next = { ...prev };
      delete next[key];
      return next;
    });
  }, []);

  const handleChangeProperty = useCallback((key: string, def: PropertyDef) => {
    setProperties((prev) => ({ ...prev, [key]: def }));
  }, []);

  const handleSave = async () => {
    setSaving(true);
    try {
      let updatedManifest: MuralManifest;
      if (layerId) {
        const updatedLayers = (wallpaper.manifest.layers ?? []).map((l) =>
          l.id === layerId ? { ...l, properties } : l
        );
        updatedManifest = { ...wallpaper.manifest, layers: updatedLayers };
      } else {
        updatedManifest = { ...wallpaper.manifest, properties };
      }
      await saveCreatorManifest(wallpaper.path, updatedManifest);
      onManifestUpdated(updatedManifest);
      toast.success("Saved");
    } catch (err) {
      toast.error(`Failed to save: ${err}`);
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="flex h-full flex-col">
      {/* Toolbar */}
      <div className="flex items-center justify-between border-b border-border px-3 py-2">
        <span className="text-xs font-medium text-foreground-secondary uppercase tracking-wide">
          Properties
        </span>
        <div className="flex gap-1">
          <Button
            variant="ghost"
            size="icon"
            className="size-6"
            onClick={() => setShowAdd(true)}
            title="Add property"
          >
            <Plus className="size-4" />
          </Button>
          <Button
            size="sm"
            className="h-6 px-2 text-xs"
            onClick={handleSave}
            disabled={saving}
          >
            {saving ? "Saving…" : "Save"}
          </Button>
        </div>
      </div>

      {/* Property list */}
      <div className="flex-1 overflow-y-auto p-3 space-y-2">
        {/* Source file — top-level video wallpaper */}
        {isFileWallpaper && (
          <div className="space-y-1 pb-3 mb-1 border-b border-border">
            <label className="text-xs text-foreground-muted">Source File</label>
            <div className="flex items-center gap-2">
              <span
                className="flex-1 truncate font-mono text-xs text-foreground-secondary"
                title={wallpaper.manifest.entry}
              >
                {wallpaper.manifest.entry || "(not set)"}
              </span>
              {isTauriContext() && (
                <Button
                  size="sm"
                  variant="outline"
                  className="h-7 shrink-0 gap-1.5 px-2 text-xs"
                  onClick={handlePickEntryFile}
                >
                  <FolderOpen className="size-3" />
                  Browse
                </Button>
              )}
            </div>
          </div>
        )}

        {/* Source file — scene image/video layer */}
        {sceneMediaLayer && (
          <div className="space-y-1 pb-3 mb-1 border-b border-border">
            <label className="text-xs text-foreground-muted">Source File</label>
            <div className="flex items-center gap-2">
              <span
                className="flex-1 truncate font-mono text-xs text-foreground-secondary"
                title={sceneMediaLayer.src}
              >
                {sceneMediaLayer.src || "(not set)"}
              </span>
              {isTauriContext() && (
                <Button
                  size="sm"
                  variant="outline"
                  className="h-7 shrink-0 gap-1.5 px-2 text-xs"
                  onClick={handlePickLayerFile}
                >
                  <FolderOpen className="size-3" />
                  Browse
                </Button>
              )}
            </div>
          </div>
        )}

        {propertyKeys.length === 0 ? (
          <div className="flex flex-col items-center gap-2 py-6 text-center">
            <p className="text-xs text-foreground-muted">
              No properties defined.
              <br />
              Click <strong>+</strong> to add one.
            </p>
          </div>
        ) : (
          propertyKeys.map((k) => (
            <PropertyRow
              key={k}
              propKey={k}
              def={properties[k]}
              onChange={(def) => handleChangeProperty(k, def)}
              onRemove={() => handleRemoveProperty(k)}
            />
          ))
        )}
      </div>

      <AddPropertyDialog
        open={showAdd}
        existingKeys={propertyKeys}
        onClose={() => setShowAdd(false)}
        onAdd={handleAddProperty}
      />
    </div>
  );
}
