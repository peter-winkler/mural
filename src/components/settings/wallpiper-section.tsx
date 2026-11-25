import { useCallback, useEffect, useState } from "react";
import {
  AlertCircle,
  CheckCircle2,
  Cpu,
  Info,
  Loader2,
  RefreshCw,
  XCircle,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  getWallpiperStatus,
  type WallpiperCheckStatus,
  type WallpiperStatus,
} from "@/types/tauri";
import { SettingsSection } from "./settings-section";

function StatusIcon({ status }: { status: WallpiperCheckStatus }) {
  switch (status) {
    case "ok":
      return <CheckCircle2 className="size-4 shrink-0 text-success" />;
    case "warn":
      return <AlertCircle className="size-4 shrink-0 text-warning" />;
    case "fail":
      return <XCircle className="size-4 shrink-0 text-error" />;
    default:
      return <Info className="size-4 shrink-0 text-foreground-muted" />;
  }
}

/** Read-only prerequisite checklist for the optional wallpiper renderer. */
export function WallpiperSection() {
  const [status, setStatus] = useState<WallpiperStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [checking, setChecking] = useState(false);

  const refresh = useCallback(async () => {
    setChecking(true);
    try {
      setStatus(await getWallpiperStatus());
      setError(null);
    } catch (e) {
      setError(String(e));
    } finally {
      setChecking(false);
    }
  }, []);

  useEffect(() => {
    refresh();
  }, [refresh]);

  return (
    <SettingsSection
      title="Wallpaper Engine renderer (wallpiper)"
      description="Optional backend that runs the real Wallpaper Engine via Proton. Not enabled yet."
      icon={Cpu}
    >
      <div className="flex items-center justify-between gap-4 rounded-lg border border-border bg-surface p-4">
        <div className="flex items-center gap-2 text-sm">
          {status === null ? (
            <span className="text-foreground-muted">
              {error ? "Check failed" : "Checking prerequisites..."}
            </span>
          ) : status.ready ? (
            <>
              <CheckCircle2 className="size-5 text-success" />
              <span>All prerequisites found</span>
            </>
          ) : (
            <>
              <XCircle className="size-5 text-error" />
              <span>Some prerequisites are missing</span>
            </>
          )}
        </div>
        <Button variant="outline" size="sm" onClick={refresh} disabled={checking}>
          {checking ? (
            <Loader2 className="mr-2 size-4 animate-spin" />
          ) : (
            <RefreshCw className="mr-2 size-4" />
          )}
          Refresh
        </Button>
      </div>

      {error && <p className="text-sm text-error">{error}</p>}

      {status && (
        <ul className="divide-y divide-border rounded-lg border border-border bg-surface">
          {status.checks.map((check) => (
            <li key={check.id} className="flex gap-3 px-4 py-3">
              <div className="pt-0.5">
                <StatusIcon status={check.status} />
              </div>
              <div className="min-w-0 space-y-1">
                <p className="text-sm font-medium">{check.label}</p>
                <p className="break-words text-xs text-foreground-muted">
                  {check.detail}
                </p>
                {check.hint && (
                  <p className="break-words text-xs text-foreground-secondary">
                    {check.hint}
                  </p>
                )}
              </div>
            </li>
          ))}
        </ul>
      )}
    </SettingsSection>
  );
}
