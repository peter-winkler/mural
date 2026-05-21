import { useState, useRef, useEffect } from "react";
import { Eye, EyeOff, ChevronUp, ChevronDown, ChevronRight, Plus, FileCode, Film, ImageIcon, Palette, Type, Sparkles, Trash2, Search, Layers } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { cn } from "@/lib/utils";
import { type LayerDef, type LayerType, type LayerGroup } from "@/types/mural";

// ── Helpers ────────────────────────────────────────────────────────────────

function layerTypeIcon(type: LayerType) {
  switch (type) {
    case "shader":   return <FileCode className="size-3.5 shrink-0 text-accent" />;
    case "video":    return <Film className="size-3.5 shrink-0 text-blue-400" />;
    case "image":    return <ImageIcon className="size-3.5 shrink-0 text-green-400" />;
    case "color":    return <Palette className="size-3.5 shrink-0 text-purple-400" />;
    case "text":     return <Type className="size-3.5 shrink-0 text-orange-400" />;
    case "particle": return <Sparkles className="size-3.5 shrink-0 text-yellow-400" />;
  }
}

// ── InlineRenameInput ──────────────────────────────────────────────────────

function InlineRenameInput({
  initialValue,
  onCommit,
  onCancel,
}: {
  initialValue: string;
  onCommit: (value: string) => void;
  onCancel: () => void;
}) {
  const [value, setValue] = useState(initialValue);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    inputRef.current?.select();
  }, []);

  return (
    <input
      ref={inputRef}
      className="flex-1 min-w-0 rounded bg-background border border-accent px-1 py-0 text-xs text-foreground outline-none"
      value={value}
      onChange={(e) => setValue(e.target.value)}
      onKeyDown={(e) => {
        if (e.key === "Enter") { e.stopPropagation(); onCommit(value.trim() || initialValue); }
        if (e.key === "Escape") { e.stopPropagation(); onCancel(); }
      }}
      onBlur={() => onCommit(value.trim() || initialValue)}
      onClick={(e) => e.stopPropagation()}
    />
  );
}

// ── LayerStack ─────────────────────────────────────────────────────────────

interface LayerStackProps {
  layers: LayerDef[];
  groups?: LayerGroup[];
  selectedId: string | null;
  onSelect: (id: string) => void;
  /** `visible` is the new desired value. */
  onVisibilityToggle: (id: string, visible: boolean) => void;
  /** Move the layer one step toward the top of the stack (higher render order). */
  onMoveUp: (id: string) => void;
  /** Move the layer one step toward the bottom of the stack (lower render order). */
  onMoveDown: (id: string) => void;
  onAddLayer: () => void;
  onRename: (id: string, newName: string) => void;
  onDelete: (id: string) => void;
  onToggleGroupCollapse?: (groupId: string) => void;
  onToggleGroupVisibility?: (groupId: string) => void;
}

