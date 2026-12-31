/** The Vibe tab — the director's control room, separate from the chat
 *  transcript: the directive card (one submit = one vibe run; the mode is
 *  the tab, there is no armed toggle), the live worker consoles while the
 *  director delegates, the persistent worker roster as a card grid (with
 *  the kill-all exit) and the latest vibe result with its changed files.
 *  The full transcript still lives in the Chat tab — the run is shared.
 */

import { useEffect, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";

import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Badge } from "@/components/ui/badge";
import { Textarea } from "@/components/ui/textarea";
import { Icon } from "@/components/shared/icon";
import { ThinkingBlock } from "@/components/transcript/thinking-block";
import { useI18n } from "@/hooks/use-i18n";
import { VibeOnboarding } from "./vibe-onboarding";
import { VibeWorkerLiveCard, stateIcon, stateIconClass, simplifyTier, type VibeWorkerInfo } from "./vibe-console";
import {
  codeTurnOutcome,
  formatTurnDuration,
  type CodeRunChangedFile,
  type CodeRunOutcome,
  type CodeRunSummary,
  type CodeRunTurn,
  type VibeWorkerTrace,
} from "./code-run-state";
import { AnswerWithReport, ChangedFilesRail, statsRow, stopRow } from "./transcript-rows";
import type { ChangedFile } from "@/features/chat/hooks/supervisor-types";
import { cn } from "@/lib/utils";

export interface VibeTabProps {
  workspacePath: string | null;
  busy: boolean;
  queueLength: number;
  directivePlaceholder: string;
  onSubmitDirective: (text: string) => void;
  // the live run, when it is a vibe run (tier "vibe" from the started event;
  // a stopped vibe run keeps its tier — it stays visible until superseded)
  liveTier: string | null;
  liveGoal: string | null;
  roundLabel: string | null;
  thinking: string;
  streamText: string;
  answer: string | null;
  changedFiles: Array<ChangedFile | CodeRunChangedFile>;
  summary: CodeRunSummary | null;
  outcome: CodeRunOutcome | null;
  traces: Record<string, VibeWorkerTrace>;
  // the newest PERSISTED vibe turn (tracked from the run that settled)
  lastVibeTurn: CodeRunTurn | null;
  // persistent worker roster (vibe_status)
  roster: VibeWorkerInfo[];
  onKillAll: () => void;
  /** Re-read `vibe_status` — the tab calls it on every entry (Radix Tabs
   *  unmounts inactive content, so this is a mount effect). */
  onRefreshRoster: () => void;
  // undo surface for the result rails
  onUndoFile: (file: ChangedFile | CodeRunChangedFile) => void;
  undoing: string | null;
}

function OutcomeMeta({
  outcome,
  summary,
  idPrefix,
}: {
  outcome: CodeRunOutcome | null;
  summary: CodeRunSummary | null;
  idPrefix: string;
}) {
  const { t } = useI18n();
  const rows = [];
  if (outcome?.kind === "failed") rows.push(stopRow(`${idPrefix}:outcome`, "err", t("coding.failed"), outcome.message));
  else if (outcome?.kind === "limit")
    rows.push(
      stopRow(
        `${idPrefix}:outcome`,
        "warn",
        outcome.reason === "rounds" ? t("coding.limitRounds", { rounds: outcome.rounds }) : t("coding.limitTime"),
      ),
    );
  else if (outcome?.kind === "stopped") rows.push(stopRow(`${idPrefix}:outcome`, "warn", t("coding.stopped")));
  if (summary) {
    const stats = statsRow(`${idPrefix}:stats`, summary.elapsedMs, summary.inputTokens, summary.outputTokens, t);
    if (stats) rows.push(stats);
  }
  if (rows.length === 0) return null;
  return (
    <div className="space-y-1">
      {rows.map((row) => (
        <div key={row.id}>{row.content}</div>
      ))}
    </div>
  );
}

/** One persistent worker as a roster card — state glyph, tier, latest brief,
 *  answer tail, and the turns/files/elapsed facts. The richer sibling of the
 *  HUD roster row (the HUD strip is the classic page's surface). */
