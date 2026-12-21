import { useCallback, useEffect, useRef, useState } from "react";
import { AlertCircle, CheckCircle2, Download, ExternalLink, Eye, EyeOff, Key, Loader2, LogOut, Package, RefreshCw, Save, Smartphone, Trash2, User, Users } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { SettingsSection } from "./settings-section";
import { cn, keepIfSame } from "@/lib/utils";
import { usePageVisible } from "@/hooks/usePageVisible";
import {
  clearSteamApiKey,
  getSteamStatus,
  setSteamApiKey,
  getWallpaperEngineAssets,
  installWallpaperEngineAssets,
  removeWallpaperEngineAssets,
  type WallpaperEngineAssets,
  steamSignInCancel,
  steamSignInCode,
  steamSignInPassword,
  steamSignInQr,
  steamSignOut,
  type SteamStatus,
} from "@/types/tauri";

/** A QR code drawn from its module rows, with the usual 4-module quiet zone. */
function QrCode({ rows }: { rows: boolean[][] }) {
  const n = rows.length;
  const size = n + 8;
  let d = "";
  rows.forEach((row, y) =>
    row.forEach((dark, x) => {
      if (dark) d += `M${x + 4} ${y + 4}h1v1h-1z`;
    }),
  );
  return (
    <svg viewBox={`0 0 ${size} ${size}`} className="size-44 rounded-md bg-white" shapeRendering="crispEdges" role="img" aria-label="Sign-in QR code">
      <path d={d} fill="#000" />
    </svg>
  );
}

/**
 * Wallpaper Engine's shared assets: Mural downloads just the assets folder
 * (not the Windows program) with the signed-in account.
 */
function WallpaperEngineAssetsCard({ isActive, signedIn }: { isActive: boolean; signedIn: boolean }) {
  const [assets, setAssets] = useState<WallpaperEngineAssets | null>(null);
  const refresh = useCallback(async () => {
    try {
      setAssets(keepIfSame(await getWallpaperEngineAssets()));
    } catch (e) {
      console.error("Failed to read Wallpaper Engine assets:", e);
    }
  }, []);
  const installing = assets?.progress != null;
  const pageVisible = usePageVisible();
  useEffect(() => {
    if (!isActive || !pageVisible) return;
    refresh();
    const t = setInterval(refresh, installing ? 1000 : 10000);
    return () => clearInterval(t);
  }, [isActive, pageVisible, installing, refresh]);

  const install = async () => {
    const t = setTimeout(refresh, 300);
    try {
      await installWallpaperEngineAssets();
      toast.success("Wallpaper Engine assets installed");
    } catch (e) {
      toast.error(`${e}`);
    } finally {
      clearTimeout(t);
      refresh();
    }
  };
  const remove = async () => {
    try {
      await removeWallpaperEngineAssets();
      toast.success("Removed Mural's copy of the Wallpaper Engine assets");
    } catch (e) {
      toast.error(`${e}`);
    }
    refresh();
  };

  if (!assets) return null;
  const managed = assets.managed_bytes > 0;
  const mb = Math.round(assets.managed_bytes / 1e6);
  const line = installing
    ? `Downloading… ${Math.round(assets.progress ?? 0)}%`
    : assets.source === "mural"
      ? `Installed by Mural · ${mb} MB`
      : assets.source === "steam"
        ? "Using your desktop Steam's Wallpaper Engine"
        : "Not installed. Wallpaper Engine scenes need these shaders and materials.";
  return (
    <div className="flex items-center gap-3 rounded-lg border border-border bg-surface p-4" data-testid="we-assets">
      <div className="flex size-10 items-center justify-center rounded-lg bg-accent/10 text-accent">
        <Package className="size-5" />
      </div>
      <div className="min-w-0 flex-1">
        <p className="text-sm font-medium">Wallpaper Engine assets</p>
        <p className="truncate text-xs text-foreground-muted" title={assets.path ?? undefined}>{line}</p>
        {assets.error && !installing && <p className="text-xs text-error">{assets.error}</p>}
        {installing && (
          <div className="mt-1.5 h-1 overflow-hidden rounded bg-border">
            <div className="h-full bg-accent transition-all" style={{ width: `${assets.progress ?? 0}%` }} />
          </div>
        )}
      </div>
      {signedIn && (
        <Button variant="outline" size="sm" className="gap-2" disabled={installing} onClick={install}>
          {installing ? <Loader2 className="size-4 animate-spin" /> : managed ? <RefreshCw className="size-4" /> : <Download className="size-4" />}
          {installing ? "Downloading" : managed ? "Update" : "Install"}
        </Button>
      )}
      {managed && !installing && (
        <Button variant="outline" size="sm" className="gap-2 text-error hover:text-error" disabled={installing} onClick={remove}>
          <Trash2 className="size-4" /> Remove
        </Button>
      )}
    </div>
  );
}