export function LayerStack({
  layers,
  groups,
  selectedId,
  onSelect,
  onVisibilityToggle,
  onMoveUp,
  onMoveDown,
  onAddLayer,
  onRename,
  onDelete,
  onToggleGroupCollapse,
  onToggleGroupVisibility,
}: LayerStackProps) {
  const [editingId, setEditingId] = useState<string | null>(null);
  const [filter, setFilter] = useState("");

  // Build a set of layer IDs that belong to any group
  const groupedLayerIds = new Set(groups?.flatMap((g) => g.layers) ?? []);

  // UI shows top-of-stack first → display in reverse order
  const reversed = [...layers].reverse();
  const f = filter.toLowerCase();
  const displayed = f
    ? reversed.filter((l) => l.name.toLowerCase().includes(f) || l.id.includes(f))
    : reversed;

  const commitRename = (id: string, newName: string) => {
    setEditingId(null);
    if (newName !== layers.find((l) => l.id === id)?.name) {
      onRename(id, newName);
    }
  };

  return (
    <div className="flex flex-col flex-1 min-h-0 overflow-hidden">
      {/* Header */}
      <div className="flex items-center justify-between border-b border-border px-3 py-1.5 shrink-0">
        <div className="flex items-center gap-1.5">
          <span className="text-xs font-medium uppercase tracking-wide text-foreground-muted">
            Layers
          </span>
          {filter && (
            <span className="text-xs text-foreground-muted font-mono">
              {displayed.length}/{layers.length}
            </span>
          )}
        </div>
        <Button
          variant="ghost"
          size="icon"
          className="size-6"
          onClick={onAddLayer}
          title="Add layer"
        >
          <Plus className="size-3.5" />
        </Button>
      </div>

      {/* Search filter */}
      <div className="px-2 py-1.5 shrink-0 border-b border-border">
        <div className="flex items-center gap-1.5 rounded border border-border bg-background px-2 h-6">
          <Search className="size-3 text-foreground-muted shrink-0" />
          <input
            type="text"
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
            onKeyDown={(e) => e.key === "Escape" && setFilter("")}
            placeholder="Filter layers…"
            className="flex-1 bg-transparent text-xs outline-none text-foreground placeholder:text-foreground-muted"
          />
        </div>
      </div>

      {/* Layer list */}
      <div className="flex-1 overflow-y-auto p-1 space-y-0.5">
        {displayed.length === 0 ? (
          <div className="flex items-center justify-center py-6">
            <p className="text-xs text-foreground-muted">
              {filter ? "No matches." : (
                <>
                  No layers.{" "}
                  <button className="text-accent hover:underline" onClick={onAddLayer}>
                    Add one
                  </button>
                  .
                </>
              )}
            </p>
          </div>
        ) : (() => {
          // Build rendered items: groups (with their layers) then ungrouped layers.
          // Groups render their layers in top-of-stack order (reverse of group.layers).
          const items: React.ReactNode[] = [];

          // Render a single layer row
          function LayerRow({ layer, indented }: { layer: LayerDef; indented?: boolean }) {
            const originalIdx = layers.findIndex((l) => l.id === layer.id);
            const isSelected = layer.id === selectedId;
            const isEditing  = layer.id === editingId;
            return (
              <div
                key={layer.id}
                className={cn(
                  "group flex items-center gap-1.5 rounded px-1.5 py-1 cursor-pointer transition-colors",
                  indented && "pl-4",
                  isSelected ? "bg-accent/15" : "hover:bg-surface-hover"
                )}
                onClick={() => !isEditing && onSelect(layer.id)}
              >
                <button
                  className="shrink-0 text-foreground-muted hover:text-foreground"
                  onClick={(e) => { e.stopPropagation(); onVisibilityToggle(layer.id, !layer.visible); }}
                  title={layer.visible ? "Hide layer" : "Show layer"}
                >
                  {layer.visible ? <Eye className="size-3.5" /> : <EyeOff className="size-3.5 opacity-40" />}
                </button>
                {layerTypeIcon(layer.type)}
                {isEditing ? (
                  <InlineRenameInput
                    initialValue={layer.name}
                    onCommit={(v) => commitRename(layer.id, v)}
                    onCancel={() => setEditingId(null)}
                  />
                ) : (
                  <span
                    className={cn(
                      "flex-1 truncate text-xs",
                      isSelected ? "text-accent" : "text-foreground-secondary",
                      !layer.visible && "opacity-50"
                    )}
                    onDoubleClick={(e) => { e.stopPropagation(); setEditingId(layer.id); }}
                    title="Double-click to rename"
                  >
                    {layer.name}
                  </span>
                )}
                {!isEditing && (
                  <div className="flex gap-0 opacity-0 group-hover:opacity-100" onClick={(e) => e.stopPropagation()}>
                    <Button variant="ghost" size="icon" className="size-5" disabled={originalIdx === layers.length - 1} onClick={() => onMoveUp(layer.id)} title="Move up">
                      <ChevronUp className="size-3" />
                    </Button>
                    <Button variant="ghost" size="icon" className="size-5" disabled={originalIdx === 0} onClick={() => onMoveDown(layer.id)} title="Move down">
                      <ChevronDown className="size-3" />
                    </Button>
                    <DropdownMenu>
                      <DropdownMenuTrigger asChild>
                        <Button variant="ghost" size="icon" className="size-5">
                          <span className="text-[10px] leading-none">···</span>
                        </Button>
                      </DropdownMenuTrigger>
                      <DropdownMenuContent align="end">
                        <DropdownMenuItem className="text-destructive focus:text-destructive" onClick={() => onDelete(layer.id)}>
                          <Trash2 className="mr-2 size-3.5" />Delete Layer
                        </DropdownMenuItem>
                      </DropdownMenuContent>
                    </DropdownMenu>
                  </div>
                )}
              </div>
            );
          }

          // Groups (rendered top-first = reversed order within group.layers)
          if (groups && groups.length > 0 && !filter) {
            for (const group of [...groups].reverse()) {
              const groupLayerObjs = group.layers
                .map((lid) => layers.find((l) => l.id === lid))
                .filter(Boolean) as LayerDef[];
              const allVisible = groupLayerObjs.every((l) => l.visible);
              items.push(
                <div key={`group-${group.id}`} className="space-y-0.5">
                  {/* Group header */}
                  <div className="flex items-center gap-1.5 rounded px-1.5 py-1 bg-surface-hover/40 border-b border-border/30">
                    <button
                      className="shrink-0 text-foreground-muted hover:text-foreground"
                      onClick={() => onToggleGroupVisibility?.(group.id)}
                      title={allVisible ? "Hide group" : "Show group"}
                    >
                      {allVisible ? <Eye className="size-3.5" /> : <EyeOff className="size-3.5 opacity-40" />}
                    </button>
                    <Layers className="size-3.5 shrink-0 text-foreground-muted" />
                    <span className="flex-1 truncate text-xs text-foreground-muted font-medium">{group.name}</span>
                    <span className="text-[10px] text-foreground-muted/60 font-mono mr-1">{group.layers.length}</span>
                    <button
                      className="shrink-0 text-foreground-muted hover:text-foreground"
                      onClick={() => onToggleGroupCollapse?.(group.id)}
                      title={group.collapsed ? "Expand group" : "Collapse group"}
                    >
                      {group.collapsed
                        ? <ChevronRight className="size-3.5" />
                        : <ChevronDown className="size-3.5" />
                      }
                    </button>
                  </div>
                  {/* Group layers */}
                  {!group.collapsed && [...groupLayerObjs].reverse().map((layer) => (
                    <LayerRow key={layer.id} layer={layer} indented />
                  ))}
                </div>
              );
            }
          }

          // Ungrouped layers (or all layers when no groups / filter active)
          const ungrouped = filter
            ? displayed
            : displayed.filter((l) => !groupedLayerIds.has(l.id));
          for (const layer of ungrouped) {
            items.push(<LayerRow key={layer.id} layer={layer} />);
          }

          return items;
        })()}
      </div>
    </div>
  );
}
