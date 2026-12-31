/** Shared transcript row content for the Coding pages — the pieces both the
 *  classic (omp-skin) page and the redesigned page render identically:
 *  the tool card, the changed-file review rail, the answer row and the two
 *  marker builders (stats footer, stop chip). Row assembly (which rows, which
 *  order, which undo owner) stays with each page; these are the row BODIES.
 */

import { memo, useState } from "react";

import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Icon } from "@/components/shared/icon";
import { ReportAiButton } from "@/components/shared/report-ai-dialog";
import { useI18n } from "@/hooks/use-i18n";
import type { TranslationKey, TranslationParams } from "@/lib/i18n";
import { call, errText } from "@/lib/api";
import { renderStepReport } from "@/features/workbench/components/tool-views";
import { ToolCard } from "@/components/tool-card/tool-card";
import { Badge } from "@/components/tool-card/primitives";
import { cn } from "@/lib/utils";
import type { ChangedFile } from "@/features/chat/hooks/supervisor-types";
import { formatTokenCount, formatTurnDuration, type CodeRunChangedFile, type CodeToolEntry } from "./code-run-state";
import { codeToolStub } from "./code-tool-stub";
import { partialPreviewTail, type CardExpansion } from "./card-controls";
import { deriveEditPreview } from "./code-edit-preview";
import { ToolCallPreview } from "./tool-preview";
import type { TranscriptRow } from "@/components/transcript/transcript";

/** Assistant prose with the report affordance every generated answer carries. */
export function AnswerWithReport({ text }: { text: string }) {
  return (
    <>
      {text}
      <ReportAiButton excerpt={text} />
    </>
  );
}

/** Stop/marker row: a status chip, optionally with the failure message. */
export function stopRow(id: string, tone: "err" | "warn", label: string, message?: string): TranscriptRow {
  return {
    content: (
      <span className="tr-stop">
        <span className={`tr-chip tr-chip--${tone}`}>{label}</span>
        {message && <span className="tr-stop-msg">{message}</span>}
      </span>
    ),
    id,
    kind: "marker",
  };
}

/** Per-turn stats footer row (`14.9s · 71K tok this turn`), omp's footer
 *  line; hidden when neither duration nor usage is known. */
export function statsRow(
  id: string,
  elapsedMs: number,
  inputTokens: number,
  outputTokens: number,
  t: (key: TranslationKey, params?: TranslationParams) => string,
): TranscriptRow | null {
  const totalTokens = inputTokens + outputTokens;
  if (elapsedMs <= 0 && totalTokens <= 0) return null;
  const time = elapsedMs > 0 ? formatTurnDuration(elapsedMs) : null;
  const label =
    time && totalTokens > 0
      ? t("coding.turnStats", { time, tokens: formatTokenCount(totalTokens) })
      : time
        ? t("coding.turnStatsTimeOnly", { time })
        : t("coding.turnStats", { time: "0ms", tokens: formatTokenCount(totalTokens) });
  return {
    content: <div className="tr-stats">{label}</div>,
    id,
    kind: "marker",
  };
}

/** One tool round on the omp-borrowed card chrome: derived summary +
 *  elapsed chip in the header, raw fence args and the registry report
 *  (`renderStepReport`) in the body. Settled cards collapse to head +
 *  result stub — the omp presenter model (head = call summary, stub =
 *  envelope headline fact) — and only failures open by default. Memoized
 *  on the entry identity: a streaming token re-render skips every settled
 *  card in the window. */
export const CodeToolCard = memo(function CodeToolCard({
  cardsExpanded,
  entry,
  onCardsExpanded,
  previewLabel,
}: {
  cardsExpanded: CardExpansion;
  entry: CodeToolEntry;
  onCardsExpanded: (next: CardExpansion) => void;
  previewLabel: string;
}) {
  const pendingPreview = entry.state === "running" ? deriveEditPreview(entry.tool, entry.args) : null;
  return (
    <ToolCard
      argsText={entry.args}
      defaultOpen={entry.state === "failed"}
      error={entry.state === "failed"}
      hasResult={entry.state !== "running"}
      intent={entry.intent}
      meta={entry.elapsedMs != null ? <Badge>{`${entry.elapsedMs} ms`}</Badge> : undefined}
      name={entry.tool}
      onOpenChange={() => onCardsExpanded(null)}
      open={cardsExpanded ?? undefined}
      partial={partialPreviewTail(pendingPreview) ?? undefined}
      running={entry.state === "running"}
      stub={codeToolStub(entry.tool, entry.output)}
    >
      {/* omp's presenter model while the tool runs: the call IS the
       *  preview — write-ish tools show their args-derived diff until the
       *  result replaces it with the real report. */}
      {pendingPreview != null ? (
        <ToolCallPreview args={entry.args} previewLabel={previewLabel} tool={entry.tool} />
      ) : entry.output ? (
        renderStepReport(entry.tool, entry.output)
      ) : null}
      {entry.output ? <ReportAiButton excerpt={entry.output} /> : null}
    </ToolCard>
  );
});

/** The changed-file review rail, shared by the live run and persisted turns.
 *  Enhanced: collapsible (5 default), preview button, armed Undo. */
