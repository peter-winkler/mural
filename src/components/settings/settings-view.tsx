import { useState, useEffect, useRef } from "react";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { Slider } from "@/components/ui/slider";
import {
  SettingsSection,
  SettingsItem,
  SettingsGroup,
  SettingsGroupItem,
} from "./settings-section";
import { WallpiperSection } from "./wallpiper-section";
import {
  Gauge,
  Volume2,
  Mouse,
  KeyRound,
  Key,
  Server,
  Save,
  Trash2,
  Eye,
  EyeOff,
  CheckCircle2,
  XCircle,
  Loader2,
  AlertCircle,
  ExternalLink,
  Monitor,
  Layers,
  Mic,
  Terminal,
} from "lucide-react";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  startAudioCapture,
  stopAudioCapture,
  isAudioCapturing,
  listAudioDevices,
  getAudioState,
} from "@/types/audio";
import { toast } from "sonner";
import {
  getWallpaperConfig,
  updateWallpaperConfig,
  getServiceStatus,
  installService,
  enableService,
  disableService,
  startService,
  stopService,
  storeSteamCredentials,
  hasSteamCredentials,
  deleteSteamCredentials,
  isUsingService,
  hasSteamApiKey,
  getSteamApiKeyMasked,
  setSteamApiKey,
  clearSteamApiKey,
  getAvailableMonitors,
  type WallpaperConfig,
  type ServiceStatus,
  type MonitorInfo,
} from "@/types/tauri";

type QualityPreset = "Low" | "Medium" | "High";

const QUALITY_PRESETS: Record<QualityPreset, { fps: number; label: string; description: string }> = {
  Low: { fps: 15, label: "Low", description: "15 FPS, reduced quality" },
  Medium: { fps: 30, label: "Medium", description: "30 FPS, balanced" },
  High: { fps: 60, label: "High", description: "60 FPS, best quality" },
};

// Common refresh rates for the FPS slider marks
const FPS_MARKS = [15, 30, 60, 90, 120, 144, 165, 240];

interface SettingsViewProps {
  isActive: boolean;
  /** Opens the developer logs page (formerly a sidebar item). */
  onOpenDevLogs?: () => void;
}

