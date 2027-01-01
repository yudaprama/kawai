/** The Coding page's engine — everything that is NOT skin. `CodingPage` mounts
 *  this one hook and renders its state through the omp-collab chat surface. It
 *  owns: the agent-run state machine (turns, live run, phase, outcome, queued
 *  follow-ups, elapsed clock), the persisted transcript reload/adopt cycle,
 *  the session browser (past runs), git checkpoints, the vibe worker roster,
 *  undo, idle recap, slash commands + notes, the transcript-row assembly and
 *  the composer plumbing (autocomplete, IME guard, Enter handling).
 *
 *  Skin-specific behavior arrives through `CodingRunOptions`: how a bare
 *  `/vibe` behaves, how the vibe roster polls, and rollback hooks.
 */

import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
} from "react";

import { useI18n } from "@/hooks/use-i18n";
import { call, errText } from "@/lib/api";
import { streamOperation, type StreamControl } from "@/lib/stream";
import { runningInTauri } from "@/platform";
import { overlayOwnsEscape } from "@/lib/esc";
import type { TranscriptRow } from "@/components/transcript/transcript";
import { useTranscriptScroll } from "@/components/transcript/use-transcript-scroll";
import {
  codeRunOutcome,
  codeRunReducer,
  initialCodeRunState,
  type CodeRunAction,
  type CodeRunChangedFile,
  type CodeRunEvent,
  type CodeRunOutcome,
  type CodeRunSnapshot,
  type CodeRunState,
  type RunPhase,
  type TurnEntry,
  type ViewingRun,
  withId,
} from "./code-run-state";
import { cycleCardExpansion, type CardExpansion } from "./card-controls";
import type { CodeCommand } from "./composer-commands";
import { useComposerAutocomplete } from "./use-composer-autocomplete";
import { useCodingSettings } from "./use-coding-settings";
import { buildPersistedTools, buildTranscriptRows, type TranscriptNote } from "./transcript-rows";
import type { VibeWorkerInfo } from "./vibe-console";
import type { CodeCheckpoint } from "./checkpoint-drawer";
/** One queued follow-up: the draft, its own id (React key + remove target)
 *  and the mode it will run with (`vibe` when submitted as a directive). */
export interface QueuedGoal {
  id: string;
  goal: string;
  mode?: "vibe";
}
import type { RunSummary } from "./run-history";
import type { ChangedFile } from "@/features/chat/hooks/supervisor-types";

export interface CodingRunOptions {
  /** Re-entry sync switch (mode mount/teardown). */
  active: boolean;
  workspacePath: string | null;
  hasWorkspace: boolean;
  /** Poll the vibe roster while a run is in flight (armed while vibe mode
   *  is active). */
  rosterPoll: boolean;
  /** Bare `/vibe` (no directive) toggles the director mode. MUST be
   *  referentially stable (dep of the command registry). */
  onBareVibe: () => void;
  /** Whole-workspace rollback armed (closes the checkpoint drawer first). */
  onRestoreStart?: () => void;
  /** A vibe run adopted its persisted turn. */
  onAdoptedVibeTurn?: (turnId: string) => void;
  /** The persisted transcript was reloaded wholesale (workspace switch /
   *  re-entry) — page-local derived state resets with it. */
  onSessionReset?: () => void;
}

