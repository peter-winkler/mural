import { useState, useEffect, useCallback, useRef } from "react";
import {
  type CreatorWallpaper,
  type MuralManifest,
  type LayerType,
  type TextConfig,
  type LayerTransform,
  listCreatorWallpapers,
  publishToStore,
  deleteCreatorWallpaper,
  addSceneLayer,
  removeSceneLayer,
  reorderSceneLayers,
  saveCreatorManifest,
  writeCreatorFile,
} from "@/types/tauri";
import { type LayerPresetOptions } from "@/components/creator/glsl-presets";
import { type AspectRatioValue } from "@/components/creator/preview-panel";
import { toast } from "sonner";

function topLayerId(manifest: MuralManifest): string | null {
  const layers = manifest.layers ?? [];
  return layers.length > 0 ? layers[layers.length - 1].id : null;
}

const DEFAULT_TEXT_CONFIG: TextConfig = {
  content: "Hello World",
  font_family: "sans-serif",
  font_size: 48,
  color: "#ffffff",
  align: "center",
  dynamic: false,
};

export function useCreatorState(isActive: boolean, onPlayWallpaper?: (path: string) => void) {
  const [wallpapers, setWallpapers] = useState<CreatorWallpaper[]>([]);
  const [selected, setSelected] = useState<CreatorWallpaper | null>(null);
  const [showCreate, setShowCreate] = useState(false);
  const [loading, setLoading] = useState(false);
  const [centerTab, setCenterTab] = useState<"visual" | "preview" | "code">("visual");
  const [previewRestartSignal, setPreviewRestartSignal] = useState(0);
  const [selectedLayerId, setSelectedLayerId] = useState<string | null>(null);
  const [showAddLayer, setShowAddLayer] = useState(false);
  const [previewAspect, setPreviewAspect] = useState<AspectRatioValue>("16 / 9");
  const [leftWidth, setLeftWidth] = useState(224);
  const [rightWidth, setRightWidth] = useState(280);

  const clampLeft  = (w: number) => Math.max(140, Math.min(400, w));
  const clampRight = (w: number) => Math.max(200, Math.min(520, w));

  const isScene = selected?.manifest.type === "scene";
  const selectedLayer =
    isScene && selectedLayerId
      ? (selected!.manifest.layers ?? []).find((l) => l.id === selectedLayerId) ?? null
      : null;

  // Stable refs for use in callbacks with empty deps
  const isSceneRef = useRef(isScene);
  isSceneRef.current = isScene;
  const selectedLayerIdRef = useRef(selectedLayerId);
  selectedLayerIdRef.current = selectedLayerId;
  const selectedRef = useRef(selected);
  selectedRef.current = selected;

  // Undo/redo stacks (refs avoid rerenders on push/pop)
  const undoStackRef = useRef<MuralManifest[]>([]);
  const redoStackRef = useRef<MuralManifest[]>([]);

  // Reset center tab when wallpaper type changes
  useEffect(() => {
    if (isScene) {
      setCenterTab("visual");
    } else {
      setCenterTab(selected?.manifest.type === "video" ? "preview" : "code");
    }
  }, [isScene]); // eslint-disable-line react-hooks/exhaustive-deps

  const loadWallpapers = useCallback(async () => {
    setLoading(true);
    try {
      // Studio is for your own projects: conversions of Workshop wallpapers
      // live on their Library cards (Remix makes an editable copy).
      const list = (await listCreatorWallpapers()).filter((w) => !w.manifest.source);
      setWallpapers(list);
      setSelected((prev) =>
        prev ? (list.find((w) => w.path === prev.path) ?? null) : null
      );
    } catch (err) {
      toast.error(`Failed to load creator wallpapers: ${err}`);
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    if (isActive) loadWallpapers();
  }, [isActive, loadWallpapers]);

  /** Single helper for updating selected manifest — replaces 5 duplicated lambdas. */
  const updateManifest = useCallback((updated: MuralManifest) => {
    setSelected((prev) => prev ? { ...prev, manifest: updated } : prev);
  }, []);

  /** Snapshot the current manifest onto the undo stack. Call before any mutation. */
  const pushUndo = useCallback(() => {
    const m = selectedRef.current?.manifest;
    if (!m) return;
    undoStackRef.current = [...undoStackRef.current.slice(-49), m];
    redoStackRef.current = [];
  }, []);

  const handleUndo = useCallback(async () => {
    const sel = selectedRef.current;
    if (!sel || undoStackRef.current.length === 0) return;
    const stack = [...undoStackRef.current];
    const popped = stack.pop()!;
    undoStackRef.current = stack;
    redoStackRef.current = [...redoStackRef.current, sel.manifest];
    try {
      await saveCreatorManifest(sel.path, popped);
      setSelected((prev) => prev ? { ...prev, manifest: popped } : prev);
      setPreviewRestartSignal((s) => s + 1);
    } catch (err) {
      toast.error(`Undo failed: ${err}`);
    }
  }, []); // eslint-disable-line react-hooks/exhaustive-deps

  const handleRedo = useCallback(async () => {
    const sel = selectedRef.current;
    if (!sel || redoStackRef.current.length === 0) return;
    const stack = [...redoStackRef.current];
    const popped = stack.pop()!;
    redoStackRef.current = stack;
    undoStackRef.current = [...undoStackRef.current, sel.manifest];
    try {
      await saveCreatorManifest(sel.path, popped);
      setSelected((prev) => prev ? { ...prev, manifest: popped } : prev);
      setPreviewRestartSignal((s) => s + 1);
    } catch (err) {
      toast.error(`Redo failed: ${err}`);
    }
  }, []); // eslint-disable-line react-hooks/exhaustive-deps

  function selectWallpaper(w: CreatorWallpaper) {
    setSelected(w);
    setSelectedLayerId(w.manifest.type === "scene" ? topLayerId(w.manifest) : null);
  }

  const handleCreated = (wallpaper: CreatorWallpaper) => {
    setWallpapers((prev) => [...prev, wallpaper]);
    selectWallpaper(wallpaper);
  };

  // ── Wallpaper-level handlers ──────────────────────────────────────────────

  const handleDelete = async (wallpaper: CreatorWallpaper) => {
    try {
      await deleteCreatorWallpaper(wallpaper.path);
      setWallpapers((prev) => prev.filter((w) => w.path !== wallpaper.path));
      if (selected?.path === wallpaper.path) {
        setSelected(null);
        setSelectedLayerId(null);
      }
      toast.success(`Deleted "${wallpaper.manifest.title}"`);
    } catch (err) {
      toast.error(`Failed to delete: ${err}`);
    }
  };

  // Publish a project to the Mural Store under its author name and this
  // install's author id (made once, kept in localStorage).
  const handlePublish = async (wallpaper: CreatorWallpaper) => {
    const author = wallpaper.manifest.author.trim();
    if (!author) {
      toast.error("Set an author in the project's details before publishing");
      return;
    }
    let authorId = localStorage.getItem("mural.store.authorId");
    if (!authorId) {
      authorId = crypto.randomUUID();
      localStorage.setItem("mural.store.authorId", authorId);
    }
    toast.info(`Publishing "${wallpaper.manifest.title}"...`);
    try {
      const id = await publishToStore(wallpaper.path, author, authorId);
      toast.success(`Published "${wallpaper.manifest.title}" to the Mural Store (${id})`);
    } catch (err) {
      toast.error(`Publish failed: ${err}`);
    }
  };

  const handlePlay = (wallpaper: CreatorWallpaper) => {
    onPlayWallpaper?.(wallpaper.path);
  };

  // ── Scene layer handlers ──────────────────────────────────────────────────

  const handleAddLayer = async (
    name: string,
    layerType: LayerType,
    id: string,
    color?: string,
    preset?: LayerPresetOptions
  ) => {
    pushUndo();
    const sel = selectedRef.current;
    if (!sel) return;
    try {
      let updatedManifest = await addSceneLayer(sel.path, id, name, layerType);

      if (preset && layerType === "shader") {
        const src = `${id}.glsl`;
        await writeCreatorFile(sel.path, src, preset.glsl);
        const updatedLayers = (updatedManifest.layers ?? []).map((l) =>
          l.id === id ? {
            ...l,
            blend_mode: preset.blendMode,
            opacity: preset.opacity,
            ...(preset.properties && Object.keys(preset.properties).length > 0
              ? { properties: { ...l.properties, ...preset.properties } }
              : {}),
          } : l
        );
        const withPreset = { ...updatedManifest, layers: updatedLayers };
        await saveCreatorManifest(sel.path, withPreset);
        updatedManifest = withPreset;
      }

      if (layerType === "text") {
        const updatedLayers = (updatedManifest.layers ?? []).map((l) =>
          l.id === id ? { ...l, text_config: l.text_config ?? DEFAULT_TEXT_CONFIG } : l
        );
        const withText = { ...updatedManifest, layers: updatedLayers };
        await saveCreatorManifest(sel.path, withText);
        updatedManifest = withText;
      }

      if (layerType === "color" && color) {
        const updatedLayers = (updatedManifest.layers ?? []).map((l) =>
          l.id === id ? { ...l, color } : l
        );
        const withColor = { ...updatedManifest, layers: updatedLayers };
        await saveCreatorManifest(sel.path, withColor);
        updatedManifest = withColor;
      }

      setSelected((prev) => prev ? { ...prev, manifest: updatedManifest } : prev);
      setSelectedLayerId(id);
      setPreviewRestartSignal((s) => s + 1);
    } catch (err) {
      toast.error(`Failed to add layer: ${err}`);
    }
  };

  const handleDeleteLayer = useCallback(async (layerId: string) => {
    pushUndo();
    const sel = selectedRef.current;
    if (!sel) return;
    try {
      const updatedManifest = await removeSceneLayer(sel.path, layerId);
      setSelected((prev) => prev ? { ...prev, manifest: updatedManifest } : prev);
      setSelectedLayerId((prev) =>
        prev === layerId ? topLayerId(updatedManifest) : prev
      );
      setPreviewRestartSignal((s) => s + 1);
    } catch (err) {
      toast.error(`Failed to remove layer: ${err}`);
    }
  }, []); // eslint-disable-line react-hooks/exhaustive-deps

  const handleLayerRename = async (id: string, newName: string) => {
    pushUndo();
    const sel = selectedRef.current;
    if (!sel) return;
    const updatedLayers = (sel.manifest.layers ?? []).map((l) =>
      l.id === id ? { ...l, name: newName } : l
    );
    const updatedManifest = { ...sel.manifest, layers: updatedLayers };
    try {
      await saveCreatorManifest(sel.path, updatedManifest);
      setSelected((prev) => prev ? { ...prev, manifest: updatedManifest } : prev);
    } catch (err) {
      toast.error(`Failed to rename layer: ${err}`);
    }
  };

  const handleLayerVisibility = async (id: string, visible: boolean) => {
    pushUndo();
    const sel = selectedRef.current;
    if (!sel) return;
    const updatedLayers = (sel.manifest.layers ?? []).map((l) =>
      l.id === id ? { ...l, visible } : l
    );
    const updatedManifest = { ...sel.manifest, layers: updatedLayers };
    try {
      await saveCreatorManifest(sel.path, updatedManifest);
      setSelected((prev) => prev ? { ...prev, manifest: updatedManifest } : prev);
      setPreviewRestartSignal((s) => s + 1);
    } catch (err) {
      toast.error(`Failed to update layer: ${err}`);
    }
  };

  /** Merged move handler replaces separate handleLayerMoveUp / handleLayerMoveDown. */
  const handleLayerMove = async (id: string, direction: "up" | "down") => {
    pushUndo();
    const sel = selectedRef.current;
    if (!sel) return;
    const layers = sel.manifest.layers ?? [];
    const idx = layers.findIndex((l) => l.id === id);
    const targetIdx = direction === "up" ? idx + 1 : idx - 1;
    if (targetIdx < 0 || targetIdx >= layers.length) return;
    const reordered = [...layers];
    [reordered[idx], reordered[targetIdx]] = [reordered[targetIdx], reordered[idx]];
    try {
      const updatedManifest = await reorderSceneLayers(
        sel.path,
        reordered.map((l) => l.id)
      );
      setSelected((prev) => prev ? { ...prev, manifest: updatedManifest } : prev);
      setPreviewRestartSignal((s) => s + 1);
    } catch (err) {
      toast.error(`Failed to reorder layers: ${err}`);
    }
  };

  // ── Visual editor transform handlers ─────────────────────────────────────

  const handleVisualTransformChange = useCallback((layerId: string, transform: LayerTransform) => {
    setSelected((prev) => {
      if (!prev) return prev;
      const layers = (prev.manifest.layers ?? []).map((l) =>
        l.id === layerId ? { ...l, transform } : l
      );
      return { ...prev, manifest: { ...prev.manifest, layers } };
    });
  }, []);

  const handleVisualTransformCommit = useCallback(async (layerId: string, transform: LayerTransform) => {
    pushUndo();
    const sel = selectedRef.current;
    if (!sel) return;
    const updatedLayers = (sel.manifest.layers ?? []).map((l) =>
      l.id === layerId ? { ...l, transform } : l
    );
    const updatedManifest = { ...sel.manifest, layers: updatedLayers };
    try {
      await saveCreatorManifest(sel.path, updatedManifest);
      setSelected((prev) => prev ? { ...prev, manifest: updatedManifest } : prev);
      setPreviewRestartSignal((s) => s + 1);
    } catch (err) {
      toast.error(`Failed to save transform: ${err}`);
    }
  }, []); // eslint-disable-line react-hooks/exhaustive-deps

  // Keyboard shortcuts: Ctrl+Z undo, Ctrl+Shift+Z redo, Delete layer
  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement;
      const inInput =
        target.tagName === "INPUT" ||
        target.tagName === "TEXTAREA" ||
        target.isContentEditable;

      if ((e.ctrlKey || e.metaKey) && e.key === "z") {
        if (inInput) return;
        e.preventDefault();
        if (e.shiftKey) handleRedo();
        else handleUndo();
        return;
      }

      if (e.key !== "Delete") return;
      if (!isSceneRef.current || !selectedLayerIdRef.current) return;
      if (inInput) return;
      e.preventDefault();
      handleDeleteLayer(selectedLayerIdRef.current);
    };
    document.addEventListener("keydown", handler);
    return () => document.removeEventListener("keydown", handler);
  }, [handleDeleteLayer, handleUndo, handleRedo]);

  const handleToggleGroupCollapse = async (groupId: string) => {
    const sel = selectedRef.current;
    if (!sel) return;
    const groups = (sel.manifest.groups ?? []).map((g) =>
      g.id === groupId ? { ...g, collapsed: !g.collapsed } : g
    );
    const updatedManifest = { ...sel.manifest, groups };
    try {
      await saveCreatorManifest(sel.path, updatedManifest);
      setSelected((prev) => prev ? { ...prev, manifest: updatedManifest } : prev);
    } catch (err) {
      toast.error(`Failed to update group: ${err}`);
    }
  };

  const handleToggleGroupVisibility = async (groupId: string) => {
    const sel = selectedRef.current;
    if (!sel) return;
    const group = (sel.manifest.groups ?? []).find((g) => g.id === groupId);
    if (!group) return;
    const layerIds = new Set(group.layers);
    const layers = sel.manifest.layers ?? [];
    const allVisible = layers.filter((l) => layerIds.has(l.id)).every((l) => l.visible);
    const updatedLayers = layers.map((l) =>
      layerIds.has(l.id) ? { ...l, visible: !allVisible } : l
    );
    const updatedManifest = { ...sel.manifest, layers: updatedLayers };
    try {
      await saveCreatorManifest(sel.path, updatedManifest);
      setSelected((prev) => prev ? { ...prev, manifest: updatedManifest } : prev);
      setPreviewRestartSignal((s) => s + 1);
    } catch (err) {
      toast.error(`Failed to update group visibility: ${err}`);
    }
  };

  return {
    // State
    wallpapers, selected, showCreate, setShowCreate, loading,
    centerTab, setCenterTab, previewRestartSignal, setPreviewRestartSignal,
    selectedLayerId, setSelectedLayerId, showAddLayer, setShowAddLayer,
    previewAspect, setPreviewAspect, leftWidth, setLeftWidth, rightWidth, setRightWidth,
    // Derived
    isScene, selectedLayer,
    // Helpers
    clampLeft, clampRight, updateManifest,
    // Handlers
    selectWallpaper, handleCreated, handleDelete, handlePlay, handlePublish,
    handleAddLayer, handleDeleteLayer, handleLayerRename, handleLayerVisibility,
    handleLayerMove, handleVisualTransformChange, handleVisualTransformCommit,
    handleToggleGroupCollapse, handleToggleGroupVisibility,
    loadWallpapers, pushUndo,
  };
}
