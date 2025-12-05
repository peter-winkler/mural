/**
 * Smart API bridge that automatically switches between Tauri invoke() and HTTP
 *
 * When running in Tauri: Uses native IPC via invoke()
 * When running in browser: Uses HTTP bridge server
 */

import { invoke } from '@tauri-apps/api/core';
import { shouldUseBridge, getBridgeUrl } from './env';

/**
 * Universal API call that works in both Tauri and browser contexts
 *
 * @param command - The Tauri command name (e.g., 'search_workshop')
 * @param args - Arguments object for the command
 * @returns Promise with the command result
 */
export async function apiCall<T>(command: string, args?: Record<string, any>): Promise<T> {
  if (shouldUseBridge()) {
    // Browser mode: Use HTTP bridge
    return callHttp<T>(command, args);
  } else {
    // Tauri mode: Use native invoke
    return invoke<T>(command, args);
  }
}

/**
 * Make HTTP call to bridge server
 */
async function callHttp<T>(command: string, args?: Record<string, any>): Promise<T> {
  const url = `${getBridgeUrl()}/${command}`;

  try {
    const response = await fetch(url, {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
      },
      body: JSON.stringify(args || {}),
    });

    if (!response.ok) {
      const error = await response.json().catch(() => ({ error: response.statusText }));
      throw new Error(error.error || `HTTP ${response.status}: ${response.statusText}`);
    }

    return await response.json();
  } catch (error) {
    if (error instanceof Error) {
      throw new Error(`Bridge API call failed (${command}): ${error.message}`);
    }
    throw error;
  }
}
