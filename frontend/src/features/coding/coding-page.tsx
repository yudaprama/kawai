/** The Coding mode's chat surface — built from kawai's own design system
 *  (`components/ui/*`, `components/ai-elements/*`, `LazyStreamdown`) over the
 *  shared run engine (`useCodingRun`). The omp-collab chat layout is kept
 *  (glass header, inset panel, gutter-labeled transcript, docked composer),
 *  but every primitive, token and icon is kawai's — no parallel shell CSS.
 *
 *  The transcript PERSISTS per workspace (`code_runs` table): completed
 *  turns reload on open and every settled turn appends to them. Write tools
 *  run autonomously — the changed-file rail is the review surface, every row
 *  carries Undo. Enter while a run is in flight queues the draft; a user stop
 *  parks the queue.
 */

import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
} from "react";

import {
  PromptInput,
  PromptInputBody,
  PromptInputFooter,
  PromptInputTextarea,
  PromptInputTools,
} from "@/components/ai-elements/prompt-input";
import { QueueItem, QueueItemActions, QueueItemContent } from "@/components/ai-elements/queue";
import { Suggestion, Suggestions } from "@/components/ai-elements/suggestion";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Separator } from "@/components/ui/separator";
import { Switch } from "@/components/ui/switch";
import { Icon } from "@/components/shared/icon";
import { useI18n } from "@/hooks/use-i18n";
import { call, errText } from "@/lib/api";
import { RECAP_IDLE_MAX_SECONDS, RECAP_IDLE_MIN_SECONDS } from "./coding-settings";
import { useCodingWorkspace } from "./use-coding-workspace";
import { useCodingRun } from "./use-coding-run";
import { fmtPercent, formatClock, formatTokenCount } from "./code-run-state";
import { parseVibeDirective } from "./composer-commands";
import { autosizeComposer } from "./composer-autosize";
import { TranscriptList } from "@/components/transcript/transcript";
import { cn } from "@/lib/utils";
import { ComposerSuggest } from "./composer-suggest";
import { VibeOnboarding } from "./vibe-onboarding";
import { VibeWorkerHud } from "./vibe-console";
import { CheckpointDrawer } from "./checkpoint-drawer";
import { CheckpointDiffPreview } from "./checkpoint-diff-preview";
import { formatRunAge, runOutcome } from "./run-history";
import { shortenPath } from "./workspace-path";