export function ChangedFilesRail({
  files,
  onUndo,
  undoing,
}: {
  files: Array<ChangedFile | CodeRunChangedFile>;
  /** Absent in the session browser's read-only review of a past run. */
  onUndo?: (file: ChangedFile | CodeRunChangedFile) => void;
  undoing: string | null;
}) {
  const { t } = useI18n();
  const [expanded, setExpanded] = useState(false);
  const [previewFile, setPreviewFile] = useState<string | null>(null);
  const [previewContent, setPreviewContent] = useState<string | null>(null);
  const [previewLoading, setPreviewLoading] = useState(false);
  const [previewError, setPreviewError] = useState<string | null>(null);

  const DEFAULT_COLLAPSED = 5;
  const hasMore = files.length > DEFAULT_COLLAPSED;
  const visibleFiles = expanded || !hasMore ? files : files.slice(0, DEFAULT_COLLAPSED);
  const hiddenCount = files.length - DEFAULT_COLLAPSED;

  const loadPreview = async (path: string) => {
    setPreviewFile(path);
    setPreviewContent(null);
    setPreviewLoading(true);
    setPreviewError(null);
    try {
      const result = await call<{ content: string; mimeType: string }>("office_read_file", { path });
      if (result.mimeType.startsWith("text/")) {
        setPreviewContent(result.content);
      } else {
        setPreviewError(t("coding.previewBinary"));
      }
    } catch (err) {
      setPreviewError(errText(err));
    } finally {
      setPreviewLoading(false);
    }
  };

  const closePreview = () => {
    setPreviewFile(null);
    setPreviewContent(null);
    setPreviewError(null);
  };

  return (
    <>
      <div className="border-border bg-card rounded-lg border p-3 space-y-2">
        {/* Header */}
        <div className="flex items-center justify-between">
          <h4 className="text-foreground text-sm font-semibold">
            {t("coding.changedFiles")} ({files.length})
          </h4>
          {hasMore && (
            <Button
              variant="ghost"
              size="sm"
              onClick={() => setExpanded(!expanded)}
              className="text-muted-foreground hover:text-foreground h-6 px-2 text-xs"
            >
              <Icon name={expanded ? "chevron-up" : "chevron-down"} className="size-3.5 mr-1" />
              {expanded ? t("coding.showLess") : t("coding.showMore", { count: hiddenCount })}
            </Button>
          )}
        </div>

        {/* File list */}
        <div className="space-y-1">
          {visibleFiles.map((file) => {
            const fileName = file.path.split("/").pop() || file.path;
            const dirPath = file.path.substring(0, file.path.length - fileName.length);
            return (
              <div key={file.path} className="hover:bg-muted/50 group flex items-center gap-2 rounded px-2 py-1.5">
                <Icon
                  name={file.created ? "file-plus" : "file-text"}
                  className={cn("size-4 shrink-0", file.created ? "text-success" : "text-warning")}
                />
                <div className="min-w-0 flex-1">
                  <div className="flex items-baseline gap-1.5">
                    <span className="text-foreground truncate text-sm font-medium">{fileName}</span>
                    <span className="text-muted-foreground text-xs">
                      ({file.created ? t("coding.created") : t("coding.modified")})
                    </span>
                  </div>
                  {dirPath && <div className="text-muted-foreground truncate font-mono text-xs">{dirPath}</div>}
                </div>
                <Button
                  variant="ghost"
                  size="sm"
                  className="h-7 shrink-0 px-2 text-xs opacity-0 transition-opacity group-hover:opacity-100"
                  onClick={() => void loadPreview(file.path)}
                >
                  <Icon name="file" className="size-3.5 mr-1" />
                  {t("coding.preview")}
                </Button>
                {onUndo && (
                  <Button
                    variant="ghost"
                    size="sm"
                    className="h-7 shrink-0 px-2 text-xs"
                    disabled={undoing !== null}
                    onClick={() => onUndo(file)}
                    title={file.created ? t("coding.deleteFile") : t("coding.restoreFile")}
                  >
                    {undoing === file.path ? (
                      <Icon name="loader-circle" className="size-3 animate-spin" />
                    ) : (
                      <Icon name="undo" className="size-3" />
                    )}
                  </Button>
                )}
              </div>
            );
          })}
        </div>
      </div>

      {/* Preview Dialog */}
      <Dialog open={previewFile !== null} onOpenChange={(open) => !open && closePreview()}>
        <DialogContent className="max-h-[80vh] max-w-4xl">
          <DialogHeader>
            <DialogTitle className="truncate font-mono text-sm">{previewFile}</DialogTitle>
          </DialogHeader>
          {previewLoading && (
            <div className="flex items-center justify-center py-12">
              <Icon name="loader-circle" className="text-muted-foreground size-6 animate-spin" />
            </div>
          )}
          {previewError && <div className="text-destructive py-4 text-sm">{previewError}</div>}
          {previewContent && (
            <ScrollArea className="h-full max-h-[60vh]">
              <div className="bg-muted rounded-lg border p-3 space-y-0.5 font-mono text-xs">
                {previewContent.split("\n").map((line) => {
                  const cls = line.startsWith("+")
                    ? "text-success bg-success/5"
                    : line.startsWith("-")
                      ? "text-destructive bg-destructive/5"
                      : line.startsWith("@@") || line.startsWith("---") || line.startsWith("+++")
                        ? "text-muted-foreground"
                        : "text-foreground";
                  return (
                    <div key={line} className={cn(cls, "whitespace-pre")}>
                      {line.length > 0 ? line : " "}
                    </div>
                  );
                })}
              </div>
            </ScrollArea>
          )}
        </DialogContent>
      </Dialog>
    </>
  );
}
