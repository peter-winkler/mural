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
  /** "steam_workshop", "mural_created" or "mural_store". */
  source?: string;
  mural_version?: string;
  /** The converted (native) version of this Workshop wallpaper, if any. */
  native_path?: string;
  /** null = automatic (native unless rated major), else "native" / "wallpaper_engine". */
  preferred_engine?: string | null;
  /** Fidelity verdict of the native version, when it has one. */
  native_fidelity?: { level: 'faithful' | 'minor' | 'major'; problems?: string[] };
}

/** Where a converted wallpaper came from (mural.json `source`). */
export interface ManifestSource {
  kind: string;
  workshop_id?: string;
  original_path: string;
  converted_at: string;
  /** What the converter could not reproduce (absent for older conversions). */
  fidelity?: { level: 'faithful' | 'minor' | 'major'; problems?: string[] };
  converter: string;
}

/** The directory to play for a Workshop item: its native version unless the
 *  user chose the original. */
export async function resolvePlayPath(workshopId: string, originalPath: string): Promise<string> {
  return apiCall('resolve_play_path', { workshopId, originalPath });
}

/** Remember which engine plays a library wallpaper (null = native). */
export async function setPreferredEngine(
  id: number,
  engine: 'native' | 'wallpaper_engine' | null,
): Promise<void> {
  return apiCall('set_preferred_engine', { id, engine });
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

export type ScalingMode = 'Default' | 'Stretch' | 'Fit' | 'Fill';
export type ClampingMode = 'Default' | 'Clamp' | 'Border' | 'Repeat';

export interface WallpaperConfig {
  fps: number;
  quality_preset: 'Low' | 'Medium' | 'High';
  audio_enabled: boolean;
  volume: number;
  mouse_input_enabled: boolean;
  auto_pause_on_battery: boolean;
  auto_pause_on_fullscreen: boolean;
  monitor?: string | null;
  // Visual settings
  parallax_enabled: boolean;
  scaling: ScalingMode;
  clamping: ClampingMode;
  // Audio settings
  no_automute: boolean;
  audio_processing_enabled: boolean;
  // Behavior
  no_fullscreen_pause: boolean;
}

export interface MonitorInfo {
  name: string;
  width: number;
  height: number;
  primary: boolean;
}

export interface ServiceStatus {
  installed: boolean;
  enabled: boolean;
  running: boolean;
}

/** Result of one wallpiper prerequisite probe. */
export type WallpiperCheckStatus = 'ok' | 'warn' | 'fail' | 'info';

export interface WallpiperCheck {
  id: string;
  label: string;
  status: WallpiperCheckStatus;
  detail: string;
  hint: string | null;
}

/** Read-only readiness report for the optional wallpiper renderer. */
export interface WallpiperStatus {
  ready: boolean;
  checks: WallpiperCheck[];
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

export type WallpaperEngine = 'native' | 'wallpaper_engine';

export interface WallpaperDescription {
  engine: WallpaperEngine;
  title?: string | null;
  workshop_id?: string | null;
}

/** How a wallpaper directory plays: Mural's own renderer or linux-wallpaperengine. */
export async function describeWallpaper(path: string): Promise<WallpaperDescription> {
  return apiCall('describe_wallpaper', { path });
}

export async function detectRunningWallpaper(): Promise<string | null> {
  return apiCall('detect_running_wallpaper');
}

export async function updateWallpaperConfig(config: WallpaperConfig): Promise<boolean> {
  return apiCall('update_wallpaper_config', { config });
}

export async function getWallpaperConfig(): Promise<WallpaperConfig> {
  return apiCall('get_wallpaper_config');
}

export async function getAvailableMonitors(): Promise<MonitorInfo[]> {
  return apiCall('get_available_monitors');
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
// Native Mural Wallpaper (Phase 2 / mural-runtime)
// ============================================================================

/** Returns true when the current wallpaper is running via mural-runtime (not lwe). */
export async function isUsingNativeRuntime(): Promise<boolean> {
  return apiCall('is_using_native_runtime');
}

/** Push a live property update to the running mural-runtime wallpaper. No-op for lwe wallpapers. */
export async function setWallpaperProperty(name: string, value: unknown): Promise<void> {
  return apiCall('set_wallpaper_property', { name, value });
}

/** Read default property values from a Mural wallpaper's mural.json. */
export async function getNativeWallpaperProperties(wallpaperPath: string): Promise<Record<string, unknown>> {
  return apiCall('get_native_wallpaper_properties', { wallpaperPath });
}

/** Reload the WebView in the running mural-runtime wallpaper. No-op for lwe wallpapers. */
export async function reloadWallpaper(): Promise<void> {
  return apiCall('reload_wallpaper');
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

export async function refreshLibraryPreviews(): Promise<number> {
  return apiCall('refresh_library_previews');
}

// --- Preview file server ---

let _previewServerPort: number | null = null;

export async function initPreviewServerPort(): Promise<void> {
  _previewServerPort = await apiCall<number>('get_preview_server_port');
}

/** Convert an absolute local file path to a URL served by the in-process
 *  file server.  Falls back to an empty string if the port isn't ready yet. */
export function localFileUrl(filePath: string): string {
  if (_previewServerPort === null || _previewServerPort === 0) return '';
  return `http://127.0.0.1:${_previewServerPort}/file?path=${encodeURIComponent(filePath)}`;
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

/** Favourites and collections of wallpapers made in Studio, keyed by path. */
export interface PathMarks {
  favorites: string[];
  /** [collection id, project path] */
  collections: [number, string][];
}

export async function togglePathFavorite(path: string): Promise<boolean> {
  return apiCall('toggle_path_favorite', { path });
}

export async function addPathToCollection(collectionId: number, path: string): Promise<void> {
  return apiCall('add_path_to_collection', { collectionId, path });
}

export async function getPathMarks(): Promise<PathMarks> {
  return apiCall('get_path_marks');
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

/** Check whether the host could run the wallpiper renderer (nothing is started). */
export async function getWallpiperStatus(): Promise<WallpiperStatus> {
  return apiCall('get_wallpiper_status');
}

// ============================================================================
// Steam account (DepotDownloader sign-in)
// ============================================================================

export type SteamSignInState =
  | { state: 'idle' }
  | { state: 'connecting' }
  /** Scan with the Steam app; rows of modules, true is dark. */
  | { state: 'qr'; rows: boolean[][] }
  /** Approve the sign-in in the Steam app. */
  | { state: 'approve' }
  | { state: 'code'; email?: string | null; previous_wrong: boolean }
  | { state: 'failed'; message: string };

export interface SteamStatus {
  /** DepotDownloader was found. */
  available: boolean;
  /** Account with a saved session, or the last one when it expired. */
  account?: string | null;
  /** The saved session was rejected; sign in again. */
  expired: boolean;
  owns_wallpaper_engine?: boolean | null;
  sign_in: SteamSignInState;
  /** Where Mural keeps its Workshop downloads. */
  library_dir: string;
}

export async function getSteamStatus(): Promise<SteamStatus> {
  return apiCall('get_steam_status');
}

export async function steamSignInQr(): Promise<void> {
  return apiCall('steam_sign_in_qr');
}

/** Password sign-in; approve in the Steam app, or with useCode type a Steam Guard code. The password is not kept. */
export async function steamSignInPassword(account: string, password: string, useCode: boolean): Promise<void> {
  return apiCall('steam_sign_in_password', { account, password, useCode });
}

export async function steamSignInCode(code: string): Promise<void> {
  return apiCall('steam_sign_in_code', { code });
}

export async function steamSignInCancel(): Promise<void> {
  return apiCall('steam_sign_in_cancel');
}

export async function steamSignOut(): Promise<void> {
  return apiCall('steam_sign_out');
}

/** Wallpaper Engine's shared assets (shaders, materials) that Workshop scenes need. */
export interface WallpaperEngineAssets {
  path?: string | null;
  /** "mural" = Mural's own copy, "steam" = a desktop Steam install. */
  source?: 'mural' | 'steam' | null;
  managed_bytes: number;
  /** Percent while installing or updating. */
  progress?: number | null;
  error?: string | null;
}

export async function getWallpaperEngineAssets(): Promise<WallpaperEngineAssets> {
  return apiCall('get_wallpaper_engine_assets');
}

/** Download or update the assets into Mural's folder; resolves when done. */
export async function installWallpaperEngineAssets(): Promise<void> {
  return apiCall('install_wallpaper_engine_assets');
}

export async function removeWallpaperEngineAssets(): Promise<void> {
  return apiCall('remove_wallpaper_engine_assets');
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
  return apiCall('get_logs_since', { sinceTimestamp });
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

// ============================================================================
// Creator Commands
// ============================================================================

export type WallpaperTypeStr = 'shader' | 'web' | 'video' | 'scene';

export type BlendMode =
  | 'normal' | 'add' | 'multiply' | 'screen' | 'overlay'
  | 'soft_light' | 'hard_light' | 'difference' | 'exclusion'
  | 'color_dodge' | 'color_burn' | 'lighten' | 'darken'
  | 'subtract' | 'vivid_light' | 'linear_light' | 'pin_light'
  | 'hue' | 'saturation' | 'color' | 'luminosity';

export type VideoFit = 'cover' | 'contain' | 'stretch';
export type LayerType = 'shader' | 'video' | 'image' | 'color' | 'text' | 'particle';

export type TextAlign = 'left' | 'center' | 'right';

export interface TextConfig {
  content: string;
  font_family: string;
  font_size: number;
  color: string;
  align: TextAlign;
  dynamic: boolean;
}

export interface LayerTransform {
  /** Screen-space centre [0,1]. Default [0.5, 0.5]. */
  origin:   [number, number];
  /** Scale relative to fullscreen. Default [1.0, 1.0]. */
  scale:    [number, number];
  /** Clockwise rotation in degrees. Default 0. */
  rotation: number;
  /** Pivot in layer-local [0,1]. Default [0.5, 0.5]. */
  anchor:   [number, number];
}

export const DEFAULT_TRANSFORM: LayerTransform = {
  origin:   [0.5, 0.5],
  scale:    [1.0, 1.0],
  rotation: 0,
  anchor:   [0.5, 0.5],
};

export interface SpriteSheet {
  cols: number;
  rows: number;
  fps: number;
  frame_count?: number;
}

export type TextureWrap = 'repeat' | 'clamp_to_edge' | 'mirrored_repeat';
export type TextureFilter = 'linear' | 'nearest';

export interface InputConfig {
  wrap?: TextureWrap;
  filter?: TextureFilter;
}

export interface WeParallax {
  enabled: boolean;
  amount: number;
  influence: number;
  delay: number;
  depth: [number, number];
}

export interface LayerDef {
  id: string;
  name: string;
  type: LayerType;
  src?: string;
  visible: boolean;
  opacity: number;
  blend_mode: BlendMode;
  properties?: Record<string, PropertyDef>;
  loop_video?: boolean;
  fit?: VideoFit;
  muted?: boolean;
  color?: string;
  /** Spatial transform. Omitted = identity (fullscreen, no rotation). */
  transform?: LayerTransform;
  /** Native Mural mouse-parallax strength. 0 = static. */
  parallax?: number;
  /** Converted Wallpaper Engine per-axis camera-parallax contract. */
  we_parallax?: WeParallax;
  /** iChannel inputs for shader layers: channel index (0-3) → source layer ID. */
  inputs?: Record<number, string>;
  /** Layer ID to use as an alpha mask (luminance → alpha multiplier). */
  mask_id?: string;
  /** Sprite sheet animation (image layers only). */
  sprite_sheet?: SpriteSheet;
  /** Text rendering config (text layers only). */
  text_config?: TextConfig;
  /** Per-channel texture sampling configuration (shader layers only). */
  input_configs?: Record<number, InputConfig>;
  /** Custom vertex shader filename relative to wallpaper dir (scene shader/particle layers only). */
  vertex_src?: string;
  /** Particle system configuration (particle layers only). */
  particle_config?: ParticleConfig;
  /** Additional shader passes (shader layers only). */
  passes?: ShaderPass[];
}

export interface ShaderPass {
  src: string;
  blend_mode: BlendMode;
  inputs?: Record<number, string>;
  properties?: Record<string, PropertyDef>;
}

export interface LayerGroup {
  id: string;
  name: string;
  collapsed?: boolean;
  layers: string[];
}

export interface ColorStop {
  t: number;
  color: string;
  alpha: number;
}

export interface ParticleConfig {
  count: number;
  lifetime: [number, number];
  sprite?: string;
  gravity: [number, number];
  speed: [number, number];
  size: [number, number];
  color_gradient: ColorStop[];
  emitter_type: string;
  rate: number;
}

export interface MuralManifest {
  version: string;
  type: WallpaperTypeStr;
  title: string;
  description: string;
  author: string;
  tags: string[];
  entry: string;
  preview?: string | null;
  audio: boolean;
  audio_gain?: 'auto' | 'fixed' | null;
  properties: Record<string, PropertyDef>;
  // video fields
  loop_video: boolean;
  fit: VideoFit;
  muted: boolean;
  // scene fields
  layers?: LayerDef[];
  groups?: LayerGroup[];
  property_groups?: { label: string; properties: string[] }[];
  /** Set on converted wallpapers; absent on ones made in Studio. */
  source?: ManifestSource;
}

export type PropertyDef =
  | { type: 'color'; label: string; default: string; uniform?: string }
  | { type: 'slider'; label: string; default: number; min: number; max: number; step?: number; uniform?: string }
  | { type: 'toggle'; label: string; default: boolean; uniform?: string }
  | { type: 'select'; label: string; default: string; options: { value: string; label: string }[]; uniform?: string }
  | { type: 'text'; label: string; default: string };

export interface CreatorWallpaper {
  path: string;
  manifest: MuralManifest;
}

export async function createWallpaper(title: string, wallpaperType: WallpaperTypeStr): Promise<CreatorWallpaper> {
  return apiCall('create_wallpaper', { title, wallpaperType });
}

/** Copy a converted wallpaper into a new Studio project of its own. */
export async function remixWallpaper(wallpaperPath: string): Promise<CreatorWallpaper> {
  return apiCall('remix_wallpaper', { wallpaperPath });
}

export async function listCreatorWallpapers(): Promise<CreatorWallpaper[]> {
  return apiCall('list_creator_wallpapers');
}

export async function getCreatorWallpaper(wallpaperPath: string): Promise<CreatorWallpaper> {
  return apiCall('get_creator_wallpaper', { wallpaperPath });
}

export async function readCreatorFile(wallpaperPath: string, filename: string): Promise<string> {
  return apiCall('read_creator_file', { wallpaperPath, filename });
}

export async function writeCreatorFile(wallpaperPath: string, filename: string, content: string): Promise<void> {
  return apiCall('write_creator_file', { wallpaperPath, filename, content });
}

export async function saveCreatorManifest(wallpaperPath: string, manifest: MuralManifest): Promise<void> {
  return apiCall('save_creator_manifest', { wallpaperPath, manifest });
}

export async function deleteCreatorWallpaper(wallpaperPath: string): Promise<void> {
  return apiCall('delete_creator_wallpaper', { wallpaperPath });
}

export async function getCreatorWallpaperKind(wallpaperPath: string): Promise<string> {
  return apiCall('get_creator_wallpaper_kind', { wallpaperPath });
}

export async function addSceneLayer(
  wallpaperPath: string,
  id: string,
  name: string,
  layerType: LayerType,
  src?: string,
): Promise<MuralManifest> {
  return apiCall('add_scene_layer', { wallpaperPath, id, name, layerType, src });
}

export async function removeSceneLayer(wallpaperPath: string, layerId: string): Promise<MuralManifest> {
  return apiCall('remove_scene_layer', { wallpaperPath, layerId });
}

export async function reorderSceneLayers(wallpaperPath: string, layerIds: string[]): Promise<MuralManifest> {
  return apiCall('reorder_scene_layers', { wallpaperPath, layerIds });
}

/**
 * Copy a file from anywhere on the filesystem into a wallpaper directory.
 * Returns the basename of the copied file (suitable for `src` / `entry`).
 */
export async function importCreatorFile(wallpaperPath: string, sourcePath: string): Promise<string> {
  return apiCall('import_creator_file', { wallpaperPath, sourcePath });
}

export type PreviewContent =
  | { type: "srcdoc"; content: string }
  | { type: "src";    url: string     };

/** Generate the preview for a Mural wallpaper. Returns null if not previewable. */
export async function generatePreviewHtml(wallpaperPath: string): Promise<PreviewContent | null> {
  return apiCall('generate_preview_html', { wallpaperPath });
}

// ============================================================================
// Community Store Commands
// ============================================================================

export interface StoreWallpaper {
  id: string;
  title: string;
  description: string;
  author_name: string;
  author_id: string;
  type: WallpaperTypeStr;
  entry: string;
  tags: string[];
  downloads: number;
  preview_url: string | null;
  created_at: string;
}

export interface StoreListParams {
  q?: string;
  wallpaper_type?: WallpaperTypeStr;
  sort?: 'newest' | 'popular';
  limit?: number;
  offset?: number;
}

export async function listStoreWallpapers(params: StoreListParams = {}): Promise<StoreWallpaper[]> {
  return apiCall('list_store_wallpapers', { params });
}

export async function getStoreWallpaper(id: string): Promise<StoreWallpaper> {
  return apiCall('get_store_wallpaper', { id });
}

/** Download and install a store wallpaper. Returns the local path. */
export async function installStoreWallpaper(id: string): Promise<string> {
  return apiCall('install_store_wallpaper', { id });
}

export async function isStoreWallpaperInstalled(id: string): Promise<boolean> {
  return apiCall('is_store_wallpaper_installed', { id });
}

/** Publish a locally-created wallpaper to the community store. Returns the store ID. */
export async function publishToStore(
  wallpaperPath: string,
  authorName: string,
  authorId: string,
): Promise<string> {
  return apiCall('publish_to_store', { wallpaperPath, authorName, authorId });
}

// ============================================================================
// Wallpaper Engine Conversion
// ============================================================================

export interface ConversionResult {
  /** Absolute path to the new Mural wallpaper directory. */
  path: string;
  /** Non-fatal warnings about skipped assets or unsupported features. */
  warnings: string[];
}

/**
 * Convert a downloaded Wallpaper Engine workshop directory to a Mural native
 * wallpaper.  Supports video, web, and scene types.
 *
 * @param wallpaperPath - Absolute path to the WE wallpaper directory containing project.json
 */
export async function convertWorkshopWallpaper(wallpaperPath: string): Promise<ConversionResult> {
  return apiCall('convert_workshop_wallpaper', { wallpaperPath });
}
