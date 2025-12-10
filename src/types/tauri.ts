import { apiCall } from '../utils/bridge';

// ============================================================================
// Core Data Types
// ============================================================================

export interface WorkshopItem {
  publishedfileid: string;
  title: string;
  description?: string | null;
  creator: string;
  creator_appid?: number;
  consumer_appid: number;
  file_size: number;
  preview_url: string;
  time_created: number;
  time_updated: number;
  visibility: number;
  banned: number;
  ban_reason?: string;
  subscriptions: number;
  favorited: number;
  lifetime_subscriptions: number;
  lifetime_favorited: number;
  views: number;
  tags?: WorkshopTag[];
  vote_data?: VoteData;
}

export interface WorkshopTag {
  tag: string;
  display_name?: string;
}

export interface VoteData {
  score: number;
  votes_up: number;
  votes_down: number;
}

export interface Wallpaper {
  id: number;
  workshop_id: string;
  title: string;
  description: string;
  author: string;
  file_path: string;
  preview_path: string;
  downloaded_at: string;
  last_used_at?: string;
  is_favorite: boolean;
  tags: string[];
}

export interface NewWallpaper {
  workshop_id: string;
  title: string;
  description: string;
  author: string;
  file_path: string;
  preview_path: string;
  tags: string[];
}

export type LibrarySortBy = 'recently_added' | 'recently_used' | 'title' | 'author';

export interface WallpaperFilter {
  query?: string;
  favorite_only?: boolean;
  tags?: string[];
  collection_id?: number;
  sort_by?: LibrarySortBy;
}

export interface Collection {
  id: number;
  name: string;
  created_at: string;
}

export interface LibraryStats {
  total_wallpapers: number;
  total_favorites: number;
  total_collections: number;
  total_downloads: number;
}

export interface WallpaperConfig {
  fps: number;
  quality_preset: 'Low' | 'Medium' | 'High';
  audio_enabled: boolean;
  volume: number;
  mouse_input_enabled: boolean;
  auto_pause_on_battery: boolean;
  auto_pause_on_fullscreen: boolean;
}

export interface ServiceStatus {
  installed: boolean;
  enabled: boolean;
  running: boolean;
}

// ============================================================================
// Workshop API Commands
// ============================================================================

export type SortType = 'popular' | 'recent' | 'trending';

/** Time period for filtering workshop results (in days) */
export type TimePeriod = 1 | 3 | 7 | null;

export async function searchWorkshop(
  query: string | null,
  page: number,
  perPage: number,
  tags: string[],
  sortBy?: SortType,
  days?: TimePeriod
): Promise<WorkshopItem[]> {
  return apiCall('search_workshop', { query, page, perPage, tags, sortBy, days });
}

export async function getWorkshopDetails(workshopIds: string[]): Promise<WorkshopItem[]> {
  return apiCall('get_workshop_details', { workshopIds });
}

export async function getPopularWorkshop(count: number, sortBy?: SortType, days?: TimePeriod): Promise<WorkshopItem[]> {
  return apiCall('get_popular_workshop', { count, sortBy, days });
}

export async function getRecentWorkshop(count: number): Promise<WorkshopItem[]> {
  return apiCall('get_recent_workshop', { count });
}

/**
 * Unsubscribe from a Steam Workshop item.
 * This removes the wallpaper from your Steam subscriptions and deletes local files.
 * Requires Steam API key to be configured.
 * @param workshopId - The workshop item ID
 * @param deleteFiles - Whether to delete local files (default: true)
 */
export async function unsubscribeFromWorkshop(workshopId: string, deleteFiles: boolean = true): Promise<void> {
  return apiCall('unsubscribe_from_workshop', { workshopId, deleteFiles });
}

export async function downloadPreviewImage(url: string): Promise<number[]> {
  return apiCall('download_preview_image', { url });
}

// ============================================================================
// Download Commands
// ============================================================================

export type DownloadStatus = 'pending' | 'connecting' | 'downloading' | 'complete' | 'failed';

export interface DownloadProgress {
  workshop_id: string;
  status: DownloadStatus;
  message?: string | null;
  bytes_downloaded?: number | null;
}

export async function downloadWallpaper(workshopId: string): Promise<string> {
  return apiCall('download_wallpaper', { workshopId });
}

export async function getDownloadProgress(workshopId: string): Promise<DownloadProgress | null> {
  return apiCall('get_download_progress', { workshopId });
}

export async function isWallpaperDownloaded(workshopId: string): Promise<boolean> {
  return apiCall('is_wallpaper_downloaded', { workshopId });
}

export async function listDownloadedWallpapers(): Promise<string[]> {
  return apiCall('list_downloaded_wallpapers');
}

