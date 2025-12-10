import { useState } from "react";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Badge } from "@/components/ui/badge";
import { Checkbox } from "@/components/ui/checkbox";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  Search,
  X,
  ChevronDown,
  Sparkles,
  Clock,
  TrendingUp,
  Filter,
  Monitor,
  Tag,
  ShieldCheck,
  Calendar,
} from "lucide-react";
import { Switch } from "@/components/ui/switch";
import type { SortType, TimePeriod } from "@/types/tauri";

export interface FilterOption {
  value: string;
  label: string;
}

interface FilterBarProps {
  searchQuery: string;
  onSearchChange: (query: string) => void;
  onSearch: () => void;
  sortBy: SortType;
  onSortChange: (sort: SortType) => void;
  timePeriod: TimePeriod;
  onTimePeriodChange: (period: TimePeriod) => void;
  selectedCategories: string[];
  onCategoriesChange: (categories: string[]) => void;
  selectedResolutions: string[];
  onResolutionsChange: (resolutions: string[]) => void;
  categories: FilterOption[];
  resolutions: FilterOption[];
  safeMode: boolean;
  onSafeModeChange: (enabled: boolean) => void;
  className?: string;
}

export function FilterBar({
  searchQuery,
  onSearchChange,
  onSearch,
  sortBy,
  onSortChange,
  timePeriod,
  onTimePeriodChange,
  selectedCategories,
  onCategoriesChange,
  selectedResolutions,
  onResolutionsChange,
  categories,
  resolutions,
  safeMode,
  onSafeModeChange,
  className,
}: FilterBarProps) {
  const [categoriesOpen, setCategoriesOpen] = useState(false);
  const [resolutionsOpen, setResolutionsOpen] = useState(false);

  const handleSearchSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    onSearch();
  };

  const toggleCategory = (value: string) => {
    if (selectedCategories.includes(value)) {
      onCategoriesChange(selectedCategories.filter((c) => c !== value));
    } else {
      onCategoriesChange([...selectedCategories, value]);
    }
  };

  const toggleResolution = (value: string) => {
    if (selectedResolutions.includes(value)) {
      onResolutionsChange(selectedResolutions.filter((r) => r !== value));
    } else {
      onResolutionsChange([...selectedResolutions, value]);
    }
  };

  const clearCategories = () => {
    onCategoriesChange([]);
  };

  const clearResolutions = () => {
    onResolutionsChange([]);
  };

  const totalFilters = selectedCategories.length + selectedResolutions.length;

  return (
    <div className={cn("space-y-4", className)}>
      {/* Search and Sort Row */}
      <div className="flex items-center gap-4">
        <form onSubmit={handleSearchSubmit} className="flex-1 flex gap-3">
          <div className="relative flex-1">
            <Search className="absolute left-3 top-1/2 size-4 -translate-y-1/2 text-foreground-muted" />
            <Input
              type="text"
              placeholder="Search wallpapers..."
              value={searchQuery}
              onChange={(e) => onSearchChange(e.target.value)}
              className="pl-9"
            />
          </div>
          <Button type="submit" size="sm">
            Search
          </Button>
        </form>

        <Select value={sortBy} onValueChange={(v) => onSortChange(v as SortType)}>
          <SelectTrigger className="w-44">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="popular">
              <div className="flex items-center gap-2">
                <Sparkles className="size-4" />
                Most Subscribed
              </div>
            </SelectItem>
            <SelectItem value="recent">
              <div className="flex items-center gap-2">
                <Clock className="size-4" />
                Most Recent
              </div>
            </SelectItem>
            <SelectItem value="trending">
              <div className="flex items-center gap-2">
                <TrendingUp className="size-4" />
                Trending
              </div>
            </SelectItem>
          </SelectContent>
        </Select>

        {/* Time Period Filter - Only visible for Trending sort */}
        {sortBy === "trending" && (
          <Select
            value={timePeriod === null ? "all" : String(timePeriod)}
            onValueChange={(v) => onTimePeriodChange(v === "all" ? null : (Number(v) as TimePeriod))}
          >
            <SelectTrigger className="w-36">
              <Calendar className="size-4 mr-2 text-foreground-muted" />
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="all">All Time</SelectItem>
              <SelectItem value="1">Today</SelectItem>
              <SelectItem value="3">Past 3 Days</SelectItem>
              <SelectItem value="7">Past Week</SelectItem>
            </SelectContent>
          </Select>
        )}
      </div>

      {/* Filters Row */}
      <div className="flex items-center gap-4 flex-wrap">
        {/* Category Filter */}
        <Popover open={categoriesOpen} onOpenChange={setCategoriesOpen}>
          <PopoverTrigger asChild>
            <Button
              variant="outline"
              size="sm"
              className={cn(
                "gap-2",
                selectedCategories.length > 0 && "border-accent"
              )}
            >
              <Tag className="size-4" />
              Categories
              {selectedCategories.length > 0 && (
                <Badge variant="secondary" className="ml-1 px-1.5 py-0 text-xs">
                  {selectedCategories.length}
                </Badge>
              )}
              <ChevronDown className="size-3.5" />
            </Button>
          </PopoverTrigger>
          <PopoverContent className="w-64 p-2" align="start">
            <div className="flex items-center justify-between mb-2 px-1">
              <span className="text-sm font-medium">Categories</span>
              {selectedCategories.length > 0 && (
                <Button
                  variant="ghost"
                  size="sm"
                  className="h-6 px-2 text-xs"
                  onClick={clearCategories}
                >
                  Clear
                </Button>
              )}
            </div>
            <div className="grid grid-cols-2 gap-1">
              {categories.map((category) => (
                <label
                  key={category.value}
                  className="flex items-center gap-2 px-2 py-1.5 rounded-md hover:bg-accent/10 cursor-pointer"
                >
                  <Checkbox
                    checked={selectedCategories.includes(category.value)}
                    onCheckedChange={() => toggleCategory(category.value)}
                  />
                  <span className="text-sm">{category.label}</span>
                </label>
              ))}
            </div>
          </PopoverContent>
        </Popover>

        {/* Resolution Filter */}
        <Popover open={resolutionsOpen} onOpenChange={setResolutionsOpen}>
          <PopoverTrigger asChild>
            <Button
              variant="outline"
              size="sm"
              className={cn(
                "gap-2",
                selectedResolutions.length > 0 && "border-accent"
              )}
            >
              <Monitor className="size-4" />
              Resolution
              {selectedResolutions.length > 0 && (
                <Badge variant="secondary" className="ml-1 px-1.5 py-0 text-xs">
                  {selectedResolutions.length}
                </Badge>
              )}
              <ChevronDown className="size-3.5" />
            </Button>
          </PopoverTrigger>
          <PopoverContent className="w-72 p-2" align="start">
            <div className="flex items-center justify-between mb-2 px-1">
              <span className="text-sm font-medium">Resolution</span>
              {selectedResolutions.length > 0 && (
                <Button
                  variant="ghost"
                  size="sm"
                  className="h-6 px-2 text-xs"
                  onClick={clearResolutions}
                >
                  Clear
                </Button>
              )}
            </div>
            <div className="space-y-1">
              {resolutions.map((resolution) => (
                <label
                  key={resolution.value}
                  className="flex items-center gap-2 px-2 py-1.5 rounded-md hover:bg-accent/10 cursor-pointer"
                >
                  <Checkbox
                    checked={selectedResolutions.includes(resolution.value)}
                    onCheckedChange={() => toggleResolution(resolution.value)}
                  />
                  <span className="text-sm">{resolution.label}</span>
                </label>
              ))}
            </div>
          </PopoverContent>
        </Popover>

        {/* Safe Mode Toggle */}
        <div className="flex items-center gap-2">
          <div className="h-6 w-px bg-border" />
          <label className="flex items-center gap-2 cursor-pointer select-none">
            <Switch
              checked={safeMode}
              onCheckedChange={onSafeModeChange}
              className="data-[state=checked]:bg-success"
            />
            <div className="flex items-center gap-1.5 text-sm">
              <ShieldCheck className={cn("size-4", safeMode ? "text-success" : "text-foreground-muted")} />
              <span className={cn(safeMode ? "text-success" : "text-foreground-muted")}>
                Safe Mode
              </span>
            </div>
          </label>
        </div>

        {/* Active Filters Display */}
        {totalFilters > 0 && (
          <>
            <div className="h-6 w-px bg-border mx-1" />
            <div className="flex items-center gap-1.5 text-sm text-foreground-muted">
              <Filter className="size-3.5" />
              <span>{totalFilters} active</span>
            </div>
          </>
        )}

        {/* Clear All Filters */}
        {totalFilters > 0 && (
          <Button
            variant="ghost"
            size="sm"
            className="h-7 px-2 text-xs gap-1"
            onClick={() => {
              clearCategories();
              clearResolutions();
            }}
          >
            <X className="size-3" />
            Clear all
          </Button>
        )}
      </div>

      {/* Active Filter Tags */}
      {(selectedCategories.length > 0 || selectedResolutions.length > 0) && (
        <div className="flex items-center gap-2 flex-wrap">
          {selectedCategories.map((cat) => {
            const label = categories.find((c) => c.value === cat)?.label || cat;
            return (
              <Badge
                key={cat}
                variant="secondary"
                className="gap-1 pr-1 cursor-pointer hover:bg-surface-elevated"
                onClick={() => toggleCategory(cat)}
              >
                {label}
                <X className="size-3" />
              </Badge>
            );
          })}
          {selectedResolutions.map((res) => {
            const label = resolutions.find((r) => r.value === res)?.label || res;
            return (
              <Badge
                key={res}
                variant="secondary"
                className="gap-1 pr-1 cursor-pointer hover:bg-surface-elevated"
                onClick={() => toggleResolution(res)}
              >
                {label}
                <X className="size-3" />
              </Badge>
            );
          })}
        </div>
      )}
    </div>
  );
}
