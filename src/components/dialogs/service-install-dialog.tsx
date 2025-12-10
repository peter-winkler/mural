import { useState } from "react";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { Loader2, Zap, Power } from "lucide-react";
import { installService, enableService } from "@/types/tauri";
import { toast } from "sonner";

const STORAGE_KEY = "service-prompt-dismissed";

interface ServiceInstallDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onComplete: () => void;
}

export function ServiceInstallDialog({
  open,
  onOpenChange,
  onComplete,
}: ServiceInstallDialogProps) {
  const [installing, setInstalling] = useState(false);

  const handleInstall = async () => {
    setInstalling(true);
    try {
      await installService();
      await enableService();
      toast.success("Service installed! Your wallpaper will auto-start on login.");
      onOpenChange(false);
      onComplete();
    } catch (error) {
      console.error("Failed to install service:", error);
      toast.error(`Failed to install service: ${error}`);
    } finally {
      setInstalling(false);
    }
  };

  const handleSkip = () => {
    localStorage.setItem(STORAGE_KEY, "true");
    onOpenChange(false);
    onComplete();
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <Zap className="size-5 text-accent" />
            Enable Auto-Start?
          </DialogTitle>
          <DialogDescription className="text-left pt-2 space-y-3">
            <p>
              Would you like to install a background service so your wallpaper
              automatically starts when you log in?
            </p>
            <div className="rounded-lg bg-surface p-3 space-y-2">
              <div className="flex items-start gap-2 text-sm">
                <Power className="size-4 mt-0.5 text-success shrink-0" />
                <span>Wallpaper persists after closing this app</span>
              </div>
              <div className="flex items-start gap-2 text-sm">
                <Zap className="size-4 mt-0.5 text-accent shrink-0" />
                <span>Auto-starts your last wallpaper on login</span>
              </div>
            </div>
            <p className="text-xs text-foreground-muted">
              You can always change this later in Settings.
            </p>
          </DialogDescription>
        </DialogHeader>
        <DialogFooter className="flex-row gap-2 sm:gap-2">
          <Button
            variant="ghost"
            onClick={handleSkip}
            disabled={installing}
            className="flex-1"
          >
            Skip for now
          </Button>
          <Button
            onClick={handleInstall}
            disabled={installing}
            className="flex-1"
          >
            {installing ? (
              <>
                <Loader2 className="size-4 mr-2 animate-spin" />
                Installing...
              </>
            ) : (
              "Install Service"
            )}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

/**
 * Check if the service prompt has been dismissed
 */
export function isServicePromptDismissed(): boolean {
  return localStorage.getItem(STORAGE_KEY) === "true";
}

/**
 * Reset the service prompt dismissed state (for testing)
 */
export function resetServicePrompt(): void {
  localStorage.removeItem(STORAGE_KEY);
}