export function CodingPage({ active }: { active: boolean }) {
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

  /** Workspace switcher menu state (the popover owns its own outside-click). */
  const [wsMenuOpen, setWsMenuOpen] = useState(false);

  // ── chat surface state ───────────────────────────────────────────────────
  /** omp's `/vibe` mode: a read-only director over persistent workers. */
  const [vibe, setVibe] = useState(false);
  const [historyOpen, setHistoryOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [checkpointDrawerOpen, setCheckpointDrawerOpen] = useState(false);
  // omp's dock HUD is pinned — the roster strip starts open; users collapse it.
  const [rosterOpen, setRosterOpen] = useState(true);

  // `/vibe` routing is defined after the engine hook — the command registry
  // and submits reach it through this latest-ref.
  const bareVibeRef = useRef<() => void>(() => {});

  // ── shared engine (run state, transcript, checkpoints, roster, undo) ────
  const engine = useCodingRun({
    active,
    workspacePath: ws.workspacePath,
    hasWorkspace,
    rosterPoll: vibe,
    onBareVibe: useCallback(() => bareVibeRef.current(), []),
    onRestoreStart: () => setCheckpointDrawerOpen(false),
  });
  const {
    run,
    phase,
    busy,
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
    restoreCheckpoint,
    roster,
    refreshRoster,
    undoError,
    pushNote,
    settings,
    update,
  } = engine;

  /** omp's `/vibe`: entering arms the director; leaving KILLS every remaining
   *  worker in the workspace scope and drops their persisted rows — entering
   *  again starts fresh workers. */
  const toggleVibe = useCallback(() => {
    setVibe((cur) => {
      const next = !cur;
      if (next) {
        pushNote(<span className="tr-recap">{t("coding.noteVibeOn")}</span>);
      } else {
        pushNote(<span className="tr-recap">{t("coding.noteVibeOffPending")}</span>);
        void (async () => {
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
        })();
      }
      return next;
    });
  }, [pushNote, refreshRoster, t]);
  bareVibeRef.current = toggleVibe;

  const openHistory = useCallback(() => {
    if (!idle()) return;
    setHistoryOpen((v) => !v);
  }, [idle]);

  // The list fetches on open (and on a workspace switch while open) — the
  // browser browses the ACTIVE workspace only, matching run continuation.
  useEffect(() => {
    if (!historyOpen) return;
    void refreshRuns();
  }, [historyOpen, refreshRuns]);

  // omp Composer: grow the textarea with its content (capped) — the height
  // depends on the controlled value through the DOM ref, which the
  // dependency analyzer cannot see.
  // biome-ignore lint/correctness/useExhaustiveDependencies: ref-measured autosize
  useLayoutEffect(() => {
    autosizeComposer(textareaRef.current);
  }, [input]);

  /** Launch one run — the mode resolves from the armed vibe toggle unless a
   *  caller overrides it (the `/vibe <directive>` one-shot). */
  const startRun = useCallback(
    (goal: string, modeOverride?: "vibe") => {
      launchRun(goal, modeOverride ?? (vibe ? "vibe" : undefined));
    },
    [launchRun, vibe],
  );
  startRunRef.current = startRun;

  /** omp's one-shot entry: `/vibe <directive>` arms the mode AND submits the
   *  directive as the first one — no separate toggle + send. */
  const runVibeDirective = useCallback(
    (directive: string) => {
      setInput("");
      exitView();
      setVibe(true);
      if (!idle()) {
        enqueue(directive);
        return;
      }
      startRun(directive, "vibe");
    },
    [enqueue, exitView, idle, setInput, startRun],
  );
  runVibeDirectiveRef.current = runVibeDirective;

  const submit = useCallback(() => {
    const goal = input.trim();
    if (!goal || !hasWorkspace) return;
    // omp's `/vibe <directive>` fires the directive as a vibe run;
    // bare `/vibe` stays the mode toggle.
    const vibeCmd = parseVibeDirective(goal);
    if (vibeCmd) {
      if (vibeCmd.kind === "directive") runVibeDirective(vibeCmd.text);
      else {
        setInput("");
        toggleVibe();
      }
      return;
    }
    setInput("");
    // A submit always lands in the live view — an open past-run review
    // closes first.
    exitView();
    // omp keeps the composer live while the agent works: Enter queues the
    // draft; the queue replays when this run settles.
    if (!idle()) {
      enqueue(goal);
      return;
    }
    startRun(goal);
  }, [enqueue, exitView, hasWorkspace, idle, input, runVibeDirective, setInput, startRun, toggleVibe]);

  const onComposerSubmit = useCallback(
    (e: ReactKeyboardEvent<HTMLTextAreaElement>) => {
      onComposerKeyDown(e, submit);
    },
    [onComposerKeyDown, submit],
  );

  // ── render ───────────────────────────────────────────────────────────────

  const recent = workspace?.recent ?? [];

  // Status pill: green ping when idle, amber pulse while a turn is in flight;
  // the gauge speaks context usage.
  const statusPhase = busy ? "waiting" : "live";
  const statusLabel = busy ? (phase === "stopping" ? t("coding.stopped") : t("coding.running")) : t("coding.live");
  const ctxPct =
    run.usage != null && run.usage.maxContextChars > 0
      ? (run.usage.contextChars / run.usage.maxContextChars) * 100
      : null;

  /** Empty transcript landing — starter prompts drop an EDITABLE draft into
   *  the composer (never auto-submitted), like the Workbench's recipe chips. */
  const pickStarter = (draft: string) => {
    setInput(draft);
    textareaRef.current?.focus();
  };
  const emptyState = (
    <div className="mx-auto flex w-full max-w-xl flex-col items-center gap-4 px-4 py-12 text-center">
      <div className="bg-muted flex size-11 items-center justify-center rounded-xl border">
        <Icon aria-hidden="true" className="text-primary size-5" name="code" />
      </div>
      <div className="space-y-1.5">
        <h2 className="text-foreground text-base font-semibold">{t("coding.emptyTitle")}</h2>
        <p className="text-muted-foreground text-sm">{t("coding.transcriptEmpty")}</p>
      </div>
      <Suggestions className="justify-center">
        <Suggestion onClick={pickStarter} suggestion={t("coding.starterExplain")} />
        <Suggestion onClick={pickStarter} suggestion={t("coding.starterBugfix")} />
        <Suggestion onClick={pickStarter} suggestion={t("coding.starterFeature")} />
      </Suggestions>
    </div>
  );

  return (
    <div className="bg-background flex h-full min-h-0 flex-1 flex-col">
      {/* Glass header — workspace identity + run meter + chrome controls. */}
      <header className="bg-background/80 relative z-20 flex min-h-13 shrink-0 items-center justify-between gap-3 border-b px-4 backdrop-blur-md">
        <div className="flex min-w-0 items-center gap-2">
          <Icon aria-hidden="true" className="text-primary size-4 shrink-0" name="code" />
          <span className="text-foreground/60 font-light" aria-hidden="true">
            /
          </span>
          <span className="text-foreground max-w-[26ch] truncate text-sm font-medium" title={workspace?.active?.path}>
            {workspace?.active?.label ?? t("coding.workspaceEmpty")}
          </span>
          {workspace?.active && (
            <span
              className="text-muted-foreground max-w-[40ch] truncate font-mono text-[11px]"
              title={workspace.active.path}
            >
              {shortenPath(workspace.active.path)}
            </span>
          )}
          <DropdownMenu open={wsMenuOpen} onOpenChange={setWsMenuOpen}>
            <DropdownMenuTrigger asChild>
              <Button
                aria-label={t("coding.workspace")}
                className="size-7 shrink-0"
                size="icon"
                title={t("coding.workspace")}
                variant="ghost"
              >
                <Icon className="size-3.5" name="folder" />
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="start" className="w-80">
              {recent.length > 0 && <DropdownMenuLabel>{t("coding.recent")}</DropdownMenuLabel>}
              {recent.slice(0, 6).map((r) => (
                <DropdownMenuItem key={r.path} onClick={() => void applyWorkspace(r.path)} title={r.path}>
                  <span className="min-w-0 flex-1 truncate">{r.label}</span>
                  <span className="text-muted-foreground font-mono text-xs">{shortenPath(r.path)}</span>
                </DropdownMenuItem>
              ))}
              {recent.length > 0 && <DropdownMenuSeparator />}
              {desktopPicker && (
                <DropdownMenuItem disabled={workspaceBusy} onSelect={() => void pickFolder()}>
                  <Icon className="size-3.5" name="folder-open" />
                  {t("coding.pickFolder")}
                </DropdownMenuItem>
              )}
              {!desktopPicker && (
                <div className="flex items-center gap-2 p-1.5">
                  <Input
                    aria-label={t("coding.needsDesktop")}
                    className="h-7 flex-1 font-mono text-xs"
                    onChange={(e) => setManualPath(e.target.value)}
                    onKeyDown={(e) => {
                      // Radix closes the menu on Enter/Space — the manual path
                      // is a text field, the keys belong to it while typing.
                      e.stopPropagation();
                      if (e.key === "Enter") void applyWorkspace(manualPath);
                    }}
                    placeholder={t("coding.pathPlaceholder")}
                    value={manualPath}
                  />
                  <Button
                    className="h-7"
                    disabled={workspaceBusy || !manualPath.trim()}
                    onClick={() => void applyWorkspace(manualPath)}
                    size="sm"
                  >
                    {t("coding.applyPath")}
                  </Button>
                </div>
              )}
              {workspaceError && (
                <p className="text-destructive px-2 py-1.5 text-xs" role="alert">
                  {t("coding.loadFailed")}: {workspaceError}
                </p>
              )}
            </DropdownMenuContent>
          </DropdownMenu>
        </div>

        <div className="flex shrink-0 items-center gap-1.5">
          <Badge
            className="gap-1.5 rounded-full font-normal"
            title={busy ? `${workingLabel} · ${formatClock(elapsedMs)}` : undefined}
            variant="outline"
          >
            <span
              aria-hidden="true"
              className={cn("size-2 rounded-full", statusPhase === "live" ? "bg-success" : "bg-warning animate-pulse")}
            />
            {statusLabel}
            {busy && <span className="font-mono text-[10px] tabular-nums">{formatClock(elapsedMs)}</span>}
          </Badge>
          {tierLabel && (
            <Badge className="text-muted-foreground rounded-full font-mono text-[11px]" variant="secondary">
              {tierLabel}
            </Badge>
          )}
          {vibe && (
            <Badge className="text-muted-foreground rounded-full font-mono text-[11px]" variant="secondary">
              {t("coding.tierVibe")}
            </Badge>
          )}
          {busy && run.maxRounds != null && run.round > 0 && (
            <Badge className="text-muted-foreground rounded-full font-mono text-[11px]" variant="secondary">
              {t("coding.round", { index: run.round, max: run.maxRounds })}
            </Badge>
          )}
          {ctxPct != null && (
            <div
              className="flex items-center gap-1.5 rounded-full border bg-card px-2.5 py-1"
              title={`context · ${fmtPercent(ctxPct)} · ${formatTokenCount(run.usage?.inputTokens ?? 0)} in · ${formatTokenCount(run.usage?.outputTokens ?? 0)} out`}
            >
              <div className="bg-muted h-1 w-14 overflow-hidden rounded-full">
                <div
                  className={cn("h-full", ctxPct > 80 ? "bg-destructive" : "bg-primary")}
                  style={{ width: `${Math.min(100, Math.max(0, ctxPct))}%` }}
                />
              </div>
              <span className="text-muted-foreground font-mono text-[11px] tabular-nums">{fmtPercent(ctxPct)}</span>
            </div>
          )}
          {hasWorkspace && (
            <>
              <Button
                aria-label={t("coding.expandTools")}
                aria-pressed={cardsExpanded === true}
                onClick={cycleCards}
                size="icon"
                title={`${t("coding.expandTools")} (Ctrl+O)`}
                variant={cardsExpanded != null ? "secondary" : "ghost"}
              >
                <Icon className="size-3.5" name="chevrons-up-down" />
              </Button>
              <Button
                aria-expanded={historyOpen}
                aria-label={t("coding.history")}
                disabled={busy}
                onClick={openHistory}
                size="icon"
                title={t("coding.history")}
                variant={historyOpen ? "secondary" : "ghost"}
              >
                <Icon className="size-3.5" name="history" />
              </Button>
              <Button
                aria-expanded={checkpointDrawerOpen}
                aria-label={t("coding.checkpoints")}
                disabled={busy || checkpoints.length === 0}
                onClick={() => setCheckpointDrawerOpen(true)}
                size="icon"
                title={
                  checkpoints.length === 0
                    ? t("coding.noCheckpoints")
                    : `${t("coding.checkpoints")} (${checkpoints.length})`
                }
                variant={checkpointDrawerOpen ? "secondary" : "ghost"}
              >
                <Icon className="size-3.5" name="git-branch" />
              </Button>
              <Popover onOpenChange={setSettingsOpen} open={settingsOpen}>
                <PopoverTrigger asChild>
                  <Button aria-label={t("coding.settings")} size="icon" title={t("coding.settings")} variant="ghost">
                    <Icon className="size-3.5" name="settings" />
                  </Button>
                </PopoverTrigger>
                <PopoverContent align="end" className="w-72 space-y-3">
                  <div className="flex items-center justify-between gap-3">
                    <label className="text-sm font-medium" htmlFor="coding-recap-toggle">
                      {t("coding.recapEnabled")}
                    </label>
                    <Switch
                      aria-label={t("coding.recapEnabled")}
                      checked={settings.recap}
                      id="coding-recap-toggle"
                      onCheckedChange={(checked) => update({ recap: checked })}
                    />
                  </div>
                  <div className={cn("flex items-center justify-between gap-3", !settings.recap && "opacity-50")}>
                    <label className="text-muted-foreground text-sm" htmlFor="coding-recap-seconds">
                      {t("coding.recapIdleSeconds")}
                    </label>
                    <Input
                      aria-label={t("coding.recapIdleSeconds")}
                      className="h-7 w-20 text-xs"
                      defaultValue={settings.recapIdleSeconds}
                      disabled={!settings.recap}
                      id="coding-recap-seconds"
                      key={settings.recapIdleSeconds}
                      max={RECAP_IDLE_MAX_SECONDS}
                      min={RECAP_IDLE_MIN_SECONDS}
                      onBlur={(e) => update({ recapIdleSeconds: Number(e.target.value) })}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") e.currentTarget.blur();
                      }}
                      type="number"
                    />
                  </div>
                  <Separator />
                  <p className="text-muted-foreground font-mono text-[11px]">/vibe · /stop · /undo · /recap</p>
                </PopoverContent>
              </Popover>
            </>
          )}
        </div>
      </header>

      {/* Inset panel: the transcript column + docked composer, framed on the
       * page background (omp's chat layout, kawai's design system). */}
      <div className="flex min-h-0 flex-1 flex-col overflow-hidden p-2 pt-0">
        <div className="flex min-h-0 flex-1 flex-col overflow-hidden rounded-xl border bg-card shadow-sm">
          <div className="mx-auto flex min-h-0 w-full max-w-4xl flex-1 flex-col">
            {!hasWorkspace ? (
              <div className="flex flex-1 items-center justify-center p-6">
                <div className="w-full max-w-md space-y-3 rounded-xl border bg-background p-6 text-center">
                  <Icon aria-hidden="true" className="text-primary mx-auto size-8" name="folder-open" />
                  <p className="text-foreground text-sm font-medium">{t("coding.pickWorkspace")}</p>
                  <p className="text-muted-foreground text-sm">{t("coding.noWorkspaceHint")}</p>
                  <Button onClick={() => setWsMenuOpen(true)} size="sm">
                    <Icon className="size-3.5" name="folder-open" />
                    {t("coding.pickFolder")}
                  </Button>
                </div>
              </div>
            ) : (
              <TranscriptList
                ariaLabel={t("coding.workspace")}
                className="min-h-0 w-full flex-1"
                controller={scroll}
                earlierLabel={(hidden) => t("coding.showEarlier", { count: hidden })}
                empty={!busy && rows.length === 0}
                emptyLabel={emptyState}
                rows={rows}
                working={showShimmer}
                workingLabel={workingLabel}
              />
            )}
            {undoError && (
              <p className="text-destructive px-4 pb-1 font-mono text-xs" role="alert">
                {t("coding.undoFailed")}: {undoError}
              </p>
            )}
          </div>

          {hasWorkspace && (
            <div className="mx-auto w-full max-w-4xl px-4 pt-2 pb-4">
              {historyOpen && (
                <div className="bg-background rounded-lg border p-2 text-xs shadow-sm">
                  {history.length === 0 ? (
                    <p className="text-muted-foreground px-2 py-1.5">{t("coding.historyEmpty")}</p>
                  ) : (
                    <ul className="max-h-64 space-y-0.5 overflow-y-auto">
                      {history.map((s) => {
                        const outcome = runOutcome(s);
                        return (
                          <li key={s.runId}>
                            <button
                              aria-current={viewing?.runId === s.runId ? "true" : undefined}
                              className={cn(
                                "hover:bg-muted flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left transition-colors",
                                viewing?.runId === s.runId && "bg-muted",
                              )}
                              onClick={() => openRun(s)}
                              type="button"
                            >
                              <span
                                aria-hidden="true"
                                className={cn(
                                  "size-2 shrink-0 rounded-full",
                                  outcome === "ok" && "bg-success",
                                  outcome === "err" && "bg-destructive",
                                  outcome === "limit" && "bg-warning",
                                )}
                              />
                              <span className="min-w-0 flex-1 truncate">{s.goal}</span>
                              <span className="text-muted-foreground shrink-0 font-mono text-[10px]">
                                {t("coding.runMeta", { turns: s.turns, tools: s.toolCalls, files: s.changedFiles })}
                              </span>
                              <span className="text-muted-foreground w-14 shrink-0 text-right font-mono text-[10px]">
                                {formatRunAge(s.updatedAt, Date.now())}
                              </span>
                            </button>
                          </li>
                        );
                      })}
                    </ul>
                  )}
                </div>
              )}
              {settingsOpen && (
                <div className="bg-background flex flex-wrap items-center gap-x-4 gap-y-2 rounded-lg border p-2 text-xs shadow-sm">
                  <label className="flex items-center gap-1.5">
                    <input
                      checked={settings.recap}
                      className="accent-primary size-3.5"
                      onChange={(e) => update({ recap: e.target.checked })}
                      type="checkbox"
                    />
                    {t("coding.recapEnabled")}
                  </label>
                  <span className={cn("flex items-center gap-1.5", !settings.recap && "opacity-50")}>
                    {t("coding.recapIdleSeconds")}
                    <Input
                      aria-label={t("coding.recapIdleSeconds")}
                      className="h-6 w-16 text-xs"
                      defaultValue={settings.recapIdleSeconds}
                      disabled={!settings.recap}
                      key={settings.recapIdleSeconds}
                      max={RECAP_IDLE_MAX_SECONDS}
                      min={RECAP_IDLE_MIN_SECONDS}
                      onBlur={(e) => update({ recapIdleSeconds: Number(e.target.value) })}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") e.currentTarget.blur();
                      }}
                      type="number"
                    />
                  </span>
                </div>
              )}
              <VibeOnboarding workspacePath={ws.workspacePath} />
              {(vibe || roster.length > 0) && (
                <VibeWorkerHud
                  onToggle={() => setRosterOpen((v) => !v)}
                  open={rosterOpen && roster.some((w) => w.state === "running")}
                  workers={roster}
                />
              )}
              {queue.length > 0 && (
                <div className="bg-background mb-2 rounded-lg border p-2 text-xs shadow-sm">
                  <p className="text-muted-foreground px-1 pb-1 font-mono text-[10px] uppercase tracking-wider">
                    {t("coding.queued")} · {queue.length}
                  </p>
                  <ul>
                    {queue.map((q) => (
                      <QueueItem key={q.id}>
                        <QueueItemContent className="text-foreground text-xs">{q.goal}</QueueItemContent>
                        <QueueItemActions>
                          <Button
                            aria-label={t("coding.removeQueued")}
                            className="size-6"
                            onClick={() => removeQueued(q.id)}
                            size="icon"
                            variant="ghost"
                          >
                            <Icon className="size-3" name="x" />
                          </Button>
                        </QueueItemActions>
                      </QueueItem>
                    ))}
                  </ul>
                </div>
              )}
              <div className="relative">
                {ac.open && (
                  <ComposerSuggest
                    emptyLabel={t("coding.noFiles")}
                    items={ac.items}
                    onPick={ac.pick}
                    selected={ac.selected}
                  />
                )}
                <PromptInput onSubmit={() => void submit()}>
                  <PromptInputBody>
                    <PromptInputTextarea
                      onChange={(e) => {
                        setInput(e.currentTarget.value);
                        ac.onChange(e.currentTarget.value, e.currentTarget.selectionStart ?? 0);
                      }}
                      onCompositionEnd={onCompositionEnd}
                      onCompositionStart={onCompositionStart}
                      onKeyDown={onComposerSubmit}
                      onSelect={(e) => ac.onCaret(e.currentTarget.selectionStart ?? 0)}
                      placeholder={t(vibe ? "coding.vibeDirectivePlaceholder" : "coding.composerPlaceholder")}
                      ref={textareaRef}
                      rows={1}
                      spellCheck={false}
                      value={input}
                    />
                  </PromptInputBody>
                  <PromptInputFooter className="pt-1">
                    <PromptInputTools>
                      <span className={cn("text-muted-foreground font-mono text-[11px]", busy && "text-primary")}>
                        {busy && queue.length > 0 ? `${t("coding.queued")} ×${queue.length}` : t("coding.composerHint")}
                      </span>
                    </PromptInputTools>
                    <PromptInputTools>
                      {busy && (
                        <Button
                          className="text-destructive hover:text-destructive"
                          onClick={stop}
                          size="sm"
                          title="stop the current turn"
                          type="button"
                          variant="outline"
                        >
                          <Icon className="size-3" name="square" />
                          {t("coding.stop")}
                        </Button>
                      )}
                      <Button disabled={!input.trim()} size="sm" title="send (Enter)" type="submit">
                        <Icon className="size-3" name="send" />
                        {t("coding.send")}
                      </Button>
                    </PromptInputTools>
                  </PromptInputFooter>
                </PromptInput>
              </div>
            </div>
          )}
        </div>
      </div>

      {/* Checkpoint drawer + diff preview */}
      <CheckpointDrawer
        checkpoints={checkpoints}
        onOpenChange={setCheckpointDrawerOpen}
        onPreview={(id) => setPreviewCheckpointId(id)}
        onRestore={(id) => void restoreCheckpoint(id)}
        open={checkpointDrawerOpen}
        restoring={restoring}
      />
      <CheckpointDiffPreview
        checkpointId={previewCheckpointId}
        onOpenChange={(open) => !open && setPreviewCheckpointId(null)}
        open={previewCheckpointId !== null}
      />
    </div>
  );
}
