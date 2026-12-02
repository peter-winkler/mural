/**
 * The one list of things you can do with a wallpaper.
 *
 * Every surface -- the card's right-click menu, its ⋮ menu and the details
 * dialog -- draws its actions from `wallpaperActions`, so an action has one
 * name and one place whatever you opened. An action appears only when it
 * applies to this kind of wallpaper and the surface has a handler for it.
 */
import { Fragment, type ElementType } from "react";
import {
  Check,
  Copy,
  Download,
  ExternalLink,
  Eye,
  FolderPlus,
  Heart,
  Info,
  MonitorPlay,
  Pencil,
  Play,
  RefreshCw,
  Trash2,
  Upload,
  Wand2,
} from "lucide-react";
import { cn } from "@/lib/utils";
import {
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuSub,
  ContextMenuSubContent,
  ContextMenuSubTrigger,
} from "@/components/ui/context-menu";
import {
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
} from "@/components/ui/dropdown-menu";
import type { Collection, WallpaperData } from "./wallpaper-card";

/** Which engine plays a wallpaper that has a native version. */
export type EngineChoice = "automatic" | "native" | "wallpaper_engine";

export function engineChoice(w: WallpaperData): EngineChoice {
  if (w.preferNative) return "native";
  if (w.preferOriginal) return "wallpaper_engine";
  return "automatic";
}

/** What Automatic picks: native unless the conversion dropped something. */
export function automaticPlaysNative(w: WallpaperData): boolean {
  return w.nativeFidelity?.level !== "major";
}

export type WallpaperKind = "discover" | "workshop" | "native" | "own" | "store";

export function wallpaperKind(w: WallpaperData): WallpaperKind {
  if (w.origin === "mine") return "own";
  if (w.origin === "store") return "store";
  if (!w.isDownloaded) return "discover";
  return w.nativePath ? "native" : "workshop";
}

type Handler = (w: WallpaperData) => void;

export interface WallpaperActionHandlers {
  onApply: Handler;
  onPreview?: Handler;
  onViewDetails?: Handler;
  onSetEngine?: (w: WallpaperData, engine: EngineChoice) => void;
  onConvert?: Handler;
  onRemix?: Handler;
  onEditInStudio?: Handler;
  onAddToLibrary?: Handler;
  onToggleFavorite?: Handler;
  onAddToCollection?: (w: WallpaperData, collectionId: number) => void;
  onOpenInWorkshop?: Handler;
  onPublish?: Handler;
  /** Remove from the Library (a Workshop item is unsubscribed), or delete
   *  your own project. */
  onRemove?: Handler;
}

export type ActionGroup = "play" | "native" | "organise" | "source" | "remove";

export interface WallpaperAction {
  id: string;
  group: ActionGroup;
  label: string;
  hint?: string;
  icon: ElementType;
  danger?: boolean;
  disabled?: boolean;
  active?: boolean;
  run?: () => void;
  /** Choices shown as a submenu (collections, engine). */
  choices?: { key: string; label: string; checked?: boolean; run: () => void }[];
}

