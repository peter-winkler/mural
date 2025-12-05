import { useEffect, useRef, useCallback } from 'react';

interface UseInfiniteScrollOptions {
  /**
   * Callback fired when user scrolls near the bottom
   */
  onLoadMore: () => void;

  /**
   * Whether there are more items to load
   */
  hasMore: boolean;

  /**
   * Whether currently loading
   */
  isLoading: boolean;

  /**
   * Distance from bottom to trigger load (in pixels)
   * Default: 100
   */
  threshold?: number;
}

/**
 * Hook for infinite scroll implementation using IntersectionObserver
 *
 * Usage:
 * ```tsx
 * const sentinelRef = useInfiniteScroll({
 *   onLoadMore: () => loadNextPage(),
 *   hasMore: hasMoreItems,
 *   isLoading: loading
 * });
 *
 * return (
 *   <div>
 *     {items.map(item => <Item key={item.id} {...item} />)}
 *     <div ref={sentinelRef} />
 *   </div>
 * );
 * ```
 */
export function useInfiniteScroll({
  onLoadMore,
  hasMore,
  isLoading,
  threshold = 100,
}: UseInfiniteScrollOptions) {
  const sentinelRef = useRef<HTMLDivElement>(null);
  const observerRef = useRef<IntersectionObserver | null>(null);

  const handleObserver = useCallback(
    (entries: IntersectionObserverEntry[]) => {
      const target = entries[0];

      // Only trigger if:
      // 1. Sentinel is visible
      // 2. Not currently loading
      // 3. There are more items to load
      if (target.isIntersecting && !isLoading && hasMore) {
        onLoadMore();
      }
    },
    [onLoadMore, isLoading, hasMore]
  );

  useEffect(() => {
    // Create observer with rootMargin to trigger before element is visible
    const observer = new IntersectionObserver(handleObserver, {
      root: null, // viewport
      rootMargin: `${threshold}px`, // trigger when within threshold pixels
      threshold: 0.1, // trigger when 10% visible
    });

    observerRef.current = observer;

    // Start observing the sentinel element
    if (sentinelRef.current) {
      observer.observe(sentinelRef.current);
    }

    // Cleanup
    return () => {
      if (observerRef.current) {
        observerRef.current.disconnect();
      }
    };
  }, [handleObserver, threshold]);

  return sentinelRef;
}
