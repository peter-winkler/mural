import { useState, useEffect, useRef } from "react";
import { Layers, FolderOpen } from "lucide-react";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import {
  type CreatorWallpaper,
  type LayerDef,
  type MuralManifest,
  type PropertyDef,
  saveCreatorManifest,
  importCreatorFile,
} from "@/types/tauri";
import { useAutoSave } from "@/hooks/useAutoSave";
import { CollapsibleSection } from "./collapsible-section";
import { LayerSettings } from "./layer-settings";
import { MetadataPanel } from "./metadata-panel";
import { ErrorBoundary } from "./error-boundary";
import { isTauriContext } from "@/utils/env";
import { toast } from "sonner";

export type RightTab = "inspector" | "metadata";

// ── SaveDot ────────────────────────────────────────────────────────────────

function SaveDot({ isDirty, isSaving }: { isDirty: boolean; isSaving: boolean }) {
  if (isSaving) return <span className="inline-block size-2 rounded-full bg-yellow-400 animate-pulse" title="Saving…" />;
  if (isDirty)  return <span className="inline-block size-2 rounded-full bg-yellow-400" title="Unsaved changes" />;
  return <span className="inline-block size-2 rounded-full bg-green-500" title="Saved" />;
}

// ── PropList ───────────────────────────────────────────────────────────────

