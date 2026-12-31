import { useEffect, useState } from "react";
import { Dialog, DialogContent, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Badge } from "@/components/ui/badge";
import { Icon } from "@/components/shared/icon";
import { call, errText } from "@/lib/api";
import { useI18n } from "@/hooks/use-i18n";
import { cn } from "@/lib/utils";

interface DiffFile {
  path: string;
  status: string;
}

interface DiffResult {
  base: string | null;
  files: DiffFile[];
  patch: string | null;
  truncated: boolean;
}

interface CheckpointDiffPreviewProps {
  checkpointId: string | null;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}

/** One unified-diff line with syntax coloring. */
function DiffLine({ text }: { text: string }) {
  const cls = text.startsWith("+")
    ? "text-success bg-success/5"
    : text.startsWith("-")
      ? "text-destructive bg-destructive/5"
      : text.startsWith("@@") || text.startsWith("---") || text.startsWith("+++")
        ? "text-muted-foreground"
        : "text-foreground";
  return <div className={cn(cls, "whitespace-pre font-mono text-xs")}>{text.length > 0 ? text : " "}</div>;
}

/** File status badge variant. */
function statusVariant(status: string): "default" | "destructive" | "outline" | "secondary" {
  if (status === "A") return "secondary"; // success variant doesn't exist
  if (status === "D") return "destructive";
  return "outline";
}

/** File status label. */
function statusLabel(status: string): string {
  if (status === "A") return "added";
  if (status === "M") return "modified";
  if (status === "D") return "deleted";
  return status;
}

/**
 * Checkpoint diff preview modal — shows git diff output (name-status + patch)
 * via `code_git_diff` op. Loads on open.
 */
export function CheckpointDiffPreview({ checkpointId, open, onOpenChange }: CheckpointDiffPreviewProps) {
  const { t } = useI18n();
  const [diff, setDiff] = useState<DiffResult | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open || !checkpointId) {
      setDiff(null);
      setError(null);
      return;
    }

    let cancelled = false;
    setLoading(true);
    setError(null);

    void (async () => {
      try {
        const result = await call<DiffResult>("code_git_diff", { base: checkpointId });
        if (!cancelled) setDiff(result);
      } catch (err) {
        if (!cancelled) setError(errText(err));
      } finally {
        if (!cancelled) setLoading(false);
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [open, checkpointId]);

  const handleClose = () => {
    onOpenChange(false);
    // Clear state after animation
    setTimeout(() => {
      setDiff(null);
      setError(null);
    }, 200);
  };

  return (
    <Dialog open={open} onOpenChange={handleClose}>
      <DialogContent className="max-w-5xl max-h-[85vh] flex flex-col">
        <DialogHeader>
          <DialogTitle className="font-mono text-sm">
            {checkpointId ? `${t("coding.diffVsCheckpoint")} ${checkpointId.slice(0, 10)}` : t("coding.diff")}
          </DialogTitle>
        </DialogHeader>

        {loading && (
          <div className="flex flex-col items-center justify-center py-12 gap-3">
            <Icon name="loader-circle" className="size-8 animate-spin text-muted-foreground" />
            <p className="text-sm text-muted-foreground">{t("common.loading")}</p>
          </div>
        )}

        {error && (
          <div className="text-destructive text-sm py-4 px-3 bg-destructive/5 rounded-md border border-destructive/20">
            <p className="font-medium mb-1">{t("common.error")}</p>
            <p className="text-xs">{error}</p>
          </div>
        )}

        {diff && !diff.patch && (
          <div className="text-muted-foreground text-sm py-12 text-center">
            <Icon name="check-circle" className="size-12 text-success/30 mx-auto mb-3" />
            {t("coding.diffClean", { base: diff.base ?? "checkpoint" })}
          </div>
        )}

        {diff?.patch && (
          <div className="flex-1 min-h-0 space-y-3">
            {/* File list */}
            {diff.files.length > 0 && (
              <div>
                <p className="text-xs text-muted-foreground mb-2">
                  {diff.files.length} {diff.files.length === 1 ? "file" : "files"} changed
                </p>
                <div className="flex flex-wrap gap-1.5">
                  {diff.files.map((file) => (
                    <Badge key={file.path} variant={statusVariant(file.status)} className="text-xs font-mono">
                      <span className="opacity-70 mr-1">{statusLabel(file.status)}</span>
                      {file.path}
                    </Badge>
                  ))}
                </div>
              </div>
            )}

            {/* Patch */}
            <ScrollArea className="h-full max-h-[55vh] border rounded-lg">
              <div className="bg-muted p-3 space-y-0.5">
                {diff.patch.split("\n").map((line) => (
                  <DiffLine key={line} text={line} />
                ))}
              </div>
            </ScrollArea>

            {diff.truncated && <p className="text-muted-foreground text-xs text-center">{t("coding.diffTruncated")}</p>}
          </div>
        )}
      </DialogContent>
    </Dialog>
  );
}
