import type { MonitorInfo, WorkshopQuery, WorkshopSortKey } from "@/types/tauri";

/** Wallpaper Engine's Workshop tags (steamcommunity.com/app/431960/workshop). */
export const WE_TAGS = {
  type: ["Scene", "Video", "Web"],
  genre: [
    "Abstract", "Animal", "Anime", "Cartoon", "CGI", "Cyberpunk", "Fantasy", "Game", "Girls", "Guys",
    "Landscape", "Medieval", "Memes", "MMD", "Music", "Nature", "Pixel art", "Relaxing", "Retro",
    "Sci-Fi", "Sports", "Technology", "Television", "Vehicle", "Unspecified",
  ],
  features: [
    "Approved", "Audio responsive", "3D", "Customizable", "Puppet Warp", "HDR",
    "Media Integration", "User Shortcut", "Video Texture",
  ],
  age: ["Everyone", "Questionable", "Mature"],
  resolution: {
    Standard: ["Standard Definition", "1280 x 720", "1366 x 768", "1920 x 1080", "2560 x 1440", "3840 x 2160"],
    Ultrawide: ["Ultrawide Standard Definition", "Ultrawide 2560 x 1080", "Ultrawide 3440 x 1440"],
    Dual: ["Dual Standard Definition", "Dual 3840 x 1080", "Dual 5120 x 1440", "Dual 7680 x 2160"],
    Triple: ["Triple Standard Definition", "Triple 4096 x 768", "Triple 5760 x 1080", "Triple 7680 x 1440", "Triple 11520 x 2160"],
    Portrait: ["Portrait Standard Definition", "Portrait 720 x 1280", "Portrait 1080 x 1920", "Portrait 1440 x 2560", "Portrait 2160 x 3840"],
    Other: ["Other resolution", "Dynamic resolution"],
  } as Record<string, string[]>,
};

export const SORTS: { value: WorkshopSortKey; label: string }[] = [
  { value: "trend", label: "Trending" },
  { value: "top_rated", label: "Top rated (all time)" },
  { value: "most_subscribed", label: "Most subscribed" },
  { value: "most_upvoted", label: "Most upvoted" },
  { value: "newest", label: "Newest" },
  { value: "recently_updated", label: "Recently updated" },
  { value: "relevance", label: "Best match (search)" },
  { value: "friends_favorites", label: "Favourited by friends" },
];

export const TREND_WINDOWS: { days: number; label: string }[] = [
  { days: 1, label: "Today" },
  { days: 7, label: "Week" },
  { days: 30, label: "Month" },
  { days: 90, label: "3 months" },
  { days: 180, label: "6 months" },
  { days: 365, label: "Year" },
];

export type DateWindow = "any" | "week" | "month" | "year";
export const DATE_WINDOWS: { value: DateWindow; label: string; days: number }[] = [
  { value: "any", label: "Any time", days: 0 },
  { value: "week", label: "Past week", days: 7 },
  { value: "month", label: "Past month", days: 30 },
  { value: "year", label: "Past year", days: 365 },
];

/** 1 = required, -1 = excluded. */
export type TriState = Record<string, 1 | -1>;

/** Everything the Browse sidebar can set. Plain JSON so it can be pinned. */
export interface BrowseFilters {
  text: string;
  exact: boolean;
  sort: WorkshopSortKey;
  days: number;
  type: TriState;
  genre: TriState;
  genreMatchAll: boolean;
  features: TriState;
  resolutions: string[];
  fitsMyMonitors: boolean;
  ages: string[];
  released: DateWindow;
  updated: DateWindow;
  hideOwned: boolean;
  includePresets: boolean;
  creator?: { steamid: string; name: string } | null;
  collection?: { id: string; title: string } | null;
}

export const defaultFilters = (): BrowseFilters => ({
  text: "",
  exact: false,
  sort: "trend",
  days: 7,
  type: {},
  genre: {},
  genreMatchAll: false,
  features: {},
  resolutions: [],
  fitsMyMonitors: false,
  ages: ["Everyone"],
  released: "any",
  updated: "any",
  hideOwned: false,
  includePresets: false,
  creator: null,
  collection: null,
});

const pick = (t: TriState, v: 1 | -1) => Object.entries(t).filter(([, s]) => s === v).map(([k]) => k);