function PropList({
  entries,
  updateProp,
}: {
  entries: [string, PropertyDef][];
  updateProp: (key: string, def: PropertyDef) => void;
}) {
  return (
    <div className="space-y-3">
      {entries.map(([key, def]) => {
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
        if (def.type === "select" && def.options) {
          return (
            <div key={key} className="space-y-1">
              <label className="text-xs text-foreground-muted">{def.label || key}</label>
              <Select
                value={def.default as string}
                onValueChange={(v) => updateProp(key, { ...def, default: v })}
              >
                <SelectTrigger className="h-7 text-xs">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {def.options.map((o) => (
                    <SelectItem key={o.value} value={o.value} className="text-xs">{o.label}</SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
          );
        }
        return null;
      })}
    </div>
  );
}

// ── WallpaperInspector (non-scene) ─────────────────────────────────────────

interface WallpaperInspectorProps {
  wallpaper: CreatorWallpaper;
  onManifestUpdated: (manifest: MuralManifest) => void;
  /** Called after params are saved so the preview can reload with new values. */
  onParamsChanged?: () => void;
}

function WallpaperInspector({ wallpaper, onManifestUpdated, onParamsChanged }: WallpaperInspectorProps) {
  const m = wallpaper.manifest;
  const [properties, setProperties] = useState<Record<string, PropertyDef>>(
    () => m.properties ?? {}
  );

  const manifestRef = useRef(wallpaper.manifest);
  const pathRef     = useRef(wallpaper.path);
  const propsRef    = useRef(properties);
  manifestRef.current = wallpaper.manifest;
  pathRef.current     = wallpaper.path;
  propsRef.current    = properties;

  const saveFn = async () => {
    const updated = { ...manifestRef.current, properties: propsRef.current };
    try {
      await saveCreatorManifest(pathRef.current, updated);
      onManifestUpdated(updated);
      onParamsChanged?.();
    } catch (err) {
      toast.error(`Failed to save: ${err}`);
      throw err;
    }
  };

  const { isDirty, isSaving, markDirty, reset } = useAutoSave(saveFn);

  useEffect(() => {
    setProperties(m.properties ?? {});
    reset();
  }, [wallpaper.path]); // eslint-disable-line react-hooks/exhaustive-deps

  const updateProp = (key: string, def: PropertyDef) => {
    setProperties((prev) => ({ ...prev, [key]: def }));
    markDirty();
  };

  const handlePickSource = async () => {
    const picked = await openFileDialog({
      filters: [{ name: "Video", extensions: ["mp4", "webm", "mkv", "mov", "avi"] }],
      multiple: false,
    });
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

  // Filter out decorative WE text properties (separator HTML, Discord links, etc.)
  const propEntries = Object.entries(properties).filter(([, def]) => def.type !== "text");
  const hasParams = (m.type === "shader" || m.type === "web") && propEntries.length > 0;

  // Build grouped sections: honour property_groups order, then any ungrouped keys at end.
  const groups = m.property_groups ?? [];
  const groupedKeys = new Set(groups.flatMap((g) => g.properties));
  const ungroupedEntries = propEntries.filter(([k]) => !groupedKeys.has(k));

  return (
    <div className="flex flex-col h-full overflow-hidden">
      {hasParams && (
        <div className="flex items-center justify-between border-b border-border px-4 py-2 shrink-0">
          <span className="text-xs font-medium text-foreground-secondary truncate">{m.title || "Wallpaper"}</span>
          <SaveDot isDirty={isDirty} isSaving={isSaving} />
        </div>
      )}

      <div className="flex-1 overflow-y-auto">
        {/* Video: source file */}
        {m.type === "video" && (
          <CollapsibleSection title="Source" defaultOpen storageKey="wi-source">
            <div className="space-y-1">
              <span
                className="block truncate font-mono text-xs text-foreground-secondary"
                title={m.entry}
              >
                {m.entry || "(not set)"}
              </span>
              {isTauriContext() && (
                <Button
                  size="sm"
                  variant="outline"
                  className="h-7 w-full gap-1.5 text-xs"
                  onClick={handlePickSource}
                >
                  <FolderOpen className="size-3" />
                  Browse
                </Button>
              )}
            </div>
          </CollapsibleSection>
        )}

        {/* Shader: interactive parameter controls */}
        {hasParams && groups.length > 0 ? (
          <>
            {groups.map((group) => {
              const entries = group.properties
                .map((k) => [k, properties[k]] as [string, PropertyDef])
                .filter(([, def]) => def && def.type !== "text");
              if (entries.length === 0) return null;
              return (
                <CollapsibleSection
                  key={group.label}
                  title={group.label}
                  defaultOpen
                  storageKey={`wi-group-${group.label}`}
                >
                  <PropList entries={entries} updateProp={updateProp} />
                </CollapsibleSection>
              );
            })}
            {ungroupedEntries.length > 0 && (
              <CollapsibleSection title="Other" defaultOpen storageKey="wi-group-other">
                <PropList entries={ungroupedEntries} updateProp={updateProp} />
              </CollapsibleSection>
            )}
          </>
        ) : hasParams ? (
          <CollapsibleSection title="Parameters" defaultOpen storageKey="wi-params">
            <PropList entries={propEntries} updateProp={updateProp} />
          </CollapsibleSection>
        ) : null}

        {/* Empty state */}
        {!hasParams && m.type !== "video" && (
          <div className="flex items-center justify-center h-32 p-6">
            <p className="text-xs text-foreground-muted text-center">Nothing to configure.</p>
          </div>
        )}
      </div>
    </div>
  );
}

// ── InspectorPanel ─────────────────────────────────────────────────────────

interface InspectorPanelProps {
  width: number;
  selected: CreatorWallpaper;
  isScene: boolean;
  selectedLayer: LayerDef | null;
  rightTab: RightTab;
  setRightTab: (tab: RightTab) => void;
  allLayers: LayerDef[];
  onManifestUpdated: (manifest: MuralManifest) => void;
  onDeleteLayer?: () => void;
  onParamsChanged?: () => void;
  /** Increments on undo/redo to force LayerSettings to remount with fresh state. */
  refreshSignal?: number;
  /** Called before each LayerSettings auto-save for undo snapshot. */
  onBeforeSave?: () => void;
}

export function InspectorPanel({
  width,
  selected,
  isScene,
  selectedLayer,
  rightTab,
  setRightTab,
  allLayers,
  onManifestUpdated,
  onDeleteLayer,
  onParamsChanged,
  refreshSignal,
  onBeforeSave,
}: InspectorPanelProps) {
  return (
    <aside
      className="flex shrink-0 flex-col bg-surface border-l border-border"
      style={{ width }}
    >
      {/* Tab bar */}
      <div className="flex border-b border-border shrink-0">
        {(["inspector", "metadata"] as RightTab[]).map((tab) => (
          <button
            key={tab}
            onClick={() => setRightTab(tab)}
            className={cn(
              "flex-1 py-1.5 text-xs transition-colors",
              rightTab === tab
                ? "border-b-2 border-accent text-accent"
                : "text-foreground-muted hover:text-foreground"
            )}
          >
            {tab === "inspector" ? "Inspector" : "Info"}
          </button>
        ))}
      </div>

      <div className="flex-1 overflow-hidden">
        {rightTab === "inspector" ? (
          isScene ? (
            selectedLayer ? (
              <ErrorBoundary key={`${selectedLayer.id}-${refreshSignal ?? 0}`}>
                <LayerSettings
                  key={`${selectedLayer.id}-${refreshSignal ?? 0}`}
                  layer={selectedLayer}
                  wallpaperPath={selected.path}
                  manifest={selected.manifest}
                  allLayers={allLayers}
                  onManifestUpdated={onManifestUpdated}
                  onDeleteLayer={onDeleteLayer ?? (() => {})}
                  onSaved={onParamsChanged}
                  onBeforeSave={onBeforeSave}
                />
              </ErrorBoundary>
            ) : (
              <div className="flex flex-col items-center justify-center gap-2 p-6 text-center h-full">
                <Layers className="size-6 text-foreground-muted/30" />
                <p className="text-xs text-foreground-muted">
                  Click a layer in the viewport or layer list to configure it.
                </p>
              </div>
            )
          ) : (
            <WallpaperInspector
              key={selected.path}
              wallpaper={selected}
              onManifestUpdated={onManifestUpdated}
              onParamsChanged={onParamsChanged}
            />
          )
        ) : (
          <MetadataPanel
            wallpaper={selected}
            onManifestUpdated={onManifestUpdated}
          />
        )}
      </div>
    </aside>
  );
}