/**
 * The Steam Web API key row. Workshop search and details need one; it acts
 * for the account that owns it, which is why Remove only unsubscribes on
 * Steam when that is the signed-in account.
 */
function WebApiKeyCard({ status, onChange }: { status: SteamStatus; onChange: () => Promise<void> }) {
  const [editing, setEditing] = useState(false);
  const [value, setValue] = useState("");
  const [show, setShow] = useState(false);
  const [saving, setSaving] = useState(false);
  const key = status.api_key;
  const fromEnv = status.api_key_source === "environment";

  const save = async () => {
    setSaving(true);
    try {
      await setSteamApiKey(value.trim());
      setValue("");
      setEditing(false);
      await onChange();
      toast.success("Steam Web API key saved");
    } catch (e) {
      toast.error(`${e}`);
    } finally {
      setSaving(false);
    }
  };

  const remove = async () => {
    try {
      await clearSteamApiKey();
      await onChange();
      toast.success("Steam Web API key removed");
    } catch (e) {
      toast.error(`${e}`);
    }
  };

  let line: React.ReactNode;
  if (!key) {
    line = <span className="text-warning">Not set. Browse and most of Discover need one.</span>;
  } else if (status.api_key_is_account === false) {
    line = (
      <span className="text-warning">
        Belongs to another Steam account, so Remove won't unsubscribe on Steam.
      </span>
    );
  } else if (status.api_key_is_account === true) {
    line = <>Belongs to {status.account} · Remove also unsubscribes on Steam</>;
  } else {
    line = <>Stored in your system keyring</>;
  }

  return (
    <div className="space-y-3 rounded-lg border border-border bg-surface p-4" data-testid="steam-api-key">
      <div className="flex items-center gap-3">
        <div className="flex size-10 items-center justify-center rounded-lg bg-accent/10 text-accent">
          <Key className="size-5" />
        </div>
        <div className="min-w-0 flex-1">
          <p className="flex items-center gap-2 text-sm font-medium">
            Web API key
            {key && (
              <code className="rounded bg-surface-elevated px-2 py-0.5 text-xs font-normal text-foreground-muted">{key}</code>
            )}
            {fromEnv && <span className="text-xs font-normal text-foreground-muted">from STEAM_API_KEY</span>}
          </p>
          <p className="text-xs text-foreground-muted">{line}</p>
        </div>
        {!editing && (
          <Button variant="outline" size="sm" className="gap-2" onClick={() => setEditing(true)}>
            <Key className="size-4" /> {key ? "Change" : "Add key"}
          </Button>
        )}
        {key && !fromEnv && !editing && (
          <Button variant="outline" size="sm" className="gap-2 text-error hover:text-error" onClick={remove}>
            <Trash2 className="size-4" /> Remove
          </Button>
        )}
      </div>
      {editing && (
        <form
          className="space-y-2"
          onSubmit={(e) => {
            e.preventDefault();
            save();
          }}
        >
          <div className="flex gap-2">
            <div className="relative flex-1">
              <Input
                autoFocus
                type={show ? "text" : "password"}
                placeholder="Paste your Steam Web API key"
                value={value}
                onChange={(e) => setValue(e.target.value)}
                disabled={saving}
                className="pr-10"
              />
              <button
                type="button"
                onClick={() => setShow(!show)}
                className="absolute right-3 top-1/2 -translate-y-1/2 text-foreground-muted hover:text-foreground"
                aria-label={show ? "Hide key" : "Show key"}
              >
                {show ? <EyeOff className="size-4" /> : <Eye className="size-4" />}
              </button>
            </div>
            <Button type="submit" className="gap-2" disabled={saving || !value.trim()}>
              {saving ? <Loader2 className="size-4 animate-spin" /> : <Save className="size-4" />} Save
            </Button>
            <Button type="button" variant="outline" onClick={() => { setEditing(false); setValue(""); }}>
              Cancel
            </Button>
          </div>
          <p className="text-xs text-foreground-muted">
            Get one free from the{" "}
            <a
              href="https://steamcommunity.com/dev/apikey"
              target="_blank"
              rel="noopener noreferrer"
              className="inline-flex items-center gap-1 text-accent hover:underline"
            >
              Steam Web API Key page <ExternalLink className="size-3" />
            </a>
            , signed in as the account Mural uses, so Remove can unsubscribe there. It is kept in your system keyring.
          </p>
        </form>
      )}
    </div>
  );
}