function WorkerCard({ worker }: { worker: VibeWorkerInfo }) {
  const { t } = useI18n();
  return (
    <Card className="gap-2 py-0">
      <div className="flex items-center gap-2 px-4 pt-3">
        <Icon
          aria-label={worker.state}
          className={cn("size-4 shrink-0", stateIconClass(worker.state))}
          name={stateIcon(worker.state)}
        />
        <span className="min-w-0 truncate font-mono text-sm font-medium">{worker.name}</span>
        <Badge className="px-1.5 py-0 text-[10px]" variant="outline">
          {simplifyTier(worker.tier)}
        </Badge>
        <span className="text-muted-foreground ml-auto shrink-0 font-mono text-[10px] uppercase">{worker.state}</span>
      </div>
      {worker.lastBrief && (
        <p className="text-muted-foreground truncate px-4 text-xs" title={worker.lastBrief}>
          {worker.lastBrief}
        </p>
      )}
      {worker.answer && (
        <p className="text-foreground/80 px-4 text-xs italic line-clamp-2" title={worker.answer}>
          {worker.answer}
        </p>
      )}
      <div className="text-muted-foreground flex items-center gap-3 px-4 pb-3 font-mono text-[11px]">
        <span>{t("coding.workerTurns", { turns: worker.turns })}</span>
        <span>{t("coding.workerFiles", { count: worker.files.length })}</span>
        {worker.elapsedMs > 0 && <span>{formatTurnDuration(worker.elapsedMs)}</span>}
      </div>
    </Card>
  );
}

