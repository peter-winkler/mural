import { memo, useState, useEffect, useRef, useCallback } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { cn } from "@/lib/utils";
import {
  getLogs,
  getLogsSince,
  clearLogs,
  type LogEntry,
} from "@/types/tauri";
import { usePageVisible } from "@/hooks/usePageVisible";
import {
  Trash2,
  Pause,
  Play,
  Search,
  Download,
  ArrowDown,
  Filter,
} from "lucide-react";

const LOG_LEVEL_COLORS: Record<string, string> = {
  TRACE: "text-foreground-muted",
  DEBUG: "text-blue-400",
  INFO: "text-green-400",
  WARN: "text-yellow-400",
  ERROR: "text-red-400",
};

const LOG_LEVEL_BG: Record<string, string> = {
  TRACE: "bg-foreground-muted/10",
  DEBUG: "bg-blue-400/10",
  INFO: "bg-green-400/10",
  WARN: "bg-yellow-400/10",
  ERROR: "bg-red-400/10",
};

interface DevLogsViewProps {
  isActive: boolean;
}

export const DevLogsView = memo(function DevLogsView({ isActive }: DevLogsViewProps) {
  const [logs, setLogs] = useState<LogEntry[]>([]);
  const [filteredLogs, setFilteredLogs] = useState<LogEntry[]>([]);
  const [searchQuery, setSearchQuery] = useState("");
  const [isAutoScroll, setIsAutoScroll] = useState(true);
  const [isPaused, setIsPaused] = useState(false);
  const [levelFilter, setLevelFilter] = useState<string[]>(["TRACE", "DEBUG", "INFO", "WARN", "ERROR"]);
  const [lastTimestamp, setLastTimestamp] = useState<string | null>(null);
  const logContainerRef = useRef<HTMLDivElement>(null);

  // Load initial logs
  useEffect(() => {
    if (!isActive) return;

    const loadInitialLogs = async () => {
      try {
        console.log("DevLogs: Loading initial logs...");
        const initialLogs = await getLogs();
        console.log("DevLogs: Received", initialLogs?.length ?? 0, "logs:", initialLogs);
        setLogs(initialLogs || []);
        if (initialLogs && initialLogs.length > 0) {
          setLastTimestamp(initialLogs[initialLogs.length - 1].timestamp);
        }
      } catch (err) {
        console.error("DevLogs: Failed to load logs:", err);
      }
    };
    loadInitialLogs();
  }, [isActive]);

  // Poll for new logs
  const pageVisible = usePageVisible();
  useEffect(() => {
    if (!isActive || isPaused || !pageVisible) return;

    const pollLogs = async () => {
      try {
        if (lastTimestamp) {
          const newLogs = await getLogsSince(lastTimestamp);
          if (newLogs.length > 0) {
            setLogs((prev) => [...prev, ...newLogs].slice(-1000)); // Keep last 1000
            setLastTimestamp(newLogs[newLogs.length - 1].timestamp);
          }
        } else {
          const allLogs = await getLogs();
          setLogs(allLogs);
          if (allLogs.length > 0) {
            setLastTimestamp(allLogs[allLogs.length - 1].timestamp);
          }
        }
      } catch (err) {
        console.error("Failed to poll logs:", err);
      }
    };

    const interval = setInterval(pollLogs, 500);
    return () => clearInterval(interval);
  }, [isActive, isPaused, pageVisible, lastTimestamp]);

  // Filter logs
  useEffect(() => {
    let result = logs;

    // Filter by level
    result = result.filter((log) => levelFilter.includes(log.level));

    // Filter by search query
    if (searchQuery) {
      const query = searchQuery.toLowerCase();
      result = result.filter(
        (log) =>
          log.message.toLowerCase().includes(query) ||
          log.target.toLowerCase().includes(query)
      );
    }

    setFilteredLogs(result);
  }, [logs, searchQuery, levelFilter]);

  // Auto-scroll to bottom
  useEffect(() => {
    if (isAutoScroll && logContainerRef.current) {
      logContainerRef.current.scrollTop = logContainerRef.current.scrollHeight;
    }
  }, [filteredLogs, isAutoScroll]);

  // Handle scroll to detect if user scrolled up
  const handleScroll = useCallback(() => {
    if (!logContainerRef.current) return;
    const { scrollTop, scrollHeight, clientHeight } = logContainerRef.current;
    const isAtBottom = scrollHeight - scrollTop - clientHeight < 50;
    setIsAutoScroll(isAtBottom);
  }, []);

  // Clear logs
  const handleClearLogs = async () => {
    try {
      await clearLogs();
      setLogs([]);
      setLastTimestamp(null);
    } catch (err) {
      console.error("Failed to clear logs:", err);
    }
  };

  // Export logs
  const handleExportLogs = () => {
    const content = filteredLogs
      .map((log) => `[${log.timestamp}] [${log.level}] [${log.target}] ${log.message}`)
      .join("\n");
    const blob = new Blob([content], { type: "text/plain" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = `wallpaper-engine-logs-${new Date().toISOString().slice(0, 19).replace(/:/g, "-")}.txt`;
    a.click();
    URL.revokeObjectURL(url);
  };

  // Toggle level filter
  const toggleLevelFilter = (level: string) => {
    setLevelFilter((prev) =>
      prev.includes(level) ? prev.filter((l) => l !== level) : [...prev, level]
    );
  };

  // Scroll to bottom
  const scrollToBottom = () => {
    if (logContainerRef.current) {
      logContainerRef.current.scrollTop = logContainerRef.current.scrollHeight;
      setIsAutoScroll(true);
    }
  };

  // Format timestamp for display
  const formatTimestamp = (timestamp: string) => {
    try {
      const date = new Date(timestamp);
      const timeStr = date.toLocaleTimeString("en-US", {
        hour12: false,
        hour: "2-digit",
        minute: "2-digit",
        second: "2-digit",
      });
      const ms = String(date.getMilliseconds()).padStart(3, "0");
      return `${timeStr}.${ms}`;
    } catch {
      return timestamp;
    }
  };

  return (
    <div className="flex flex-col h-full">
      {/* Toolbar */}
      <div className="shrink-0 p-4 border-b border-border space-y-3">
        <div className="flex items-center gap-3">
          {/* Search */}
          <div className="relative flex-1 max-w-md">
            <Search className="absolute left-3 top-1/2 -translate-y-1/2 size-4 text-foreground-muted" />
            <Input
              placeholder="Search logs..."
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              className="pl-10"
            />
          </div>

          {/* Level Filters */}
          <div className="flex items-center gap-1">
            <Filter className="size-4 text-foreground-muted mr-2" />
            {["ERROR", "WARN", "INFO", "DEBUG", "TRACE"].map((level) => (
              <Button
                key={level}
                variant={levelFilter.includes(level) ? "default" : "outline"}
                size="sm"
                className={cn(
                  "text-xs px-2 py-1 h-7",
                  levelFilter.includes(level) && LOG_LEVEL_BG[level]
                )}
                onClick={() => toggleLevelFilter(level)}
              >
                <span className={LOG_LEVEL_COLORS[level]}>{level}</span>
              </Button>
            ))}
          </div>

          {/* Actions */}
          <div className="flex items-center gap-2 ml-auto">
            <Button
              variant="outline"
              size="sm"
              onClick={() => setIsPaused(!isPaused)}
              title={isPaused ? "Resume" : "Pause"}
            >
              {isPaused ? <Play className="size-4" /> : <Pause className="size-4" />}
            </Button>
            <Button
              variant="outline"
              size="sm"
              onClick={handleExportLogs}
              title="Export logs"
            >
              <Download className="size-4" />
            </Button>
            <Button
              variant="outline"
              size="sm"
              onClick={handleClearLogs}
              title="Clear logs"
            >
              <Trash2 className="size-4" />
            </Button>
          </div>
        </div>

        {/* Status bar */}
        <div className="flex items-center justify-between text-xs text-foreground-muted">
          <span>
            Showing {filteredLogs.length} of {logs.length} entries
            {isPaused && " (paused)"}
          </span>
          {!isAutoScroll && (
            <Button
              variant="ghost"
              size="sm"
              className="h-6 text-xs gap-1"
              onClick={scrollToBottom}
            >
              <ArrowDown className="size-3" />
              Scroll to bottom
            </Button>
          )}
        </div>
      </div>

      {/* Log Content */}
      <div
        ref={logContainerRef}
        className="flex-1 overflow-auto font-mono text-sm bg-black/50 p-2"
        onScroll={handleScroll}
      >
        {filteredLogs.length === 0 ? (
          <div className="flex items-center justify-center h-full text-foreground-muted">
            {logs.length === 0 ? "No logs yet" : "No matching logs"}
          </div>
        ) : (
          <div className="space-y-0.5">
            {filteredLogs.map((log, index) => (
              <LogLine key={`${log.timestamp}-${index}`} log={log} formatTimestamp={formatTimestamp} />
            ))}
          </div>
        )}
      </div>
    </div>
  );
});

interface LogLineProps {
  log: LogEntry;
  formatTimestamp: (ts: string) => string;
}

function LogLine({ log, formatTimestamp }: LogLineProps) {
  const [expanded, setExpanded] = useState(false);
  const isLongMessage = log.message.length > 200;

  return (
    <div
      className={cn(
        "flex gap-2 px-2 py-0.5 rounded hover:bg-white/5 cursor-pointer",
        LOG_LEVEL_BG[log.level]
      )}
      onClick={() => isLongMessage && setExpanded(!expanded)}
    >
      {/* Timestamp */}
      <span className="text-foreground-muted shrink-0 w-24">
        {formatTimestamp(log.timestamp)}
      </span>

      {/* Level */}
      <span className={cn("shrink-0 w-14 font-semibold", LOG_LEVEL_COLORS[log.level])}>
        {log.level}
      </span>

      {/* Target */}
      <span className="text-foreground-secondary shrink-0 w-48 truncate" title={log.target}>
        {log.target}
      </span>

      {/* Message */}
      <span
        className={cn(
          "text-foreground flex-1",
          !expanded && "truncate"
        )}
        title={!expanded ? log.message : undefined}
      >
        {expanded ? log.message : log.message.slice(0, 200)}
        {isLongMessage && !expanded && "..."}
      </span>
    </div>
  );
}
