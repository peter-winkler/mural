import { useSyncExternalStore } from "react";

function subscribe(onChange: () => void) {
  document.addEventListener("visibilitychange", onChange);
  return () => document.removeEventListener("visibilitychange", onChange);
}

/** Whether the window is shown now; for pollers outside React state. */
export function isPageVisible(): boolean {
  return document.visibilityState !== "hidden";
}

/** Whether the window is shown. Polls gate on it so a hidden window costs nothing. */
export function usePageVisible(): boolean {
  return useSyncExternalStore(subscribe, isPageVisible);
}
