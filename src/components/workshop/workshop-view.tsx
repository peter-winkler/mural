import { memo, useState, useEffect, useCallback, useMemo, useRef } from "react";
import { cn } from "@/lib/utils";
import { BrowseFilterSidebar } from "./browse-filters";
import { DiscoverHome } from "./discover-home";
import {
  defaultFilters,
  describe,
  loadPinned,
  monitorTags,
  savePinned,
  SORTS,
  toWorkshopQuery,
  TREND_WINDOWS,
  type BrowseFilters,
} from "./browse-model";
import {
  WallpaperGrid,
  WallpaperDetail,
  type WallpaperActionHandlers,
  type WallpaperData,
} from "@/components/wallpaper";
import { AlertCircle, Pin, Search, X } from "lucide-react";
import {
  queryWorkshop,
  getAvailableMonitors,
  type MonitorInfo,
  downloadWallpaper,
  isWallpaperDownloaded,
  getWallpaperPath,
  resolvePlayPath,
  getDownloadProgress,
  startWallpaper,
  startPreview,
  unsubscribeFromWorkshop,
  getWallpaperWarnings,
  type WorkshopItem,
  listLibrary,
  deleteFromLibrary,
} from "@/types/tauri";
import { toast } from "sonner";
import { useStableHandlers } from "@/hooks/useStableHandlers";
import { isPageVisible } from "@/hooks/usePageVisible";

