/** Transcript row content for the Coding page — the tool card, the
 *  changed-file review rail, the markdown answer rows and the marker builders
 *  (stats footer, stop chip). Row assembly (which rows, which order, which
 *  undo owner) stays with each page; these are the row BODIES.
 */

import { memo, useState, type ReactNode } from "react";

import { Reasoning, ReasoningContent, ReasoningTrigger } from "@/components/ai-elements/reasoning";
import { Button } from "@/components/ui/button";
import { LazyStreamdown } from "@/components/shared/lazy-streamdown";
import { useStreamdownConfig } from "@/hooks/use-streamdown";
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
import {
  codeTurnOutcome,
  formatTokenCount,
  formatTurnDuration,
  type CodeRunChangedFile,
  type CodeRunOutcome,
  type CodeRunState,
  type CodeToolEntry,
  type TurnEntry,
  type ViewingRun,
} from "./code-run-state";
import { AskCard } from "./ask-card";
import { codeToolStub } from "./code-tool-stub";
import { partialPreviewTail, type CardExpansion } from "./card-controls";
import { deriveEditPreview } from "./code-edit-preview";
import { ToolCallPreview } from "./tool-preview";
import { VibeWorkerLiveCard } from "./vibe-console";
import type { TranscriptRow } from "@/components/transcript/transcript";

/** Prose row — kawai's streamdown pipeline (code, math, mermaid, CJK) with
 *  omp's transcript rhythm. Plain text shows while the CDN modules load. */
export function TranscriptMarkdown({ text, streaming }: { text: string; streaming?: boolean }) {
  const { plugins, translations, mermaid } = useStreamdownConfig();
  return (
    <div className="tr-md">
      <LazyStreamdown
        fallback={<div className="whitespace-pre-wrap">{text}</div>}
        isAnimating={streaming}
        mermaid={mermaid}
        plugins={plugins}
        translations={translations}
      >
        {text}
      </LazyStreamdown>
    </div>
  );
}

/** Collapsed reasoning row — ai-elements `Reasoning`, consistent with the
 *  Workbench's thinking views. */
function TranscriptReasoning({ text, label }: { text: string; label: string }) {
  return (
    <Reasoning defaultOpen={false}>
      <ReasoningTrigger getThinkingMessage={() => label} />
      <ReasoningContent>{text}</ReasoningContent>
    </Reasoning>
  );
}

