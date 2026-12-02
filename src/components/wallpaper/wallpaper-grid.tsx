import { useCallback } from "react";
import { cn } from "@/lib/utils";
import {
  WallpaperCard,
  WallpaperCardSkeleton,
  type WallpaperData,
  type Collection,
} from "./wallpaper-card";

interface WallpaperGridProps {
  wallpapers: WallpaperData[];
  collections?: Collection[];
  isLoading?: boolean;
  showWorkshopActions?: boolean;
  showLibraryActions?: boolean;
  onApply: (wallpaper: WallpaperData) => void;
  onPreview?: (wallpaper: WallpaperData) => void;
  onViewDetails: (wallpaper: WallpaperData) => void;
  onToggleFavorite?: (wallpaper: WallpaperData) => void;
  onUnsubscribe?: (wallpaper: WallpaperData) => void;
  onAddToCollection?: (wallpaper: WallpaperData, collectionId: number) => void;
  onOpenInWorkshop?: (wallpaper: WallpaperData) => void;
  onConvertToMural?: (wallpaper: WallpaperData) => void;
  onApplyOriginal?: (wallpaper: WallpaperData) => void;
  onDelete?: (wallpaper: WallpaperData) => void;
  onLoadMore?: () => void;
  hasMore?: boolean;
  emptyState?: React.ReactNode;
  className?: string;
}

export function WallpaperGrid({
  wallpapers,
  collections = [],
  isLoading = false,
  showWorkshopActions = false,
  showLibraryActions = false,
  onApply,
  onPreview,
  onViewDetails,
  onToggleFavorite,
  onUnsubscribe,
  onAddToCollection,
  onOpenInWorkshop,
  onConvertToMural,
  onApplyOriginal,
  onDelete,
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
              showWorkshopActions={showWorkshopActions}
              showLibraryActions={showLibraryActions}
              onApply={onApply}
              onPreview={onPreview}
              onViewDetails={onViewDetails}
              onToggleFavorite={onToggleFavorite}
              onUnsubscribe={onUnsubscribe}
              onAddToCollection={onAddToCollection}
              onOpenInWorkshop={onOpenInWorkshop}
              onConvertToMural={onConvertToMural}
              onApplyOriginal={onApplyOriginal}
              onDelete={onDelete}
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