export function workshopItemToWallpaperData(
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

export const WorkshopView = memo(function WorkshopView() {
  const [tab, setTab] = useState<"discover" | "browse">("discover");
  const [filters, setFilters] = useState<BrowseFilters>(defaultFilters);
  const [searchText, setSearchText] = useState("");
  const [matureAllowed, setMatureAllowed] = useState(() => localStorage.getItem("mural.workshop.mature") === "1");
  const [monitors, setMonitors] = useState<MonitorInfo[]>([]);
  const [total, setTotal] = useState(0);
  const [pinsVersion, setPinsVersion] = useState(0);

  useEffect(() => {
    getAvailableMonitors().then(setMonitors).catch(() => setMonitors([]));
  }, []);
  useEffect(() => {
    localStorage.setItem("mural.workshop.mature", matureAllowed ? "1" : "0");
  }, [matureAllowed]);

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

  // Track loaded IDs to prevent duplicates
  const loadedIdsRef = useRef(new Set<string>());
  const isLoadingRef = useRef(false);
  const itemsPerPage = 24;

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
        const page_ = await queryWorkshop(toWorkshopQuery(filters, page, itemsPerPage, monitors));
        const results = page_.items;
        setTotal(page_.total);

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

        setHasMore(page_.has_more);
      } catch (err) {
        console.error("Failed to load workshop items:", err);
        setError(String(err));
        setHasMore(false);
      } finally {
        setLoading(false);
        setIsLoadingMore(false);
        if (isInitialLoad) {
          isLoadingRef.current = false;
        }
      }
    },
    [filters, monitors]
  );

  // Reload whenever the search changes while Browse is showing.
  const lastQueryRef = useRef("");
  useEffect(() => {
    if (tab !== "browse") return;
    const sig = JSON.stringify([filters, monitors.length]);
    if (sig === lastQueryRef.current) return;
    lastQueryRef.current = sig;
    setItems([]);
    setCurrentPage(1);
    setHasMore(true);
    setError("");
    loadItems(1, true);
  }, [tab, filters, monitors, loadItems]);

  const updateFilters = (f: BrowseFilters) => {
    // A search without text can't be ranked by relevance.
    if (f.sort === "relevance" && !f.text.trim()) f = { ...f, sort: "trend" };
    setFilters(f);
  };
  const submitSearch = () => {
    const text = searchText.trim();
    updateFilters({ ...filters, text, sort: text && filters.sort === "trend" ? "relevance" : filters.sort });
  };
  const openInBrowse = (f: BrowseFilters) => {
    setSearchText(f.text);
    setFilters(f);
    setTab("browse");
  };
  const pinSearch = () => {
    const rows = loadPinned();
    rows.push({ id: String(Date.now()), title: describe(filters), filters });
    savePinned(rows);
    setPinsVersion((v) => v + 1);
    toast.success(`Pinned "${describe(filters)}" to Discover`);
  };

  /** Mark which of these are already in the Library. */
  const noteItems = useCallback((list: WorkshopItem[]) => {
    Promise.all(list.map((i) => isWallpaperDownloaded(i.publishedfileid).then((d) => (d ? i.publishedfileid : null)).catch(() => null))).then(
      (ids) => {
        const owned = ids.filter((x): x is string => !!x);
        if (owned.length) setDownloadedIds((prev) => new Set([...prev, ...owned]));
      },
    );
  }, []);

  // Load more for infinite scroll
  const handleLoadMore = useCallback(() => {
    if (!isLoadingMore && !loading && hasMore) {
      const nextPage = currentPage + 1;
      setCurrentPage(nextPage);
      loadItems(nextPage, false);
    }
  }, [currentPage, isLoadingMore, loading, hasMore, loadItems]);

  // Convert items to WallpaperData
  const wallpapers: WallpaperData[] = useMemo(
    () =>
      items
        .filter((item) => !(filters.hideOwned && downloadedIds.has(item.publishedfileid)))
        .map((item) =>
          workshopItemToWallpaperData(
            item,
            downloadedIds.has(item.publishedfileid),
            downloadProgress.get(item.publishedfileid),
          ),
        ),
    [items, filters.hideOwned, downloadedIds, downloadProgress],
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

  // Handle subscribe (download) or apply
  // Download a Workshop item, which adds it to the Library; its path, or null.
  const addToLibrary = async (wallpaper: WallpaperData): Promise<string | null> => {
      if (!wallpaper.workshopId) return null;
      const workshopId = wallpaper.workshopId;
      toast.info(`Adding "${wallpaper.title}"...`);
      setDownloadProgress((prev) => new Map(prev).set(workshopId, { progress: -1, message: "Connecting to Steam..." }));

      const pollProgress = async () => {
        if (!isPageVisible()) return;
        try {
          const progress = await getDownloadProgress(workshopId);
          if (progress) {
            const message = progress.message || progress.status;
            // Unchanged progress keeps the same Map, so nothing re-renders
            setDownloadProgress((prev) =>
              prev.get(workshopId)?.message === message
                ? prev
                : new Map(prev).set(workshopId, { progress: -1, message }),
            );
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
      if (downloadedPath) await applyResolved(wallpaper, downloadedPath);
    } else {
      try {
        await applyResolved(wallpaper, await getWallpaperPath(wallpaper.workshopId));
      } catch (err) {
        console.error("Failed to apply wallpaper:", err);
        toast.error(`Failed to apply: ${err}`);
      }
    }
  };

  // Apply a downloaded item: its native version when there is one (and the
  // original wasn't chosen).
  const applyResolved = async (wallpaper: WallpaperData, originalPath: string) => {
    {
      try {
        const path = wallpaper.workshopId
          ? await resolvePlayPath(wallpaper.workshopId, originalPath)
          : originalPath;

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

  const actionHandlers: WallpaperActionHandlers = useStableHandlers({
    onApply: handleApply,
    onPreview: handlePreview,
    onViewDetails: handleViewDetails,
    onAddToLibrary: (w: WallpaperData) => void addToLibrary(w),
    onOpenInWorkshop: handleOpenInWorkshop,
    onRemove: (w: WallpaperData) => {
      setDetailOpen(false);
      handleUnsubscribe(w);
    },
  });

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

  const toCard = useCallback(
    (item: WorkshopItem) =>
      workshopItemToWallpaperData(item, downloadedIds.has(item.publishedfileid), downloadProgress.get(item.publishedfileid)),
    [downloadedIds, downloadProgress],
  );
  const myMonitors = monitorTags(monitors).filter((t) => t !== "Dynamic resolution").join(", ") || "unknown";
  const chips = activeChips(filters, updateFilters);
  const sortLabel =
    (SORTS.find((x) => x.value === filters.sort)?.label ?? "") +
    (filters.sort === "trend" ? ` · ${TREND_WINDOWS.find((w) => w.days === filters.days)?.label ?? ""}` : "");

  return (
    <div className="flex h-full flex-col">
      <div className="flex shrink-0 items-center gap-1 px-4 pt-3">
        {(["discover", "browse"] as const).map((t) => (
          <button
            key={t}
            type="button"
            onClick={() => setTab(t)}
            className={cn(
              "rounded-md px-3 py-1 text-sm capitalize",
              tab === t ? "bg-accent text-accent-foreground font-medium" : "text-foreground-muted hover:text-foreground",
            )}
          >
            {t}
          </button>
        ))}
      </div>

      {tab === "discover" && (
        <div className="min-h-0 flex-1 overflow-y-auto px-4 pt-3">
          <DiscoverHome
            active={tab === "discover"}
            matureAllowed={matureAllowed}
            monitors={monitors}
            toCard={toCard}
            actions={actionHandlers}
            onItems={noteItems}
            onSeeAll={openInBrowse}
            pinsVersion={pinsVersion}
          />
        </div>
      )}

      {tab === "browse" && (
        <div className="flex min-h-0 flex-1 gap-4 px-4 pt-3">
          <aside
            className={cn(
              "w-60 shrink-0 overflow-y-auto rounded-lg border border-border bg-surface px-2 py-1",
              filters.collection && "pointer-events-none opacity-40",
            )}
            title={filters.collection ? "A collection is shown as its creator ordered it; remove the collection chip to filter" : undefined}
          >
            <BrowseFilterSidebar
              filters={filters}
              onChange={updateFilters}
              monitorLabel={myMonitors}
              matureAllowed={matureAllowed}
              onMatureAllowedChange={setMatureAllowed}
            />
          </aside>
          <div className="flex min-h-0 min-w-0 flex-1 flex-col">
            <form
              className="flex shrink-0 items-center gap-2"
              onSubmit={(e) => {
                e.preventDefault();
                submitSearch();
              }}
            >
              <div className="relative flex-1">
                <Search className="absolute left-3 top-1/2 size-4 -translate-y-1/2 text-foreground-muted" />
                <input
                  value={searchText}
                  onChange={(e) => setSearchText(e.target.value)}
                  placeholder="Search titles, descriptions and tags…"
                  className="w-full rounded-md border border-border bg-background py-1.5 pl-9 pr-3 text-sm"
                />
              </div>
              <label className="flex items-center gap-1 whitespace-nowrap text-xs text-foreground-muted">
                <input type="checkbox" checked={filters.exact} onChange={(e) => updateFilters({ ...filters, exact: e.target.checked })} />
                Exact phrase
              </label>
              <button type="submit" className="rounded-md bg-accent px-3 py-1.5 text-sm text-accent-foreground">
                Search
              </button>
              <button
                type="button"
                onClick={pinSearch}
                className="flex items-center gap-1 whitespace-nowrap rounded-md border border-border px-2.5 py-1.5 text-xs hover:border-accent"
                title="Show this search as a row on Discover"
              >
                <Pin className="size-3.5" /> Pin as Discover row
              </button>
            </form>

            <div className="mt-2 flex min-h-6 shrink-0 flex-wrap items-center gap-1.5 text-xs">
              <span className="text-foreground-muted">{filters.collection ? "In collection order" : sortLabel}</span>
              {chips}
              {chips.length > 0 && (
                <button type="button" className="text-foreground-muted hover:text-foreground" onClick={() => { setSearchText(""); updateFilters(defaultFilters()); }}>
                  Clear all
                </button>
              )}
              <span className="ml-auto text-foreground-muted">
                {total > 0 && `${total.toLocaleString()} ${filters.creator || filters.collection ? "wallpapers" : "matches"}`}
              </span>
            </div>

            {error && (
              <div className="mt-2 flex items-start gap-3 rounded-lg border border-error/30 bg-error/10 p-3">
                <AlertCircle className="mt-0.5 size-4 shrink-0 text-error" />
                <p className="text-sm text-error">{error}</p>
              </div>
            )}

            <div className="mt-2 min-h-0 flex-1">
              <WallpaperGrid
                wallpapers={wallpapers}
                isLoading={loading}
                showInLibraryBadge={true}
                actions={actionHandlers}
                onLoadMore={handleLoadMore}
                hasMore={hasMore}
                emptyState={
                  <div className="py-12 text-center">
                    <p className="text-lg font-medium text-foreground-secondary">No wallpapers found</p>
                    <p className="mt-1 text-sm text-foreground-muted">Try removing a filter</p>
                  </div>
                }
              />
            </div>
          </div>
        </div>
      )}

      {/* Detail Modal */}
      <WallpaperDetail
        wallpaper={selectedWallpaper}
        open={detailOpen}
        onOpenChange={setDetailOpen}
        actions={actionHandlers}
      />

    </div>
  );
});

/** Removable chips for every active filter. */
function activeChips(f: BrowseFilters, set: (f: BrowseFilters) => void) {
  const chip = (key: string, label: string, onRemove: () => void, negative = false) => (
    <button
      key={key}
      type="button"
      onClick={onRemove}
      className={cn(
        "flex items-center gap-1 rounded-full border px-2 py-0.5",
        negative ? "border-error/50 bg-error/15" : "border-accent bg-accent/15",
      )}
    >
      {label}
      <X className="size-3 opacity-70" />
    </button>
  );
  const out = [];
  if (f.creator) out.push(chip("creator", `By ${f.creator.name}`, () => set({ ...f, creator: null })));
  if (f.collection) out.push(chip("collection", `Collection: ${f.collection.title}`, () => set({ ...f, collection: null })));
  if (f.text) out.push(chip("text", `“${f.text}”${f.exact ? " (exact)" : ""}`, () => set({ ...f, text: "", sort: f.sort === "relevance" ? "trend" : f.sort })));
  for (const key of ["type", "genre", "features"] as const) {
    for (const [tag, s] of Object.entries(f[key])) {
      out.push(
        chip(`${key}-${tag}`, s === -1 ? `not ${tag}` : tag, () => {
          const next = { ...f[key] };
          delete next[tag];
          set({ ...f, [key]: next });
        }, s === -1),
      );
    }
  }
  if (Object.values(f.genre).filter((v) => v === 1).length > 1) out.push(<span key="gm" className="text-foreground-muted">genres: match {f.genreMatchAll ? "all" : "any"}</span>);
  if (f.fitsMyMonitors) out.push(chip("fit", "Fits my monitors", () => set({ ...f, fitsMyMonitors: false })));
  for (const r of f.resolutions) out.push(chip(`res-${r}`, r, () => set({ ...f, resolutions: f.resolutions.filter((x) => x !== r) })));
  if (!(f.ages.length === 1 && f.ages[0] === "Everyone")) out.push(chip("ages", f.ages.join(" + "), () => set({ ...f, ages: ["Everyone"] })));
  if (f.released !== "any") out.push(chip("rel", `Released: past ${f.released}`, () => set({ ...f, released: "any" })));
  if (f.updated !== "any") out.push(chip("upd", `Updated: past ${f.updated}`, () => set({ ...f, updated: "any" })));
  if (f.hideOwned) out.push(chip("own", "Not in my library", () => set({ ...f, hideOwned: false })));
  if (f.includePresets) out.push(chip("pre", "Including presets", () => set({ ...f, includePresets: false })));
  return out;
}