export async function getWallpaperPath(workshopId: string): Promise<string> {
  return apiCall('get_wallpaper_path', { workshopId });
}

// ============================================================================
// Wallpaper Manager Commands
// ============================================================================

export async function startWallpaper(wallpaperPath: string): Promise<void> {
  return apiCall('start_wallpaper', { wallpaperPath });
}

export async function stopWallpaper(): Promise<void> {
  return apiCall('stop_wallpaper');
}

export async function pauseWallpaper(): Promise<void> {
  return apiCall('pause_wallpaper');
}

export async function resumeWallpaper(): Promise<void> {
  return apiCall('resume_wallpaper');
}

export async function isWallpaperRunning(): Promise<boolean> {
  return apiCall('is_wallpaper_running');
}

export async function getCurrentWallpaper(): Promise<string | null> {
  return apiCall('get_current_wallpaper');
}

export async function detectRunningWallpaper(): Promise<string | null> {
  return apiCall('detect_running_wallpaper');
}

export async function updateWallpaperConfig(config: WallpaperConfig): Promise<void> {
  return apiCall('update_wallpaper_config', { config });
}

export async function getWallpaperConfig(): Promise<WallpaperConfig> {
  return apiCall('get_wallpaper_config');
}

// ============================================================================
// Preview Commands
// ============================================================================

export async function startPreview(wallpaperPath: string): Promise<void> {
  return apiCall('start_preview', { wallpaperPath });
}

export async function stopPreview(): Promise<void> {
  return apiCall('stop_preview');
}

export async function isPreviewRunning(): Promise<boolean> {
  return apiCall('is_preview_running');
}

// ============================================================================
// Wallpaper Warnings
// ============================================================================

/**
 * Represents a compatibility warning from linux-wallpaperengine
 */
export interface WallpaperWarning {
  category: string;
  message: string;
}

/**
 * Get all warnings from the current wallpaper/preview.
 * Warnings indicate features that may not work correctly.
 */
export async function getWallpaperWarnings(): Promise<WallpaperWarning[]> {
  return apiCall('get_wallpaper_warnings');
}

/**
 * Clear all wallpaper warnings.
 */
export async function clearWallpaperWarnings(): Promise<void> {
  return apiCall('clear_wallpaper_warnings');
}

/**
 * Check if wallpaper is currently being managed by systemd service.
 * Returns true if using service mode, false if using direct process spawning.
 */
export async function isUsingService(): Promise<boolean> {
  return apiCall('is_using_service');
}

// ============================================================================
// Library Database Commands
// ============================================================================

export async function refreshLibraryAuthorNames(): Promise<number> {
  return apiCall('refresh_library_author_names');
}

export async function addToLibrary(wallpaper: NewWallpaper): Promise<number> {
  return apiCall('add_to_library', { wallpaper });
}

export async function getLibraryWallpaper(id: number): Promise<Wallpaper | null> {
  return apiCall('get_library_wallpaper', { id });
}

export async function getLibraryWallpaperByWorkshopId(workshopId: string): Promise<Wallpaper | null> {
  return apiCall('get_library_wallpaper_by_workshop_id', { workshopId });
}

export async function listLibrary(filter: WallpaperFilter): Promise<Wallpaper[]> {
  return apiCall('list_library', { filter });
}

export async function toggleFavorite(id: number): Promise<boolean> {
  return apiCall('toggle_favorite', { id });
}

export async function deleteFromLibrary(id: number): Promise<void> {
  return apiCall('delete_from_library', { id });
}

export async function createCollection(name: string): Promise<number> {
  return apiCall('create_collection', { name });
}

export async function listCollections(): Promise<Collection[]> {
  return apiCall('list_collections');
}

export async function deleteCollection(id: number): Promise<void> {
  return apiCall('delete_collection', { id });
}

export async function addToCollection(collectionId: number, wallpaperId: number): Promise<void> {
  return apiCall('add_to_collection', { collectionId, wallpaperId });
}

export async function getLibraryStats(): Promise<LibraryStats> {
  return apiCall('get_library_stats');
}

// ============================================================================
// System Service Commands
// ============================================================================

export async function installService(): Promise<void> {
  return apiCall('install_service');
}

export async function enableService(): Promise<void> {
  return apiCall('enable_service');
}

export async function disableService(): Promise<void> {
  return apiCall('disable_service');
}

export async function startService(): Promise<void> {
  return apiCall('start_service');
}

export async function stopService(): Promise<void> {
  return apiCall('stop_service');
}

export async function getServiceStatus(): Promise<ServiceStatus> {
  return apiCall('get_service_status');
}

// ============================================================================
// Steam Auth Commands
// ============================================================================

export async function checkSteamInstallation(): Promise<boolean> {
  return apiCall('check_steam_installation');
}

