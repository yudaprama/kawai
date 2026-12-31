/** The History tab — the workspace's file/git state in one place: the
 *  outstanding changed files (live run first, else the newest settled turn,
 *  with per-file Undo and the turn-level Undo all), then Past runs (the
 *  session browser — a click loads the run read-only into the Chat
 *  transcript) and the Git checkpoint timeline (preview the diff, two-step
 *  restore). Replaces the classic page's header buttons + dock + drawer.
 */

import { useEffect, useState } from "react";
import { formatDistanceToNow } from "date-fns";
import { id as localeId } from "date-fns/locale";

import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Icon } from "@/components/shared/icon";
import { useI18n } from "@/hooks/use-i18n";
import { getLocale } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { ChangedFilesRail } from "./transcript-rows";
import type { CodeCheckpoint } from "./checkpoint-drawer";
import { formatRunAge, runOutcome, type RunSummary } from "./run-history";
import type { CodeRunChangedFile } from "./code-run-state";
import type { ChangedFile } from "@/features/chat/hooks/supervisor-types";

export interface HistoryTabProps {
  runs: RunSummary[];
  viewing: { runId: string; goal: string } | null;
  onOpenRun: (run: RunSummary) => void;
  /** Re-read `code_list_runs` — the tab calls it on every entry (Radix
   *  Tabs unmounts inactive content, so this is a mount effect). */
  onRefreshRuns: () => void;
  checkpoints: CodeCheckpoint[];
  restoring: string | null;
  restoreError: string | null;
  onRestore: (id: string) => void;
  onPreview: (id: string) => void;
  liveFiles: Array<ChangedFile | CodeRunChangedFile>;
  lastTurnFiles: Array<ChangedFile | CodeRunChangedFile>;
  onUndoFile: (file: ChangedFile | CodeRunChangedFile) => void;
  undoing: string | null;
  onUndoAll: () => void;
  busy: boolean;
}

/** Relative time with locale support (`2 minutes ago` / `2 menit yang lalu`). */
function relativeTime(ms: number, locale: string): string {
  const dateLocale = locale === "id" ? localeId : undefined;
  return formatDistanceToNow(new Date(ms), { addSuffix: true, locale: dateLocale });
}

const OUTCOME_DOT: Record<"ok" | "err" | "limit", string> = {
  ok: "bg-success",
  err: "bg-destructive",
  limit: "bg-warning",
};

