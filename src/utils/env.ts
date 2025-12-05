/**
 * Environment detection utilities for Tauri vs Browser context
 */

/**
 * Check if running in Tauri native window
 */
export function isTauriContext(): boolean {
  return (
    typeof window !== 'undefined' &&
    typeof (window as any).__TAURI__ !== 'undefined'
  );
}

/**
 * Check if running in browser (not Tauri)
 */
export function isBrowserContext(): boolean {
  return !isTauriContext();
}

/**
 * Get the HTTP bridge base URL for browser mode
 */
export function getBridgeUrl(): string {
  return 'http://127.0.0.1:3030/api';
}

/**
 * Check if HTTP bridge should be used
 * Use HTTP bridge when in browser AND in dev mode
 */
export function shouldUseBridge(): boolean {
  return isBrowserContext() && import.meta.env.DEV;
}
