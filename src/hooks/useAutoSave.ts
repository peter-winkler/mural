import { useState, useEffect, useRef, useCallback } from "react";

interface UseAutoSaveOptions {
  delay?: number;
}

/**
 * Explicit auto-save hook. Call `markDirty()` when the user makes a change
 * to schedule a debounced save. Call `reset()` when switching to a new item
 * (e.g., layer change) to cancel any pending saves.
 */
export function useAutoSave(
  saveFn: () => Promise<void>,
  options?: UseAutoSaveOptions
) {
  const delay = options?.delay ?? 800;
  const [isDirty, setIsDirty] = useState(false);
  const [isSaving, setIsSaving] = useState(false);
  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  // Always call the latest version of saveFn (avoids stale closures)
  const saveFnRef = useRef(saveFn);
  saveFnRef.current = saveFn;

  const markDirty = useCallback(() => {
    setIsDirty(true);
    if (timerRef.current) clearTimeout(timerRef.current);
    timerRef.current = setTimeout(async () => {
      timerRef.current = null;
      setIsSaving(true);
      try {
        await saveFnRef.current();
        setIsDirty(false);
      } catch {
        // saveFn is responsible for error toasts
      } finally {
        setIsSaving(false);
      }
    }, delay);
  }, [delay]);

  const reset = useCallback(() => {
    if (timerRef.current) {
      clearTimeout(timerRef.current);
      timerRef.current = null;
    }
    setIsDirty(false);
  }, []);

  const saveNow = useCallback(() => {
    if (timerRef.current) {
      clearTimeout(timerRef.current);
      timerRef.current = null;
    }
    saveFnRef.current();
  }, []);

  // Cancel timer on unmount
  useEffect(() => {
    return () => {
      if (timerRef.current) clearTimeout(timerRef.current);
    };
  }, []);

  return { isDirty, isSaving, markDirty, reset, saveNow };
}