/** Assistant prose with the report affordance every generated answer carries. */
export function AnswerWithReport({ text, streaming }: { text: string; streaming?: boolean }) {
  return (
    <div className="tr-answer">
      <TranscriptMarkdown streaming={streaming} text={text} />
      <ReportAiButton className="tr-report" excerpt={text} />
    </div>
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
  defaultOpen,
  entry,
  onCardsExpanded,
  previewLabel,
}: {
  cardsExpanded: CardExpansion;
  /** Row-builder override (the latest todo card opens to show progress). */
  defaultOpen?: boolean;
  entry: CodeToolEntry;
  onCardsExpanded: (next: CardExpansion) => void;
  previewLabel: string;
}) {
  const pendingPreview = entry.state === "running" ? deriveEditPreview(entry.tool, entry.args) : null;
  return (
    <ToolCard
      argsText={entry.args}
      defaultOpen={defaultOpen ?? entry.state === "failed"}
      error={entry.state === "failed"}
      hasResult={entry.state !== "running"}
      intent={entry.intent}
      meta={entry.elapsedMs != null ? <Badge>{`${entry.elapsedMs} ms`}</Badge> : undefined}
      name={entry.tool}
      onOpenChange={() => onCardsExpanded(null)}
      open={cardsExpanded ?? undefined}
      partial={partialPreviewTail(pendingPreview) ?? undefined}
      running={entry.state === "running"}
      showArgs={false}
      banner={entry.state === "running" && entry.ask ? <AskCard ask={entry.ask} /> : undefined}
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

/** A page-local transcript marker row (slash-command reports, notes). */
export interface TranscriptNote {
  id: string;
  node: ReactNode;
}

/** Everything the transcript folds into ordered rows — the pages supply the
 *  state, this module owns the row layout (shared by both Coding skins). */
export interface TranscriptRowsInput {
  t: (key: TranslationKey, params?: TranslationParams) => string;
  /** Viewed past run's turns, else the live session's turns. */
  shownTurns: TurnEntry[];
  viewing: ViewingRun | null;
  continueRun: () => void;
  exitView: () => void;
  /** Memoized CodeToolEntry per persisted tool call (`<turnId>:t<i>`). */
  persistedTools: Map<string, CodeToolEntry>;
  cardsExpanded: CardExpansion;
  setCardsExpanded: (expansion: CardExpansion) => void;
  undoFile: (file: ChangedFile | CodeRunChangedFile, owner: "live" | string) => Promise<void>;
  undoing: string | null;
  currentGoal: string | null;
  run: CodeRunState;
  preview: CodeRunState["preview"];
  outcome: CodeRunOutcome | null;
  recap: string | null;
  notes: TranscriptNote[];
}

/** Memoized tool ENTRY objects for the persisted turns — the memo'd
 *  CodeToolCard re-renders only the row that actually changed. */
export function buildPersistedTools(shownTurns: TurnEntry[]): Map<string, CodeToolEntry> {
  const map = new Map<string, CodeToolEntry>();
  for (const turn of shownTurns) {
    turn.tools.forEach((record, i) => {
      map.set(`${turn.id}:t${i}`, {
        args: record.args,
        elapsedMs: record.elapsedMs,
        id: `${turn.id}:t${i}`,
        ...(record.intent ? { intent: record.intent } : {}),
        ok: record.ok,
        output: record.output,
        state: record.ok ? "completed" : "failed",
        tool: record.tool,
      });
    });
  }
  return map;
}

/** Every surface folds into ordered rows — persisted turns first (oldest
 *  history), then the live run. TranscriptList owns tail-follow + windowing;
 *  this builder owns the row order: viewing banner, turn cards, the live
 *  run's round trace, outcome/stop rows, the recap and page notes. */
export function buildTranscriptRows(input: TranscriptRowsInput): TranscriptRow[] {
  const {
    t,
    shownTurns,
    viewing,
    continueRun,
    exitView,
    persistedTools,
    cardsExpanded,
    setCardsExpanded,
    undoFile,
    undoing,
    currentGoal,
    run,
    preview,
    outcome,
    recap,
    notes,
  } = input;
  const out: TranscriptRow[] = [];
  // omp's gutter labels: "host" for prompts, "agent" for assistant prose.
  const hostGutter = t("coding.gutterHost");
  const agentGutter = t("coding.gutterAgent");
  // The newest code_todo card opens by default — its progress list is the
  // point of the card; earlier todo snapshots stay collapsed.
  let lastTodoId: string | null = null;
  for (const turn of shownTurns) {
    turn.tools.forEach((record, i) => {
      if (record.tool === "code_todo") lastTodoId = `${turn.id}:t${i}`;
    });
  }
  for (const entry of run.tools) {
    if (entry.tool === "code_todo") lastTodoId = `live:t${entry.id}`;
  }
  // The session browser's banner sits above the viewed turns; the rows
  // render the SELECTED source (viewed past run, else the live session).
  if (viewing != null) {
    out.push({
      content: (
        <div className="bg-accent/10 flex items-center justify-between gap-2 rounded-md border px-3 py-2 text-xs">
          <span className="text-muted-foreground min-w-0 truncate">
            {t("coding.viewingPast")} · <span className="font-mono">{viewing.goal}</span>
          </span>
          <span className="flex shrink-0 items-center gap-1">
            <Button className="h-6 px-2 text-[11px]" onClick={continueRun} size="sm" variant="ghost">
              {t("coding.continueHere")}
            </Button>
            <Button className="text-muted-foreground h-6 px-2 text-[11px]" onClick={exitView} size="sm" variant="ghost">
              {t("coding.backToLive")}
            </Button>
          </span>
        </div>
      ),
      id: "viewing:banner",
      kind: "marker",
    });
  }
  for (const turn of shownTurns) {
    out.push({
      content: <TranscriptMarkdown text={turn.goal} />,
      gutter: hostGutter,
      id: `${turn.id}:goal`,
      kind: "user",
    });
    for (let i = 0; i < turn.tools.length; i++) {
      const entry = persistedTools.get(`${turn.id}:t${i}`);
      if (entry)
        out.push({
          content: (
            <CodeToolCard
              cardsExpanded={cardsExpanded}
              defaultOpen={entry.tool === "code_todo" ? entry.id === lastTodoId : undefined}
              entry={entry}
              onCardsExpanded={setCardsExpanded}
              previewLabel={t("coding.previewing")}
            />
          ),
          id: entry.id,
          kind: "tool",
        });
    }
    if (turn.changedFiles.length > 0) {
      out.push({
        content: (
          <ChangedFilesRail
            files={turn.changedFiles}
            // A viewed past run is read-only review — no Undo there.
            onUndo={viewing == null ? (file) => void undoFile(file, turn.id) : undefined}
            undoing={undoing}
          />
        ),
        id: `${turn.id}:files`,
        kind: "custom",
      });
    }
    // Reasoning precedes the answer it produced — same order as the live row.
    if (turn.thinking) {
      out.push({
        content: <TranscriptReasoning label={t("coding.thinking")} text={turn.thinking} />,
        gutter: agentGutter,
        id: `${turn.id}:thinking`,
        kind: "assistant",
      });
    }
    if (turn.answer)
      out.push({
        content: <AnswerWithReport text={turn.answer} />,
        gutter: agentGutter,
        id: `${turn.id}:answer`,
        kind: "assistant",
      });
    const turnOutcome = codeTurnOutcome(turn);
    if (turnOutcome.kind === "failed") {
      out.push(stopRow(`${turn.id}:outcome`, "err", t("coding.failed"), turnOutcome.message));
    } else if (turnOutcome.kind === "limit") {
      out.push(
        stopRow(
          `${turn.id}:outcome`,
          "warn",
          turnOutcome.reason === "rounds"
            ? t("coding.limitRounds", { rounds: turnOutcome.rounds })
            : t("coding.limitTime"),
        ),
      );
    }
    const stats = statsRow(`${turn.id}:stats`, turn.elapsedMs ?? 0, turn.inputTokens ?? 0, turn.outputTokens ?? 0, t);
    if (stats) out.push(stats);
  }

  if (currentGoal)
    out.push({
      content: <TranscriptMarkdown text={currentGoal} />,
      gutter: hostGutter,
      id: "live:goal",
      kind: "user",
    });
  // Reasoning preview ABOVE what it produced (omp interleave); survives the
  // round's tool calls, cleared when the next round opens.
  if (run.thinking) {
    out.push({
      content: <TranscriptReasoning label={t("coding.thinking")} text={run.thinking} />,
      gutter: agentGutter,
      id: "live:thinking",
      kind: "assistant",
    });
  }
  // Live Vibe worker trace (omp's inset worker card): a mini console per
  // worker — prose tail, current tool, reasoning — replacing dead air while
  // the worker runs its full loop before the director's toolResult lands.
  for (const [worker, trace] of Object.entries(run.vibeProgress)) {
    out.push({
      content: <VibeWorkerLiveCard key={worker} name={worker} trace={trace} />,
      id: `live:vibe:${worker}`,
      kind: "tool",
    });
  }
  for (const entry of run.tools) {
    out.push({
      content: (
        <CodeToolCard
          cardsExpanded={cardsExpanded}
          defaultOpen={entry.tool === "code_todo" ? `live:t${entry.id}` === lastTodoId : undefined}
          entry={entry}
          onCardsExpanded={setCardsExpanded}
          previewLabel={t("coding.previewing")}
        />
      ),
      id: `live:t${entry.id}`,
      kind: "tool",
    });
  }
  if (run.streamText)
    out.push({
      content: <AnswerWithReport streaming text={run.streamText} />,
      gutter: agentGutter,
      id: "live:prose",
      kind: "assistant",
    });
  // The streaming call preview (omp parity): a completed fence parsed while
  // the model was still typing — the pending edit, before dispatch. Cleared
  // by the real toolCall, so the running card takes over 1:1.
  if (preview) {
    out.push({
      content: <ToolCallPreview args={preview.args} previewLabel={t("coding.previewing")} tool={preview.tool} />,
      id: "live:preview",
      kind: "tool",
    });
  }
  if (run.changedFiles.length > 0) {
    out.push({
      content: (
        <ChangedFilesRail files={run.changedFiles} onUndo={(file) => void undoFile(file, "live")} undoing={undoing} />
      ),
      id: "live:files",
      kind: "custom",
    });
  }
  if (run.answer)
    out.push({
      content: <AnswerWithReport text={run.answer} />,
      gutter: agentGutter,
      id: "live:answer",
      kind: "assistant",
    });
  if (run.compactions > 0) {
    out.push({
      content: <div className="tr-divider">{t("coding.compacted", { count: run.compactions })}</div>,
      id: "live:compacted",
      kind: "marker",
    });
  }
  if (outcome?.kind === "failed") {
    out.push(stopRow("live:outcome", "err", t("coding.failed"), outcome.message));
  } else if (outcome?.kind === "limit") {
    out.push(
      stopRow(
        "live:outcome",
        "warn",
        outcome.reason === "rounds" ? t("coding.limitRounds", { rounds: outcome.rounds }) : t("coding.limitTime"),
      ),
    );
  } else if (outcome?.kind === "stopped") {
    out.push(stopRow("live:outcome", "warn", t("coding.stopped")));
  }
  if (run.summary) {
    const stats = statsRow("live:stats", run.summary.elapsedMs, run.summary.inputTokens, run.summary.outputTokens, t);
    if (stats) out.push(stats);
  }
  if (recap) {
    out.push({
      content: (
        <div className="tr-recap">
          <span className="tr-recap-mark">※</span> <span className="tr-recap-label">{t("coding.recap")}:</span> {recap}
        </div>
      ),
      id: "recap",
      kind: "marker",
    });
  }
  for (const note of notes) out.push({ content: note.node, id: note.id, kind: "marker" });
  return out;
}
