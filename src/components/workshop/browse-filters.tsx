import { useState, type ReactNode } from "react";
import { Check, ChevronDown, ChevronRight, Minus } from "lucide-react";
import { cn } from "@/lib/utils";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import {
  DATE_WINDOWS,
  SORTS,
  TREND_WINDOWS,
  WE_TAGS,
  type BrowseFilters,
  type DateWindow,
  type TriState,
} from "./browse-model";

interface Props {
  filters: BrowseFilters;
  onChange: (f: BrowseFilters) => void;
  /** Resolution tags of the user's monitors, shown under "Fits my monitors". */
  monitorLabel: string;
  matureAllowed: boolean;
  onMatureAllowedChange: (v: boolean) => void;
}

function Group({ title, count, defaultOpen, children }: { title: string; count?: number; defaultOpen?: boolean; children: ReactNode }) {
  const [open, setOpen] = useState(defaultOpen ?? false);
  return (
    <div className="border-b border-border py-2 last:border-0">
      <button
        type="button"
        onClick={() => setOpen(!open)}
        className="flex w-full items-center gap-1 px-1 py-0.5 text-[11px] font-semibold uppercase tracking-wide text-foreground-muted hover:text-foreground"
      >
        {open ? <ChevronDown className="size-3" /> : <ChevronRight className="size-3" />}
        {title}
        {!!count && (
          <span className="ml-auto rounded-full bg-accent px-1.5 text-[10px] text-accent-foreground">{count}</span>
        )}
      </button>
      {open && <div className="mt-1.5 px-1">{children}</div>}
    </div>
  );
}

/** Click once to require a tag, again to exclude it, again to clear it. */
function TriList({ options, state, onChange, columns }: { options: string[]; state: TriState; onChange: (s: TriState) => void; columns?: boolean }) {
  const cycle = (o: string) => {
    const next = { ...state };
    const cur = state[o];
    if (cur === undefined) next[o] = 1;
    else if (cur === 1) next[o] = -1;
    else delete next[o];
    onChange(next);
  };
  return (
    <div className={cn(columns && "grid grid-cols-2 gap-x-2")}>
      {options.map((o) => {
        const s = state[o];
        return (
          <button
            key={o}
            type="button"
            onClick={() => cycle(o)}
            title={s === 1 ? "Required: click to exclude" : s === -1 ? "Excluded: click to clear" : "Click to require"}
            className="flex w-full items-center gap-2 rounded px-1 py-0.5 text-left text-xs hover:bg-surface-elevated"
          >
            <span
              className={cn(
                "grid size-3.5 shrink-0 place-items-center rounded-[3px] border border-border",
                s === 1 && "border-accent bg-accent text-accent-foreground",
                s === -1 && "border-error bg-error text-white",
              )}
            >
              {s === 1 && <Check className="size-2.5" strokeWidth={3} />}
              {s === -1 && <Minus className="size-2.5" strokeWidth={3} />}
            </span>
            <span className={cn("truncate", s === -1 && "text-foreground-muted line-through")}>{o}</span>
          </button>
        );
      })}
    </div>
  );
}

function CheckRow({ checked, onChange, children }: { checked: boolean; onChange: (v: boolean) => void; children: ReactNode }) {
  return (
    <label className="flex cursor-pointer items-center gap-2 rounded px-1 py-0.5 text-xs hover:bg-surface-elevated">
      <input type="checkbox" className="accent-[var(--color-accent)]" checked={checked} onChange={(e) => onChange(e.target.checked)} />
      {children}
    </label>
  );
}

