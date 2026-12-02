import { useState } from "react";
import { Plus, Palette, Search } from "lucide-react";
import { Button } from "@/components/ui/button";
import { type CreatorWallpaper, type LayerDef } from "@/types/tauri";
import { type LayerGroup } from "@/types/mural";
import { WallpaperListItem } from "./wallpaper-list-item";
import { LayerStack } from "./layer-stack";

interface ProjectSidebarProps {
  wallpapers: CreatorWallpaper[];
  selected: CreatorWallpaper | null;
  loading: boolean;
  width: number;
  isScene: boolean;
  selectedLayerId: string | null;
  layers: LayerDef[];
  groups?: LayerGroup[];
  onNewWallpaper: () => void;
  onSelect: (w: CreatorWallpaper) => void;
  onDelete: (w: CreatorWallpaper) => void;
  onPlay: (w: CreatorWallpaper) => void;
  onPublish?: (w: CreatorWallpaper) => void;
  onLayerSelect: (id: string) => void;
  onLayerVisibility: (id: string, visible: boolean) => void;
  onLayerMoveUp: (id: string) => void;
  onLayerMoveDown: (id: string) => void;
  onAddLayer: () => void;
  onLayerRename: (id: string, newName: string) => void;
  onLayerDelete: (id: string) => void;
  onToggleGroupCollapse?: (groupId: string) => void;
  onToggleGroupVisibility?: (groupId: string) => void;
}

export function ProjectSidebar({
  wallpapers,
  selected,
  loading,
  width,
  isScene,
  selectedLayerId,
  layers,
  groups,
  onNewWallpaper,
  onSelect,
  onDelete,
  onPlay,
  onPublish,
  onLayerSelect,
  onLayerVisibility,
  onLayerMoveUp,
  onLayerMoveDown,
  onAddLayer,
  onLayerRename,
  onLayerDelete,
  onToggleGroupCollapse,
  onToggleGroupVisibility,
}: ProjectSidebarProps) {
  const [filter, setFilter] = useState("");
  const filteredWallpapers = filter
    ? wallpapers.filter((w) =>
        w.manifest.title.toLowerCase().includes(filter.toLowerCase())
      )
    : wallpapers;

  return (
    <aside
      className="flex shrink-0 flex-col border-r border-border bg-surface overflow-hidden"
      style={{ width }}
    >
      {/* Projects header */}
      <div className="flex items-center justify-between border-b border-border px-3 py-2 shrink-0">
        <span className="text-xs font-medium uppercase tracking-wide text-foreground-muted">
          Projects
        </span>
        <Button
          variant="ghost"
          size="icon"
          className="size-6"
          onClick={onNewWallpaper}
          title="New wallpaper"
        >
          <Plus className="size-4" />
        </Button>
      </div>

      {/* Search filter */}
      <div className="px-2 py-1.5 shrink-0 border-b border-border">
        <div className="flex items-center gap-1.5 rounded border border-border bg-background px-2 h-7">
          <Search className="size-3 text-foreground-muted shrink-0" />
          <input
            type="text"
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
            onKeyDown={(e) => e.key === "Escape" && setFilter("")}
            placeholder="Filter projects…"
            className="flex-1 bg-transparent text-xs outline-none text-foreground placeholder:text-foreground-muted"
          />
        </div>
      </div>

      {/* Project list */}
      <div
        className="overflow-y-auto p-1.5 space-y-0.5"
        style={isScene && selected ? { flex: "0 0 auto", maxHeight: "40%" } : { flex: "1 1 auto" }}
      >
        {loading ? (
          <div className="flex items-center justify-center py-8">
            <div className="size-5 animate-spin rounded-full border-2 border-border border-t-accent" />
          </div>
        ) : filteredWallpapers.length === 0 ? (
          filter ? (
            <div className="flex items-center justify-center py-8 px-3">
              <p className="text-xs text-foreground-muted text-center">No matches.</p>
            </div>
          ) : (
            <div className="flex flex-col items-center gap-2 py-8 text-center px-3">
              <Palette className="size-8 text-foreground-muted/40" />
              <p className="text-xs text-foreground-muted">
                No wallpapers yet.
                <br />
                Click{" "}
                <button className="text-accent hover:underline" onClick={onNewWallpaper}>
                  + New
                </button>{" "}
                to create one.
              </p>
            </div>
          )
        ) : (
          filteredWallpapers.map((w) => (
            <WallpaperListItem
              key={w.path}
              wallpaper={w}
              isSelected={selected?.path === w.path}
              onSelect={() => onSelect(w)}
              onDelete={() => onDelete(w)}
              onPlay={() => onPlay(w)}
              onPublish={onPublish ? () => onPublish(w) : undefined}
            />
          ))
        )}
      </div>

      {/* Layer stack — scene wallpapers only */}
      {isScene && selected && (
        <>
          <div className="border-t border-border shrink-0" />
          <div className="flex flex-col flex-1 min-h-0 overflow-hidden">
            <LayerStack
              layers={layers}
              groups={groups}
              selectedId={selectedLayerId}
              onSelect={onLayerSelect}
              onVisibilityToggle={onLayerVisibility}
              onMoveUp={onLayerMoveUp}
              onMoveDown={onLayerMoveDown}
              onAddLayer={onAddLayer}
              onRename={onLayerRename}
              onDelete={onLayerDelete}
              onToggleGroupCollapse={onToggleGroupCollapse}
              onToggleGroupVisibility={onToggleGroupVisibility}
            />
          </div>
        </>
      )}
    </aside>
  );
}