export function VibeTab({
  workspacePath,
  busy,
  queueLength,
  directivePlaceholder,
  onSubmitDirective,
  liveTier,
  liveGoal,
  roundLabel,
  thinking,
  streamText,
  answer,
  changedFiles,
  summary,
  outcome,
  traces,
  lastVibeTurn,
  roster,
  onKillAll,
  onRefreshRoster,
  onUndoFile,
  undoing,
}: VibeTabProps) {
  const { t } = useI18n();
  const [directive, setDirective] = useState("");
  const [armKill, setArmKill] = useState(false);

  // Fresh roster on every tab entry — between-runs worker states change
  // outside this tab (runs settle, workers persist across restarts).
  useEffect(() => {
    onRefreshRoster();
  }, [onRefreshRoster]);

  const submitDirective = () => {
    const text = directive.trim();
    if (!text) return;
    setDirective("");
    onSubmitDirective(text);
  };

  const onDirectiveKeyDown = (e: ReactKeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key !== "Enter" || e.shiftKey) return;
    if (e.nativeEvent.isComposing) return;
    e.preventDefault();
    submitDirective();
  };

  const turnOutcome = lastVibeTurn != null ? codeTurnOutcome(lastVibeTurn) : null;
  const showLive = liveTier === "vibe";
  const showWorkers = roster.length > 0;
  const showResult = lastVibeTurn != null && !showLive;
  const showEmpty = !showLive && !showWorkers && !showResult;

  return (
    <div className="h-full overflow-y-auto">
      <div className="mx-auto w-full max-w-3xl space-y-4 px-4 py-4">
        <VibeOnboarding workspacePath={workspacePath} />

        {/* directive */}
        <Card className="gap-3 py-4">
          <div className="space-y-1.5 px-4">
            <h3 className="flex items-center gap-2 text-sm font-semibold">
              <Icon aria-hidden="true" className="text-primary size-4" name="zap" />
              {t("coding.vibeTitle")}
            </h3>
            <p className="text-muted-foreground text-sm">{t("coding.vibeDescription")}</p>
          </div>
          <div className="space-y-2 px-4">
            <Textarea
              className="min-h-24 resize-none"
              disabled={!workspacePath}
              onChange={(e) => setDirective(e.target.value)}
              onKeyDown={onDirectiveKeyDown}
              placeholder={directivePlaceholder}
              value={directive}
            />
            <div className="flex items-center justify-between gap-3">
              <span className="text-muted-foreground text-xs">
                {busy && queueLength > 0
                  ? `${t("coding.queued")} ×${queueLength}`
                  : busy
                    ? t("coding.running")
                    : t("coding.vibeHint")}
              </span>
              <Button disabled={!directive.trim() || !workspacePath} onClick={submitDirective} size="sm">
                <Icon aria-hidden="true" className="size-3.5" name="send" />
                {t("coding.send")}
              </Button>
            </div>
          </div>
        </Card>

        {/* live vibe run — worker consoles replace dead air while the
            director delegates; the prose/answer land as they stream */}
        {showLive && (
          <Card className="gap-0 py-0">
            <div className="flex items-center gap-2 border-b px-4 py-3">
              <Icon aria-hidden="true" className="text-primary size-4" name="zap" />
              <span className="min-w-0 flex-1 truncate text-sm font-medium" title={liveGoal ?? undefined}>
                {liveGoal ?? t("coding.tierVibe")}
              </span>
              {roundLabel && <span className="text-muted-foreground shrink-0 font-mono text-xs">{roundLabel}</span>}
            </div>
            <div className="space-y-3 px-4 py-3">
              {thinking && <ThinkingBlock text={thinking} />}
              {Object.entries(traces).map(([worker, trace]) => (
                <VibeWorkerLiveCard key={worker} name={worker} trace={trace} />
              ))}
              {(streamText || answer) && (
                <div className="text-sm leading-relaxed whitespace-pre-wrap">
                  <AnswerWithReport text={answer ?? streamText} />
                </div>
              )}
              {changedFiles.length > 0 && (
                <ChangedFilesRail files={changedFiles} onUndo={onUndoFile} undoing={undoing} />
              )}
              <OutcomeMeta idPrefix="vibe-live" outcome={outcome} summary={summary} />
            </div>
          </Card>
        )}

        {/* persistent worker roster */}
        {showWorkers && (
          <section className="space-y-2">
            <div className="flex items-center gap-2">
              <Icon aria-hidden="true" className="text-muted-foreground size-4" name="bot" />
              <h3 className="text-foreground text-sm font-semibold">{t("coding.workers")}</h3>
              <Badge className="text-muted-foreground" variant="secondary">
                {roster.filter((w) => w.state === "running").length > 0
                  ? t("coding.workersRunning", { count: roster.filter((w) => w.state === "running").length })
                  : t("coding.workersIdle")}
              </Badge>
              <Button
                className="text-muted-foreground ml-auto h-7 px-2 text-xs"
                disabled={busy}
                onClick={() => {
                  if (!armKill) {
                    setArmKill(true);
                    return;
                  }
                  setArmKill(false);
                  onKillAll();
                }}
                size="sm"
                variant={armKill ? "destructive" : "ghost"}
              >
                <Icon aria-hidden="true" className="size-3" name="square" />
                {armKill ? t("coding.restoreConfirm") : t("coding.killAllWorkers")}
              </Button>
            </div>
            <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
              {roster.map((worker) => (
                <WorkerCard key={worker.id} worker={worker} />
              ))}
            </div>
          </section>
        )}

        {/* latest settled vibe result */}
        {showResult && lastVibeTurn != null && (
          <Card className="gap-3 py-4">
            <div className="space-y-1 px-4">
              <h3 className="text-foreground text-sm font-semibold">{t("coding.results")}</h3>
              <p className="text-muted-foreground truncate text-xs" title={lastVibeTurn.goal}>
                {lastVibeTurn.goal}
              </p>
            </div>
            <div className="space-y-3 px-4">
              {lastVibeTurn.answer && (
                <div className="text-sm leading-relaxed whitespace-pre-wrap">
                  <AnswerWithReport text={lastVibeTurn.answer} />
                </div>
              )}
              {lastVibeTurn.changedFiles.length > 0 && (
                <ChangedFilesRail files={lastVibeTurn.changedFiles} onUndo={onUndoFile} undoing={undoing} />
              )}
              <OutcomeMeta idPrefix="vibe-result" outcome={turnOutcome} summary={null} />
              {(() => {
                const stats = statsRow(
                  "vibe-result:stats",
                  lastVibeTurn.elapsedMs ?? 0,
                  lastVibeTurn.inputTokens ?? 0,
                  lastVibeTurn.outputTokens ?? 0,
                  t,
                );
                return stats ? <div>{stats.content}</div> : null;
              })()}
            </div>
          </Card>
        )}

        {showEmpty && (
          <div className="text-muted-foreground flex flex-col items-center gap-2 py-8 text-center text-sm">
            <Icon aria-hidden="true" className="size-8" name="bot" />
            <p>{t("coding.workersEmpty")}</p>
          </div>
        )}
      </div>
    </div>
  );
}
