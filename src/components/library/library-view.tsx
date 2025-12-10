import { useState, useEffect, useCallback, useRef } from "react";
import { LibraryToolbar } from "./library-toolbar";
import { CollectionTabs } from "./collection-tabs";
import { WallpaperGrid, WallpaperDetail, type WallpaperData, type Collection as WallpaperCollection } from "@/components/wallpaper";
import { ServiceInstallDialog, isServicePromptDismissed } from "@/components/dialogs";
import { AlertCircle, Download } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  listLibrary,
  getLibraryStats,
  listCollections,
  createCollection,
  listDownloadedWallpapers,
  getWorkshopDetails,
  addToLibrary,
  getWallpaperPath,
  toggleFavorite,
  deleteFromLibrary,
  addToCollection,
  startWallpaper,
  startPreview,
  refreshLibraryAuthorNames,
  unsubscribeFromWorkshop,
  getWallpaperWarnings,
  getServiceStatus,
  type Wallpaper,
  type Collection,
  type LibraryStats,
  type WallpaperFilter,
  type NewWallpaper,
  type LibrarySortBy,
} from "@/types/tauri";
import { toast } from "sonner";

function libraryWallpaperToWallpaperData(
  wallpaper: Wallpaper
): WallpaperData {
  return {
    id: String(wallpaper.id),
    workshopId: wallpaper.workshop_id,
    title: wallpaper.title,
    author: wallpaper.author || "Unknown",
    previewUrl: wallpaper.preview_path,
    isDownloaded: true,
    isFavorite: wallpaper.is_favorite,
  };
}

interface LibraryViewProps {
  isActive?: boolean;
}

