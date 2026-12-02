import { useState, useEffect, useCallback, useRef } from "react";
import { FilterBar, type FilterOption } from "./filter-bar";
import {
  WallpaperGrid,
  WallpaperDetail,
  type WallpaperActionHandlers,
  type WallpaperData,
} from "@/components/wallpaper";
import { ServiceInstallDialog, isServicePromptDismissed } from "@/components/dialogs";
import { AlertCircle } from "lucide-react";
import {
  searchWorkshop,
  downloadWallpaper,
  isWallpaperDownloaded,
  getWallpaperPath,
  resolvePlayPath,
  getDownloadProgress,
  startWallpaper,
  startPreview,
  unsubscribeFromWorkshop,
  getWallpaperWarnings,
  getServiceStatus,
  type WorkshopItem,
  type SortType,
  type TimePeriod,
  listLibrary,
  deleteFromLibrary,
} from "@/types/tauri";
import { toast } from "sonner";

// Common Wallpaper Engine categories (exact tag names from Steam Workshop)
const CATEGORIES: FilterOption[] = [
  { value: "Anime", label: "Anime" },
  { value: "Abstract", label: "Abstract" },
  { value: "Nature", label: "Nature" },
  { value: "Sci-Fi", label: "Sci-Fi" },
  { value: "Fantasy", label: "Fantasy" },
  { value: "Game", label: "Gaming" },
  { value: "Relaxing", label: "Relaxing" },
  { value: "MMD", label: "MMD" },
  { value: "Landscape", label: "Landscape" },
  { value: "Girls", label: "Girls" },
  { value: "Technology", label: "Technology" },
  { value: "Cyberpunk", label: "Cyberpunk" },
];

// Common wallpaper resolutions (exact tag names from Steam Workshop)
const RESOLUTIONS: FilterOption[] = [
  { value: "1920 x 1080", label: "1920×1080 (FHD)" },
  { value: "2560 x 1440", label: "2560×1440 (QHD)" },
  { value: "3840 x 2160", label: "3840×2160 (4K)" },
  { value: "Ultrawide 2560 x 1080", label: "Ultrawide 21:9" },
  { value: "Ultrawide 3440 x 1440", label: "Ultrawide QHD" },
  { value: "Dual 3840 x 1080", label: "Dual Monitor" },
  { value: "Triple 5760 x 1080", label: "Triple Monitor" },
];

function workshopItemToWallpaperData(
  item: WorkshopItem,
  isDownloaded: boolean = false,
  downloadProgress?: { progress: number; message?: string }
): WallpaperData {
  // Calculate rating percentage from vote data
  let rating: number | undefined;
  if (item.vote_data) {
    const total = item.vote_data.votes_up + item.vote_data.votes_down;
    if (total > 0) {
      rating = Math.round((item.vote_data.votes_up / total) * 100);
    }
  }

  // Extract type from tags
  const typeTag = item.tags?.find((t) =>
    ["Scene", "Video", "Web", "Application"].includes(t.tag)
  );

  // Extract resolution from tags
  const resTag = item.tags?.find((t) =>
    t.tag.includes("x") || t.tag.includes("Ultrawide") || t.tag.includes("Dual") || t.tag.includes("Triple")
  );

  return {
    id: item.publishedfileid,
    workshopId: item.publishedfileid,
    title: item.title,
    author: item.creator || "Unknown",
    previewUrl: item.preview_url,
    rating,
    subscriptions: item.subscriptions,
    isDownloaded,
    isFavorite: false,
    downloadProgress: downloadProgress?.progress,
    downloadMessage: downloadProgress?.message,
    type: typeTag?.tag,
    resolution: resTag?.tag?.replace(" x ", "×"),
  };
}

