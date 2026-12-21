import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ArrowRight, Pin, RefreshCw, X } from "lucide-react";
import { cn } from "@/lib/utils";
import { steamThumbnailUrl } from "@/lib/steam-image";
import { WallpaperCard, type WallpaperData } from "@/components/wallpaper/wallpaper-card";
import type { WallpaperActionHandlers } from "@/components/wallpaper/wallpaper-actions";
import {
  getWorkshopDiscover,
  getWorkshopItems,
  queryWorkshop,
  type DiscoverEntry,
  type MonitorInfo,
  type WorkshopItem,
  type WorkshopSortKey,
} from "@/types/tauri";
import {
  defaultFilters,
  loadPinned,
  loadTaste,
  savePinned,
  saveTaste,
  toWorkshopQuery,
  WE_TAGS,
  type BrowseFilters,
  type PinnedRow,
} from "./browse-model";

interface Props {
  active: boolean;
  matureAllowed: boolean;
  monitors: MonitorInfo[];
  toCard: (item: WorkshopItem) => WallpaperData;
  actions: WallpaperActionHandlers;
  /** Lets the parent mark which of these are already in the Library. */
  onItems: (items: WorkshopItem[]) => void;
  onSeeAll: (filters: BrowseFilters) => void;
  /** Bumped by the parent when a pin is added from Browse. */
  pinsVersion: number;
}

interface Row {
  key: string;
  emoji: string;
  title: string;
  sub: string;
  filters: BrowseFilters;
  items: WorkshopItem[] | null;
  pinned?: boolean;
}

interface Spotlight {
  key: string;
  title: string;
  sub: string;
  cover: WorkshopItem;
  filters: BrowseFilters;
}

const SEASONS: [string, string][] = [
  ["❄️ Winter", "winter snow"], ["💝 Valentine's", "valentine"], ["🌸 Spring", "spring blossom"],
  ["🌸 Spring", "spring flowers"], ["🌷 Spring", "spring"], ["☀️ Summer", "summer"],
  ["🏖️ Summer", "summer beach"], ["☀️ Summer", "summer sunset"], ["🍂 Autumn", "autumn"],
  ["🎃 Halloween", "halloween"], ["🍂 Autumn", "autumn leaves"], ["🎄 Christmas & winter", "christmas"],
];

const FEED_SORT: Record<string, { sort: WorkshopSortKey; days?: number }> = {
  top_rated: { sort: "top_rated" },
  trend_year: { sort: "trend", days: 365 },
  published_votes: { sort: "top_rated" },
  published_desc: { sort: "newest" },
};

function shuffle<T>(a: T[]): T[] {
  const r = [...a];
  for (let i = r.length - 1; i > 0; i--) {
    const j = Math.floor(Math.random() * (i + 1));
    [r[i], r[j]] = [r[j], r[i]];
  }
  return r;
}

/** Shuffle, then put entries matching the user's genres first. */
function byTaste<T extends { tags: string[] }>(entries: T[], taste: string[]): T[] {
  const s = shuffle(entries);
  if (!taste.length) return s;
  return [...s.filter((e) => e.tags.some((t) => taste.includes(t))), ...s.filter((e) => !e.tags.some((t) => taste.includes(t)))];
}

const hasTag = (i: WorkshopItem, t: string) => !!i.tags?.some((x) => x.tag === t);

function Shelf({ row, toCard, actions, onSeeAll, onUnpin }: { row: Row; toCard: Props["toCard"]; actions: WallpaperActionHandlers; onSeeAll: () => void; onUnpin?: () => void }) {
  if (row.items && row.items.length === 0 && !row.pinned) return null;
  return (
    <section className="mt-6">
      <div className="mb-2 flex items-baseline gap-3">
        <h2 className="text-sm font-semibold">
          {row.emoji} {row.title}
        </h2>
        <span className="truncate text-xs text-foreground-muted">{row.sub}</span>
        {onUnpin && (
          <button type="button" onClick={onUnpin} className="text-foreground-muted hover:text-error" title="Remove this row">
            <X className="size-3.5" />
          </button>
        )}
        <button type="button" onClick={onSeeAll} className="ml-auto flex shrink-0 items-center gap-1 text-xs text-accent hover:underline">
          See all <ArrowRight className="size-3" />
        </button>
      </div>
      <div className="grid auto-cols-[230px] grid-flow-col gap-3 overflow-x-auto pb-2">
        {row.items === null
          ? Array.from({ length: 6 }, (_, i) => <div key={i} className="aspect-video animate-pulse rounded-lg bg-surface" />)
          : row.items.length === 0
            ? <p className="text-xs text-foreground-muted">Nothing matches this search right now.</p>
            : row.items.map((it) => <WallpaperCard key={it.publishedfileid} wallpaper={toCard(it)} showInLibraryBadge actions={actions} />)}
      </div>
    </section>
  );
}

