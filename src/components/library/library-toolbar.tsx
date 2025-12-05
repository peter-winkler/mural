import { useState } from "react";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  Search,
  Heart,
  RefreshCw,
  Plus,
  FolderPlus,
  Library,
  Star,
  Folders,
} from "lucide-react";
import type { LibraryStats } from "@/types/tauri";

interface LibraryToolbarProps {
  searchQuery: string;
  onSearchChange: (query: string) => void;
  showFavoritesOnly: boolean;
  onToggleFavorites: () => void;
  onSync: () => void;
  isSyncing: boolean;
  syncStatus: string;
  stats: LibraryStats | null;
  onCreateCollection: (name: string) => void;
  className?: string;
}

export function LibraryToolbar({
  searchQuery,
  onSearchChange,
  showFavoritesOnly,
  onToggleFavorites,
  onSync,
  isSyncing,
  syncStatus,
  stats,
  onCreateCollection,
  className,
}: LibraryToolbarProps) {
  const [showNewCollectionDialog, setShowNewCollectionDialog] = useState(false);
  const [newCollectionName, setNewCollectionName] = useState("");

  const handleCreateCollection = (e: React.FormEvent) => {
    e.preventDefault();
    if (!newCollectionName.trim()) return;
    onCreateCollection(newCollectionName.trim());
    setNewCollectionName("");
    setShowNewCollectionDialog(false);
  };

  return (
    <div className={cn("space-y-4", className)}>
      {/* Stats Row */}
      {stats && (
        <div className="flex items-center gap-6">
          <div className="flex items-center gap-2">
            <Library className="size-4 text-foreground-muted" />
            <span className="text-2xl font-semibold">{stats.total_wallpapers}</span>
            <span className="text-sm text-foreground-muted">wallpapers</span>
          </div>
          <div className="flex items-center gap-2">
            <Star className="size-4 text-warning" />
            <span className="text-lg font-medium">{stats.total_favorites}</span>
            <span className="text-sm text-foreground-muted">favorites</span>
          </div>
          <div className="flex items-center gap-2">
            <Folders className="size-4 text-foreground-muted" />
            <span className="text-lg font-medium">{stats.total_collections}</span>
            <span className="text-sm text-foreground-muted">collections</span>
          </div>
        </div>
      )}

      {/* Controls Row */}
      <div className="flex items-center gap-4">
        {/* Search */}
        <div className="relative flex-1 max-w-md">
          <Search className="absolute left-3 top-1/2 size-4 -translate-y-1/2 text-foreground-muted" />
          <Input
            type="text"
            placeholder="Search library..."
            value={searchQuery}
            onChange={(e) => onSearchChange(e.target.value)}
            className="pl-9"
          />
        </div>

        {/* Favorites Toggle */}
        <Button
          variant={showFavoritesOnly ? "default" : "outline"}
          size="sm"
          className={cn(
            "gap-2",
            showFavoritesOnly && "bg-accent/20 text-accent hover:bg-accent/30 border-accent"
          )}
          onClick={onToggleFavorites}
        >
          <Heart
            className={cn(
              "size-4",
              showFavoritesOnly && "fill-current"
            )}
          />
          Favorites
        </Button>

        {/* Sync Button */}
        <Button
          variant="outline"
          size="sm"
          className="gap-2"
          onClick={onSync}
          disabled={isSyncing}
        >
          <RefreshCw className={cn("size-4", isSyncing && "animate-spin")} />
          {isSyncing ? "Syncing..." : "Sync Subscriptions"}
        </Button>

        {/* New Collection Button */}
        <Button
          variant="outline"
          size="sm"
          className="gap-2"
          onClick={() => setShowNewCollectionDialog(true)}
        >
          <FolderPlus className="size-4" />
          New Collection
        </Button>
      </div>

      {/* Sync Status */}
      {syncStatus && (
        <div className="flex items-center gap-2 px-3 py-2 rounded-md bg-surface-elevated text-sm">
          <RefreshCw className="size-4 text-accent animate-spin" />
          <span>{syncStatus}</span>
        </div>
      )}

      {/* Create Collection Dialog */}
      <Dialog open={showNewCollectionDialog} onOpenChange={setShowNewCollectionDialog}>
        <DialogContent className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle>Create New Collection</DialogTitle>
          </DialogHeader>
          <form onSubmit={handleCreateCollection} className="space-y-4">
            <Input
              type="text"
              placeholder="Collection name"
              value={newCollectionName}
              onChange={(e) => setNewCollectionName(e.target.value)}
              autoFocus
            />
            <div className="flex justify-end gap-3">
              <Button
                type="button"
                variant="outline"
                onClick={() => setShowNewCollectionDialog(false)}
              >
                Cancel
              </Button>
              <Button type="submit" disabled={!newCollectionName.trim()}>
                <Plus className="size-4 mr-2" />
                Create
              </Button>
            </div>
          </form>
        </DialogContent>
      </Dialog>
    </div>
  );
}