export async function checkSteamcmdInstallation(): Promise<boolean> {
  return apiCall('check_steamcmd_installation');
}

// ============================================================================
// Steam Credentials & Auth Commands
// ============================================================================

export type AuthStatus = 'not_connected' | 'connecting' | 'waiting_for_2fa' | 'authenticated' | 'failed' | 'anonymous';

export interface AuthStatusInfo {
  status: AuthStatus;
  username?: string | null;
  error?: string | null;
  /** Whether we're using cached authentication (no 2FA required for future logins) */
  using_cached_auth: boolean;
  /** Whether credentials are stored in the system keyring */
  has_stored_credentials: boolean;
}

export async function storeSteamCredentials(username: string, password: string): Promise<void> {
  return apiCall('store_steam_credentials', { username, password });
}

export async function hasSteamCredentials(): Promise<boolean> {
  return apiCall('has_steam_credentials');
}

export async function deleteSteamCredentials(): Promise<void> {
  return apiCall('delete_steam_credentials');
}

export async function authenticateSteam(
  username: string,
  password: string,
  storeCredentials: boolean
): Promise<void> {
  return apiCall('authenticate_steam', { username, password, storeCredentials });
}

export async function getSteamAuthStatus(): Promise<AuthStatusInfo> {
  return apiCall('get_steam_auth_status');
}

/**
 * Retry authentication with stored credentials.
 * Use this after approving Steam Guard on your mobile device.
 */
export async function retrySteamAuth(): Promise<void> {
  return apiCall('retry_steam_auth');
}

/**
 * Disconnect the current Steam session.
 * This clears authentication state and allows re-authentication with different credentials.
 */
export async function disconnectSteam(): Promise<void> {
  return apiCall('disconnect_steam');
}

// ============================================================================
// Dev Logs Commands
// ============================================================================

export type LogLevel = 'TRACE' | 'DEBUG' | 'INFO' | 'WARN' | 'ERROR';

export interface LogEntry {
  timestamp: string;
  level: string;
  target: string;
  message: string;
}

/**
 * Get recent log entries from the in-memory log buffer.
 * @param count Optional number of recent entries to fetch. If not provided, returns all.
 */
export async function getLogs(count?: number): Promise<LogEntry[]> {
  // Only pass count if defined, otherwise pass empty object
  return apiCall('get_logs', count !== undefined ? { count } : {});
}

/**
 * Get log entries since a specific timestamp.
 * @param sinceTimestamp ISO 8601 timestamp to get logs after
 */
export async function getLogsSince(sinceTimestamp: string): Promise<LogEntry[]> {
  // Rust expects snake_case: since_timestamp
  return apiCall('get_logs_since', { since_timestamp: sinceTimestamp });
}

/**
 * Clear all log entries from the in-memory buffer.
 */
export async function clearLogs(): Promise<void> {
  return apiCall('clear_logs');
}

/**
 * Get the count of log entries in the buffer.
 */
export async function getLogCount(): Promise<number> {
  return apiCall('get_log_count');
}

// ============================================================================
// Theme Commands
// ============================================================================

export interface GtkThemeColors {
  theme_name: string;
  background: string;
  background_secondary: string;
  surface: string;
  surface_hover: string;
  border: string;
  foreground: string;
  foreground_secondary: string;
  foreground_muted: string;
  accent: string;
  success: string;
  warning: string;
  error: string;
}

/**
 * Get the current GTK theme colors.
 * Extracts colors from the active GTK theme CSS.
 */
export async function getThemeColors(): Promise<GtkThemeColors> {
  return apiCall('get_theme_colors');
}

/**
 * Check if running on a tiling window manager (Hyprland, Sway, i3, etc.)
 * These WMs typically provide their own window decorations.
 */
export async function isTilingWm(): Promise<boolean> {
  return apiCall('is_tiling_wm');
}

// ============================================================================
// Steam API Key Management Commands
// ============================================================================

/**
 * Check if a Steam API key is configured (stored in system keyring).
 */
export async function hasSteamApiKey(): Promise<boolean> {
  return apiCall('has_steam_api_key');
}

/**
 * Get the Steam API key in masked format for display (e.g., "4B0A...7FD").
 * Returns null if no key is stored.
 */
export async function getSteamApiKeyMasked(): Promise<string | null> {
  return apiCall('get_steam_api_key_masked');
}

/**
 * Store the Steam API key in the system keyring.
 * This key is used for Workshop search functionality.
 * @param apiKey The Steam Web API key to store
 */
export async function setSteamApiKey(apiKey: string): Promise<void> {
  return apiCall('set_steam_api_key', { apiKey });
}

/**
 * Clear the Steam API key from the system keyring.
 */
export async function clearSteamApiKey(): Promise<void> {
  return apiCall('clear_steam_api_key');
}