function SpotlightShelf({ emoji, title, sub, items, onOpen }: { emoji: string; title: string; sub: string; items: Spotlight[]; onOpen: (s: Spotlight) => void }) {
  if (!items.length) return null;
  return (
    <section className="mt-6">
      <div className="mb-2 flex items-baseline gap-3">
        <h2 className="text-sm font-semibold">
          {emoji} {title}
        </h2>
        <span className="text-xs text-foreground-muted">{sub}</span>
      </div>
      <div className="grid auto-cols-[230px] grid-flow-col gap-3 overflow-x-auto pb-2">
        {items.map((s) => (
          <button key={s.key} type="button" onClick={() => onOpen(s)} className="overflow-hidden rounded-lg bg-surface text-left hover:ring-2 hover:ring-accent">
            <img
              src={steamThumbnailUrl(s.cover.preview_url)}
              alt=""
              width={480}
              height={270}
              loading="lazy"
              decoding="async"
              className="aspect-video w-full object-cover"
            />
            <div className="px-2.5 py-2">
              <div className="truncate text-xs font-semibold">{s.title}</div>
              <div className="truncate text-[11px] text-foreground-muted">{s.sub}</div>
            </div>
          </button>
        ))}
      </div>
    </section>
  );
}

function HeroTile({ item, label, big, onOpen }: { item: WorkshopItem; label: string; big?: boolean; onOpen: () => void }) {
  return (
    <button type="button" onClick={onOpen} className="group relative min-h-0 overflow-hidden rounded-xl bg-surface text-left">
      <img src={item.preview_url} alt="" className="absolute inset-0 size-full object-cover transition-transform group-hover:scale-[1.02]" />
      <div className={cn("absolute inset-x-0 bottom-0 bg-gradient-to-t from-black/85 to-transparent", big ? "px-4 pb-3 pt-12" : "px-3 pb-2 pt-8")}>
        <div className="text-[11px] text-white/70">{label}</div>
        <div className={cn("truncate font-semibold text-white", big ? "text-lg" : "text-sm")}>{item.title}</div>
        <div className="truncate text-[11px] text-white/70">by {item.creator}</div>
      </div>
    </button>
  );
}

