/** The Coding mode's redesigned page — the kawai design language over the
 *  shared run engine (`useCodingRun`). Everything that is NOT skin lives in
 *  the engine hook: the agent-run state machine, persisted transcript,
 *  session browser, checkpoints, vibe roster, undo, recap, slash commands
 *  and the composer plumbing. This file owns the redesign chrome: the
 *  header, the Chat/Vibe/History tabs, and the tab-aware submit/vibe
 *  routing (a bare `/vibe` switches to the Vibe tab — the tab IS the mode).
 *
 *  The engine records the vibe run's adopted turn (`onAdoptedVibeTurn`) so
 *  the Vibe tab can show its result; both pages implement the same `active`
 *  contract (re-sync on re-entry, cancel the stream on teardown).
 */

import { useCallback, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";

import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Icon } from "@/components/shared/icon";
import { useI18n } from "@/hooks/use-i18n";
import { call, errText } from "@/lib/api";
import type { CodeRunChangedFile, CodeRunTurn } from "./code-run-state";
import { fmtPercent, formatClock, formatTokenCount } from "./code-run-state";
import { parseVibeDirective } from "./composer-commands";
import { useCodingWorkspace } from "./use-coding-workspace";
import { useCodingRun } from "./use-coding-run";
import { ChatTab } from "./chat-tab";
import { VibeTab } from "./vibe-tab";
import { HistoryTab } from "./history-tab";
import { CodingHeader, type HeaderPhase } from "./coding-header";
import { CheckpointDiffPreview } from "./checkpoint-diff-preview";
import { writeCodingUi } from "./coding-ui-flag";
import type { ChangedFile } from "@/features/chat/hooks/supervisor-types";

type CodingTab = "chat" | "vibe" | "history";