export function wallpaperActions(
  w: WallpaperData,
  h: WallpaperActionHandlers,
  collections: Collection[] = [],
  busy = false,
): WallpaperAction[] {
  const kind = wallpaperKind(w);
  const inLibrary = kind !== "discover";
  const out: WallpaperAction[] = [];
  const add = (when: unknown, a: WallpaperAction) => {
    if (when) out.push(a);
  };

  // Play
  add(true, {
    id: "set", group: "play", label: "Set as wallpaper", icon: Play, disabled: busy,
    hint: kind === "discover" ? "downloads first" : undefined,
    run: () => h.onApply(w),
  });
  add(h.onPreview && inLibrary, {
    id: "preview", group: "play", label: "Preview", icon: Eye, run: () => h.onPreview!(w),
  });
  add(h.onSetEngine && kind === "native", {
    id: "engine", group: "play", label: "Play with", icon: MonitorPlay,
    choices: ([
      ["automatic", `Automatic (${automaticPlaysNative(w) ? "native" : "Wallpaper Engine"})`],
      ["native", "Native"],
      ["wallpaper_engine", "Wallpaper Engine"],
    ] as [EngineChoice, string][]).map(([key, label]) => ({
      key, label, checked: engineChoice(w) === key, run: () => h.onSetEngine!(w, key),
    })),
  });

  // Native version
  add(h.onConvert && kind === "workshop", {
    id: "convert", group: "native", label: "Make native", icon: Wand2, run: () => h.onConvert!(w),
  });
  add(h.onConvert && kind === "native", {
    id: "reconvert", group: "native", label: "Reconvert", icon: RefreshCw, run: () => h.onConvert!(w),
  });
  add(h.onRemix && (kind === "native" || kind === "store") && w.nativePath, {
    id: "remix", group: "native", label: "Remix in Studio", hint: "your own copy", icon: Copy,
    run: () => h.onRemix!(w),
  });
  add(h.onEditInStudio && kind === "own", {
    id: "edit", group: "native", label: "Edit in Studio", icon: Pencil, run: () => h.onEditInStudio!(w),
  });

  // Organise
  add(h.onAddToLibrary && kind === "discover", {
    id: "add", group: "organise", label: "Add to library", icon: Download, disabled: busy,
    run: () => h.onAddToLibrary!(w),
  });
  add(h.onToggleFavorite && inLibrary, {
    id: "favorite", group: "organise", icon: Heart, active: !!w.isFavorite,
    label: w.isFavorite ? "Remove from favorites" : "Add to favorites",
    run: () => h.onToggleFavorite!(w),
  });
  add(h.onAddToCollection && inLibrary && collections.length > 0, {
    id: "collection", group: "organise", label: "Add to collection", icon: FolderPlus,
    choices: collections.map((c) => ({
      key: String(c.id), label: c.name, run: () => h.onAddToCollection!(w, c.id),
    })),
  });

  // Source
  add(h.onViewDetails, {
    id: "details", group: "source", label: "Details…", icon: Info, run: () => h.onViewDetails!(w),
  });
  add(h.onOpenInWorkshop && w.workshopId, {
    id: "workshop", group: "source", label: "Open in Steam Workshop", icon: ExternalLink,
    run: () => h.onOpenInWorkshop!(w),
  });
  add(h.onPublish && kind === "own", {
    id: "publish", group: "source", label: "Publish to Mural Store", icon: Upload,
    run: () => h.onPublish!(w),
  });

  // Remove
  add(h.onRemove && inLibrary && kind !== "own", {
    id: "remove", group: "remove", label: "Remove from library", icon: Trash2, danger: true,
    hint: w.workshopId ? "unsubscribes" : undefined, run: () => h.onRemove!(w),
  });
  add(h.onRemove && kind === "own", {
    id: "delete", group: "remove", label: "Delete project", icon: Trash2, danger: true,
    run: () => h.onRemove!(w),
  });
  return out;
}

const PRIMITIVES = {
  context: {
    Item: ContextMenuItem, Separator: ContextMenuSeparator, Sub: ContextMenuSub,
    SubTrigger: ContextMenuSubTrigger, SubContent: ContextMenuSubContent,
  },
  dropdown: {
    Item: DropdownMenuItem, Separator: DropdownMenuSeparator, Sub: DropdownMenuSub,
    SubTrigger: DropdownMenuSubTrigger, SubContent: DropdownMenuSubContent,
  },
};

/** The action list as menu items, for a right-click or a ⋮ menu. */
export function WallpaperActionItems({
  actions,
  menu,
}: {
  actions: WallpaperAction[];
  menu: "context" | "dropdown";
}) {
  const P = PRIMITIVES[menu];
  return (
    <>
      {actions.map((a, i) => {
        const sep = i > 0 && actions[i - 1].group !== a.group ? <P.Separator /> : null;
        const Icon = a.icon;
        const body = (
          <>
            <Icon className={cn("mr-2 size-4", a.active && "fill-current")} />
            <span className="flex-1">{a.label}</span>
            {a.hint && <span className="ml-3 text-xs text-foreground-muted">{a.hint}</span>}
          </>
        );
        return (
          <Fragment key={a.id}>
            {sep}
            {a.choices ? (
              <P.Sub>
                <P.SubTrigger>{body}</P.SubTrigger>
                <P.SubContent className="w-56">
                  {a.choices.map((c) => (
                    <P.Item key={c.key} onClick={c.run}>
                      <Check className={cn("mr-2 size-4", !c.checked && "invisible")} />
                      {c.label}
                    </P.Item>
                  ))}
                </P.SubContent>
              </P.Sub>
            ) : (
              <P.Item
                onClick={a.run}
                disabled={a.disabled}
                className={cn(a.danger && "text-error focus:text-error")}
                data-action={a.id}
              >
                {body}
              </P.Item>
            )}
          </Fragment>
        );
      })}
    </>
  );
}