export function LibraryView({ isActive = true }: LibraryViewProps) {
  // Filter state
  const [searchQuery, setSearchQuery] = useState("");
  const [showFavoritesOnly, setShowFavoritesOnly] = useState(false);
  const [selectedCollection, setSelectedCollection] = useState<number | null>(null);
  const [sortBy, setSortBy] = useState<LibrarySortBy>("recently_added");

  // Data state
  const [wallpapers, setWallpapers] = useState<Wallpaper[]>([]);
  const [collections, setCollections] = useState<Collection[]>([]);
  const [stats, setStats] = useState<LibraryStats | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string>("");

  // Sync state
  const [syncing, setSyncing] = useState(false);
  const [syncStatus, setSyncStatus] = useState("");

  // Detail modal state
  const [selectedWallpaper, setSelectedWallpaper] = useState<WallpaperData | null>(null);
  const [detailOpen, setDetailOpen] = useState(false);

  // Service install dialog state
  const [serviceDialogOpen, setServiceDialogOpen] = useState(false);
  const pendingApplyRef = useRef<{ wallpaper: WallpaperData; path: string } | null>(null);

  // Load library data
  const loadLibrary = useCallback(async () => {
    setLoading(true);
    setError("");
    try {
      const filter: WallpaperFilter = {
        query: searchQuery || undefined,
        favorite_only: showFavoritesOnly,
        collection_id: selectedCollection || undefined,
        sort_by: sortBy,
      };
      const items = await listLibrary(filter);
      setWallpapers(items);
    } catch (err) {
      console.error("Failed to load library:", err);
      setError(`Failed to load library: ${err}`);
    } finally {
      setLoading(false);
    }
  }, [searchQuery, showFavoritesOnly, selectedCollection, sortBy]);

  const loadCollections = async () => {
    try {
      const cols = await listCollections();
      setCollections(cols);
    } catch (err) {
      console.error("Failed to load collections:", err);
    }
  };

  const loadStats = async () => {
    try {
      const libraryStats = await getLibraryStats();
      setStats(libraryStats);
    } catch (err) {
      console.error("Failed to load stats:", err);
    }
  };

  // Initial load
  useEffect(() => {
    const initialize = async () => {
      // Refresh author names on first load to fix any Steam IDs
      try {
        const updatedCount = await refreshLibraryAuthorNames();
        if (updatedCount > 0) {
          console.log(`Updated ${updatedCount} author names on initial load`);
        }
      } catch (err) {
        console.error("Failed to refresh author names on load:", err);
      }

      // Load library data
      loadLibrary();
      loadCollections();
      loadStats();
    };

    initialize();
  }, []);

  // Reload when filters change
  useEffect(() => {
    loadLibrary();
  }, [loadLibrary]);

  // Reload when view becomes active (e.g., after unsubscribing from workshop)
  useEffect(() => {
    if (isActive) {
      loadLibrary();
      loadStats();
    }
  }, [isActive]);

  // Handle sync subscriptions
  const handleSync = async () => {
    setSyncing(true);
    setSyncStatus("Scanning Steam Workshop directory...");

    try {
      const workshopIds = await listDownloadedWallpapers();
      setSyncStatus(`Found ${workshopIds.length} subscribed wallpapers...`);

      if (workshopIds.length === 0) {
        setSyncStatus("No subscribed wallpapers found in Steam Workshop directory.");
        toast.info("No subscribed wallpapers found");
        setTimeout(() => setSyncStatus(""), 3000);
        return;
      }

      // Get current library to check for existing wallpapers
      const currentLibrary = await listLibrary({});
      const existingWorkshopIds = new Set(currentLibrary.map((w) => w.workshop_id));

      // Filter out wallpapers that are already in the library
      const newWorkshopIds = workshopIds.filter((id) => !existingWorkshopIds.has(id));

      if (newWorkshopIds.length === 0) {
        setSyncStatus(`All ${workshopIds.length} wallpapers are already in your library!`);
        toast.success("Library is up to date");
        setTimeout(() => setSyncStatus(""), 3000);
        return;
      }

      setSyncStatus(`Found ${newWorkshopIds.length} new wallpapers...`);

      // Fetch details for new workshop items
      const details = await getWorkshopDetails(newWorkshopIds);
      setSyncStatus(`Adding ${details.length} wallpapers to library...`);

      // Add each to library
      let added = 0;
      for (const item of details) {
        let filePath = "";
        try {
          filePath = await getWallpaperPath(item.publishedfileid);
        } catch {
          console.warn(`Could not get path for ${item.publishedfileid}`);
        }

        const newWallpaper: NewWallpaper = {
          workshop_id: item.publishedfileid,
          title: item.title,
          description: item.description || "",
          author: item.creator,
          file_path: filePath,
          preview_path: item.preview_url,
          tags: item.tags?.map((t) => t.tag) || [],
        };

        try {
          await addToLibrary(newWallpaper);
          added++;
        } catch (err) {
          console.error(`Failed to add ${item.title}:`, err);
        }
      }

      setSyncStatus(`Added ${added} wallpapers!`);
      toast.success(`Added ${added} new wallpapers to library`);

      // Refresh author names for all library items (fixes Steam IDs → display names)
      setSyncStatus("Refreshing author names...");
      try {
        const updatedCount = await refreshLibraryAuthorNames();
        console.log(`Updated ${updatedCount} author names`);
      } catch (err) {
        console.error("Failed to refresh author names:", err);
      }

      await loadLibrary();
      await loadStats();

      setTimeout(() => setSyncStatus(""), 3000);
    } catch (err) {
      console.error("Sync failed:", err);
      setSyncStatus(`Sync failed: ${err}`);
      toast.error(`Sync failed: ${err}`);
      setTimeout(() => setSyncStatus(""), 5000);
    } finally {
      setSyncing(false);
    }
  };

  // Handle create collection
  const handleCreateCollection = async (name: string) => {
    try {
      await createCollection(name);
      await loadCollections();
      await loadStats();
      toast.success(`Created collection "${name}"`);
    } catch (err) {
      console.error("Failed to create collection:", err);
      toast.error(`Failed to create collection: ${err}`);
    }
  };

  // Convert to WallpaperData
  const wallpaperData: WallpaperData[] = wallpapers.map(libraryWallpaperToWallpaperData);

  // Convert collections for WallpaperCard
  const wallpaperCollections: WallpaperCollection[] = collections.map((c) => ({
    id: c.id,
    name: c.name,
  }));

  // Actually apply the wallpaper (called after service check)
  const doApplyWallpaper = async (wallpaper: WallpaperData, path: string) => {
    try {
      await startWallpaper(path);
      toast.success(`Applied "${wallpaper.title}"`);

      // Check for compatibility warnings after a short delay
      setTimeout(async () => {
        try {
          const warnings = await getWallpaperWarnings();
          if (warnings.length > 0) {
            const uniqueWarnings = [...new Map(warnings.map(w => [w.message, w])).values()];
            const warningMessages = uniqueWarnings.slice(0, 3).map(w => w.message);
            const moreCount = uniqueWarnings.length - 3;

            toast.warning(
              <div className="space-y-1">
                <div className="font-medium">Compatibility Issues</div>
                <div className="text-sm opacity-90">
                  {warningMessages.map((msg, i) => (
                    <div key={i}>• {msg}</div>
                  ))}
                  {moreCount > 0 && <div>• ...and {moreCount} more</div>}
                </div>
              </div>,
              { duration: 8000 }
            );
          }
        } catch (err) {
          console.error("Failed to get wallpaper warnings:", err);
        }
      }, 2000);
    } catch (err) {
      console.error("Failed to apply wallpaper:", err);
      toast.error(`Failed to apply: ${err}`);
    }
  };

  // Handle apply wallpaper (with service check)
  const handleApply = async (wallpaper: WallpaperData) => {
    const libraryWallpaper = wallpapers.find((w) => String(w.id) === wallpaper.id);
    if (!libraryWallpaper) {
      toast.error("Could not find wallpaper in library");
      return;
    }

    try {
      // Use file_path if available, otherwise look up by workshop_id
      let path = libraryWallpaper.file_path;
      if (!path && libraryWallpaper.workshop_id) {
        path = await getWallpaperPath(libraryWallpaper.workshop_id);
      }

      if (!path) {
        toast.error("Wallpaper path not found");
        return;
      }

      // Check if we should show the service install prompt
      const serviceStatus = await getServiceStatus();
      if (!serviceStatus.installed && !isServicePromptDismissed()) {
        // Store pending apply and show dialog
        pendingApplyRef.current = { wallpaper, path };
        setServiceDialogOpen(true);
        return;
      }

      // Apply directly if service is installed or prompt was dismissed
      await doApplyWallpaper(wallpaper, path);
    } catch (err) {
      console.error("Failed to apply wallpaper:", err);
      toast.error(`Failed to apply: ${err}`);
    }
  };

  // Handle service dialog completion
  const handleServiceDialogComplete = () => {
    if (pendingApplyRef.current) {
      const { wallpaper, path } = pendingApplyRef.current;
      pendingApplyRef.current = null;
      doApplyWallpaper(wallpaper, path);
    }
  };

  // Handle view details
  const handleViewDetails = (wallpaper: WallpaperData) => {
    setSelectedWallpaper(wallpaper);
    setDetailOpen(true);
  };

  // Handle preview (windowed mode)
  const handlePreview = async (wallpaper: WallpaperData) => {
    const libraryWallpaper = wallpapers.find((w) => String(w.id) === wallpaper.id);
    if (!libraryWallpaper) return;

    try {
      // Use file_path if available, otherwise look up by workshop_id
      let path = libraryWallpaper.file_path;
      if (!path && libraryWallpaper.workshop_id) {
        path = await getWallpaperPath(libraryWallpaper.workshop_id);
      }

      if (!path) {
        toast.error("Wallpaper path not found");
        return;
      }

      await startPreview(path);
      toast.success(`Previewing "${wallpaper.title}"`);

      // Check for compatibility warnings after a short delay
      setTimeout(async () => {
        try {
          const warnings = await getWallpaperWarnings();
          if (warnings.length > 0) {
            // Deduplicate by message
            const uniqueWarnings = [...new Map(warnings.map(w => [w.message, w])).values()];
            const warningMessages = uniqueWarnings.slice(0, 3).map(w => w.message);
            const moreCount = uniqueWarnings.length - 3;

            toast.warning(
              <div className="space-y-1">
                <div className="font-medium">Compatibility Issues</div>
                <div className="text-sm opacity-90">
                  {warningMessages.map((msg, i) => (
                    <div key={i}>• {msg}</div>
                  ))}
                  {moreCount > 0 && <div>• ...and {moreCount} more</div>}
                </div>
              </div>,
              { duration: 8000 }
            );
          }
        } catch (err) {
          console.error("Failed to get wallpaper warnings:", err);
        }
      }, 2000); // Wait 2s for warnings to accumulate
    } catch (err) {
      console.error("Failed to preview wallpaper:", err);
      toast.error(`Failed to preview: ${err}`);
    }
  };

  // Handle toggle favorite (optimistic update)
  const handleToggleFavorite = (wallpaper: WallpaperData) => {
    const libraryWallpaper = wallpapers.find((w) => String(w.id) === wallpaper.id);
    if (!libraryWallpaper) return;

    const libraryId = libraryWallpaper.id;
    const currentState = libraryWallpaper.is_favorite;
    const newState = !currentState;

    // Optimistically update UI immediately
    setWallpapers((prev) =>
      prev.map((w) =>
        w.id === libraryId ? { ...w, is_favorite: newState } : w
      )
    );

    // Fire off the API call without blocking
    toggleFavorite(libraryId)
      .then((serverState) => {
        // Server might return different state, sync if needed
        if (serverState !== newState) {
          setWallpapers((prev) =>
            prev.map((w) =>
              w.id === libraryId ? { ...w, is_favorite: serverState } : w
            )
          );
        }
        toast.success(serverState ? "Added to favorites" : "Removed from favorites");
        loadStats();
      })
      .catch((err) => {
        console.error("Failed to toggle favorite:", err);
        toast.error(`Failed to update favorite: ${err}`);
        // Revert the optimistic update on failure
        setWallpapers((prev) =>
          prev.map((w) =>
            w.id === libraryId ? { ...w, is_favorite: currentState } : w
          )
        );
      });
  };

  // Handle add to collection
  const handleAddToCollection = async (wallpaper: WallpaperData, collectionId: number) => {
    const libraryWallpaper = wallpapers.find((w) => String(w.id) === wallpaper.id);
    if (!libraryWallpaper) return;

    try {
      await addToCollection(collectionId, libraryWallpaper.id);
      const collection = collections.find((c) => c.id === collectionId);
      toast.success(`Added to "${collection?.name}"`);
    } catch (err) {
      console.error("Failed to add to collection:", err);
      toast.error(`Failed to add to collection: ${err}`);
    }
  };

  // Handle open in workshop
  const handleOpenInWorkshop = (wallpaper: WallpaperData) => {
    if (wallpaper.workshopId) {
      window.open(
        `https://steamcommunity.com/sharedfiles/filedetails/?id=${wallpaper.workshopId}`,
        "_blank"
      );
    }
  };

  // Handle unsubscribe from Steam Workshop (also deletes from library) - optimistic update
  const handleUnsubscribe = (wallpaper: WallpaperData) => {
    if (!wallpaper.workshopId) return;

    const libraryWallpaper = wallpapers.find((w) => String(w.id) === wallpaper.id);
    if (!libraryWallpaper) return;

    const workshopId = wallpaper.workshopId;
    const libraryId = libraryWallpaper.id;
    const title = wallpaper.title;

    // Optimistically remove from UI immediately
    setWallpapers((prev) => prev.filter((w) => w.id !== libraryId));

    // Fire off the API calls without blocking
    Promise.all([
      unsubscribeFromWorkshop(workshopId),
      deleteFromLibrary(libraryId),
    ])
      .then(() => {
        toast.success(`Unsubscribed and removed "${title}"`);
        // Refresh stats in background
        loadStats();
      })
      .catch((err) => {
        console.error("Failed to unsubscribe:", err);
        toast.error(`Failed to unsubscribe: ${err}`);
        // Revert the optimistic update on failure
        loadLibrary();
      });
  };

  return (
    <div className="flex flex-col h-full">
      {/* Toolbar */}
      <div className="shrink-0 p-4 border-b border-border space-y-3">
        <LibraryToolbar
          searchQuery={searchQuery}
          onSearchChange={setSearchQuery}
          showFavoritesOnly={showFavoritesOnly}
          onToggleFavorites={() => setShowFavoritesOnly(!showFavoritesOnly)}
          sortBy={sortBy}
          onSortChange={setSortBy}
          onSync={handleSync}
          isSyncing={syncing}
          syncStatus={syncStatus}
          stats={stats}
          onCreateCollection={handleCreateCollection}
        />

        <CollectionTabs
          collections={collections}
          selectedCollection={selectedCollection}
          onSelectCollection={setSelectedCollection}
        />
      </div>

      {/* Error Banner */}
      {error && (
        <div className="mx-4 mt-4 p-4 rounded-lg bg-error/10 border border-error/30 flex items-start gap-3">
          <AlertCircle className="size-5 text-error shrink-0 mt-0.5" />
          <p className="text-sm text-error">{error}</p>
        </div>
      )}

      {/* Grid */}
      <div className="flex-1 min-h-0 p-4">
        <WallpaperGrid
          wallpapers={wallpaperData}
          collections={wallpaperCollections}
          isLoading={loading}
          showLibraryActions={true}
          onApply={handleApply}
          onPreview={handlePreview}
          onViewDetails={handleViewDetails}
          onToggleFavorite={handleToggleFavorite}
          onUnsubscribe={handleUnsubscribe}
          onAddToCollection={handleAddToCollection}
          onOpenInWorkshop={handleOpenInWorkshop}
          emptyState={
            <div className="text-center py-12">
              <Download className="size-12 text-foreground-muted mx-auto mb-4" />
              <p className="text-lg font-medium text-foreground-secondary">
                Your library is empty
              </p>
              <p className="text-sm text-foreground-muted mt-1">
                Browse the Workshop to download wallpapers
              </p>
              <Button variant="outline" className="mt-4 gap-2" onClick={handleSync}>
                Or sync your Steam subscriptions
              </Button>
            </div>
          }
        />
      </div>

      {/* Detail Modal */}
      <WallpaperDetail
        wallpaper={selectedWallpaper}
        open={detailOpen}
        onOpenChange={setDetailOpen}
        collections={wallpaperCollections}
        onApply={handleApply}
        onPreview={handlePreview}
        onToggleFavorite={handleToggleFavorite}
        onAddToCollection={handleAddToCollection}
        onOpenInWorkshop={handleOpenInWorkshop}
      />

      {/* Service Install Dialog */}
      <ServiceInstallDialog
        open={serviceDialogOpen}
        onOpenChange={setServiceDialogOpen}
        onComplete={handleServiceDialogComplete}
      />
    </div>
  );
}