/** Workshop resolution tags a monitor matches. */
export function monitorTags(monitors: MonitorInfo[]): string[] {
  const all = Object.values(WE_TAGS.resolution).flat();
  const tags = new Set<string>(["Dynamic resolution"]);
  for (const m of monitors) {
    const [w, h] = [m.width, m.height];
    const plain = `${w} x ${h}`;
    const ratio = w / h;
    const name = ratio < 1 ? `Portrait ${plain}` : ratio > 2.1 ? `Ultrawide ${plain}` : plain;
    if (all.includes(name)) tags.add(name);
    else tags.add(ratio < 1 ? "Portrait Standard Definition" : ratio > 2.1 ? "Ultrawide Standard Definition" : "Standard Definition");
  }
  return [...tags];
}

const ago = (days: number) => Math.floor(Date.now() / 1000) - days * 86400;

export function toWorkshopQuery(f: BrowseFilters, page: number, perPage: number, monitors: MonitorInfo[]): WorkshopQuery {
  const anyOf: string[][] = [];
  const allTags = [...pick(f.type, 1), ...pick(f.features, 1)];
  // Several required types can't all hold; treat them as any-of.
  if (pick(f.type, 1).length > 1) {
    allTags.splice(0, pick(f.type, 1).length);
    anyOf.push(pick(f.type, 1));
  }
  const genres = pick(f.genre, 1);
  if (f.genreMatchAll) allTags.push(...genres);
  else if (genres.length) anyOf.push(genres);
  const res = f.fitsMyMonitors ? monitorTags(monitors) : f.resolutions;
  if (res.length) anyOf.push(res);
  const days = (w: DateWindow) => DATE_WINDOWS.find((d) => d.value === w)?.days ?? 0;
  return {
    text: f.text.trim() || null,
    exact: f.exact,
    sort: f.sort,
    days: f.sort === "trend" ? f.days : null,
    allTags,
    anyOf,
    excludedTags: [...pick(f.type, -1), ...pick(f.genre, -1), ...pick(f.features, -1)],
    ages: f.ages,
    includePresets: f.includePresets,
    createdAfter: days(f.released) ? ago(days(f.released)) : null,
    updatedAfter: days(f.updated) ? ago(days(f.updated)) : null,
    creator: f.creator?.steamid ?? null,
    collection: f.collection?.id ?? null,
    page,
    perPage,
  };
}

/** Number of active filters, for badges and "Clear all". */
export function activeCount(f: BrowseFilters): number {
  return (
    Object.keys(f.type).length + Object.keys(f.genre).length + Object.keys(f.features).length +
    (f.fitsMyMonitors ? 1 : f.resolutions.length) +
    (f.ages.length === 1 && f.ages[0] === "Everyone" ? 0 : 1) +
    (f.released !== "any" ? 1 : 0) + (f.updated !== "any" ? 1 : 0) +
    (f.hideOwned ? 1 : 0) + (f.includePresets ? 1 : 0) + (f.creator ? 1 : 0) + (f.collection ? 1 : 0)
  );
}

// ---- pinned rows (Browse searches shown on Discover) ----

export interface PinnedRow {
  id: string;
  title: string;
  filters: BrowseFilters;
}

const PIN_KEY = "mural.workshop.pinnedRows";
export function loadPinned(): PinnedRow[] {
  try {
    return JSON.parse(localStorage.getItem(PIN_KEY) || "[]");
  } catch {
    return [];
  }
}
export function savePinned(rows: PinnedRow[]) {
  localStorage.setItem(PIN_KEY, JSON.stringify(rows));
}

/** A short title for a search, for pinning. */
export function describe(f: BrowseFilters): string {
  if (f.creator) return `By ${f.creator.name}`;
  if (f.collection) return f.collection.title;
  if (f.text.trim()) return f.text.trim();
  const g = pick(f.genre, 1);
  if (g.length) return g.join(f.genreMatchAll ? " + " : " / ");
  const t = [...pick(f.type, 1), ...pick(f.features, 1)];
  if (t.length) return t.join(" · ");
  return SORTS.find((s) => s.value === f.sort)?.label ?? "My search";
}

// ---- taste (genre weighting for Discover) ----

const TASTE_KEY = "mural.workshop.taste";
export function loadTaste(): string[] {
  try {
    return JSON.parse(localStorage.getItem(TASTE_KEY) || "[]");
  } catch {
    return [];
  }
}
export function saveTaste(g: string[]) {
  localStorage.setItem(TASTE_KEY, JSON.stringify(g));
}
