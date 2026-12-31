/** The Coding mode's classic skin — the omp shell (ambient header, docked
 *  composer, transcript column) over the shared run engine (`useCodingRun`).
 *  Everything that is NOT skin lives in the engine hook: the agent-run state
 *  machine, persisted transcript, session browser, checkpoints, vibe roster,
 *  undo, recap, slash commands and the composer plumbing. This file owns the
 *  omp chrome: the workspace popover, the vibe mode toggle, the pickers and
 *  the skin's submit/vibe routing.
 *
 *  The transcript PERSISTS per workspace (`code_runs` table): completed
 *  turns reload on open and every settled turn appends to them. Write tools
 *  run autonomously — the changed-file rail is the review surface, every row
 *  carries Undo. Enter while a run is in flight queues the draft (omp's
 *  pending dock slot); a user stop parks the queue.
 */

import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
} from "react";

import { Input } from "@/components/ui/input";
import { Icon } from "@/components/shared/icon";
import { useI18n } from "@/hooks/use-i18n";
import { call, errText } from "@/lib/api";
import { RECAP_IDLE_MAX_SECONDS, RECAP_IDLE_MIN_SECONDS } from "./coding-settings";
import { writeCodingUi } from "./coding-ui-flag";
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
import { useTheme } from "@/hooks/use-theme";
import { ompSkinVars } from "./omp-skin";
import { OmpMark, SendHorizontal, Square } from "./omp-icons";
import { shortenPath } from "./coding-header";
import "./omp-shell.css";