export function HistoryTab({
  runs,
  viewing,
  onOpenRun,
  onRefreshRuns,
  checkpoints,
  restoring,
  restoreError,
  onRestore,
  onPreview,
  liveFiles,
  lastTurnFiles,
  onUndoFile,
  undoing,
  onUndoAll,
  busy,
}: HistoryTabProps) {
  const { t } = useI18n();
  const locale = getLocale();
  const [armRestoreId, setArmRestoreId] = useState<string | null>(null);

  // Fresh run list on every tab entry — runs settle outside this tab.
  useEffect(() => {
    onRefreshRuns();
  }, [onRefreshRuns]);

  return (
    <div className="h-full overflow-y-auto">
      <div className="mx-auto w-full max-w-3xl space-y-4 px-4 py-4">
        {/* outstanding changes — the live run's rail wins while a run is in
            flight; idle shows the newest settled turn's rail + Undo all */}
        {liveFiles.length > 0 && <ChangedFilesRail files={liveFiles} onUndo={onUndoFile} undoing={undoing} />}
        {liveFiles.length === 0 && lastTurnFiles.length > 0 && (
          <div className="space-y-2">
            <ChangedFilesRail files={lastTurnFiles} onUndo={onUndoFile} undoing={undoing} />
            <div className="flex justify-end">
              <Button
                className="text-muted-foreground h-7 px-2 text-xs"
                disabled={busy || undoing !== null}
                onClick={onUndoAll}
                size="sm"
                variant="ghost"
              >
                <Icon aria-hidden="true" className="size-3" name="undo" />
                {t("coding.undoAll")}
              </Button>
            </div>
          </div>
        )}

        <Tabs defaultValue="runs">
          <TabsList className="w-full">
            <TabsTrigger value="runs">{t("coding.history")}</TabsTrigger>
            <TabsTrigger value="checkpoints">{t("coding.checkpoints")}</TabsTrigger>
          </TabsList>

          <TabsContent className="mt-3 space-y-1" value="runs">
            {runs.length === 0 ? (
              <p className="text-muted-foreground py-6 text-center text-sm">{t("coding.historyEmpty")}</p>
            ) : (
              runs.map((s) => {
                const cls = runOutcome(s);
                return (
                  <button
                    className="hover:bg-accent/50 flex w-full items-center gap-3 rounded-lg border px-3 py-2.5 text-left transition-colors"
                    key={s.runId}
                    onClick={() => onOpenRun(s)}
                    type="button"
                  >
                    <span aria-hidden="true" className={cn("size-2 shrink-0 rounded-full", OUTCOME_DOT[cls])} />
                    <span className="min-w-0 flex-1">
                      <span className="block truncate text-sm font-medium">{s.goal}</span>
                      <span className="text-muted-foreground block truncate text-xs">
                        {t("coding.runMeta", { turns: s.turns, tools: s.toolCalls, files: s.changedFiles })}
                      </span>
                    </span>
                    {viewing?.runId === s.runId && (
                      <Badge className="shrink-0" variant="secondary">
                        {t("coding.viewingPast")}
                      </Badge>
                    )}
                    <span className="text-muted-foreground w-10 shrink-0 text-right font-mono text-xs">
                      {formatRunAge(s.updatedAt, Date.now())}
                    </span>
                    <Icon aria-hidden="true" className="text-muted-foreground size-3.5 shrink-0" name="chevron-right" />
                  </button>
                );
              })
            )}
          </TabsContent>

          <TabsContent className="mt-3 space-y-1" value="checkpoints">
            {restoreError && (
              <p className="text-destructive pb-1 font-mono text-xs" role="alert">
                {t("coding.restoreFailed")}: {restoreError}
              </p>
            )}
            {checkpoints.length === 0 ? (
              <p className="text-muted-foreground py-6 text-center text-sm">{t("coding.noCheckpoints")}</p>
            ) : (
              checkpoints.map((cp, idx) => (
                <div className="flex items-center gap-3 rounded-lg border px-3 py-2.5" key={cp.id}>
                  <span
                    aria-hidden="true"
                    className={cn("size-2 shrink-0 rounded-full", idx === 0 ? "bg-primary" : "bg-muted-foreground/40")}
                  />
                  <div className="min-w-0 flex-1">
                    <p className="truncate text-sm font-medium" title={cp.label}>
                      {cp.label}
                    </p>
                    <p className="text-muted-foreground text-xs">{relativeTime(cp.createdAtMs, locale)}</p>
                  </div>
                  <Button
                    className="text-muted-foreground h-7 shrink-0 px-2 text-xs"
                    disabled={busy || restoring !== null}
                    onClick={() => onPreview(cp.id)}
                    size="sm"
                    variant="ghost"
                  >
                    <Icon aria-hidden="true" className="size-3" name="eye" />
                    {t("coding.previewDiff")}
                  </Button>
                  <Button
                    className="h-7 shrink-0 px-2 text-xs"
                    disabled={busy || restoring !== null}
                    onClick={() => {
                      // Two-step arm: the restore rolls the whole workspace
                      // back (it snapshots the discarded state first, so it
                      // is itself undoable — but it is still deliberate).
                      if (armRestoreId !== cp.id) {
                        setArmRestoreId(cp.id);
                        return;
                      }
                      setArmRestoreId(null);
                      onRestore(cp.id);
                    }}
                    size="sm"
                    variant={armRestoreId === cp.id ? "destructive" : "outline"}
                  >
                    {restoring === cp.id ? (
                      <Icon aria-hidden="true" className="size-3 animate-spin" name="loader-circle" />
                    ) : armRestoreId === cp.id ? (
                      t("coding.restoreConfirm")
                    ) : (
                      t("coding.restore")
                    )}
                  </Button>
                </div>
              ))
            )}
          </TabsContent>
        </Tabs>
      </div>
    </div>
  );
}