export function WorkshopView() {
  // Filter state
  const [searchQuery, setSearchQuery] = useState("");
  const [sortBy, setSortBy] = useState<SortType>("popular");
  const [timePeriod, setTimePeriod] = useState<TimePeriod>(null);
  const [selectedCategories, setSelectedCategories] = useState<string[]>([]);
  const [selectedResolutions, setSelectedResolutions] = useState<string[]>([]);
  const [safeMode, setSafeMode] = useState(true); // Default to safe mode enabled

  // Data state
  const [items, setItems] = useState<WorkshopItem[]>([]);
  const [downloadedIds, setDownloadedIds] = useState<Set<string>>(new Set());
  const [downloadProgress, setDownloadProgress] = useState<Map<string, { progress: number; message?: string }>>(new Map());
  const [loading, setLoading] = useState(false);
  const [isLoadingMore, setIsLoadingMore] = useState(false);
  const [currentPage, setCurrentPage] = useState(1);
  const [hasMore, setHasMore] = useState(true);
  const [error, setError] = useState<string>("");

  // Detail modal state
  const [selectedWallpaper, setSelectedWallpaper] = useState<WallpaperData | null>(null);
  const [detailOpen, setDetailOpen] = useState(false);

  // Service install dialog state
  const [serviceDialogOpen, setServiceDialogOpen] = useState(false);
  const pendingApplyRef = useRef<{ wallpaper: WallpaperData; path: string } | null>(null);

  // Track loaded IDs to prevent duplicates
  const loadedIdsRef = useRef(new Set<string>());
  const isLoadingRef = useRef(false);
  const hasInitializedRef = useRef(false);
  const itemsPerPage = 20;

  // Track current filter values to detect actual changes
  const currentFiltersRef = useRef({
    sortBy,
    timePeriod,
    selectedCategories: [...selectedCategories],
    selectedResolutions: [...selectedResolutions],
    safeMode,
  });

  // Load items
  const loadItems = useCallback(
    async (page: number, isInitialLoad: boolean = false) => {
      // Prevent concurrent initial loads (React StrictMode double-render issue)
      if (isInitialLoad && isLoadingRef.current) {
        return;
      }

      // Clear loaded IDs on initial load to prevent duplicate filtering issues
      if (isInitialLoad) {
        isLoadingRef.current = true;
        loadedIdsRef.current.clear();
        setLoading(true);
      } else {
        setIsLoadingMore(true);
      }
      setError("");

      try {
        // Build tags array from selected filters
        // Add "Everyone" tag when safe mode is enabled to exclude mature content
        const tags = [
          ...selectedCategories,
          ...selectedResolutions,
          ...(safeMode ? ["Everyone"] : []),
        ];

        // Use null query for popular/browse mode
        const query = searchQuery || null;

        const results = await searchWorkshop(query, page, itemsPerPage, tags, sortBy, timePeriod);

        // Filter out duplicates
        const newItems = results.filter(
          (item) => !loadedIdsRef.current.has(item.publishedfileid)
        );

        // Track loaded IDs
        newItems.forEach((item) => loadedIdsRef.current.add(item.publishedfileid));

        // Check download status for new items
        const downloadStatusPromises = newItems.map(async (item) => {
          try {
            const downloaded = await isWallpaperDownloaded(item.publishedfileid);
            return { id: item.publishedfileid, downloaded };
          } catch {
            return { id: item.publishedfileid, downloaded: false };
          }
        });

        const downloadStatuses = await Promise.all(downloadStatusPromises);
        setDownloadedIds((prevDownloadedIds) => {
          const newDownloadedIds = new Set(prevDownloadedIds);
          downloadStatuses.forEach(({ id, downloaded }) => {
            if (downloaded) {
              newDownloadedIds.add(id);
            }
          });
          return newDownloadedIds;
        });

        // Update items state
        if (isInitialLoad) {
          setItems(newItems);
        } else {
          setItems((prev) => [...prev, ...newItems]);
        }

        // Check if there are more items to load
        setHasMore(results.length === itemsPerPage);
      } catch (err) {
        console.error("Failed to load workshop items:", err);
        const errorMsg = String(err);
        if (errorMsg.includes("Forbidden") || errorMsg.includes("key=")) {
          setError(
            "Search requires a Steam API key. Browse popular wallpapers instead, or add your Steam Web API key in Settings."
          );
        } else {
          setError(`Failed to load wallpapers: ${errorMsg}`);
        }
        setHasMore(false);
      } finally {
        setLoading(false);
        setIsLoadingMore(false);
        if (isInitialLoad) {
          isLoadingRef.current = false;
        }
      }
    },
    [searchQuery, sortBy, timePeriod, selectedCategories, selectedResolutions, safeMode]
  );

  // Reset and reload when filters change
  useEffect(() => {
    // Check if filters actually changed (avoid re-render-triggered reloads)
    const prev = currentFiltersRef.current;
    const categoriesChanged = JSON.stringify(prev.selectedCategories) !== JSON.stringify(selectedCategories);
    const resolutionsChanged = JSON.stringify(prev.selectedResolutions) !== JSON.stringify(selectedResolutions);
    const sortChanged = prev.sortBy !== sortBy;
    const timePeriodChanged = prev.timePeriod !== timePeriod;
    const safeModeChanged = prev.safeMode !== safeMode;

    const filtersActuallyChanged = categoriesChanged || resolutionsChanged || sortChanged || timePeriodChanged || safeModeChanged;

    // On first run (initialization), load items
    if (!hasInitializedRef.current) {
      hasInitializedRef.current = true;
      loadItems(1, true);
      return;
    }

    // Skip if filters haven't actually changed (just a re-render)
    if (!filtersActuallyChanged) {
      return;
    }

    // Update the ref to track current filter values
    currentFiltersRef.current = {
      sortBy,
      timePeriod,
      selectedCategories: [...selectedCategories],
      selectedResolutions: [...selectedResolutions],
      safeMode,
    };

    setItems([]);
    setCurrentPage(1);
    setHasMore(true);
    setError("");
    // loadedIdsRef is cleared inside loadItems when isInitialLoad=true
    loadItems(1, true);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sortBy, timePeriod, selectedCategories, selectedResolutions, safeMode]);

  // Handle search
  const handleSearch = () => {
    setItems([]);
    setCurrentPage(1);
    setHasMore(true);
    setError("");
    // loadedIdsRef is cleared inside loadItems when isInitialLoad=true
    loadItems(1, true);
  };

  // Load more for infinite scroll
  const handleLoadMore = useCallback(() => {
    if (!isLoadingMore && !loading && hasMore) {
      const nextPage = currentPage + 1;
      setCurrentPage(nextPage);
      loadItems(nextPage, false);
    }
  }, [currentPage, isLoadingMore, loading, hasMore, loadItems]);

  // Convert items to WallpaperData
  const wallpapers: WallpaperData[] = items.map((item) =>
    workshopItemToWallpaperData(
      item,
      downloadedIds.has(item.publishedfileid),
      downloadProgress.get(item.publishedfileid)
    )
  );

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

  // Handle service dialog completion
  const handleServiceDialogComplete = () => {
    if (pendingApplyRef.current) {
      const { wallpaper, path } = pendingApplyRef.current;
      pendingApplyRef.current = null;
      doApplyWallpaper(wallpaper, path);
    }
  };

  // Handle subscribe (download) or apply
  // Download a Workshop item, which adds it to the Library; its path, or null.
  const addToLibrary = async (wallpaper: WallpaperData): Promise<string | null> => {
      if (!wallpaper.workshopId) return null;
      const workshopId = wallpaper.workshopId;
      toast.info(`Adding "${wallpaper.title}"...`);
      setDownloadProgress((prev) => new Map(prev).set(workshopId, { progress: -1, message: "Connecting to Steam..." }));

      const pollProgress = async () => {
        try {
          const progress = await getDownloadProgress(workshopId);
          if (progress) {
            setDownloadProgress((prev) => new Map(prev).set(workshopId, {
              progress: -1,
              message: progress.message || progress.status,
            }));
          }
        } catch (err) {
          console.error("Failed to get download progress:", err);
        }
      };
      void pollProgress();
      const progressInterval = setInterval(() => void pollProgress(), 500);

      let downloadedPath: string | null = null;
      try {
        downloadedPath = await downloadWallpaper(workshopId);
        setDownloadedIds((prev) => new Set(prev).add(workshopId));
        toast.success(`Added "${wallpaper.title}" to your Library`);
      } catch (err) {
        console.error("Subscribe failed:", err);
        toast.error(`Subscribe failed: ${err}`);
      } finally {
        clearInterval(progressInterval);
        setDownloadProgress((prev) => {
          const next = new Map(prev);
          next.delete(workshopId);
          return next;
        });
      }
      return downloadedPath;
  };

  const handleApply = async (wallpaper: WallpaperData) => {
    if (!wallpaper.workshopId) return;
    if (!wallpaper.isDownloaded) {
      // One step: add it to the Library, then set it.
      const downloadedPath = await addToLibrary(wallpaper);
      if (downloadedPath) await applyWithServiceCheck(wallpaper, downloadedPath);
    } else {
      try {
        await applyWithServiceCheck(wallpaper, await getWallpaperPath(wallpaper.workshopId));
      } catch (err) {
        console.error("Failed to apply wallpaper:", err);
        toast.error(`Failed to apply: ${err}`);
      }
    }
  };

  // Apply a downloaded item: its native version when there is one (and the
  // original wasn't chosen), after the service prompt.
  const applyWithServiceCheck = async (wallpaper: WallpaperData, originalPath: string) => {
    {
      try {
        const path = wallpaper.workshopId
          ? await resolvePlayPath(wallpaper.workshopId, originalPath)
          : originalPath;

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
    }
  };

  // Handle view details
  const handleViewDetails = (wallpaper: WallpaperData) => {
    setSelectedWallpaper(wallpaper);
    setDetailOpen(true);
  };

  // Handle preview (windowed mode)
  const handlePreview = async (wallpaper: WallpaperData) => {
    if (!wallpaper.workshopId || !wallpaper.isDownloaded) return;

    try {
      const path = await getWallpaperPath(wallpaper.workshopId);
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

  // Handle open in workshop
  const handleOpenInWorkshop = (wallpaper: WallpaperData) => {
    if (wallpaper.workshopId) {
      window.open(
        `https://steamcommunity.com/sharedfiles/filedetails/?id=${wallpaper.workshopId}`,
        "_blank"
      );
    }
  };

  const actionHandlers: WallpaperActionHandlers = {
    onApply: handleApply,
    onPreview: handlePreview,
    onViewDetails: handleViewDetails,
    onAddToLibrary: (w) => void addToLibrary(w),
    onOpenInWorkshop: handleOpenInWorkshop,
    onRemove: (w) => {
      setDetailOpen(false);
      handleUnsubscribe(w);
    },
  };

  // Remove from library: unsubscribe and drop it from the Library (optimistic)
  const handleUnsubscribe = (wallpaper: WallpaperData) => {
    if (!wallpaper.workshopId) return;

    const workshopId = wallpaper.workshopId;
    const title = wallpaper.title;

    // Optimistically update UI immediately
    setDownloadedIds((prev) => {
      const next = new Set(prev);
      next.delete(workshopId);
      return next;
    });

    // Same as Remove from library in the Library: unsubscribe and drop the row
    Promise.all([
      unsubscribeFromWorkshop(workshopId),
      listLibrary({}).then((rows) => {
        const row = rows.find((r) => r.workshop_id === workshopId);
        return row ? deleteFromLibrary(row.id) : undefined;
      }),
    ])
      .then(() => {
        toast.success(`Removed "${title}" from your library`);
      })
      .catch((err) => {
        console.error("Failed to unsubscribe:", err);
        toast.error(`Failed to unsubscribe: ${err}`);
        // Revert the optimistic update on failure
        setDownloadedIds((prev) => new Set(prev).add(workshopId));
      });
  };

  return (
    <div className="flex flex-col h-full">
      {/* Filter Bar */}
      <div className="shrink-0 p-4 border-b border-border">
        <FilterBar
          searchQuery={searchQuery}
          onSearchChange={setSearchQuery}
          onSearch={handleSearch}
          sortBy={sortBy}
          onSortChange={(newSort) => {
            setSortBy(newSort);
            // Reset time period when switching away from trending
            if (newSort !== "trending" && timePeriod !== null) {
              setTimePeriod(null);
            }
          }}
          timePeriod={timePeriod}
          onTimePeriodChange={setTimePeriod}
          selectedCategories={selectedCategories}
          onCategoriesChange={setSelectedCategories}
          selectedResolutions={selectedResolutions}
          onResolutionsChange={setSelectedResolutions}
          categories={CATEGORIES}
          resolutions={RESOLUTIONS}
          safeMode={safeMode}
          onSafeModeChange={setSafeMode}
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
          wallpapers={wallpapers}
          isLoading={loading}
          showInLibraryBadge={true}
          actions={actionHandlers}
          onLoadMore={handleLoadMore}
          hasMore={hasMore}
          emptyState={
            <div className="text-center py-12">
              <p className="text-lg font-medium text-foreground-secondary">
                No wallpapers found
              </p>
              <p className="text-sm text-foreground-muted mt-1">
                Try adjusting your search or filters
              </p>
            </div>
          }
        />
      </div>

      {/* Detail Modal */}
      <WallpaperDetail
        wallpaper={selectedWallpaper}
        open={detailOpen}
        onOpenChange={setDetailOpen}
        actions={actionHandlers}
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
