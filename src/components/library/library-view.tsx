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
  listCreatorWallpapers,
  deleteCreatorWallpaper,
  convertWorkshopWallpaper,
  refreshLibraryPreviews,
  type Wallpaper,
  type Collection,
  type LibraryStats,
  type WallpaperFilter,
  type NewWallpaper,
  type LibrarySortBy,
  type CreatorWallpaper,
} from "@/types/tauri";
import { cn } from "@/lib/utils";
import { Palette, Globe, FileCode, Film, Layers, Play, Eye, Trash2, RefreshCw } from "lucide-react";
import { StoreView } from "@/components/workshop/store-view";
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

type LibrarySource = "workshop" | "created" | "store";

export function LibraryView({ isActive = true }: LibraryViewProps) {
  // Source tab
  const [source, setSource] = useState<LibrarySource>("workshop");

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
  const [creatorWallpapers, setCreatorWallpapers] = useState<CreatorWallpaper[]>([]);
  const [creatorLoading, setCreatorLoading] = useState(false);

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

      // Refresh any CDN preview URLs to local cached files (fire-and-forget)
      refreshLibraryPreviews()
        .then((count) => {
          if (count > 0) {
            loadLibrary();
          }
        })
        .catch((err) => console.warn("Preview refresh failed:", err));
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

  // Load creator wallpapers when switching to that tab
  useEffect(() => {
    if (source !== "created") return;
    setCreatorLoading(true);
    listCreatorWallpapers()
      .then(setCreatorWallpapers)
      .catch((err) => console.error("Failed to load creator wallpapers:", err))
      .finally(() => setCreatorLoading(false));
  }, [source]);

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

  // Client-side pagination
  const PAGE_SIZE = 48;
  const [visibleCount, setVisibleCount] = useState(PAGE_SIZE);

  // Reset pagination when wallpapers list changes (filter/sort change)
  useEffect(() => {
    setVisibleCount(PAGE_SIZE);
  }, [wallpapers]);

  const allWallpaperData: WallpaperData[] = wallpapers.map(libraryWallpaperToWallpaperData);
  const wallpaperData = allWallpaperData.slice(0, visibleCount);
  const hasMore = visibleCount < allWallpaperData.length;
  const handleLoadMore = () => setVisibleCount((n) => n + PAGE_SIZE);

  // Convert collections for WallpaperCard
  const wallpaperCollections: WallpaperCollection[] = collections.map((c) => ({
    id: c.id,
    name: c.name,
  }));

  // Show compatibility warnings from lwe after a short delay for warnings to accumulate.
  const showCompatibilityWarnings = () => {
    setTimeout(async () => {
      try {
        const warnings = await getWallpaperWarnings();
        if (warnings.length === 0) return;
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
      } catch {
        // Non-critical — swallow silently
      }
    }, 2000);
  };

  // Actually apply the wallpaper (called after service check)
  const doApplyWallpaper = async (wallpaper: WallpaperData, path: string) => {
    try {
      await startWallpaper(path);
      toast.success(`Applied "${wallpaper.title}"`);
      showCompatibilityWarnings();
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
      showCompatibilityWarnings();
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

  // Handle converting a WE wallpaper to Mural native format
  const handleConvertToMural = async (wallpaper: WallpaperData) => {
    const libraryWallpaper = wallpapers.find((w) => String(w.id) === wallpaper.id);
    if (!libraryWallpaper) return;

    let path = libraryWallpaper.file_path;
    if (!path && libraryWallpaper.workshop_id) {
      try {
        path = await getWallpaperPath(libraryWallpaper.workshop_id);
      } catch {
        toast.error("Could not resolve wallpaper path for conversion");
        return;
      }
    }

    if (!path) {
      toast.error("Wallpaper path not found");
      return;
    }

    const toastId = toast.loading(`Converting "${wallpaper.title}"…`);
    try {
      const result = await convertWorkshopWallpaper(path);
      toast.dismiss(toastId);

      if (result.warnings.length > 0) {
        const shown = result.warnings.slice(0, 3);
        const moreCount = result.warnings.length - 3;
        toast.success(
          <div className="space-y-1">
            <div className="font-medium">Converted "{wallpaper.title}"</div>
            <div className="text-sm opacity-90">
              {shown.map((msg, i) => (
                <div key={i}>⚠ {msg}</div>
              ))}
              {moreCount > 0 && <div>…and {moreCount} more warning{moreCount !== 1 ? "s" : ""}</div>}
            </div>
          </div>,
          { duration: 8000 }
        );
      } else {
        toast.success(`Converted "${wallpaper.title}" — open in Creator to edit`);
      }
    } catch (err) {
      toast.dismiss(toastId);
      toast.error(`Conversion failed: ${err}`);
    }
  };

  return (
    <div className="flex flex-col h-full">
      {/* Source tabs */}
      <div className="flex border-b border-border bg-surface shrink-0">
        {([
          { id: "workshop" as LibrarySource, label: "Workshop" },
          { id: "created" as LibrarySource, label: "Created" },
          { id: "store" as LibrarySource, label: "Store" },
        ]).map((tab) => (
          <button
            key={tab.id}
            onClick={() => setSource(tab.id)}
            className={cn(
              "px-4 py-2 text-sm transition-colors border-b-2",
              source === tab.id
                ? "border-accent text-accent"
                : "border-transparent text-foreground-muted hover:text-foreground"
            )}
          >
            {tab.label}
          </button>
        ))}
      </div>

      {/* Created tab content */}
      {source === "created" && (
        <div className="flex-1 min-h-0 overflow-y-auto p-4">
          {/* Toolbar */}
          <div className="flex items-center justify-between mb-3">
            <p className="text-xs text-foreground-muted">
              {creatorWallpapers.length > 0 ? `${creatorWallpapers.length} wallpaper${creatorWallpapers.length !== 1 ? "s" : ""}` : ""}
            </p>
            <Button
              size="sm"
              variant="ghost"
              className="h-7 gap-1.5 text-xs"
              disabled={creatorLoading}
              onClick={() => {
                setCreatorLoading(true);
                listCreatorWallpapers()
                  .then(setCreatorWallpapers)
                  .catch((err) => console.error("Failed to reload:", err))
                  .finally(() => setCreatorLoading(false));
              }}
            >
              <RefreshCw className={cn("size-3", creatorLoading && "animate-spin")} />
              Refresh
            </Button>
          </div>

          {creatorLoading ? (
            <div className="flex items-center justify-center py-12">
              <div className="size-8 animate-spin rounded-full border-2 border-border border-t-accent" />
            </div>
          ) : creatorWallpapers.length === 0 ? (
            <div className="flex flex-col items-center gap-3 py-12 text-center">
              <Palette className="size-12 text-foreground-muted/30" />
              <p className="text-sm text-foreground-muted">
                No created wallpapers yet. Use the Creator to build one.
              </p>
            </div>
          ) : (
            <div className="grid grid-cols-2 gap-3 sm:grid-cols-3 lg:grid-cols-4">
              {creatorWallpapers.map((w) => {
                const TypeIcon = w.manifest.type === "shader" ? FileCode
                  : w.manifest.type === "video" ? Film
                  : w.manifest.type === "scene" ? Layers
                  : Globe;
                return (
                  <div
                    key={w.path}
                    className="group flex flex-col rounded-lg border border-border bg-surface overflow-hidden"
                  >
                    <div className="flex items-center gap-2 bg-accent/5 px-3 py-2">
                      <TypeIcon className="size-4 shrink-0 text-accent" />
                      <span className="flex-1 text-xs text-foreground-muted capitalize">{w.manifest.type}</span>
                      <button
                        className="opacity-0 group-hover:opacity-100 transition-opacity p-0.5 rounded hover:text-error hover:bg-error/10"
                        title="Delete wallpaper"
                        onClick={async () => {
                          if (!confirm(`Delete "${w.manifest.title}"?`)) return;
                          try {
                            await deleteCreatorWallpaper(w.path);
                            setCreatorWallpapers((prev) => prev.filter((x) => x.path !== w.path));
                            toast.success(`Deleted "${w.manifest.title}"`);
                          } catch (err) {
                            toast.error(`Failed to delete: ${err}`);
                          }
                        }}
                      >
                        <Trash2 className="size-3" />
                      </button>
                    </div>
                    <div className="flex flex-1 flex-col gap-1 p-3">
                      <p className="text-sm font-medium truncate" title={w.manifest.title}>
                        {w.manifest.title}
                      </p>
                      {w.manifest.description && (
                        <p className="text-xs text-foreground-muted line-clamp-2">
                          {w.manifest.description}
                        </p>
                      )}
                    </div>
                    <div className="border-t border-border grid grid-cols-2 divide-x divide-border opacity-0 group-hover:opacity-100 transition-opacity">
                      <Button
                        size="sm"
                        variant="ghost"
                        className="h-7 rounded-none text-xs"
                        onClick={async () => {
                          try {
                            await startPreview(w.path);
                            toast.success(`Previewing "${w.manifest.title}"`);
                          } catch (err) {
                            toast.error(`Failed to preview: ${err}`);
                          }
                        }}
                      >
                        <Eye className="mr-1 size-3" />
                        Preview
                      </Button>
                      <Button
                        size="sm"
                        variant="ghost"
                        className="h-7 rounded-none text-xs"
                        onClick={async () => {
                          try {
                            await startWallpaper(w.path);
                            toast.success(`Applied "${w.manifest.title}"`);
                          } catch (err) {
                            toast.error(`Failed to apply: ${err}`);
                          }
                        }}
                      >
                        <Play className="mr-1 size-3" />
                        Apply
                      </Button>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </div>
      )}

      {/* Store tab content */}
      {source === "store" && (
        <div className="flex-1 min-h-0 overflow-y-auto">
          <StoreView isActive={source === "store"} />
        </div>
      )}

      {/* Workshop tab content */}
      {source === "workshop" && <>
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
          onConvertToMural={handleConvertToMural}
          hasMore={hasMore}
          onLoadMore={handleLoadMore}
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
      </>}
    </div>
  );
}