/** What works with the current sign-in and key, in one line. */
function StatusChip({ status, signedIn }: { status: SteamStatus; signedIn: boolean }) {
  const missing = [!signedIn && "Sign in to download", !status.api_key && "Browse needs a Web API key"].filter(Boolean);
  const ok = missing.length === 0;
  return (
    <span
      data-testid="steam-chip"
      className={cn(
        "inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-xs",
        ok ? "bg-success/15 text-success" : "bg-warning/15 text-warning",
      )}
    >
      {ok ? <CheckCircle2 className="size-3" /> : <AlertCircle className="size-3" />}
      {ok ? "Downloads · Browse · Discover" : missing.join(" · ")}
    </span>
  );
}

/**
 * Mural's own Steam account: sign in like the Steam client (password on the
 * left, QR code on the right), approve in the Steam app or enter a code.
 */
export function SteamAccountSection({ isActive }: { isActive: boolean }) {
  const [status, setStatus] = useState<SteamStatus | null>(null);
  const [account, setAccount] = useState("");
  const [password, setPassword] = useState("");
  const [showPassword, setShowPassword] = useState(false);
  const [code, setCode] = useState("");
  /** Password sign-in in progress (the QR side then shows its progress). */
  const [viaPassword, setViaPassword] = useState(false);
  const qrStarted = useRef(false);

  const refresh = useCallback(async () => {
    try {
      setStatus(keepIfSame(await getSteamStatus()));
    } catch (e) {
      console.error("Failed to read Steam status:", e);
    }
  }, []);

  const signedIn = !!status?.account && !status.expired;
  const signIn = status?.sign_in ?? { state: "idle" as const };
  const busy = signIn.state !== "idle" && signIn.state !== "failed";

  const pageVisible = usePageVisible();
  useEffect(() => {
    if (!isActive || !pageVisible) return;
    refresh();
    const t = setInterval(refresh, busy || !signedIn ? 1000 : 5000);
    return () => clearInterval(t);
  }, [isActive, pageVisible, busy, signedIn, refresh]);

  // Show a QR code while Settings is open and nobody is signed in; stop
  // waiting for a scan on leaving.
  useEffect(() => {
    if (!status?.available) return;
    if (isActive && !signedIn && signIn.state === "idle" && !qrStarted.current) {
      qrStarted.current = true;
      setViaPassword(false);
      steamSignInQr().then(refresh).catch((e) => toast.error(`${e}`));
    }
    if (!isActive && qrStarted.current && !viaPassword) {
      qrStarted.current = false;
      steamSignInCancel().catch(() => {});
    }
  }, [isActive, signedIn, signIn.state, status?.available, viaPassword, refresh]);

  // Signed in: forget what was typed.
  useEffect(() => {
    if (signedIn && signIn.state === "idle") {
      setPassword("");
      setCode("");
      setViaPassword(false);
      qrStarted.current = false;
    }
  }, [signedIn, signIn.state]);

  const startPassword = async (useCode: boolean) => {
    setViaPassword(true);
    qrStarted.current = true;
    try {
      await steamSignInPassword(account, password, useCode);
      await refresh();
    } catch (e) {
      toast.error(`${e}`);
      setViaPassword(false);
    }
  };

  const sendCode = async () => {
    try {
      await steamSignInCode(code);
      setCode("");
      await refresh();
    } catch (e) {
      toast.error(`${e}`);
    }
  };

  const newQr = async () => {
    setViaPassword(false);
    qrStarted.current = true;
    await steamSignInQr().catch((e) => toast.error(`${e}`));
    await refresh();
  };

  const signOut = async (thenSignIn: boolean) => {
    await steamSignOut().catch((e) => toast.error(`${e}`));
    qrStarted.current = false;
    setAccount(thenSignIn ? "" : status?.account ?? "");
    await refresh();
  };

  let body: React.ReactNode;
  if (!status) {
    body = <Loader2 className="size-5 animate-spin text-foreground-muted" />;
  } else if (!status.available) {
    body = (
      <div className="flex items-start gap-2 rounded-lg border border-border bg-surface p-4 text-sm">
        <AlertCircle className="mt-0.5 size-4 shrink-0 text-error" />
        <p>DepotDownloader is missing from this installation, so Mural can't sign in to Steam. Reinstall Mural.</p>
      </div>
    );
  } else if (signedIn) {
    body = (
      <div className="space-y-3 rounded-lg border border-border bg-surface p-4" data-testid="steam-signed-in">
        <div className="flex items-center gap-3">
          <div className="flex size-10 items-center justify-center rounded-full bg-accent/15 text-accent">
            <User className="size-5" />
          </div>
          <div className="min-w-0 flex-1">
            <p className="text-sm font-medium">Signed in as {status.account}</p>
            {status.owns_wallpaper_engine === false ? (
              <p className="flex items-center gap-1 text-xs text-warning">
                <AlertCircle className="size-3" /> This account doesn't own Wallpaper Engine; Workshop downloads may fail.
              </p>
            ) : (
              <p className="flex items-center gap-1 text-xs text-foreground-muted">
                <CheckCircle2 className="size-3 text-success" /> Owns Wallpaper Engine · separate from your desktop Steam
              </p>
            )}
          </div>
          <Button variant="outline" size="sm" className="gap-2" onClick={() => signOut(true)}>
            <Users className="size-4" /> Switch account
          </Button>
          <Button variant="outline" size="sm" className="gap-2 text-error hover:text-error" onClick={() => signOut(false)}>
            <LogOut className="size-4" /> Sign out
          </Button>
        </div>
        <p className="truncate text-xs text-foreground-muted" title={status.library_dir}>
          Downloads go to {status.library_dir}
        </p>
      </div>
    );
  } else {
    const failed = signIn.state === "failed" ? signIn.message : null;
    let right: React.ReactNode;
    if (signIn.state === "qr" && !viaPassword) {
      right = (
        <>
          <QrCode rows={signIn.rows} />
          <p className="text-center text-xs text-foreground-muted">Scan with the Steam app on your phone</p>
        </>
      );
    } else if (signIn.state === "approve") {
      right = (
        <div className="space-y-3 text-center" data-testid="steam-approve">
          <Smartphone className="mx-auto size-10 text-accent" />
          <p className="text-sm font-medium">Approve the sign-in in the Steam app</p>
          <p className="text-xs text-foreground-muted">Waiting for your phone…</p>
          <button type="button" className="text-xs text-accent hover:underline" onClick={() => startPassword(true)}>
            Enter a code instead
          </button>
        </div>
      );
    } else if (signIn.state === "code") {
      right = (
        <form
          className="w-full space-y-2"
          data-testid="steam-code"
          onSubmit={(e) => {
            e.preventDefault();
            sendCode();
          }}
        >
          <p className="text-sm font-medium">
            {signIn.email ? `Enter the code sent to ${signIn.email}` : "Enter the code from the Steam app"}
          </p>
          {signIn.previous_wrong && <p className="text-xs text-error">That code wasn't right. Try the current one.</p>}
          <Input
            autoFocus
            value={code}
            onChange={(e) => setCode(e.target.value.toUpperCase())}
            placeholder="XXXXX"
            maxLength={5}
            className="text-center font-mono tracking-[0.4em]"
          />
          <Button type="submit" className="w-full" disabled={code.trim().length < 5}>
            Submit code
          </Button>
        </form>
      );
    } else if (signIn.state === "failed" || (signIn.state === "idle" && qrStarted.current === false)) {
      right = (
        <Button variant="outline" className="gap-2" onClick={newQr}>
          <RefreshCw className="size-4" /> Show a QR code
        </Button>
      );
    } else {
      right = (
        <div className="flex flex-col items-center gap-2 text-xs text-foreground-muted">
          <Loader2 className="size-6 animate-spin" />
          {viaPassword ? "Signing in…" : "Contacting Steam…"}
        </div>
      );
    }
    body = (
      <div className="space-y-3">
        {status.expired && status.account && (
          <div className="flex items-center gap-2 rounded-lg border border-warning/40 bg-warning/10 p-3 text-sm">
            <AlertCircle className="size-4 text-warning" />
            The session for {status.account} expired. Sign in again.
          </div>
        )}
        <div className="grid grid-cols-[1fr_auto_220px] gap-6 rounded-lg border border-border bg-surface p-5">
          <form
            className="space-y-3"
            onSubmit={(e) => {
              e.preventDefault();
              startPassword(false);
            }}
          >
            <p className="text-xs font-semibold uppercase tracking-wide text-accent">Sign in with account name</p>
            <Input
              placeholder="Account name"
              autoComplete="username"
              value={account}
              onChange={(e) => setAccount(e.target.value)}
              disabled={busy && viaPassword}
            />
            <div className="relative">
              <Input
                type={showPassword ? "text" : "password"}
                placeholder="Password"
                autoComplete="current-password"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                disabled={busy && viaPassword}
                className="pr-10"
              />
              <button
                type="button"
                onClick={() => setShowPassword(!showPassword)}
                className="absolute right-3 top-1/2 -translate-y-1/2 text-foreground-muted hover:text-foreground"
                aria-label={showPassword ? "Hide password" : "Show password"}
              >
                {showPassword ? <EyeOff className="size-4" /> : <Eye className="size-4" />}
              </button>
            </div>
            {failed && <p className="text-xs text-error" data-testid="steam-error">{failed}</p>}
            <div className="flex gap-2">
              <Button type="submit" disabled={!account.trim() || !password || (busy && viaPassword)} className="gap-2">
                {busy && viaPassword && <Loader2 className="size-4 animate-spin" />}
                Sign in
              </Button>
              {busy && viaPassword && (
                <Button type="button" variant="outline" onClick={() => newQr()}>
                  Cancel
                </Button>
              )}
            </div>
            <p className="text-xs text-foreground-muted">
              Your password goes to Steam only and is not saved; Mural keeps a session you can sign out of.
            </p>
          </form>
          <div className="w-px bg-border" />
          <div className="flex flex-col items-center justify-center gap-2">
            <p className="self-start text-xs font-semibold uppercase tracking-wide text-accent">
              {viaPassword && busy ? "Steam Guard" : "Or sign in with QR"}
            </p>
            {right}
          </div>
        </div>
      </div>
    );
  }

  return (
    <div id="steam-account" className="scroll-mt-4">
      <SettingsSection
        title="Steam"
        description="Everything Mural asks of Steam: its own sign-in for downloads, separate from your desktop Steam, and a Web API key for Workshop search"
        icon={User}
      >
        {status && <StatusChip status={status} signedIn={signedIn} />}
        {body}
        {status && <WebApiKeyCard status={status} onChange={refresh} />}
        {status?.available && <WallpaperEngineAssetsCard isActive={isActive} signedIn={signedIn} />}
      </SettingsSection>
    </div>
  );
}