export function SettingsView({ isActive, onOpenDevLogs }: SettingsViewProps) {
  // Config state
  const [config, setConfig] = useState<WallpaperConfig>({
    fps: 30,
    quality_preset: "Medium",
    audio_enabled: true,
    volume: 50,
    mouse_input_enabled: false,
    auto_pause_on_battery: true,
    auto_pause_on_fullscreen: true,
    monitor: null,
    // Visual settings
    parallax_enabled: true,
    scaling: "Default",
    clamping: "Default",
    // Audio settings
    no_automute: false,
    audio_processing_enabled: true,
    // Behavior
    no_fullscreen_pause: false,
  });

  // Monitor state
  const [monitors, setMonitors] = useState<MonitorInfo[]>([]);

  // Service state
  const [serviceStatus, setServiceStatus] = useState<ServiceStatus>({
    installed: false,
    enabled: false,
    running: false,
  });
  const [usingServiceMode, setUsingServiceMode] = useState(false);

  // UI state
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);

  // Steam credentials state
  const [steamUsername, setSteamUsername] = useState("");
  const [steamPassword, setSteamPassword] = useState("");
  const [hasCredentials, setHasCredentials] = useState(false);
  const [showPassword, setShowPassword] = useState(false);
  const [savingCredentials, setSavingCredentials] = useState(false);

  // Steam API key state
  const [apiKeyInput, setApiKeyInput] = useState("");
  const [hasApiKey, setHasApiKey] = useState(false);
  const [maskedApiKey, setMaskedApiKey] = useState<string | null>(null);
  const [showApiKey, setShowApiKey] = useState(false);
  const [savingApiKey, setSavingApiKey] = useState(false);

  // Audio reactivity state
  const [audioCapturing, setAudioCapturing] = useState(false);
  const [audioDevices, setAudioDevices] = useState<string[]>([]);
  const [selectedDevice, setSelectedDevice] = useState("auto");
  const [audioLevels, setAudioLevels] = useState<number[]>(Array(16).fill(0));
  const audioIntervalRef = useRef<ReturnType<typeof setInterval> | null>(null);

  // Poll audio levels while capturing
  useEffect(() => {
    if (!isActive || !audioCapturing) {
      setAudioLevels(Array(16).fill(0));
      return;
    }
    audioIntervalRef.current = setInterval(async () => {
      try {
        const state = await getAudioState();
        setAudioLevels(state.bands.slice(0, 16));
      } catch { /* no-op in non-Tauri */ }
    }, 80);
    return () => {
      if (audioIntervalRef.current) clearInterval(audioIntervalRef.current);
    };
  }, [isActive, audioCapturing]);

  // Load all settings on mount
  useEffect(() => {
    loadAllSettings();
  }, []);

  const loadAllSettings = async () => {
    setLoading(true);
    try {
      await Promise.all([
        loadConfig(),
        loadServiceStatus(),
        loadCredentialStatus(),
        loadServiceMode(),
        loadApiKeyStatus(),
        loadMonitors(),
        loadAudioState(),
      ]);
    } finally {
      setLoading(false);
    }
  };

  const loadAudioState = async () => {
    try {
      const [capturing, devices] = await Promise.all([
        isAudioCapturing(),
        listAudioDevices(),
      ]);
      setAudioCapturing(capturing);
      setAudioDevices(devices);
    } catch { /* no-op in non-Tauri */ }
  };

  const loadMonitors = async () => {
    try {
      const availableMonitors = await getAvailableMonitors();
      setMonitors(availableMonitors);
    } catch (error) {
      console.error("Failed to load monitors:", error);
    }
  };

  const loadConfig = async () => {
    try {
      const currentConfig = await getWallpaperConfig();
      setConfig(currentConfig);
    } catch (error) {
      console.error("Failed to load settings:", error);
      toast.error("Failed to load settings");
    }
  };

  const loadServiceStatus = async () => {
    try {
      const status = await getServiceStatus();
      setServiceStatus(status);
    } catch (error) {
      console.error("Failed to load service status:", error);
    }
  };

  const loadServiceMode = async () => {
    try {
      const usingService = await isUsingService();
      setUsingServiceMode(usingService);
    } catch (error) {
      console.error("Failed to load service mode:", error);
    }
  };

  const loadCredentialStatus = async () => {
    try {
      const status = await hasSteamCredentials();
      setHasCredentials(status);
    } catch (error) {
      console.error("Failed to load credential status:", error);
    }
  };

  const loadApiKeyStatus = async () => {
    try {
      const [hasKey, masked] = await Promise.all([
        hasSteamApiKey(),
        getSteamApiKeyMasked(),
      ]);
      setHasApiKey(hasKey);
      setMaskedApiKey(masked);
    } catch (error) {
      console.error("Failed to load API key status:", error);
    }
  };

  // Save settings
  const handleSave = async () => {
    setSaving(true);
    try {
      await updateWallpaperConfig(config);
      toast.success("Settings saved successfully");
    } catch (error) {
      console.error("Failed to save settings:", error);
      toast.error(`Failed to save settings: ${error}`);
    } finally {
      setSaving(false);
    }
  };

  const handleToggleAudioCapture = async () => {
    try {
      if (audioCapturing) {
        await stopAudioCapture();
        setAudioCapturing(false);
      } else {
        await startAudioCapture(selectedDevice === "auto" ? undefined : selectedDevice);
        setAudioCapturing(true);
      }
    } catch (err) {
      toast.error(`Audio capture: ${err}`);
    }
  };

  // Handle preset change
  const handlePresetChange = (preset: QualityPreset) => {
    setConfig({
      ...config,
      fps: QUALITY_PRESETS[preset].fps,
      quality_preset: preset,
    });
  };

  // Service handlers
  const handleInstallService = async () => {
    try {
      await installService();
      await loadServiceStatus();
      toast.success("Service installed! Enable it to auto-start your wallpaper on login.");
    } catch (error) {
      console.error("Failed to install service:", error);
      toast.error(`Failed to install service: ${error}`);
    }
  };

  const handleToggleService = async () => {
    try {
      if (serviceStatus.enabled) {
        await disableService();
        toast.success("Auto-start disabled");
      } else {
        await enableService();
        toast.success("Auto-start enabled");
      }
      await loadServiceStatus();
    } catch (error) {
      console.error("Failed to toggle service:", error);
      toast.error(`Failed to toggle service: ${error}`);
    }
  };

  const handleStartStopService = async () => {
    try {
      if (serviceStatus.running) {
        await stopService();
        toast.success("Service stopped");
      } else {
        await startService();
        toast.success("Service started");
      }
      await loadServiceStatus();
    } catch (error) {
      console.error("Failed to start/stop service:", error);
      toast.error(`Failed to ${serviceStatus.running ? "stop" : "start"} service: ${error}`);
    }
  };

  // Credential handlers
  const handleSaveCredentials = async () => {
    if (!steamUsername.trim() || !steamPassword.trim()) {
      toast.error("Please enter both username and password");
      return;
    }

    setSavingCredentials(true);
    try {
      await storeSteamCredentials(steamUsername, steamPassword);
      await loadCredentialStatus();
      toast.success("Steam credentials saved securely");
      setSteamPassword("");
      setSteamUsername("");
    } catch (error) {
      console.error("Failed to save credentials:", error);
      toast.error(`Failed to save credentials: ${error}`);
    } finally {
      setSavingCredentials(false);
    }
  };

  const handleDeleteCredentials = async () => {
    try {
      await deleteSteamCredentials();
      await loadCredentialStatus();
      toast.success("Steam credentials deleted");
    } catch (error) {
      console.error("Failed to delete credentials:", error);
      toast.error(`Failed to delete credentials: ${error}`);
    }
  };

  // API key handlers
  const handleSaveApiKey = async () => {
    if (!apiKeyInput.trim()) {
      toast.error("Please enter an API key");
      return;
    }

    setSavingApiKey(true);
    try {
      await setSteamApiKey(apiKeyInput.trim());
      await loadApiKeyStatus();
      toast.success("Steam API key saved. Workshop search is now available.");
      setApiKeyInput("");
    } catch (error) {
      console.error("Failed to save API key:", error);
      toast.error(`Failed to save API key: ${error}`);
    } finally {
      setSavingApiKey(false);
    }
  };

  const handleClearApiKey = async () => {
    try {
      await clearSteamApiKey();
      await loadApiKeyStatus();
      toast.success("Steam API key cleared");
    } catch (error) {
      console.error("Failed to clear API key:", error);
      toast.error(`Failed to clear API key: ${error}`);
    }
  };

  // Loading state
  if (loading) {
    return (
      <div className="flex h-full items-center justify-center">
        <div className="flex flex-col items-center gap-4">
          <Loader2 className="size-8 animate-spin text-accent" />
          <p className="text-sm text-foreground-muted">Loading settings...</p>
        </div>
      </div>
    );
  }

  return (
    <div className="h-full overflow-y-auto">
      <div className="mx-auto max-w-3xl space-y-8 p-6">
        {/* Header */}
        <div className="flex items-center justify-between">
          <div>
            <h1 className="text-2xl font-bold">Settings</h1>
            <p className="text-sm text-foreground-muted">
              Configure wallpaper engine behavior and system integration
            </p>
          </div>
          <Button onClick={handleSave} disabled={saving} className="gap-2">
            {saving ? (
              <Loader2 className="size-4 animate-spin" />
            ) : (
              <Save className="size-4" />
            )}
            {saving ? "Saving..." : "Save Settings"}
          </Button>
        </div>

        {/* Performance Section */}
        <SettingsSection
          title="Performance"
          description="Adjust quality and resource usage"
          icon={Gauge}
        >
          {/* Quality Presets */}
          <div className="rounded-lg border border-border bg-surface p-4">
            <p className="mb-3 text-sm font-medium">Quality Preset</p>
            <div className="flex gap-2">
              {(Object.keys(QUALITY_PRESETS) as QualityPreset[]).map((preset) => (
                <button
                  key={preset}
                  onClick={() => handlePresetChange(preset)}
                  className={cn(
                    "flex-1 rounded-md border px-4 py-2 text-sm font-medium transition-colors",
                    config.quality_preset === preset
                      ? "border-accent bg-accent text-white"
                      : "border-border bg-surface-elevated hover:border-accent/50"
                  )}
                >
                  {preset}
                </button>
              ))}
            </div>
            <p className="mt-2 text-xs text-foreground-muted">
              {QUALITY_PRESETS[config.quality_preset as QualityPreset]?.description}
            </p>
          </div>

          {/* FPS Slider */}
          <SettingsItem label="Frame Rate" description={`${config.fps} FPS`}>
            <div className="w-40">
              <Slider
                value={[config.fps]}
                min={15}
                max={240}
                step={1}
                onValueChange={([value]) => {
                  // Snap to nearest common refresh rate if within 3fps
                  const snapped = FPS_MARKS.find((m) => Math.abs(m - value) <= 3) ?? value;
                  setConfig({ ...config, fps: snapped });
                }}
              />
              <div className="mt-1 flex justify-between text-[10px] text-foreground-muted select-none">
                {[30, 60, 120, 165, 240].map((mark) => (
                  <button
                    key={mark}
                    className="hover:text-foreground transition-colors"
                    onClick={() => setConfig({ ...config, fps: mark })}
                  >
                    {mark}
                  </button>
                ))}
              </div>
            </div>
          </SettingsItem>

          {/* Auto-pause options */}
          <SettingsGroup>
            <SettingsGroupItem
              label="Auto-pause on low battery"
              description="Save power when running on battery"
            >
              <Switch
                checked={config.auto_pause_on_battery}
                onCheckedChange={(checked) =>
                  setConfig({ ...config, auto_pause_on_battery: checked })
                }
              />
            </SettingsGroupItem>
            <SettingsGroupItem
              label="Auto-pause when apps are fullscreen"
              description="Pause wallpaper when gaming or watching videos"
            >
              <Switch
                checked={config.auto_pause_on_fullscreen}
                onCheckedChange={(checked) =>
                  setConfig({ ...config, auto_pause_on_fullscreen: checked })
                }
              />
            </SettingsGroupItem>
            <SettingsGroupItem
              label="Ignore fullscreen detection"
              description="Keep wallpaper running even when fullscreen apps are detected"
            >
              <Switch
                checked={config.no_fullscreen_pause}
                onCheckedChange={(checked) =>
                  setConfig({ ...config, no_fullscreen_pause: checked })
                }
              />
            </SettingsGroupItem>
          </SettingsGroup>
        </SettingsSection>

        {/* Display Section */}
        <SettingsSection
          title="Display"
          description="Choose which monitor to display wallpapers on"
          icon={Monitor}
        >
          <div className="rounded-lg border border-border bg-surface p-4">
            <p className="mb-3 text-sm font-medium">Target Monitor</p>
            <div className="flex flex-col gap-2">
              {/* Auto-detect option */}
              <button
                onClick={() => setConfig({ ...config, monitor: null })}
                className={cn(
                  "flex items-center justify-between rounded-md border px-4 py-3 text-sm transition-colors text-left",
                  !config.monitor
                    ? "border-accent bg-accent/10"
                    : "border-border bg-surface-elevated hover:border-accent/50"
                )}
              >
                <div>
                  <span className="font-medium">Auto-detect</span>
                  <p className="text-xs text-foreground-muted mt-0.5">
                    Use the primary monitor
                  </p>
                </div>
                {!config.monitor && (
                  <CheckCircle2 className="size-4 text-accent" />
                )}
              </button>

              {/* Monitor options */}
              {monitors.map((monitor) => (
                <button
                  key={monitor.name}
                  onClick={() => setConfig({ ...config, monitor: monitor.name })}
                  className={cn(
                    "flex items-center justify-between rounded-md border px-4 py-3 text-sm transition-colors text-left",
                    config.monitor === monitor.name
                      ? "border-accent bg-accent/10"
                      : "border-border bg-surface-elevated hover:border-accent/50"
                  )}
                >
                  <div>
                    <span className="font-medium">{monitor.name}</span>
                    {monitor.primary && (
                      <span className="ml-2 text-xs text-accent">(Primary)</span>
                    )}
                    <p className="text-xs text-foreground-muted mt-0.5">
                      {monitor.width} × {monitor.height}
                    </p>
                  </div>
                  {config.monitor === monitor.name && (
                    <CheckCircle2 className="size-4 text-accent" />
                  )}
                </button>
              ))}
            </div>
            {monitors.length === 0 && (
              <p className="text-sm text-foreground-muted mt-2">
                No monitors detected. Using auto-detect.
              </p>
            )}
          </div>
        </SettingsSection>

        {/* Visual Section */}
        <SettingsSection
          title="Visual"
          description="Wallpaper rendering and effects"
          icon={Layers}
        >
          <SettingsGroup>
            <SettingsGroupItem
              label="Parallax effect"
              description="Enable depth/3D parallax mouse tracking"
            >
              <Switch
                checked={config.parallax_enabled}
                onCheckedChange={(checked) =>
                  setConfig({ ...config, parallax_enabled: checked })
                }
              />
            </SettingsGroupItem>
          </SettingsGroup>

          {/* Scaling Mode */}
          <div className="rounded-lg border border-border bg-surface p-4">
            <p className="mb-3 text-sm font-medium">Scaling Mode</p>
            <div className="grid grid-cols-4 gap-2">
              {(["Default", "Stretch", "Fit", "Fill"] as const).map((mode) => (
                <button
                  key={mode}
                  onClick={() => setConfig({ ...config, scaling: mode })}
                  className={cn(
                    "rounded-md border px-3 py-2 text-sm font-medium transition-colors",
                    config.scaling === mode
                      ? "border-accent bg-accent text-white"
                      : "border-border bg-surface-elevated hover:border-accent/50"
                  )}
                >
                  {mode}
                </button>
              ))}
            </div>
            <p className="mt-2 text-xs text-foreground-muted">
              How the wallpaper is scaled to fit your screen
            </p>
          </div>

          {/* Clamping Mode */}
          <div className="rounded-lg border border-border bg-surface p-4">
            <p className="mb-3 text-sm font-medium">Texture Clamping</p>
            <div className="grid grid-cols-4 gap-2">
              {(["Default", "Clamp", "Border", "Repeat"] as const).map((mode) => (
                <button
                  key={mode}
                  onClick={() => setConfig({ ...config, clamping: mode })}
                  className={cn(
                    "rounded-md border px-3 py-2 text-sm font-medium transition-colors",
                    config.clamping === mode
                      ? "border-accent bg-accent text-white"
                      : "border-border bg-surface-elevated hover:border-accent/50"
                  )}
                >
                  {mode}
                </button>
              ))}
            </div>
            <p className="mt-2 text-xs text-foreground-muted">
              How textures behave at edges (affects some wallpapers)
            </p>
          </div>
        </SettingsSection>

        {/* Audio Section */}
        <SettingsSection
          title="Audio"
          description="Configure wallpaper sound settings"
          icon={Volume2}
        >
          <SettingsItem
            label="Enable audio"
            description="Allow wallpapers to play sound"
          >
            <Switch
              checked={config.audio_enabled}
              onCheckedChange={(checked) =>
                setConfig({ ...config, audio_enabled: checked })
              }
            />
          </SettingsItem>

          {config.audio_enabled && (
            <>
              <SettingsItem label="Volume" description={`${config.volume}%`}>
                <div className="w-32">
                  <Slider
                    value={[config.volume]}
                    min={0}
                    max={100}
                    step={5}
                    onValueChange={([value]) =>
                      setConfig({ ...config, volume: value })
                    }
                  />
                </div>
              </SettingsItem>

              <SettingsGroup>
                <SettingsGroupItem
                  label="Audio-reactive visuals"
                  description="Allow wallpapers to react to audio"
                >
                  <Switch
                    checked={config.audio_processing_enabled}
                    onCheckedChange={(checked) =>
                      setConfig({ ...config, audio_processing_enabled: checked })
                    }
                  />
                </SettingsGroupItem>
                <SettingsGroupItem
                  label="Disable auto-mute"
                  description="Keep wallpaper audio when other apps play sound"
                >
                  <Switch
                    checked={config.no_automute}
                    onCheckedChange={(checked) =>
                      setConfig({ ...config, no_automute: checked })
                    }
                  />
                </SettingsGroupItem>
              </SettingsGroup>
            </>
          )}
        </SettingsSection>

        {/* Audio Reactivity Section */}
        <SettingsSection
          title="Audio Reactivity"
          description="Capture system audio to drive wallpaper animations"
          icon={Mic}
        >
          <SettingsItem
            label="Audio capture"
            description={
              audioCapturing
                ? "Capturing system audio"
                : "Enable to allow Mural wallpapers to react to audio"
            }
          >
            <Switch
              checked={audioCapturing}
              onCheckedChange={handleToggleAudioCapture}
            />
          </SettingsItem>

          <div className="rounded-lg border border-border bg-surface p-4 space-y-3">
            <div className="space-y-1.5">
              <label className="text-xs text-foreground-muted">Input Device</label>
              <Select
                value={selectedDevice}
                onValueChange={setSelectedDevice}
              >
                <SelectTrigger className="h-8 text-sm">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="auto">Auto (system default)</SelectItem>
                  {audioDevices.map((d) => (
                    <SelectItem key={d} value={d}>{d}</SelectItem>
                  ))}
                </SelectContent>
              </Select>
              <p className="text-xs text-foreground-muted">
                Devices containing "monitor" capture system audio output.
              </p>
            </div>

            {/* Frequency level meter */}
            <div>
              <label className="text-xs text-foreground-muted mb-1.5 block">
                {audioCapturing ? "Live level" : "Level (inactive)"}
              </label>
              <div className="flex items-end gap-px h-8 rounded bg-surface-elevated px-1.5 py-1">
                {audioLevels.map((v, i) => (
                  <div
                    key={i}
                    className="flex-1 rounded-sm bg-accent/70 transition-[height] duration-75"
                    style={{ height: `${Math.max(4, v * 100)}%` }}
                  />
                ))}
              </div>
            </div>
          </div>

          <p className="text-xs text-foreground-muted">
            Audio reactivity requires Mural native wallpapers (shader or scene type)
            rendered via mural-runtime. Change the device and restart capture if
            levels appear wrong.
          </p>
        </SettingsSection>

        {/* Input Section */}
        <SettingsSection
          title="Input"
          description="Mouse and keyboard interaction"
          icon={Mouse}
        >
          <SettingsItem
            label="Enable mouse interaction"
            description="Allow interactive wallpapers to respond to mouse"
          >
            <Switch
              checked={config.mouse_input_enabled}
              onCheckedChange={(checked) =>
                setConfig({ ...config, mouse_input_enabled: checked })
              }
            />
          </SettingsItem>
        </SettingsSection>

        {/* Steam API Key Section */}
        <SettingsSection
          title="Steam API Key"
          description="Required for Workshop search functionality"
          icon={Key}
        >
          {/* Status */}
          <div className="flex items-center gap-2 rounded-lg border border-border bg-surface p-4">
            {hasApiKey ? (
              <>
                <CheckCircle2 className="size-5 text-success" />
                <span className="text-sm">API key configured</span>
                {maskedApiKey && (
                  <code className="ml-2 rounded bg-surface-elevated px-2 py-0.5 text-xs text-foreground-muted">
                    {maskedApiKey}
                  </code>
                )}
              </>
            ) : (
              <>
                <XCircle className="size-5 text-error" />
                <span className="text-sm">No API key configured - Workshop search is limited</span>
              </>
            )}
          </div>

          {/* API key input */}
          <div className="space-y-3 rounded-lg border border-border bg-surface p-4">
            <div className="space-y-2">
              <label className="text-sm font-medium">Steam Web API Key</label>
              <div className="relative">
                <Input
                  type={showApiKey ? "text" : "password"}
                  placeholder="Enter your Steam Web API key"
                  value={apiKeyInput}
                  onChange={(e) => setApiKeyInput(e.target.value)}
                  disabled={savingApiKey}
                  className="pr-10"
                />
                <button
                  type="button"
                  onClick={() => setShowApiKey(!showApiKey)}
                  className="absolute right-3 top-1/2 -translate-y-1/2 text-foreground-muted hover:text-foreground"
                >
                  {showApiKey ? (
                    <EyeOff className="size-4" />
                  ) : (
                    <Eye className="size-4" />
                  )}
                </button>
              </div>
            </div>

            <div className="flex gap-2 pt-2">
              <Button
                onClick={handleSaveApiKey}
                disabled={savingApiKey || !apiKeyInput.trim()}
                className="gap-2"
              >
                {savingApiKey ? (
                  <Loader2 className="size-4 animate-spin" />
                ) : (
                  <Save className="size-4" />
                )}
                Save API Key
              </Button>
              {hasApiKey && (
                <Button
                  variant="outline"
                  onClick={handleClearApiKey}
                  className="gap-2 text-error hover:text-error"
                >
                  <Trash2 className="size-4" />
                  Clear
                </Button>
              )}
            </div>
          </div>

          <div className="flex flex-col gap-2 text-xs text-foreground-muted">
            <div className="flex items-start gap-2">
              <AlertCircle className="mt-0.5 size-4 shrink-0" />
              <p>
                Get your free API key from the{" "}
                <a
                  href="https://steamcommunity.com/dev/apikey"
                  target="_blank"
                  rel="noopener noreferrer"
                  className="inline-flex items-center gap-1 text-accent hover:underline"
                >
                  Steam Web API Key page
                  <ExternalLink className="size-3" />
                </a>
                . This key enables full Workshop search functionality.
              </p>
            </div>
            <p className="ml-6">
              Your API key is stored securely in your system keyring.
            </p>
          </div>
        </SettingsSection>

        {/* Steam Credentials Section */}
        <SettingsSection
          title="Steam Credentials"
          description="Required to download wallpapers from the Workshop"
          icon={KeyRound}
        >
          {/* Status */}
          <div className="flex items-center gap-2 rounded-lg border border-border bg-surface p-4">
            {hasCredentials ? (
              <>
                <CheckCircle2 className="size-5 text-success" />
                <span className="text-sm">Credentials stored securely</span>
              </>
            ) : (
              <>
                <XCircle className="size-5 text-error" />
                <span className="text-sm">No credentials saved</span>
              </>
            )}
          </div>

          {/* Credential inputs */}
          <div className="space-y-3 rounded-lg border border-border bg-surface p-4">
            <div className="space-y-2">
              <label className="text-sm font-medium">Steam Username</label>
              <Input
                type="text"
                placeholder="Enter your Steam username"
                value={steamUsername}
                onChange={(e) => setSteamUsername(e.target.value)}
                disabled={savingCredentials}
              />
            </div>

            <div className="space-y-2">
              <label className="text-sm font-medium">Steam Password</label>
              <div className="relative">
                <Input
                  type={showPassword ? "text" : "password"}
                  placeholder="Enter your Steam password"
                  value={steamPassword}
                  onChange={(e) => setSteamPassword(e.target.value)}
                  disabled={savingCredentials}
                  className="pr-10"
                />
                <button
                  type="button"
                  onClick={() => setShowPassword(!showPassword)}
                  className="absolute right-3 top-1/2 -translate-y-1/2 text-foreground-muted hover:text-foreground"
                >
                  {showPassword ? (
                    <EyeOff className="size-4" />
                  ) : (
                    <Eye className="size-4" />
                  )}
                </button>
              </div>
            </div>

            <div className="flex gap-2 pt-2">
              <Button
                onClick={handleSaveCredentials}
                disabled={savingCredentials || !steamUsername.trim() || !steamPassword.trim()}
                className="gap-2"
              >
                {savingCredentials ? (
                  <Loader2 className="size-4 animate-spin" />
                ) : (
                  <Save className="size-4" />
                )}
                Save Credentials
              </Button>
              {hasCredentials && (
                <Button
                  variant="outline"
                  onClick={handleDeleteCredentials}
                  className="gap-2 text-error hover:text-error"
                >
                  <Trash2 className="size-4" />
                  Delete
                </Button>
              )}
            </div>
          </div>

          <div className="flex items-start gap-2 text-xs text-foreground-muted">
            <AlertCircle className="mt-0.5 size-4 shrink-0" />
            <p>
              Your password is never stored in plain text. It's encrypted by your
              system keyring (GNOME Keyring/KWallet).
            </p>
          </div>
        </SettingsSection>

        {/* System Service Section */}
        <SettingsSection
          title="System Service"
          description="Auto-start wallpaper on login"
          icon={Server}
        >
          {/* Current Mode Indicator */}
          <div className="rounded-lg border border-border bg-surface p-4">
            <div className="flex items-center justify-between">
              <div className="flex items-center gap-2">
                <span className="text-sm text-foreground-muted">Wallpaper managed by:</span>
                <span className={cn(
                  "text-sm font-medium px-2 py-0.5 rounded",
                  usingServiceMode
                    ? "bg-accent/20 text-accent"
                    : "bg-surface-elevated text-foreground-secondary"
                )}>
                  {usingServiceMode ? "systemd service" : "direct process"}
                </span>
              </div>
              {serviceStatus.installed && !usingServiceMode && serviceStatus.running && (
                <span className="text-xs text-foreground-muted">
                  Service available but not currently in use
                </span>
              )}
            </div>
          </div>

          {/* Service Status */}
          <div className="rounded-lg border border-border bg-surface p-4">
            <div className="grid grid-cols-3 gap-4 text-sm">
              <div className="flex items-center gap-2">
                <span className="text-foreground-muted">Installed:</span>
                {serviceStatus.installed ? (
                  <CheckCircle2 className="size-4 text-success" />
                ) : (
                  <XCircle className="size-4 text-error" />
                )}
              </div>
              <div className="flex items-center gap-2">
                <span className="text-foreground-muted">Enabled:</span>
                {serviceStatus.enabled ? (
                  <CheckCircle2 className="size-4 text-success" />
                ) : (
                  <XCircle className="size-4 text-error" />
                )}
              </div>
              <div className="flex items-center gap-2">
                <span className="text-foreground-muted">Running:</span>
                {serviceStatus.running ? (
                  <CheckCircle2 className="size-4 text-success" />
                ) : (
                  <XCircle className="size-4 text-error" />
                )}
              </div>
            </div>
          </div>

          {/* Service Actions */}
          <div className="flex gap-2">
            {!serviceStatus.installed ? (
              <Button onClick={handleInstallService}>Install Service</Button>
            ) : (
              <>
                <Button variant="outline" onClick={handleToggleService}>
                  {serviceStatus.enabled ? "Disable Auto-Start" : "Enable Auto-Start"}
                </Button>
                <Button
                  variant={serviceStatus.running ? "destructive" : "default"}
                  onClick={handleStartStopService}
                >
                  {serviceStatus.running ? "Stop Service" : "Start Service"}
                </Button>
              </>
            )}
          </div>

          <p className="text-xs text-foreground-muted">
            The wallpaper service keeps your selected wallpaper running. Enable
            auto-start to launch it automatically when you log in.
          </p>
        </SettingsSection>

        {/* wallpiper renderer prerequisites (diagnostics only) */}
        <WallpiperSection />

        {onOpenDevLogs && (
          <SettingsSection
            title="Diagnostics"
            description="Backend and runtime logs, for troubleshooting"
            icon={Terminal}
          >
            <Button variant="outline" onClick={onOpenDevLogs}>
              <Terminal className="mr-2 size-4" />
              Open developer logs
            </Button>
          </SettingsSection>
        )}
      </div>
    </div>
  );
}
