import { useState } from "react";
import { formatDistanceToNow } from "date-fns";
import { id as localeId } from "date-fns/locale";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Icon } from "@/components/shared/icon";
import { useI18n } from "@/hooks/use-i18n";
import { getLocale } from "@/lib/i18n";
import { cn } from "@/lib/utils";

/** One git checkpoint on kawai's chain. */
export interface CodeCheckpoint {
  id: string;
  label: string;
  createdAtMs: number;
}

interface CheckpointDrawerProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  checkpoints: CodeCheckpoint[];
  onPreview: (id: string) => void;
  onRestore: (id: string) => void;
  restoring: string | null;
}

/** Format relative time with locale support. */
function formatRelativeTime(ms: number, locale: string): string {
  const dateLocale = locale === "id" ? localeId : undefined;
  return formatDistanceToNow(new Date(ms), { addSuffix: true, locale: dateLocale });
}

/** Shorten checkpoint label — truncate goal to 60 chars. */
function shortenLabel(label: string): string {
  if (label.length <= 60) return label;
  return `${label.slice(0, 57)}...`;
}

/**
 * Checkpoint timeline drawer — sidebar on desktop, bottom sheet on mobile.
 * Shows git checkpoints newest first, with preview and restore actions.
 */
export function CheckpointDrawer({
  open,
  onOpenChange,
  checkpoints,
  onPreview,
  onRestore,
  restoring,
}: CheckpointDrawerProps) {
  const { t } = useI18n();
  const locale = getLocale();
  const [armedId, setArmedId] = useState<string | null>(null);

  // Clear armed state when drawer closes
  const handleOpenChange = (nextOpen: boolean) => {
    if (!nextOpen) {
      setArmedId(null);
    }
    onOpenChange(nextOpen);
  };

  const handleRestore = (id: string) => {
    if (armedId !== id) {
      setArmedId(id);
      // Lapse after 3s
      setTimeout(() => setArmedId(null), 3000);
      return;
    }
    setArmedId(null);
    onRestore(id);
  };

  return (
    <Dialog open={open} onOpenChange={handleOpenChange}>
      <DialogContent className="max-w-md max-h-[85vh] flex flex-col">
        <DialogHeader>
          <DialogTitle>{t("coding.checkpoints")}</DialogTitle>
          <DialogDescription className="text-xs text-muted-foreground">{t("coding.checkpointsDesc")}</DialogDescription>
        </DialogHeader>

        {checkpoints.length === 0 ? (
          <div className="flex flex-col items-center justify-center py-16 text-center px-6">
            <Icon name="git-branch" className="size-16 text-muted-foreground/20 mb-4" />
            <p className="text-sm text-muted-foreground mb-2">{t("coding.noCheckpoints")}</p>
            <p className="text-xs text-muted-foreground/70 max-w-xs">{t("coding.checkpointsDesc")}</p>
          </div>
        ) : (
          <ScrollArea className="h-[calc(100vh-180px)] mt-6">
            <div className="space-y-3">
              {checkpoints.map((cp) => {
                const isArmed = armedId === cp.id;
                const isRestoring = restoring === cp.id;
                return (
                  <div
                    key={cp.id}
                    className={cn(
                      "border rounded-lg p-3 space-y-2 transition-colors",
                      isArmed && "border-destructive bg-destructive/5",
                    )}
                  >
                    {/* Header: time + id */}
                    <div className="flex items-start justify-between gap-2">
                      <div className="flex-1 min-w-0">
                        <div className="text-xs text-muted-foreground">
                          {formatRelativeTime(cp.createdAtMs, locale)}
                        </div>
                        <div className="text-xs font-mono text-muted-foreground/70 mt-0.5">{cp.id.slice(0, 10)}</div>
                      </div>
                      <Icon name="git-commit" className="size-4 text-muted-foreground shrink-0 mt-0.5" />
                    </div>

                    {/* Label */}
                    <p className="text-sm text-foreground line-clamp-2" title={cp.label}>
                      {shortenLabel(cp.label)}
                    </p>

                    {/* Actions */}
                    <div className="flex items-center gap-2">
                      <Button
                        variant="outline"
                        size="sm"
                        onClick={() => onPreview(cp.id)}
                        disabled={isRestoring}
                        className="flex-1 text-xs"
                      >
                        <Icon name="file-diff" className="size-3.5 mr-1.5" />
                        {t("coding.previewDiff")}
                      </Button>
                      <Button
                        variant={isArmed ? "destructive" : "outline"}
                        size="sm"
                        onClick={() => handleRestore(cp.id)}
                        disabled={isRestoring}
                        className="flex-1 text-xs"
                      >
                        {isRestoring ? (
                          <Icon name="loader-circle" className="size-3.5 mr-1.5 animate-spin" />
                        ) : (
                          <Icon name="undo" className="size-3.5 mr-1.5" />
                        )}
                        {isArmed ? t("coding.restoreConfirm") : t("coding.restore")}
                      </Button>
                    </div>
                  </div>
                );
              })}
            </div>
          </ScrollArea>
        )}
      </DialogContent>
    </Dialog>
  );
}
