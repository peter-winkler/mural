import { useCallback } from "react";
import { cn } from "@/lib/utils";
import {
  WallpaperCard,
  WallpaperCardSkeleton,
  type WallpaperData,
  type Collection,
} from "./wallpaper-card";
import type { WallpaperActionHandlers } from "./wallpaper-actions";

interface WallpaperGridProps {
  wallpapers: WallpaperData[];
  collections?: Collection[];
  isLoading?: boolean;
  showInLibraryBadge?: boolean;
  actions: WallpaperActionHandlers;
  onLoadMore?: () => void;
  hasMore?: boolean;
  emptyState?: React.ReactNode;
  className?: string;
}

/** One empty list for every grid without collections, so memoised cards see the same prop. */
const NO_COLLECTIONS: Collection[] = [];

export function WallpaperGrid({
  wallpapers,
  collections = NO_COLLECTIONS,
  isLoading = false,
  showInLibraryBadge = false,
  actions,
  onLoadMore,
  hasMore = false,
  emptyState,
  className,
}: WallpaperGridProps) {
  // Intersection observer for infinite scroll
  const loadMoreCallback = useCallback(
    (node: HTMLDivElement | null) => {
      if (!node || !onLoadMore || !hasMore || isLoading) return;

      const observer = new IntersectionObserver(
        (entries) => {
          if (entries[0].isIntersecting && hasMore && !isLoading) {
            onLoadMore();
          }
        },
        { threshold: 0.1 }
      );

      observer.observe(node);
      return () => observer.disconnect();
    },
    [onLoadMore, hasMore, isLoading]
  );

  // Empty state
  if (!isLoading && wallpapers.length === 0) {
    return (
      <div className={cn("flex h-full items-center justify-center", className)}>
        {emptyState || (
          <div className="text-center">
            <p className="text-lg font-medium text-foreground-secondary">
              No wallpapers found
            </p>
            <p className="text-sm text-foreground-muted">
              Try adjusting your search or filters
            </p>
          </div>
        )}
      </div>
    );
  }

  return (
    <div className={cn("h-full overflow-y-auto", className)}>
      {/* CSS Grid with auto-fill for dynamic columns */}
      {/* Cards have min 280px width, expand to fill available space */}
      {/* Gap is fixed at 16px */}
      {/* contain: layout isolates repaints for better resize performance */}
      <div
        className="grid gap-4"
        style={{
          gridTemplateColumns: "repeat(auto-fill, minmax(280px, 1fr))",
          contain: "layout style",
        }}
      >
        {wallpapers.map((wallpaper) => (
          <div key={wallpaper.id}>
            <WallpaperCard
              wallpaper={wallpaper}
              collections={collections}
              showInLibraryBadge={showInLibraryBadge}
              actions={actions}
            />
          </div>
        ))}

        {/* Loading skeletons for initial load */}
        {isLoading &&
          wallpapers.length === 0 &&
          Array.from({ length: 12 }).map((_, i) => (
            <WallpaperCardSkeleton key={`skeleton-${i}`} />
          ))}
      </div>

      {/* Load more trigger */}
      {hasMore && (
        <div
          ref={loadMoreCallback}
          className="flex justify-center py-8"
        >
          {isLoading ? (
            <div className="flex items-center gap-2 text-foreground-muted">
              <div className="size-5 animate-spin rounded-full border-2 border-border border-t-accent" />
              <span className="text-sm">Loading more...</span>
            </div>
          ) : (
            <div className="h-8" />
          )}
        </div>
      )}
    </div>
  );
}