export function useCodingRun(options: CodingRunOptions) {
  const { active, hasWorkspace, rosterPoll, workspacePath } = options;
  // Skin callbacks ride a latest-ref: they may be inline closures, and the
  // effects below must not re-arm because a render produced a new identity.
  const optionsRef = useRef(options);
  optionsRef.current = options;
  const { t } = useI18n();

  // ── agent run ────────────────────────────────────────────────────────────
  // Persisted turns of this workspace's coding session + the live run in
  // flight (one per page). The live run folds through the reducer; once its
  // snapshot lands persisted it is adopted into `turns` and the live view
  // clears — a stopped run never persists and stays live instead. Each
  // adopted entry gets a local id (React key + undo target; the wire type
  // carries none).
  const [turns, setTurns] = useState<TurnEntry[]>([]);
  const [currentGoal, setCurrentGoal] = useState<string | null>(null);
  const [run, setRun] = useState<CodeRunState>(() => initialCodeRunState());
  const runRef = useRef<CodeRunState>(run);
  const [outcome, setOutcome] = useState<CodeRunOutcome | null>(null);
  const [phase, setPhase] = useState<RunPhase>("idle");
  /** Journaled idle recap of the current run's newest turn. */
  const [recap, setRecap] = useState<string | null>(null);
  // Device preferences for the idle recap (on/off + quiet window).
  const { settings, update } = useCodingSettings();
  const [input, setInput] = useState("");
  /** omp's global tool-card expansion cycle (`ctrl+o`).
   *  `null` = each card's own default (failed open, settled collapsed). */
  const [cardsExpanded, setCardsExpanded] = useState<CardExpansion>(null);
  const cycleCards = useCallback(() => setCardsExpanded((cur) => cycleCardExpansion(cur)), []);
  // The mode the in-flight (or last) run started with — a vibe run records
  // its adopted turn for callers that track it.
  const lastRunModeRef = useRef<"vibe" | undefined>(undefined);
  // Session browser state: the workspace's past runs, one loaded into the
  // transcript read-only while selected. A submit returns to the live view.
  const [history, setHistory] = useState<RunSummary[]>([]);
  const [viewing, setViewing] = useState<ViewingRun | null>(null);
  const [viewTurns, setViewTurns] = useState<TurnEntry[]>([]);
  const streamCtrl = useRef<StreamControl | null>(null);
  const stoppingRef = useRef(false);
  // The run id the next submit continues (null → the backend mints one).
  const runIdRef = useRef<string | null>(null);
  // True after an explicit New Session: the next snapshot adoption must
  // match the pinned fresh run id, so a cancelled first turn cannot make
  // `code_get_latest_run` resurrect the PREVIOUS session's turns.
  const freshSessionRef = useRef(false);
  // Guard against a stale post-run refresh clobbering a newer submit.
  const runSeqRef = useRef(0);
  const turnsBeforeRunRef = useRef(0);
  const phaseRef = useRef<RunPhase>("idle");
  // ── queued follow-ups (omp's pendingMessages dock slot) ─────────────────
  // The composer stays live while a run is in flight: Enter queues the
  // draft, and the next run starts the moment the current one settles —
  // except after a user Stop, which parks the queue until the next submit.
  const [queue, setQueue] = useState<QueuedGoal[]>([]);
  const queueRef = useRef<QueuedGoal[]>([]);
  const advanceRef = useRef(true);
  const [elapsedMs, setElapsedMs] = useState(0);
  const startedAtRef = useRef(0);

  const enqueue = useCallback((goal: string, mode?: "vibe") => {
    queueRef.current = [...queueRef.current, { goal, mode, id: crypto.randomUUID() }];
    setQueue(queueRef.current);
  }, []);

  const removeQueued = useCallback((id: string) => {
    queueRef.current = queueRef.current.filter((q) => q.id !== id);
    setQueue(queueRef.current);
  }, []);

  // Live elapsed clock for the status badge; resets on each launch.
  useEffect(() => {
    if (phase === "idle") return;
    const timer = setInterval(() => setElapsedMs(Date.now() - startedAtRef.current), 1000);
    return () => clearInterval(timer);
  }, [phase]);

  const applyRun = useCallback((action: CodeRunAction) => {
    runRef.current = codeRunReducer(runRef.current, action);
    setRun(runRef.current);
  }, []);

  const setPhaseSync = useCallback((next: RunPhase) => {
    phaseRef.current = next;
    setPhase(next);
  }, []);

  // Teardown cancels the in-flight stream so the backend stops working (and
  // spending) rounds whose events have nowhere to land.
  useEffect(
    () => () => {
      streamCtrl.current?.cancel();
      streamCtrl.current = null;
    },
    [],
  );

  // ── git checkpoints (durable per-turn rollback) ──────────────────────────
  const [checkpoints, setCheckpoints] = useState<CodeCheckpoint[]>([]);
  const [previewCheckpointId, setPreviewCheckpointId] = useState<string | null>(null);
  const [restoring, setRestoring] = useState<string | null>(null);
  const [restoreError, setRestoreError] = useState<string | null>(null);

  const refreshCheckpoints = useCallback(async () => {
    if (!workspacePath) {
      setCheckpoints([]);
      return;
    }
    try {
      const status = await call<{ gitAvailable: boolean; isRepo: boolean }>("code_git_status");
      if (!status.gitAvailable || !status.isRepo) {
        setCheckpoints([]);
        return;
      }
      const list = await call<{ checkpoints: CodeCheckpoint[] }>("code_git_checkpoints");
      setCheckpoints(list.checkpoints.slice(0, 8));
    } catch {
      // Best-effort: the strip keeps whatever it last had.
    }
  }, [workspacePath]);

  useEffect(() => {
    if (!active) return;
    void refreshCheckpoints();
  }, [active, refreshCheckpoints]);

  // ── Vibe worker roster ───────────────────────────────────────────────────
  // The live roster for the ACTIVE workspace (`vibe_status`). It persists
  // across runs AND app restarts (the backend hydrates it from
  // `code_vibe_workers`), so the roster surface shows the workers even
  // between director turns.
  const [roster, setRoster] = useState<VibeWorkerInfo[]>([]);

  const refreshRoster = useCallback(async () => {
    if (!workspacePath) {
      setRoster([]);
      return;
    }
    try {
      const status = await call<{ workers: VibeWorkerInfo[] }>("vibe_status");
      setRoster(status.workers ?? []);
    } catch {
      // Best-effort: the roster keeps whatever it last had.
    }
  }, [workspacePath]);

  // Re-read on workspace switch, mode toggle (the roster poll flag) and
  // every phase transition (so a freshly spawned/steered worker appears the
  // moment a run settles). `phase`/`rosterPoll` are the re-run triggers,
  // not read here.
  useEffect(() => {
    if (!active) return;
    void phase;
    void rosterPoll;
    void refreshRoster();
  }, [active, phase, rosterPoll, refreshRoster]);

  // While a run is in flight, poll so a worker mid-loop shows as `running`.
  useEffect(() => {
    if (phase === "idle" || !rosterPoll) return;
    const timer = setInterval(() => void refreshRoster(), 2500);
    return () => clearInterval(timer);
  }, [phase, rosterPoll, refreshRoster]);

  // ── past runs (session browser) ──────────────────────────────────────────
  // The list fetches on surface entry and on a workspace switch — the
  // browser browses the ACTIVE workspace only, matching run continuation.
  const refreshRuns = useCallback(async () => {
    if (!workspacePath) {
      setHistory([]);
      return;
    }
    try {
      const rows = await call<RunSummary[]>("code_list_runs", {});
      setHistory(rows);
    } catch {
      setHistory([]);
    }
  }, [workspacePath]);

  /** Load one past run into the transcript (read-only review; live view
   *  returns via the banner or the next submit). `onOpened` fires only when
   *  the snapshot actually loaded (a missing/stale row keeps the current
   *  view). */
  const openRun = useCallback((s: RunSummary, onOpened?: () => void) => {
    if (phaseRef.current !== "idle") return;
    void call<CodeRunSnapshot | null>("code_get_run", { runId: s.runId })
      .then((snap) => {
        if (!snap) return;
        setViewing({ goal: s.goal, runId: s.runId });
        setViewTurns(snap.turns.map(withId));
        onOpened?.();
      })
      .catch(() => {
        // A missing/stale row just leaves the current view in place.
      });
  }, []);

  const exitView = useCallback(() => {
    setViewing(null);
    setViewTurns([]);
  }, []);

  /** Adopt the newest persisted snapshot. `seq` must still be the latest
   *  submit; the snapshot is adopted only when it GREW past what this run
   *  started from (a stopped run persists nothing — it stays live). */
  const refreshSnapshot = useCallback(async (seq: number) => {
    try {
      const snap = await call<CodeRunSnapshot | null>("code_get_latest_run");
      if (seq !== runSeqRef.current) return;
      if (!snap) return;
      // A fresh session is pinned to its own client-minted id until its row
      // persists: while the first turn is still unsaved (or was cancelled),
      // the workspace's latest run is the PREVIOUS session — never adopt it.
      if (freshSessionRef.current) {
        if (snap.runId !== runIdRef.current) return;
        freshSessionRef.current = false;
      }
      runIdRef.current = snap.runId;
      if (snap.turns.length > turnsBeforeRunRef.current) {
        const adopted = snap.turns.map(withId);
        setTurns(adopted);
        if (lastRunModeRef.current === "vibe" && adopted.length > 0) {
          optionsRef.current.onAdoptedVibeTurn?.(adopted[adopted.length - 1].id);
        }
        setRecap(snap.recap ?? null);
        setCurrentGoal(null);
        setOutcome(null);
        runRef.current = initialCodeRunState();
        setRun(runRef.current);
      }
    } catch {
      // Best-effort: a failed refresh leaves the live view as-is.
    }
  }, []);

  const finishRun = useCallback(() => {
    streamCtrl.current = null;
    applyRun({ type: "streamDone" });
    setOutcome(codeRunOutcome(runRef.current, stoppingRef.current));
    setPhaseSync("idle");
    const seq = runSeqRef.current;
    void refreshSnapshot(seq);
    void refreshCheckpoints();
  }, [applyRun, refreshCheckpoints, refreshSnapshot, setPhaseSync]);

  const stop = useCallback(() => {
    const ctrl = streamCtrl.current;
    if (!ctrl) return;
    stoppingRef.current = true;
    // A user Stop parks the queue: they halted the agent on purpose, so the
    // next queued goal must not auto-fire under them.
    advanceRef.current = false;
    ctrl.cancel();
    setPhaseSync("stopping");
  }, [setPhaseSync]);
  /** Synchronous idle gate for skin callbacks (open pickers, submit): reads
   *  the ref, not the state, so it cannot see a stale render. */
  const idle = useCallback(() => phaseRef.current === "idle", []);

  // Key parity, scoped to this pane: `ctrl+o` cycles tool-card expansion and
  // `Escape` interrupts an in-flight run instead of leaving Coding mode
  // (App's window-level Escape handler only fires when we're idle).
  useEffect(() => {
    if (!active) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "o" && (e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey) {
        e.preventDefault();
        cycleCards();
        return;
      }
      if (e.key === "Escape" && phaseRef.current !== "idle" && !overlayOwnsEscape()) {
        e.preventDefault();
        e.stopPropagation();
        stop();
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [active, cycleCards, stop]);

  // Reload the persisted transcript when the page opens or the workspace
  // changes (idle only — an in-flight run's post-run refresh covers it).
  useEffect(() => {
    if (!active || !workspacePath || phaseRef.current !== "idle") return;
    let cancelled = false;
    void (async () => {
      try {
        const snap = await call<CodeRunSnapshot | null>("code_get_latest_run");
        if (cancelled) return;
        freshSessionRef.current = false;
        runIdRef.current = snap?.runId ?? null;
        setTurns(snap?.turns.map(withId) ?? []);
        setRecap(snap?.recap ?? null);
        setCurrentGoal(null);
        setOutcome(null);
        setViewing(null);
        setViewTurns([]);
        optionsRef.current.onSessionReset?.();
        runRef.current = initialCodeRunState();
        setRun(runRef.current);
      } catch {
        if (!cancelled) {
          setTurns([]);
          setRecap(null);
        }
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [active, workspacePath]);

  // Idle recap: once the page has been quiet for a stretch after a settled
  // turn, ask the backend for a terse recap of where the session stands. It
  // is journaled per (run, turn count) backend-side, so a reload restores it
  // without a model call; new activity resets the timer and drops the stale
  // row.
  const turnCount = turns.length;
  // Typing is activity: it restarts the quiet window (biome can't know that
  // `input` is read through the render closure on purpose).
  // biome-ignore lint/correctness/useExhaustiveDependencies: input resets the idle window
  useEffect(() => {
    if (!active || !runningInTauri || !workspacePath || phase !== "idle") return;
    // A stopped run was never persisted, so a recap of the older stored turn
    // would describe something other than what is on screen.
    if (outcome?.kind === "stopped") return;
    if (!settings.recap || turnCount === 0 || recap) return;
    let cancelled = false;
    const timer = setTimeout(() => {
      if (cancelled || phaseRef.current !== "idle") return;
      void call<string | null>("code_recap", { workspaceRoot: workspacePath })
        .then((next) => {
          if (!cancelled && next) setRecap(next);
        })
        .catch(() => {
          // Best-effort: no recap row rather than an error banner.
        });
    }, settings.recapIdleSeconds * 1000);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [active, input, outcome, phase, recap, settings, turnCount, workspacePath]);

  // Post-hoc review instead of a write gate: undo one rail row. `remove`
  // rides the code_write envelope's `stats.created` — a created file is
  // deleted, an edited one is restored to its pre-image. Gated to the idle
  // phase so undo never races an in-flight run editing the same file. Works
  // on the live rail AND persisted turns (the pre-images are shared state).
  const [undoing, setUndoing] = useState<string | null>(null);
  const [undoError, setUndoError] = useState<string | null>(null);
  const undoFile = useCallback(
    async (file: ChangedFile | CodeRunChangedFile, owner: "live" | string) => {
      if (phaseRef.current !== "idle" || undoing) return;
      setUndoing(file.path);
      setUndoError(null);
      try {
        await call("code_revert", { path: file.path, remove: file.created });
        if (owner === "live") {
          runRef.current = {
            ...runRef.current,
            changedFiles: runRef.current.changedFiles.filter((f) => f.path !== file.path),
          };
          setRun(runRef.current);
        } else {
          setTurns((prev) =>
            prev.map((entry) =>
              entry.id === owner
                ? { ...entry, changedFiles: entry.changedFiles.filter((f) => f.path !== file.path) }
                : entry,
            ),
          );
        }
      } catch (err) {
        setUndoError(errText(err));
      } finally {
        setUndoing(null);
      }
    },
    [undoing],
  );

  // ── slash commands + local notes ─────────────────────────────────────────
  // The composer's `/` opens these at message start; each runs against ops
  // the page already has and lands its result as a marker row at the
  // transcript's end. Notes are page-local chatter — a workspace switch
  // clears them.
  const [notes, setNotes] = useState<TranscriptNote[]>([]);
  const pushNote = useCallback((node: ReactNode) => {
    setNotes((prev) => [...prev.slice(-3), { id: crypto.randomUUID(), node }]);
  }, []);

  /** omp's resume: arm the composer to CONTINUE the viewed run — the next
   *  submit reuses its run id, so the backend replays its turns as
   *  PREVIOUS TURNS context. Purely frontend: `code_run` already takes a
   *  run id and the refresh-adopt gate compares against the turn count we
   *  arm here. */
  const continueRun = useCallback(() => {
    if (viewing == null || phaseRef.current !== "idle") return;
    freshSessionRef.current = false;
    runIdRef.current = viewing.runId;
    turnsBeforeRunRef.current = viewTurns.length;
    exitView();
    pushNote(<span className="tr-recap">{t("coding.noteContinuing", { goal: viewing.goal })}</span>);
  }, [exitView, pushNote, t, viewTurns.length, viewing]);

  /** `/new` + header button: start a fresh session chain for this workspace.
   *  The old run is NOT deleted — it stays in Past runs (`code_list_runs`).
   *  A client-minted run id pins the new chain before its first turn persists,
   *  and the snapshot adoption guard (freshSessionRef) keeps the previous
   *  session's latest row from being adopted into the cleared transcript. */
  const newSession = useCallback(() => {
    if (phaseRef.current !== "idle") return;
    freshSessionRef.current = true;
    runIdRef.current = `run-${crypto.randomUUID()}`;
    runSeqRef.current += 1;
    setTurns([]);
    setViewTurns([]);
    setViewing(null);
    setRecap(null);
    setOutcome(null);
    setCurrentGoal(null);
    setNotes([]);
    queueRef.current = [];
    setQueue([]);
    setUndoError(null);
    setInput("");
    runRef.current = initialCodeRunState();
    setRun(runRef.current);
    pushNote(<span className="tr-recap">{t("coding.noteNewSession")}</span>);
  }, [pushNote, t]);

  /** Whole-workspace rollback to a checkpoint. The backend snapshots the
   *  state being discarded first (a safety point on the same chain), so
   *  this is itself undoable — one deliberate confirm step (arm, then
   *  fire). */
  const restoreCheckpoint = useCallback(
    async (id: string) => {
      if (phaseRef.current !== "idle" || restoring) return;
      setRestoring(id);
      setRestoreError(null);
      optionsRef.current.onRestoreStart?.();
      try {
        await call("code_git_restore", { id });
        // The workspace rolled back wholesale — every rail row describes a
        // change that no longer exists.
        runRef.current = { ...runRef.current, changedFiles: [] };
        setRun(runRef.current);
        setTurns((prev) => prev.map((entry) => ({ ...entry, changedFiles: [] })));
        await refreshCheckpoints();
        pushNote(<span className="tr-recap">{t("coding.checkpointRestored", { id: id.slice(0, 10) })}</span>);
      } catch (err) {
        setRestoreError(errText(err));
        pushNote(
          <span className="tr-recap text-destructive">
            {t("coding.restoreFailed")}: {errText(err)}
          </span>,
        );
      } finally {
        setRestoring(null);
      }
    },
    [restoring, refreshCheckpoints, pushNote, t],
  );

  useEffect(() => {
    // Referenced so the exhaustive-deps lint accepts the trigger-only dep:
    // a workspace switch invalidates page-local notes (they reference the
    // old workspace's ops).
    void workspacePath;
    setNotes([]);
  }, [workspacePath]);

  /** `/undo` — revert the newest turn's changed files (live run first, else
   *  the last persisted turn). Rows that fail stay in the rail for a manual
   *  Undo; the note reports the count that came back. */
  const undoLastTurn = useCallback(async () => {
    if (phaseRef.current !== "idle") return;
    const live = runRef.current.changedFiles;
    const last = turns[turns.length - 1];
    const files = live.length > 0 ? live : (last?.changedFiles ?? []);
    const owner = live.length > 0 ? "live" : last?.id;
    if (files.length === 0 || owner == null) {
      pushNote(<span className="tr-recap">{t("coding.noteNothingToUndo")}</span>);
      return;
    }
    const done = new Set<string>();
    for (const file of files) {
      try {
        await call("code_revert", { path: file.path, remove: file.created });
        done.add(file.path);
      } catch {
        // Leave the failed row in the rail for a manual Undo.
      }
    }
    if (owner === "live") {
      runRef.current = {
        ...runRef.current,
        changedFiles: runRef.current.changedFiles.filter((f) => !done.has(f.path)),
      };
      setRun(runRef.current);
    } else {
      setTurns((prev) =>
        prev.map((entry) =>
          entry.id === owner ? { ...entry, changedFiles: entry.changedFiles.filter((f) => !done.has(f.path)) } : entry,
        ),
      );
    }
    pushNote(<span className="tr-recap">{t("coding.noteReverted", { count: done.size })}</span>);
  }, [pushNote, t, turns]);

  /** `/diff` — the workspace against the newest checkpoint (the op's
   *  default), patch capped in the note. */
  const showDiff = useCallback(async () => {
    try {
      const diff = await call<{
        base: string | null;
        files: Array<{ path: string; status: string }>;
        patch: string | null;
        truncated: boolean;
      }>("code_git_diff", {});
      if (!diff.patch) {
        pushNote(<span className="tr-recap">{t("coding.diffClean", { base: diff.base ?? "HEAD" })}</span>);
        return;
      }
      const lines = diff.patch.split("\n");
      pushNote(
        <div className="tr-recap space-y-1">
          <div>{t("coding.diffNote", { base: diff.base ?? "HEAD" })}</div>
          <pre className="text-muted-foreground max-h-64 overflow-auto font-mono text-[11px] whitespace-pre">
            {lines.slice(0, 160).join("\n")}
          </pre>
          {(diff.truncated || lines.length > 160) && (
            <div className="text-muted-foreground text-[10px]">{t("coding.diffTruncated")}</div>
          )}
        </div>,
      );
    } catch (err) {
      pushNote(<span className="tr-recap">{errText(err)}</span>);
    }
  }, [pushNote, t]);

  /** `/recap` — force the idle recap now instead of waiting out the timer. */
  const forceRecap = useCallback(async () => {
    if (!workspacePath) return;
    try {
      const next = await call<string | null>("code_recap", { workspaceRoot: workspacePath });
      if (next) setRecap(next);
      else pushNote(<span className="tr-recap">{t("coding.noteRecapNone")}</span>);
    } catch (err) {
      pushNote(<span className="tr-recap">{errText(err)}</span>);
    }
  }, [pushNote, t, workspacePath]);

  /** `/checkpoint` — commit a manual checkpoint on the chain now (label =
   *  the newest goal), then refresh the strip. */
  const makeCheckpoint = useCallback(async () => {
    if (phaseRef.current !== "idle" || !workspacePath) return;
    const label = turns.at(-1)?.goal ?? "manual checkpoint";
    try {
      const cp = await call<{ id: string }>("code_git_commit", { message: label });
      await refreshCheckpoints();
      pushNote(<span className="tr-recap">{t("coding.noteCheckpoint", { id: cp.id.slice(0, 10) })}</span>);
    } catch (err) {
      pushNote(<span className="tr-recap">{errText(err)}</span>);
    }
  }, [pushNote, refreshCheckpoints, t, turns, workspacePath]);

  /** `/help` — list the commands. The names are the fixed registry below. */
  const showHelp = useCallback(() => {
    const rows: Array<[string, string]> = [
      ["new", t("coding.cmdNew")],
      ["vibe", t("coding.cmdVibe")],
      ["undo", t("coding.cmdUndo")],
      ["diff", t("coding.cmdDiff")],
      ["recap", t("coding.cmdRecap")],
      ["checkpoint", t("coding.cmdCheckpoint")],
      ["help", t("coding.cmdHelp")],
    ];
    pushNote(
      <div className="tr-recap space-y-0.5">
        <div className="text-foreground font-medium">{t("coding.cmdsTitle")}</div>
        {rows.map(([name, description]) => (
          <div key={name}>
            <span className="text-primary font-mono">/{name}</span>{" "}
            <span className="text-muted-foreground">{description}</span>
          </div>
        ))}
      </div>,
    );
  }, [pushNote, t]);

  // The `/vibe <directive>` one-shot and the queue's replay launcher live in
  // the page (their mode routing is skin behavior); the command registry and
  // the settle effect reach them through these latest-refs.
  const runVibeDirectiveRef = useRef<(directive: string) => void>(() => {});
  const startRunRef = useRef<(goal: string, mode?: "vibe") => void>(() => {});

  const commands = useMemo<CodeCommand[]>(
    () => [
      { name: "new", description: t("coding.cmdNew"), run: () => newSession() },
      {
        name: "vibe",
        description: t("coding.cmdVibe"),
        run: (arg) => {
          if (!arg) {
            options.onBareVibe();
            return;
          }
          runVibeDirectiveRef.current(arg);
          return true;
        },
      },
      { name: "undo", description: t("coding.cmdUndo"), run: () => void undoLastTurn() },
      { name: "diff", description: t("coding.cmdDiff"), run: () => void showDiff() },
      { name: "recap", description: t("coding.cmdRecap"), run: () => void forceRecap() },
      { name: "checkpoint", description: t("coding.cmdCheckpoint"), run: () => void makeCheckpoint() },
      { name: "help", description: t("coding.cmdHelp"), run: showHelp },
    ],
    [forceRecap, makeCheckpoint, newSession, options.onBareVibe, showDiff, showHelp, t, undoLastTurn],
  );

  const textareaRef = useRef<HTMLTextAreaElement | null>(null);
  const ac = useComposerAutocomplete({
    commands,
    enabled: hasWorkspace,
    setValue: setInput,
    textareaRef,
    value: input,
  });

  // omp's IME composition guard: the deferred reset bridges WebKit, where
  // the confirming Enter keydown lands after `compositionend` (kawai's
  // desktop shell is a WebKit view).
  const composingRef = useRef(false);
  const onCompositionStart = useCallback(() => {
    composingRef.current = true;
  }, []);
  const onCompositionEnd = useCallback(() => {
    setTimeout(() => {
      composingRef.current = false;
    }, 0);
  }, []);

  /** omp `shouldSubmitOnEnter` (plus the autocomplete hook's first claim).
   *  `submit` is the page's — it owns the Chat/Vibe routing. */
  const onComposerKeyDown = useCallback(
    (e: ReactKeyboardEvent<HTMLTextAreaElement>, submit: () => void) => {
      if (ac.handleKeyDown(e)) return;
      if (e.key !== "Enter" || e.shiftKey) return;
      if (e.nativeEvent.isComposing || composingRef.current) return;
      e.preventDefault();
      void submit();
    },
    [ac],
  );

  // ── transcript rows ──────────────────────────────────────────────────────
  // Every surface folds into ordered rows — persisted turns first (oldest
  // history), then the live run. TranscriptList owns tail-follow + windowing;
  // the row layout is `transcript-rows`' builder.
  const busy = phase !== "idle";
  const tierLabel =
    run.tier === "vibe"
      ? t("coding.tierVibe")
      : run.tier === "device"
        ? t("coding.tierDevice")
        : run.tier === "cloud"
          ? t("coding.tierCloud")
          : null;

  const shownTurns = viewing != null ? viewTurns : turns;
  const persistedTools = useMemo(() => buildPersistedTools(shownTurns), [shownTurns]);

  // The newest streaming call preview, destructured so the rows memo can
  // list it as one stable dep (the reducer replaces the object per event).
  const preview = run.preview;
  const rows = useMemo<TranscriptRow[]>(
    () =>
      buildTranscriptRows({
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
      }),
    [
      cardsExpanded,
      continueRun,
      currentGoal,
      exitView,
      notes,
      outcome,
      persistedTools,
      preview,
      recap,
      run,
      shownTurns,
      t,
      undoFile,
      undoing,
      viewing,
    ],
  );

  const scroll = useTranscriptScroll({
    // Streamed prose grows mid-row — the row count alone would miss it.
    followKey: busy ? run.streamText.length : 0,
    totalCount: rows.length,
  });
  // The activity row: only when nothing else on screen shows life.
  const showShimmer =
    busy &&
    !run.streamText &&
    !run.tools.some((entry) => entry.state === "running") &&
    Object.keys(run.vibeProgress).length === 0;
  const workingLabel = [
    phase === "stopping" ? t("coding.stopped") : t("coding.running"),
    run.round > 0 && run.maxRounds != null ? t("coding.round", { index: run.round, max: run.maxRounds }) : null,
    tierLabel,
  ]
    .filter(Boolean)
    .join(" · ");

  /** Launch one run for `goal` — the shared body of a composer submit, a
   *  queued follow-up auto-start and a vibe directive. `mode` rides the
   *  caller (the page resolves it from its vibe toggle or a `/vibe` directive). */
  const launchRun = useCallback(
    (goal: string, mode?: "vibe") => {
      if (!hasWorkspace || phaseRef.current !== "idle") return;
      setOutcome(null);
      setRecap(null);
      setUndoError(null);
      stoppingRef.current = false;
      advanceRef.current = true;
      turnsBeforeRunRef.current = turns.length;
      runSeqRef.current += 1;
      lastRunModeRef.current = mode;
      setCurrentGoal(goal);
      runRef.current = initialCodeRunState();
      setRun(runRef.current);
      startedAtRef.current = Date.now();
      setElapsedMs(0);
      setPhaseSync("running");
      // A new run opens at its tail (omp re-arms on connect).
      scroll.jumpToTail();
      const streamId = crypto.randomUUID();
      streamCtrl.current = streamOperation<CodeRunEvent>(
        "code_run",
        { goal, mode, streamId, runId: runIdRef.current ?? undefined },
        {
          onEvent: (event) => applyRun(event),
          onDone: finishRun,
          onError: (err) => {
            applyRun({ type: "error", message: err.message });
            finishRun();
          },
        },
        streamId,
      );
    },
    [applyRun, finishRun, hasWorkspace, scroll.jumpToTail, setPhaseSync, turns.length],
  );

  // Settled (not user-stopped) runs replay the queue: fire the head once per
  // settle. `phase` flips back to running synchronously (phaseRef inside the
  // launcher), so a re-render mid-dequeue cannot double-launch.
  const queueLength = queue.length;
  useEffect(() => {
    if (phase !== "idle" || queueLength === 0 || !hasWorkspace || !advanceRef.current) return;
    const next = queueRef.current[0];
    if (next == null) return;
    queueRef.current = queueRef.current.slice(1);
    setQueue(queueRef.current);
    startRunRef.current(next.goal, next.mode);
  }, [hasWorkspace, phase, queueLength]);

  return {
    // run state
    turns,
    currentGoal,
    run,
    outcome,
    phase,
    busy,
    recap,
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
    enqueue,
    removeQueued,
    stop,
    idle,
    launchRun,
    startRunRef,
    runVibeDirectiveRef,
    // transcript
    rows,
    scroll,
    workingLabel,
    showShimmer,
    tierLabel,
    // session browser
    history,
    refreshRuns,
    openRun,
    viewing,
    exitView,
    continueRun,
    newSession,
    // checkpoints
    checkpoints,
    previewCheckpointId,
    setPreviewCheckpointId,
    restoring,
    restoreError,
    refreshCheckpoints,
    restoreCheckpoint,
    // vibe roster
    roster,
    refreshRoster,
    // undo
    undoFile,
    undoing,
    undoError,
    undoLastTurn,
    // notes + commands
    notes,
    pushNote,
    commands,
    // settings
    settings,
    update,
  };
}
