import { memo, useState, useEffect } from "react";
import { Button } from "@/components/ui/button";
import { Code2, Plus } from "lucide-react";
import { useCreatorState } from "@/hooks/useCreatorState";
import { ResizeHandle } from "./resize-handle";
import { CreateDialog } from "./create-dialog";
import { ProjectSidebar } from "./project-sidebar";
import { CenterPanel } from "./center-panel";
import { InspectorPanel, type RightTab } from "./inspector-panel";
import { AddLayerDialog } from "./add-layer-dialog";

// ── CreatorView ─────────────────────────────────────────────────────────────

interface CreatorViewProps {
  isActive: boolean;
  onPlayWallpaper?: (path: string) => void;
  /** A project to open (Edit / Remix in Studio from the Library). */
  openPath?: string | null;
  onOpened?: () => void;
}

export const CreatorView = memo(function CreatorView({ isActive, onPlayWallpaper, openPath, onOpened }: CreatorViewProps) {
  const {
    wallpapers, selected, showCreate, setShowCreate, loading,
    centerTab, setCenterTab, previewRestartSignal, setPreviewRestartSignal,
    selectedLayerId, setSelectedLayerId, showAddLayer, setShowAddLayer,
    previewAspect, setPreviewAspect, leftWidth, setLeftWidth, rightWidth, setRightWidth,
    isScene, selectedLayer,
    clampLeft, clampRight, updateManifest,
    selectWallpaper, handleCreated, handleDelete, handlePlay, handlePublish,
    handleAddLayer, handleDeleteLayer, handleLayerRename, handleLayerVisibility,
    handleLayerMove, handleVisualTransformChange, handleVisualTransformCommit,
    handleToggleGroupCollapse, handleToggleGroupVisibility,
    pushUndo,
  } = useCreatorState(isActive, onPlayWallpaper, openPath, onOpened);

  const [rightTab, setRightTab] = useState<RightTab>("inspector");

  // Reset to inspector when switching wallpapers/types
  useEffect(() => {
    setRightTab("inspector");
  }, [isScene]);

  return (
    <div className="flex h-full overflow-hidden">
      {/* Left sidebar: project list + optional layer stack */}
      <ProjectSidebar
        wallpapers={wallpapers}
        selected={selected}
        loading={loading}
        width={leftWidth}
        isScene={isScene}
        selectedLayerId={selectedLayerId}
        layers={selected?.manifest.layers ?? []}
        groups={selected?.manifest.groups}
        onNewWallpaper={() => setShowCreate(true)}
        onSelect={selectWallpaper}
        onDelete={handleDelete}
        onPlay={handlePlay}
        onPublish={handlePublish}
        onLayerSelect={setSelectedLayerId}
        onLayerVisibility={handleLayerVisibility}
        onLayerMoveUp={(id) => handleLayerMove(id, "up")}
        onLayerMoveDown={(id) => handleLayerMove(id, "down")}
        onAddLayer={() => setShowAddLayer(true)}
        onLayerRename={handleLayerRename}
        onLayerDelete={handleDeleteLayer}
        onToggleGroupCollapse={handleToggleGroupCollapse}
        onToggleGroupVisibility={handleToggleGroupVisibility}
      />

      <ResizeHandle onDelta={(d) => setLeftWidth((w) => clampLeft(w + d))} />

      {/* Main area */}
      <main className="flex flex-1 overflow-hidden">
        {selected ? (
          <>
            <CenterPanel
              wallpaper={selected}
              isActive={isActive}
              isScene={isScene}
              selectedLayer={selectedLayer}
              centerTab={centerTab}
              setCenterTab={setCenterTab}
              previewRestartSignal={previewRestartSignal}
              previewAspect={previewAspect}
              setPreviewAspect={setPreviewAspect}
              selectedLayerId={selectedLayerId}
              onLayerSelect={(id) => {
                setSelectedLayerId(id);
                setRightTab("inspector");
              }}
              onTransformChange={handleVisualTransformChange}
              onTransformCommit={handleVisualTransformCommit}
              onManifestUpdated={updateManifest}
              onSaved={() => setPreviewRestartSignal((s) => s + 1)}
            />

            <ResizeHandle onDelta={(d) => setRightWidth((w) => clampRight(w - d))} />

            <InspectorPanel
              width={rightWidth}
              selected={selected}
              isScene={isScene}
              selectedLayer={selectedLayer}
              rightTab={rightTab}
              setRightTab={setRightTab}
              allLayers={selected.manifest.layers ?? []}
              onManifestUpdated={updateManifest}
              onDeleteLayer={selectedLayer ? () => handleDeleteLayer(selectedLayer.id) : undefined}
              onParamsChanged={() => setPreviewRestartSignal((s) => s + 1)}
              refreshSignal={previewRestartSignal}
              onBeforeSave={pushUndo}
            />
          </>
        ) : (
          <div className="flex flex-1 flex-col items-center justify-center gap-4 text-center">
            <Code2 className="size-12 text-foreground-muted/30" />
            <div>
              <p className="text-sm font-medium text-foreground-secondary">
                No wallpaper selected
              </p>
              <p className="text-xs text-foreground-muted mt-1">
                Select a wallpaper from the list or create a new one.
              </p>
            </div>
            <Button onClick={() => setShowCreate(true)}>
              <Plus className="mr-2 size-4" />
              New Wallpaper
            </Button>
          </div>
        )}
      </main>

      <CreateDialog
        open={showCreate}
        onClose={() => setShowCreate(false)}
        onCreated={handleCreated}
      />

      {isScene && selected && (
        <AddLayerDialog
          open={showAddLayer}
          existingIds={(selected.manifest.layers ?? []).map((l) => l.id)}
          onClose={() => setShowAddLayer(false)}
          onAdd={handleAddLayer}
        />
      )}
    </div>
  );
});
