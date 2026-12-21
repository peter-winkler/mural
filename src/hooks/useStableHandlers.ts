import { useLayoutEffect, useMemo, useRef } from "react";

type AnyHandler = (...args: never[]) => unknown;

/**
 * The same handler object on every render, whose functions call the latest
 * handlers passed in. Lets memoised children (wallpaper cards) skip
 * re-rendering when only the parent's closures changed. Which handlers are
 * present is kept as given, since menus show an action only when it has one.
 */
export function useStableHandlers<T extends object>(handlers: T): T {
  const latest = useRef(handlers);
  useLayoutEffect(() => {
    latest.current = handlers;
  });
  const present = Object.entries(handlers)
    .filter(([, handler]) => handler !== undefined)
    .map(([key]) => key)
    .sort()
    .join(",");
  return useMemo(() => {
    const stable: Record<string, AnyHandler> = {};
    for (const key of present ? present.split(",") : []) {
      stable[key] = (...args) => (latest.current as Record<string, AnyHandler | undefined>)[key]?.(...args);
    }
    return stable as T;
  }, [present]);
}