export function CodingPage({ active }: { active: boolean }) {
  const { t } = useI18n();
  // The omp skin follows the app's resolved light/dark mode (the token map
  // rides inline on the page root, so the rest of the app keeps the user's
  // palette).
  const { resolvedTheme } = useTheme();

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

  /** omp's workspace affordance moved into a header popover (sh-ws-menu). */
  const [wsMenuOpen, setWsMenuOpen] = useState(false);

  // omp popover behavior: a pointer outside the switcher/menu closes it.
  useEffect(() => {
    if (!wsMenuOpen) return;
    const close = (e: PointerEvent) => {
      if (e.target instanceof Element && !e.target.closest(".sh-ws-menu, .sh-ws-btn")) setWsMenuOpen(false);
    };
    document.addEventListener("pointerdown", close);
    return () => document.removeEventListener("pointerdown", close);
  }, [wsMenuOpen]);

  // ── classic skin state ───────────────────────────────────────────────────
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
    // omp polls the roster only while the director mode is armed.
    rosterPoll: vibe,
    // Resolved below — the toggle is defined after the hook, so the command
    // registry routes through this latest-ref.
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

  /** omp's `/vibe`: entering arms the director (the working label and the
   *  pill carry the Vibe status); leaving KILLS every remaining worker in
   *  the workspace scope and drops their persisted rows — entering again
   *  starts fresh workers. A run still in flight fails its later
   *  vibe_send/vibe_wait harmlessly; Stop ends it. */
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
            pushNote(<span className="tr-recap">{errText(err)}</span>);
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
   *  directive as the first one — no separate toggle + send. The queued path
   *  replays through the engine reading the (already true) `vibe` state. */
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
    // omp's `/vibe <directive>`: the command enters the mode and fires the
    // directive in one line; bare `/vibe` stays the toggle (the pill too).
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

  // omp HeaderBar derived state: the connection pill speaks the run phase
  // (running → live, stopping → waiting), the gauge speaks the context.
  const statusPhase = busy ? (phase === "stopping" ? "waiting" : "live") : "live";
  const statusLabel = busy ? (phase === "stopping" ? t("coding.stopped") : t("coding.running")) : t("coding.live");
  const ctxPct =
    run.usage != null && run.usage.maxContextChars > 0
      ? (run.usage.contextChars / run.usage.maxContextChars) * 100
      : null;

  return (
    <div className="omp-app" style={ompSkinVars(resolvedTheme)}>
      <div aria-hidden="true" className="sh-ambient" />
      {/* glass header — omp HeaderBar structure: brand mark, title (the
          workspace), shortened cwd, status pill, meta chips, context gauge,
          then the page actions. Workspace switching (recents + picker +
          manual path) lives in the sh-ws-menu popover under the sh-ws-btn
          switcher; the WHERE-edits-land invariant the old composer chip
          carried is the header's permanent title + cwd. */}
      <header className="sh-header">
        <div className="sh-header-left">
          <span className="sh-brand">
            <OmpMark />
            <span className="sh-brand-slash">/</span>
          </span>
          <span className="sh-title" title={workspace?.active?.path}>
            {workspace?.active?.label ?? t("coding.workspaceEmpty")}
          </span>
          {workspace?.active && (
            <span className="sh-cwd" title={workspace.active.path}>
              {shortenPath(workspace.active.path)}
            </span>
          )}
          <button
            aria-expanded={wsMenuOpen}
            aria-label={t("coding.workspace")}
            className={cn("sh-btn sh-btn-icon sh-ws-btn", wsMenuOpen && "sh-btn-on")}
            onClick={() => setWsMenuOpen((v) => !v)}
            title={t("coding.workspace")}
            type="button"
          >
            <Icon className="size-3.5" name="folder" />
          </button>
        </div>
        <div className="sh-header-right">
          <span
            className={`sh-status sh-status-${statusPhase}`}
            title={busy ? `${workingLabel} · ${formatClock(elapsedMs)}` : undefined}
          >
            <span aria-hidden="true" className={`sh-dot sh-dot-${statusPhase}`} />
            {statusLabel}
          </span>
          {tierLabel && <span className="sh-chip sh-chip-meta">{tierLabel}</span>}
          {vibe && (
            <span className="sh-chip sh-chip-meta" title={t("coding.cmdVibe")}>
              {t("coding.tierVibe")}
            </span>
          )}
          {busy && run.maxRounds != null && run.round > 0 && (
            <span className="sh-chip sh-chip-meta">{t("coding.round", { index: run.round, max: run.maxRounds })}</span>
          )}
          {ctxPct != null && (
            <span
              className={ctxPct > 80 ? "sh-gauge sh-gauge-warn" : "sh-gauge"}
              title={`context · ${fmtPercent(ctxPct)} · ${formatTokenCount(run.usage?.inputTokens ?? 0)} in · ${formatTokenCount(run.usage?.outputTokens ?? 0)} out`}
            >
              <span className="sh-gauge-track">
                <span className="sh-gauge-fill" style={{ width: `${Math.min(100, Math.max(0, ctxPct))}%` }} />
              </span>
              <span className="sh-gauge-pct">{fmtPercent(ctxPct)}</span>
            </span>
          )}
          {hasWorkspace && (
            <>
              <button
                aria-label={t("coding.expandTools")}
                aria-pressed={cardsExpanded === true}
                className={cn("sh-btn sh-btn-icon", cardsExpanded != null && "sh-btn-on")}
                onClick={cycleCards}
                title={`${t("coding.expandTools")} (Ctrl+O)`}
                type="button"
              >
                <Icon className="size-3.5" name="chevrons-up-down" />
              </button>
              <button
                aria-expanded={historyOpen}
                aria-label={t("coding.history")}
                className="sh-btn sh-btn-icon"
                disabled={busy}
                onClick={openHistory}
                title={t("coding.history")}
                type="button"
              >
                <Icon className="size-3.5" name="history" />
              </button>
              <button
                aria-expanded={checkpointDrawerOpen}
                aria-label={t("coding.checkpoints")}
                className={cn("sh-btn sh-btn-icon", checkpointDrawerOpen && "sh-btn-on")}
                disabled={busy || checkpoints.length === 0}
                onClick={() => setCheckpointDrawerOpen(true)}
                title={
                  checkpoints.length === 0
                    ? t("coding.noCheckpoints")
                    : `${t("coding.checkpoints")} (${checkpoints.length})`
                }
                type="button"
              >
                <Icon className="size-3.5" name="git-branch" />
              </button>
              <button
                aria-expanded={settingsOpen}
                aria-label={t("coding.settings")}
                className="sh-btn sh-btn-icon"
                onClick={() => setSettingsOpen((v) => !v)}
                title={t("coding.settings")}
                type="button"
              >
                <Icon className="size-3.5" name="settings" />
              </button>
            </>
          )}
        </div>
        {wsMenuOpen && (
          <div className="sh-ws-menu" role="menu">
            {recent.length > 0 && <p className="sh-ws-menu-label">{t("coding.recent")}</p>}
            {recent.slice(0, 6).map((r) => (
              <button
                className={cn("sh-ws-menu-row", r.path === workspace?.active?.path && "sh-ws-menu-row--on")}
                key={r.path}
                onClick={() => {
                  setWsMenuOpen(false);
                  void applyWorkspace(r.path);
                }}
                role="menuitem"
                title={r.path}
                type="button"
              >
                <span className="min-w-0 truncate">{r.label}</span>
                <span className="sh-ws-menu-path">{shortenPath(r.path)}</span>
              </button>
            ))}
            {desktopPicker && (
              <button
                className="sh-ws-menu-row"
                disabled={workspaceBusy}
                onClick={() => void pickFolder()}
                role="menuitem"
                type="button"
              >
                <Icon className="size-3.5" name="folder-open" />
                {t("coding.pickFolder")}
              </button>
            )}
            {!desktopPicker && (
              <div className="flex items-center gap-2 p-1.5">
                <Input
                  aria-label={t("coding.needsDesktop")}
                  className="h-7 flex-1 font-mono text-xs"
                  onChange={(e) => setManualPath(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      setWsMenuOpen(false);
                      void applyWorkspace(manualPath);
                    }
                  }}
                  placeholder={t("coding.pathPlaceholder")}
                  value={manualPath}
                />
                <button
                  className="sh-btn"
                  disabled={workspaceBusy || !manualPath.trim()}
                  onClick={() => {
                    setWsMenuOpen(false);
                    void applyWorkspace(manualPath);
                  }}
                  type="button"
                >
                  {t("coding.applyPath")}
                </button>
              </div>
            )}
            {workspaceError && (
              <p className="sh-ws-menu-error" role="alert">
                {t("coding.loadFailed")}: {workspaceError}
              </p>
            )}
          </div>
        )}
      </header>

      {/* inset panel: the transcript column + docked composer, framed on
          the ambient page background (omp's shell model) */}
      <div className="sh-main">
        <div className="sh-panel">
          <div className="sh-transcript">
            {/* transcript — the omp transcript model: ordered rows, tail-follow,
                windowed mounting with a "show earlier" affordance */}
            {!hasWorkspace ? (
              <div className="sh-transcript-empty">
                <div className="bg-card text-muted-foreground mx-auto max-w-md space-y-2 rounded-lg border p-6 text-center text-sm">
                  <Icon className="text-muted-foreground mx-auto size-8" name="folder-open" />
                  <p>{t("coding.noWorkspaceHint")}</p>
                  <p className="flex justify-center">
                    <button className="sh-btn" onClick={() => setWsMenuOpen(true)} type="button">
                      <Icon className="size-3.5" name="folder-open" />
                      {t("coding.pickFolder")}
                    </button>
                  </p>
                </div>
              </div>
            ) : (
              <TranscriptList
                ariaLabel={t("coding.workspace")}
                className="min-h-0 w-full flex-1"
                controller={scroll}
                earlierLabel={(hidden) => t("coding.showEarlier", { count: hidden })}
                empty={!busy && rows.length === 0}
                emptyLabel={t("coding.transcriptEmpty")}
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
            <div className="sh-composer">
              {historyOpen && (
                <div className="sh-dock">
                  {history.length === 0 ? (
                    <p className="px-2 py-1.5">{t("coding.historyEmpty")}</p>
                  ) : (
                    <ul className="sh-dock-list">
                      {history.map((s) => {
                        const outcome = runOutcome(s);
                        return (
                          <li key={s.runId}>
                            <button
                              className={cn("sh-dock-row", viewing?.runId === s.runId && "sh-dock-row--on")}
                              onClick={() => openRun(s)}
                              type="button"
                            >
                              <span
                                aria-hidden="true"
                                className={cn(
                                  "sh-dot",
                                  outcome === "ok" && "sh-dot--ok",
                                  outcome === "err" && "sh-dot--err",
                                  outcome === "limit" && "sh-dot--warn",
                                )}
                              />
                              <span className="min-w-0 flex-1 truncate">{s.goal}</span>
                              <span className="sh-dock-meta shrink-0">
                                {s.turns} turns · {s.toolCalls} tools · {s.changedFiles} files
                              </span>
                              <span className="sh-dock-meta w-14 shrink-0 text-right">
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
                <div className="sh-dock flex flex-wrap items-center gap-x-4 gap-y-2">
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
                  <button
                    className="sh-btn"
                    disabled={busy}
                    onClick={() => writeCodingUi("v2")}
                    title={t("coding.tryNewUi")}
                    type="button"
                  >
                    {t("coding.tryNewUi")}
                  </button>
                </div>
              )}
              {/* Vibe onboarding banner — first time per workspace */}
              <VibeOnboarding workspacePath={ws.workspacePath} />
              {/* Vibe worker HUD — auto-collapse when idle (no running workers) */}
              {(vibe || roster.length > 0) && (
                <VibeWorkerHud
                  onToggle={() => setRosterOpen((v) => !v)}
                  open={rosterOpen && roster.some((w) => w.state === "running")}
                  workers={roster}
                />
              )}
              {queue.length > 0 && (
                <div className="sh-dock">
                  <p className="text-[11px] font-medium tracking-wide uppercase">
                    {t("coding.queued")} · {queue.length}
                  </p>
                  <ul className="mt-1 space-y-0.5">
                    {queue.map((q) => (
                      <li className="flex items-center gap-2" key={q.id}>
                        <span className="min-w-0 flex-1 truncate">{q.goal}</span>
                        <button
                          aria-label={t("coding.removeQueued")}
                          className="sh-btn sh-btn-icon size-6"
                          onClick={() => removeQueued(q.id)}
                          type="button"
                        >
                          <Icon className="size-3" name="x" />
                        </button>
                      </li>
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
                <div className="sh-composer-inner">
                  {/* omp Composer markup: bare textarea + actions row (queued
                      pill, Stop, Send). The busy metrics moved to the header
                      (status pill title + context gauge); the WHERE-edits-land
                      identity is the header's permanent title + cwd. */}
                  <textarea
                    className="sh-composer-input"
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
                  <div className="sh-composer-actions">
                    {busy && queue.length > 0 && (
                      <span className="sh-queued">
                        <span className="sh-queued-label">{t("coding.queued")} </span>×{queue.length}
                      </span>
                    )}
                    {busy ? (
                      <button className="sh-btn sh-btn-stop" onClick={stop} title="stop the current turn" type="button">
                        <Square size={11} /> <span className="sh-btn-label">{t("coding.stop")}</span>
                      </button>
                    ) : (
                      <button
                        className="sh-btn sh-btn-primary"
                        disabled={!input.trim()}
                        onClick={() => void submit()}
                        title="send (Enter)"
                        type="button"
                      >
                        <SendHorizontal size={12} /> <span className="sh-btn-label">{t("coding.send")}</span>
                      </button>
                    )}
                  </div>
                </div>
              </div>
            </div>
          )}
        </div>
      </div>

      {/* Checkpoint drawer + diff preview */}
      <CheckpointDrawer
        open={checkpointDrawerOpen}
        onOpenChange={setCheckpointDrawerOpen}
        checkpoints={checkpoints}
        onPreview={(id) => setPreviewCheckpointId(id)}
        onRestore={(id) => void restoreCheckpoint(id)}
        restoring={restoring}
      />
      <CheckpointDiffPreview
        checkpointId={previewCheckpointId}
        open={previewCheckpointId !== null}
        onOpenChange={(open) => !open && setPreviewCheckpointId(null)}
      />
    </div>
  );
}