export function CodingPageV2({ active }: { active: boolean }) {
  const { t } = useI18n();

  // ── workspace ────────────────────────────────────────────────────────────
  const ws = useCodingWorkspace(active);
  const {
    workspace,
    workspaceError,
    workspaceBusy,
    manualPath,
    setManualPath,
    applyWorkspace,
    pickFolder,
    desktopPicker,
    hasWorkspace,
  } = ws;

  // ── tab state ────────────────────────────────────────────────────────────
  // Mode = tab: Chat is the default landing; Vibe and History are surfaces
  // over the same engine state (the run, the workers, the checkpoints).
  const [activeTab, setActiveTab] = useState<CodingTab>("chat");
  /** The Vibe tab's result row — the turn a vibe run adopted. */
  const [lastVibeTurnId, setLastVibeTurnId] = useState<string | null>(null);

  // ── shared engine (run state, transcript, checkpoints, roster, undo) ────
  const engine = useCodingRun({
    active,
    workspacePath: ws.workspacePath,
    hasWorkspace,
    // The redesign polls the roster for the whole flight of any run.
    rosterPoll: true,
    // Bare `/vibe`: the tab IS the mode — take the user there.
    onBareVibe: useCallback(() => setActiveTab("vibe"), []),
    // A vibe run records its adopted turn as the Vibe tab's result.
    onAdoptedVibeTurn: setLastVibeTurnId,
    onSessionReset: () => setLastVibeTurnId(null),
  });
  const {
    run,
    outcome,
    phase,
    busy,
    currentGoal,
    input,
    setInput,
    textareaRef,
    ac,
    onComposerKeyDown,
    onCompositionStart,
    onCompositionEnd,
    cardsExpanded,
    cycleCards,
    elapsedMs,
    queue,
    queueLength,
    removeQueued,
    enqueue,
    stop,
    idle,
    launchRun,
    startRunRef,
    runVibeDirectiveRef,
    rows,
    scroll,
    workingLabel,
    showShimmer,
    tierLabel,
    history,
    refreshRuns,
    openRun,
    viewing,
    exitView,
    checkpoints,
    previewCheckpointId,
    setPreviewCheckpointId,
    restoring,
    restoreError,
    restoreCheckpoint,
    roster,
    refreshRoster,
    undoFile,
    undoing,
    undoLastTurn,
    pushNote,
    settings,
    update,
  } = engine;

  /** Leaving Vibe for good: kill EVERY worker in the workspace scope
   *  (settled or mid-turn) and drop their persisted rows. A director turn
   *  still in flight fails its later vibe_send/vibe_wait harmlessly; Stop
   *  ends the run. */
  const killVibeWorkers = useCallback(async () => {
    try {
      const res = await call<{ killed: number }>("vibe_kill_all");
      const killed = res?.killed ?? 0;
      pushNote(
        <span className="tr-recap">
          {killed > 0 ? t("coding.noteVibeOff", { count: killed }) : t("coding.noteVibeOffNone")}
        </span>,
      );
    } catch (err) {
      pushNote(<span className="tr-recap text-destructive">{errText(err)}</span>);
    }
    void refreshRoster();
  }, [pushNote, refreshRoster, t]);

  /** Launch one run — the mode rides the caller (Chat submits plain, the
   *  Vibe tab and `/vibe <directive>` submit "vibe"). */
  const startRun = useCallback(
    (goal: string, mode?: "vibe") => {
      launchRun(goal, mode);
    },
    [launchRun],
  );
  startRunRef.current = startRun;

  /** One vibe directive submit — from the Vibe tab or `/vibe <directive>`:
   *  queue behind an in-flight run (the queue remembers the mode) or launch
   *  now. */
  const submitVibeDirective = useCallback(
    (text: string) => {
      if (!idle()) {
        enqueue(text, "vibe");
        return;
      }
      startRun(text, "vibe");
    },
    [enqueue, idle, startRun],
  );

  /** omp's one-shot entry: `/vibe <directive>` submits the directive as a
   *  vibe run from the chat composer. */
  const runVibeDirective = useCallback(
    (directive: string) => {
      setInput("");
      exitView();
      submitVibeDirective(directive);
    },
    [exitView, setInput, submitVibeDirective],
  );
  runVibeDirectiveRef.current = runVibeDirective;

  const submit = useCallback(() => {
    const goal = input.trim();
    if (!goal || !hasWorkspace) return;
    // omp's `/vibe <directive>`: the command fires the directive as a vibe
    // run; bare `/vibe` switches to the Vibe tab (the tab IS the mode).
    const vibeCmd = parseVibeDirective(goal);
    if (vibeCmd) {
      if (vibeCmd.kind === "directive") runVibeDirective(vibeCmd.text);
      else {
        setInput("");
        setActiveTab("vibe");
      }
      return;
    }
    setInput("");
    // A submit always lands in the live view — an open past-run review
    // closes first.
    exitView();
    // The composer stays live while the agent works: Enter queues the
    // draft; the queue replays when this run settles.
    if (!idle()) {
      enqueue(goal);
      return;
    }
    startRun(goal);
  }, [enqueue, exitView, hasWorkspace, idle, input, runVibeDirective, setInput, startRun]);

  const onComposerSubmit = useCallback(
    (e: ReactKeyboardEvent<HTMLTextAreaElement>) => {
      onComposerKeyDown(e, submit);
    },
    [onComposerKeyDown, submit],
  );

  /** Load one past run into the transcript; the Chat tab takes over with
   *  the viewing banner (only when the snapshot actually loaded). */
  const openRunInChat = useCallback(
    (s: Parameters<typeof openRun>[0]) => {
      openRun(s, () => setActiveTab("chat"));
    },
    [openRun],
  );

  // ── render ───────────────────────────────────────────────────────────────

  const recent = workspace?.recent ?? [];

  // Header derived state: the badge speaks the run phase, the gauge the
  // context.
  const headerPhase: HeaderPhase = phase === "stopping" ? "stopping" : busy ? "running" : "live";
  const statusLabel = busy ? (phase === "stopping" ? t("coding.stopped") : t("coding.running")) : t("coding.live");
  const statusTitle = busy ? `${workingLabel} · ${formatClock(elapsedMs)}` : undefined;
  const roundLabel =
    busy && run.maxRounds != null && run.round > 0 ? t("coding.round", { index: run.round, max: run.maxRounds }) : null;
  const ctxPct =
    run.usage != null && run.usage.maxContextChars > 0
      ? (run.usage.contextChars / run.usage.maxContextChars) * 100
      : null;
  const ctxTitle =
    run.usage != null && ctxPct != null
      ? `context · ${fmtPercent(ctxPct)} · ${formatTokenCount(run.usage.inputTokens)} in · ${formatTokenCount(run.usage.outputTokens)} out`
      : null;

  const lastTurn = engine.turns.at(-1) ?? null;
  const lastVibeTurn: CodeRunTurn | null =
    lastVibeTurnId != null ? (engine.turns.find((turn) => turn.id === lastVibeTurnId) ?? null) : null;
  // The vibe tab's rail owns the LIVE files while a vibe run is on screen,
  // else the tracked vibe turn's files.
  const vibeUndo = useCallback(
    (file: ChangedFile | CodeRunChangedFile) => {
      if (run.tier === "vibe") void undoFile(file, "live");
      else if (lastVibeTurnId != null) void undoFile(file, lastVibeTurnId);
    },
    [lastVibeTurnId, run.tier, undoFile],
  );
  // The history tab's rail owns the LIVE files while one is in flight, else
  // the newest settled turn's files.
  const historyUndo = useCallback(
    (file: ChangedFile | CodeRunChangedFile) => {
      if (run.changedFiles.length > 0) void undoFile(file, "live");
      else if (lastTurn) void undoFile(file, lastTurn.id);
    },
    [lastTurn, run.changedFiles.length, undoFile],
  );

  // ── landing (no workspace) ───────────────────────────────────────────────
  if (!hasWorkspace) {
    return (
      <div className="flex h-full items-center justify-center p-6">
        <Card className="w-full max-w-md gap-4 py-6">
          <div className="space-y-1.5 px-6">
            <h2 className="flex items-center gap-2 text-base font-semibold">
              <Icon aria-hidden="true" className="text-primary size-5" name="folder-open" />
              {t("coding.pickWorkspace")}
            </h2>
            <p className="text-muted-foreground text-sm">{t("coding.pickWorkspaceDesc")}</p>
          </div>
          <div className="space-y-3 px-6">
            {desktopPicker && (
              <Button className="w-full" disabled={workspaceBusy} onClick={() => void pickFolder()}>
                <Icon aria-hidden="true" className="size-4" name="folder-open" />
                {t("coding.pickFolder")}
              </Button>
            )}
            {!desktopPicker && (
              <div className="flex items-center gap-2">
                <Input
                  aria-label={t("coding.needsDesktop")}
                  className="h-9 flex-1 font-mono text-xs"
                  onChange={(e) => setManualPath(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") void applyWorkspace(manualPath);
                  }}
                  placeholder={t("coding.pathPlaceholder")}
                  value={manualPath}
                />
                <Button disabled={workspaceBusy || !manualPath.trim()} onClick={() => void applyWorkspace(manualPath)}>
                  {t("coding.applyPath")}
                </Button>
              </div>
            )}
            {recent.length > 0 && (
              <div className="space-y-1">
                <p className="text-muted-foreground text-xs font-medium">{t("coding.recent")}</p>
                {recent.slice(0, 4).map((r) => (
                  <Button
                    className="w-full justify-between px-3 font-normal"
                    key={r.path}
                    onClick={() => void applyWorkspace(r.path)}
                    size="sm"
                    title={r.path}
                    variant="outline"
                  >
                    <span className="min-w-0 truncate">{r.label}</span>
                    <span className="text-muted-foreground shrink-0 font-mono text-xs">
                      {r.path.split("/").pop() || r.path}
                    </span>
                  </Button>
                ))}
              </div>
            )}
            {workspaceError && (
              <p className="text-destructive text-sm" role="alert">
                {t("coding.loadFailed")}: {workspaceError}
              </p>
            )}
            <p className="text-muted-foreground text-xs">{t("coding.noWorkspaceHint")}</p>
          </div>
        </Card>
      </div>
    );
  }

  // ── active workspace ─────────────────────────────────────────────────────
  return (
    <div className="flex h-full min-h-0 flex-col">
      <CodingHeader
        cardsExpanded={cardsExpanded}
        ctxPct={ctxPct}
        ctxTitle={ctxTitle}
        desktopPicker={desktopPicker}
        elapsedMs={elapsedMs}
        manualPath={manualPath}
        onApplyPath={() => void applyWorkspace(manualPath)}
        onCycleCards={cycleCards}
        onManualPathChange={setManualPath}
        onPickFolder={() => void pickFolder()}
        onPickRecent={(path) => void applyWorkspace(path)}
        onSettingsUpdate={update}
        onUseClassic={() => writeCodingUi("classic")}
        phase={headerPhase}
        recent={recent}
        roundLabel={roundLabel}
        settings={settings}
        statusLabel={statusLabel}
        statusTitle={statusTitle}
        tierLabel={tierLabel}
        workspace={workspace?.active ?? null}
        workspaceBusy={workspaceBusy}
        workspaceError={workspaceError}
      />

      <Tabs
        className="flex min-h-0 flex-1 flex-col gap-0"
        onValueChange={(v) => setActiveTab(v as CodingTab)}
        value={activeTab}
      >
        <div className="border-b px-4 pt-1.5">
          <TabsList variant="line">
            <TabsTrigger value="chat">
              <Icon aria-hidden="true" className="size-3.5" name="message-square" />
              {t("coding.tabChat")}
            </TabsTrigger>
            <TabsTrigger value="vibe">
              <Icon aria-hidden="true" className="size-3.5" name="zap" />
              {t("coding.tabVibe")}
            </TabsTrigger>
            <TabsTrigger value="history">
              <Icon aria-hidden="true" className="size-3.5" name="history" />
              {t("coding.tabHistory")}
            </TabsTrigger>
          </TabsList>
        </div>

        <TabsContent className="mt-0 min-h-0 flex-1" value="chat">
          <ChatTab
            ac={ac}
            ariaLabel={t("coding.workspace")}
            busy={busy}
            empty={!busy && rows.length === 0}
            emptyLabel={t("coding.transcriptEmpty")}
            earlierLabel={(hidden) => t("coding.showEarlier", { count: hidden })}
            input={input}
            onCompositionEnd={onCompositionEnd}
            onCompositionStart={onCompositionStart}
            onInputChange={setInput}
            onKeyDown={onComposerSubmit}
            onRemoveQueued={removeQueued}
            onSubmit={() => void submit()}
            onStop={stop}
            placeholder={t("coding.composerPlaceholder")}
            queue={queue}
            rows={rows}
            scroll={scroll}
            textareaRef={textareaRef}
            undoError={engine.undoError}
            working={showShimmer}
            workingLabel={workingLabel}
          />
        </TabsContent>

        <TabsContent className="mt-0 min-h-0 flex-1" value="vibe">
          <VibeTab
            answer={run.answer}
            busy={busy}
            changedFiles={run.changedFiles}
            directivePlaceholder={t("coding.vibeDirectivePlaceholder")}
            lastVibeTurn={lastVibeTurn}
            liveGoal={currentGoal}
            liveTier={run.tier}
            onKillAll={() => void killVibeWorkers()}
            onRefreshRoster={() => void refreshRoster()}
            onUndoFile={vibeUndo}
            onSubmitDirective={submitVibeDirective}
            outcome={outcome}
            queueLength={queueLength}
            roundLabel={roundLabel}
            roster={roster}
            streamText={run.streamText}
            summary={run.summary}
            thinking={run.thinking}
            traces={run.vibeProgress}
            undoing={undoing}
            workspacePath={ws.workspacePath}
          />
        </TabsContent>

        <TabsContent className="mt-0 min-h-0 flex-1" value="history">
          <HistoryTab
            busy={busy}
            checkpoints={checkpoints}
            lastTurnFiles={lastTurn?.changedFiles ?? []}
            liveFiles={run.changedFiles}
            onOpenRun={openRunInChat}
            onPreview={setPreviewCheckpointId}
            onRefreshRuns={() => void refreshRuns()}
            onRestore={(id) => void restoreCheckpoint(id)}
            onUndoAll={() => void undoLastTurn()}
            onUndoFile={historyUndo}
            restoreError={restoreError}
            restoring={restoring}
            runs={history}
            undoing={undoing}
            viewing={viewing}
          />
        </TabsContent>
      </Tabs>

      <CheckpointDiffPreview
        checkpointId={previewCheckpointId}
        open={previewCheckpointId !== null}
        onOpenChange={(open) => !open && setPreviewCheckpointId(null)}
      />
    </div>
  );
}