export function DiscoverHome({ active, matureAllowed, monitors, toCard, actions, onItems, onSeeAll, pinsVersion }: Props) {
  const [taste, setTaste] = useState<string[]>(loadTaste);
  const [pinned, setPinned] = useState<PinnedRow[]>(loadPinned);
  const [rows, setRows] = useState<Row[]>([]);
  const [hero, setHero] = useState<WorkshopItem[]>([]);
  const [creators, setCreators] = useState<Spotlight[]>([]);
  const [collections, setCollections] = useState<Spotlight[]>([]);
  const [generation, setGeneration] = useState(0);
  const loadedFor = useRef<string>("");
  /** Only the newest build may fill rows; older fetches are dropped. */
  const buildToken = useRef(0);

  useEffect(() => setPinned(loadPinned()), [pinsVersion]);

  const ages = useMemo(() => (matureAllowed ? undefined : ["Everyone"]), [matureAllowed]);
  const okAge = useCallback((i: WorkshopItem) => matureAllowed || hasTag(i, "Everyone"), [matureAllowed]);

  const fetchRow = useCallback(
    async (f: BrowseFilters, n = 12) => {
      const q = toWorkshopQuery({ ...f, ages: ages ?? f.ages }, 1, n, monitors);
      const page = await queryWorkshop(q);
      onItems(page.items);
      return page.items;
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [matureAllowed, monitors, onItems],
  );

  // Build (or rebuild) the page when first shown, on refresh, or when taste/pins change.
  useEffect(() => {
    if (!active) return;
    const sig = `${generation}|${taste.join(",")}|${pinned.map((p) => p.id).join(",")}|${matureAllowed}`;
    if (loadedFor.current === sig) return;
    loadedFor.current = sig;
    const token = ++buildToken.current;
    const isStale = () => token !== buildToken.current;

    const month = new Date().getMonth();
    const [seasonTitle, seasonText] = SEASONS[month];
    const yearStart = Math.floor(new Date(new Date().getFullYear(), 0, 1).getTime() / 1000);
    const base = defaultFilters();
    const approved = { Approved: 1 as const };
    const mural: Row[] = [
      { key: "trend", emoji: "🔥", title: "Trending this week", sub: "Approved · most popular in the last 7 days", filters: { ...base, features: approved }, items: null },
      { key: "season", emoji: "", title: seasonTitle, sub: "Seasonal picks", filters: { ...base, text: seasonText, sort: "relevance", features: approved }, items: null },
      { key: "best", emoji: "🏆", title: `Best of ${new Date().getFullYear()}`, sub: "Top rated, released this year", filters: { ...base, sort: "top_rated", released: "year", features: approved }, items: null },
    ];

    const tasteGenres = taste.length ? taste.slice(0, 3) : shuffle(["Nature", "Sci-Fi", "Pixel art", "Landscape", "Abstract", "Relaxing"]).slice(0, 2);
    const genreRows: Row[] = tasteGenres.map((g) => ({
      key: `genre-${g}`, emoji: "🎨", title: g, sub: "Genre · trending this month",
      filters: { ...base, genre: { [g]: 1 }, days: 30, features: approved }, items: null,
    }));
    const pinRows: Row[] = pinned.map((p) => ({ key: `pin-${p.id}`, emoji: "📌", title: p.title, sub: "Your pinned search", filters: p.filters, items: null, pinned: true }));

    setRows([...mural, ...genreRows, ...pinRows]);
    setHero([]);
    setCreators([]);
    setCollections([]);

    const fill = (key: string, items: WorkshopItem[]) => !isStale() && setRows((rs) => rs.map((r) => (r.key === key ? { ...r, items } : r)));
    const load = (r: Row) =>
      fetchRow(r.filters).then(
        (items) => fill(r.key, items),
        () => fill(r.key, []),
      );

    // Trending feeds the hero: its top three go up there.
    fetchRow(mural[0].filters, 15)
      .then((items) => {
        if (isStale()) return;
        setHero(items.slice(0, 3));
        fill("trend", items.slice(3));
      })
      .catch(() => fill("trend", []));
    // The year's best needs an exact Jan 1 start, which the sidebar's windows don't offer.
    queryWorkshop({ ...toWorkshopQuery({ ...mural[2].filters, released: "any", ages: ages ?? base.ages }, 1, 12, monitors), createdAfter: yearStart })
      .then((p) => {
        onItems(p.items);
        fill("best", p.items);
      })
      .catch(() => fill("best", []));
    [mural[1], ...genreRows, ...pinRows].forEach(load);

    // Wallpaper Engine's curated rows.
    getWorkshopDiscover()
      .then(async (feed) => {
        if (isStale() || !feed.length) return;
        const keywords = byTaste(feed.filter((e) => e.category === "keyword" && e.keyword), taste).slice(0, 4);
        const kwRows: Row[] = keywords.map((e: DiscoverEntry) => {
          const s = FEED_SORT[e.querytypes[0]] ?? { sort: "relevance" as WorkshopSortKey };
          return {
            key: `kw-${e.keyword}`, emoji: "🎯", title: e.keyword!, sub: e.tags.join(" · "),
            filters: {
              ...base, text: e.keyword!, exact: e.exact,
              sort: s.sort === "top_rated" ? "relevance" : s.sort, days: s.days ?? 7,
              features: Object.fromEntries(e.includetags.filter((t) => WE_TAGS.features.includes(t)).map((t) => [t, 1 as const])),
              genre: Object.fromEntries(e.excludetags.filter((t) => WE_TAGS.genre.includes(t)).map((t) => [t, -1 as const])),
            },
            items: null,
          };
        });
        if (isStale()) return;
        // Themed rows sit after the Mural rows, before genres and pins.
        setRows((rs) => [...rs.slice(0, 3), ...kwRows, ...rs.slice(3)]);
        kwRows.forEach(load);

        const cr = byTaste(feed.filter((e) => e.category === "creator" && e.itemid && e.coversubmission), taste).slice(0, 14);
        const co = feed.filter((e) => e.category === "collection" && e.itemid && e.coversubmission);
        const covers = await getWorkshopItems([...cr, ...co].map((e) => e.coversubmission!));
        const meta = await getWorkshopItems(co.map((e) => e.itemid!)).catch(() => [] as WorkshopItem[]);
        if (isStale()) return;
        const byId = new Map(covers.map((c) => [c.publishedfileid, c]));
        const seen = new Set<string>();
        setCreators(
          cr.flatMap((e) => {
            const c = byId.get(e.coversubmission!);
            if (!c || !okAge(c) || seen.has(e.itemid!)) return [];
            seen.add(e.itemid!);
            return [{
              key: e.itemid!, title: c.creator, sub: e.tags.join(" · "), cover: c,
              filters: { ...defaultFilters(), sort: "top_rated" as const, creator: { steamid: e.itemid!, name: c.creator } },
            }];
          }).slice(0, 10),
        );
        setCollections(
          co.flatMap((e) => {
            const c = byId.get(e.coversubmission!);
            const title = meta.find((m) => m.publishedfileid === e.itemid)?.title || "Collection";
            if (!c || !okAge(c)) return [];
            return [{ key: e.itemid!, title, sub: e.tags.join(" · "), cover: c, filters: { ...defaultFilters(), collection: { id: e.itemid!, title } } }];
          }),
        );
      })
      .catch((e) => console.warn("Discover feed unavailable:", e));
  }, [active, generation, taste, pinned, matureAllowed, fetchRow, monitors, okAge, onItems, ages]);

  const toggleTaste = (g: string) => {
    const next = taste.includes(g) ? taste.filter((x) => x !== g) : [...taste, g];
    setTaste(next);
    saveTaste(next);
  };
  const unpin = (id: string) => {
    const next = pinned.filter((p) => p.id !== id);
    setPinned(next);
    savePinned(next);
  };

  const [top, ...side] = hero;
  const ordered = useMemo(() => rows, [rows]);

  return (
    <div className="pb-8">
      <div className="flex flex-wrap items-center gap-1.5">
        <span className="mr-1 text-xs text-foreground-muted">Tune the mix:</span>
        {WE_TAGS.genre.filter((g) => g !== "Unspecified").map((g) => (
          <button
            key={g}
            type="button"
            onClick={() => toggleTaste(g)}
            className={cn(
              "rounded-full border border-border px-2.5 py-0.5 text-[11px]",
              taste.includes(g) ? "border-accent bg-accent text-accent-foreground" : "text-foreground-muted hover:text-foreground",
            )}
          >
            {g}
          </button>
        ))}
        <button type="button" onClick={() => setGeneration((g) => g + 1)} className="ml-auto flex items-center gap-1 text-xs text-foreground-muted hover:text-foreground" title="Reshuffle">
          <RefreshCw className="size-3.5" /> Reshuffle
        </button>
      </div>

      {top && (
        <div className="mt-4 grid h-[300px] grid-cols-[2fr_1fr] gap-3">
          <HeroTile item={top} label="🔥 #1 trending this week" big onOpen={() => actions.onViewDetails?.(toCard(top))} />
          <div className="grid min-h-0 grid-rows-2 gap-3">
            {side.map((it, i) => (
              <HeroTile key={it.publishedfileid} item={it} label={`#${i + 2} trending`} onOpen={() => actions.onViewDetails?.(toCard(it))} />
            ))}
          </div>
        </div>
      )}

      {ordered.map((r, i) => (
        <div key={r.key}>
          <Shelf
            row={r}
            toCard={toCard}
            actions={actions}
            onSeeAll={() => onSeeAll(r.filters)}
            onUnpin={r.pinned ? () => unpin(r.key.slice(4)) : undefined}
          />
          {i === 0 && (
            <SpotlightShelf emoji="✨" title="Highlighted creators" sub="Picked by the Wallpaper Engine team" items={creators} onOpen={(s) => onSeeAll(s.filters)} />
          )}
          {i === 2 && (
            <SpotlightShelf emoji="📚" title="Collections" sub="Hand-picked sets from the Workshop" items={collections} onOpen={(s) => onSeeAll(s.filters)} />
          )}
        </div>
      ))}

      <p className="mt-8 flex items-center gap-1.5 text-xs text-foreground-muted">
        <Pin className="size-3.5" /> Use “Pin as Discover row” in Browse to add any search here.
      </p>
    </div>
  );
}
