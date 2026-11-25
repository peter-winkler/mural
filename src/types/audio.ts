/**
 * TypeScript types for Mural's audio reactivity system.
 * Mirrors the Rust structs in src-tauri/src/audio/mod.rs.
 */

import { apiCall } from "../utils/bridge";

// ─── State ────────────────────────────────────────────────────────────────────

/** Instantaneous audio analysis snapshot returned by get_audio_state. */
export interface AudioState {
  /** True while the capture thread is running. */
  enabled: boolean;
  /** 20–250 Hz energy, 0.0–1.0. */
  bass: number;
  /** 250–4000 Hz energy, 0.0–1.0. */
  mid: number;
  /** 4000–20000 Hz energy, 0.0–1.0. */
  high: number;
  /** Overall RMS amplitude, 0.0–1.0. */
  amplitude: number;
  /** 32 log-spaced frequency bands (20 Hz – 20 kHz), each 0.0–1.0. */
  bands: number[];
  /**
   * The levels above use automatic gain (independent of system volume);
   * `raw` carries the same levels at fixed gain. See docs/mural-format.md.
   */
  raw: AudioLevels;
}

export interface AudioLevels {
  bass: number;
  mid: number;
  high: number;
  amplitude: number;
  bands: number[];
}

// ─── Commands ─────────────────────────────────────────────────────────────────

/**
 * Start audio capture.
 *
 * @param deviceName Optional substring of the device name to use.
 *   If omitted, prefers monitor/loopback sources, then default input.
 */
export async function startAudioCapture(deviceName?: string): Promise<void> {
  return apiCall("start_audio_capture", { device_name: deviceName ?? null });
}

/** Stop audio capture and zero all audio state. */
export async function stopAudioCapture(): Promise<void> {
  return apiCall("stop_audio_capture", {});
}

/** Returns true if audio capture is currently running. */
export async function isAudioCapturing(): Promise<boolean> {
  return apiCall("is_audio_capturing", {});
}

/**
 * Returns the current audio analysis snapshot.
 * Poll this at animation-frame rate to drive `window.MuralAudio`.
 */
export async function getAudioState(): Promise<AudioState> {
  return apiCall("get_audio_state", {});
}

/**
 * Returns the names of all available audio input devices.
 * Names containing "monitor" are loopback sources for system audio capture.
 */
export async function listAudioDevices(): Promise<string[]> {
  return apiCall("list_audio_devices", {});
}