function Seg<T extends string | number>({ value, options, onChange }: { value: T; options: { value: T; label: string }[]; onChange: (v: T) => void }) {
  return (
    <div className="flex flex-wrap gap-1">
      {options.map((o) => (
        <button
          key={String(o.value)}
          type="button"
          onClick={() => onChange(o.value)}
          className={cn(
            "rounded-md border border-border px-2 py-0.5 text-[11px]",
            value === o.value ? "border-accent bg-accent text-accent-foreground" : "text-foreground-muted hover:text-foreground",
          )}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

const Hint = ({ children }: { children: ReactNode }) => <p className="mt-1 px-1 text-[11px] text-foreground-muted">{children}</p>;

export function BrowseFilterSidebar({ filters: f, onChange, monitorLabel, matureAllowed, onMatureAllowedChange }: Props) {
  const set = (patch: Partial<BrowseFilters>) => onChange({ ...f, ...patch });
  const n = (t: TriState) => Object.keys(t).length;
  const dateSeg = (key: "released" | "updated") => (
    <Seg<DateWindow> value={f[key]} options={DATE_WINDOWS.map((d) => ({ value: d.value, label: d.label }))} onChange={(v) => set({ [key]: v })} />
  );

  return (
    <div className="text-foreground">
      <Group title="Sort" defaultOpen>
        <Select value={f.sort} onValueChange={(v) => set({ sort: v as BrowseFilters["sort"] })}>
          <SelectTrigger className="h-8 w-full text-xs">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {SORTS.map((s) => (
              <SelectItem key={s.value} value={s.value} className="text-xs">
                {s.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        {f.sort === "trend" && (
          <div className="mt-1.5">
            <Seg<number> value={f.days} options={TREND_WINDOWS.map((w) => ({ value: w.days, label: w.label }))} onChange={(days) => set({ days })} />
          </div>
        )}
        {f.sort === "friends_favorites" && <Hint>Wallpapers your Steam friends favourited (uses your Web API key's account).</Hint>}
        {f.sort === "relevance" && !f.text.trim() && <Hint>Best match needs search text.</Hint>}
      </Group>

      <Group title="Type" count={n(f.type)} defaultOpen>
        <TriList options={WE_TAGS.type} state={f.type} onChange={(type) => set({ type })} />
      </Group>

      <Group title="Genre" count={n(f.genre)} defaultOpen>
        <div className="mb-1.5 flex items-center gap-2 px-1 text-[11px] text-foreground-muted">
          Match
          <Seg<string>
            value={f.genreMatchAll ? "all" : "any"}
            options={[
              { value: "any", label: "any" },
              { value: "all", label: "all" },
            ]}
            onChange={(v) => set({ genreMatchAll: v === "all" })}
          />
        </div>
        <TriList options={WE_TAGS.genre} state={f.genre} onChange={(genre) => set({ genre })} columns />
        <Hint>Click once to require, twice to exclude.</Hint>
      </Group>

      <Group title="Features" count={n(f.features)} defaultOpen>
        <TriList options={WE_TAGS.features} state={f.features} onChange={(features) => set({ features })} />
        <Hint>“Approved” is Wallpaper Engine's curated set.</Hint>
      </Group>

      <Group title="Resolution" count={f.fitsMyMonitors ? 1 : f.resolutions.length}>
        <CheckRow checked={f.fitsMyMonitors} onChange={(fitsMyMonitors) => set({ fitsMyMonitors })}>
          <span className="font-medium">Fits my monitors</span>
          <span className="ml-auto truncate text-[11px] text-foreground-muted">{monitorLabel}</span>
        </CheckRow>
        {!f.fitsMyMonitors &&
          Object.entries(WE_TAGS.resolution).map(([group, list]) => (
            <div key={group} className="mt-1">
              <div className="px-1 text-[11px] text-foreground-muted">{group}</div>
              {list.map((r) => (
                <CheckRow
                  key={r}
                  checked={f.resolutions.includes(r)}
                  onChange={(on) => set({ resolutions: on ? [...f.resolutions, r] : f.resolutions.filter((x) => x !== r) })}
                >
                  {r.replace(`${group} `, "")}
                </CheckRow>
              ))}
            </div>
          ))}
      </Group>

      <Group title="Age rating" count={f.ages.length === 1 && f.ages[0] === "Everyone" ? 0 : f.ages.length}>
        {WE_TAGS.age.map((a) => (
          <CheckRow
            key={a}
            checked={f.ages.includes(a)}
            onChange={(on) => {
              if (a !== "Everyone" && !matureAllowed) return;
              const ages = on ? [...f.ages, a] : f.ages.filter((x) => x !== a);
              set({ ages: ages.length ? ages : ["Everyone"] });
            }}
          >
            <span className={cn(a !== "Everyone" && !matureAllowed && "text-foreground-muted")}>{a}</span>
          </CheckRow>
        ))}
        <div className="mt-1 border-t border-border pt-1">
          <CheckRow
            checked={matureAllowed}
            onChange={(v) => {
              onMatureAllowedChange(v);
              if (!v) set({ ages: ["Everyone"] });
            }}
          >
            Allow mature content
          </CheckRow>
        </div>
      </Group>

      <Group title="Released" count={f.released !== "any" ? 1 : 0}>
        {dateSeg("released")}
      </Group>
      <Group title="Updated" count={f.updated !== "any" ? 1 : 0}>
        {dateSeg("updated")}
      </Group>

      <Group title="Library" count={(f.hideOwned ? 1 : 0) + (f.includePresets ? 1 : 0)}>
        <CheckRow checked={f.hideOwned} onChange={(hideOwned) => set({ hideOwned })}>
          Hide wallpapers I already have
        </CheckRow>
        <CheckRow checked={f.includePresets} onChange={(includePresets) => set({ includePresets })}>
          Include presets (variants of other wallpapers)
        </CheckRow>
      </Group>
    </div>
  );
}
