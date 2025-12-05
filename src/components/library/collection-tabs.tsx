import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Folder, LayoutGrid } from "lucide-react";
import type { Collection } from "@/types/tauri";

interface CollectionTabsProps {
  collections: Collection[];
  selectedCollection: number | null;
  onSelectCollection: (id: number | null) => void;
  className?: string;
}

export function CollectionTabs({
  collections,
  selectedCollection,
  onSelectCollection,
  className,
}: CollectionTabsProps) {
  return (
    <div className={cn("flex items-center gap-1 overflow-x-auto pb-1", className)}>
      {/* All Wallpapers */}
      <Button
        variant="ghost"
        size="sm"
        className={cn(
          "shrink-0 gap-2 px-3",
          selectedCollection === null && "bg-accent/20 text-accent"
        )}
        onClick={() => onSelectCollection(null)}
      >
        <LayoutGrid className="size-4" />
        All Wallpapers
      </Button>

      {/* Divider */}
      {collections.length > 0 && (
        <div className="h-6 w-px bg-border mx-1 shrink-0" />
      )}

      {/* Collection Tabs */}
      {collections.map((collection) => (
        <Button
          key={collection.id}
          variant="ghost"
          size="sm"
          className={cn(
            "shrink-0 gap-2 px-3",
            selectedCollection === collection.id && "bg-accent/20 text-accent"
          )}
          onClick={() => onSelectCollection(collection.id)}
        >
          <Folder className="size-4" />
          {collection.name}
        </Button>
      ))}
    </div>
  );
}
