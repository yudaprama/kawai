/** The Coding mode's redesigned page — the kawai design language over the
 *  same engine as the classic page. Structure:
 *
 *  - Landing (no workspace): pick a folder, recents, manual path.
 *  - Header: workspace dropdown, run status, context gauge, chrome.
 *  - Tabs (mode = tab, no armed toggle): Chat (the full transcript +
 *    composer), Vibe (directive + workers + latest result), History (files,
 *    past runs, checkpoints).
 *
 *  The engine is the `builtin.coder` open agent loop (`code_run`): model
 *  round → tool call(s) → results fed back → repeat, until the model answers
 *  in prose or a limit stops it. The transcript PERSISTS per workspace
 *  (`code_runs`): completed turns reload on open, every settled turn
 *  appends, a follow-up continues the run id. Write tools run autonomously —
 *  the changed-file rail + History tab are the review surface (`code_revert`
 *  / `code_git_restore`). One run in flight per page; Enter while it runs
 *  queues the draft (the queue remembers the mode) and auto-starts on
 *  settle. Vibe directives submit with `mode: "vibe"` from either the Vibe
 *  tab or the chat composer's `/vibe <directive>`; the newest settled vibe
 *  turn is tracked for the Vibe tab's result panel.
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
// Static like platform/index.ts: the module resolves everywhere, only the
// native dialog CALL is gated behind runningInTauri.
import { open } from "@tauri-apps/plugin-dialog";

import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Icon } from "@/components/shared/icon";
import { useI18n } from "@/hooks/use-i18n";
import { call, errText } from "@/lib/api";
import { streamOperation, type StreamControl } from "@/lib/stream";
import { platform, runningInTauri } from "@/platform";
import { overlayOwnsEscape } from "@/lib/esc";
import type { TranscriptRow } from "@/components/transcript/transcript";
import { ThinkingBlock } from "@/components/transcript/thinking-block";
import { useTranscriptScroll } from "@/components/transcript/use-transcript-scroll";
import {
  codeRunOutcome,
  codeRunReducer,
  codeTurnOutcome,
  formatClock,
  formatTokenCount,
  initialCodeRunState,
  type CodeRunAction,
  type CodeRunChangedFile,
  type CodeRunEvent,
  type CodeRunOutcome,
  type CodeRunSnapshot,
  type CodeRunState,
  type CodeRunTurn,
  type CodeToolEntry,
} from "./code-run-state";
import { cycleCardExpansion, type CardExpansion } from "./card-controls";
import type { CodeCommand } from "./composer-commands";
import { parseVibeDirective } from "./composer-commands";
import { useComposerAutocomplete } from "./use-composer-autocomplete";
import { useCodingSettings } from "./use-coding-settings";
import { AnswerWithReport, ChangedFilesRail, CodeToolCard, statsRow, stopRow } from "./transcript-rows";
import { ToolCallPreview } from "./tool-preview";
import { VibeWorkerLiveCard, type VibeWorkerInfo } from "./vibe-console";
import { CodingHeader, type HeaderPhase, type WorkspaceInfo, type WorkspaceRecent } from "./coding-header";
import { ChatTab, type QueuedGoal } from "./chat-tab";
import { VibeTab } from "./vibe-tab";
import { HistoryTab } from "./history-tab";
import { CheckpointDiffPreview } from "./checkpoint-diff-preview";
import type { RunSummary } from "./run-history";
import { writeCodingUi } from "./coding-ui-flag";
import type { ChangedFile } from "@/features/chat/hooks/supervisor-types";

/** One git checkpoint on kawai's chain (`code_git_checkpoints`). */
interface CodeCheckpoint {
  id: string;
  label: string;
  createdAtMs: number;
}

interface WorkspaceList {
  active: WorkspaceInfo | null;
  recent: WorkspaceRecent[];
}

/** A persisted turn plus its page-local id (React key + undo target). */
type TurnEntry = CodeRunTurn & { id: string };

const withId = (turn: CodeRunTurn): TurnEntry => ({ ...turn, id: crypto.randomUUID() });
type RunPhase = "idle" | "running" | "stopping";
type CodingTab = "chat" | "vibe" | "history";

/** omp `lib/format.ts::fmtPercent` — "73%", clamped 0–100. */
function fmtPercent(p: number): string {
  return `${Math.round(Math.min(100, Math.max(0, p)))}%`;
}

export function CodingPageV2({ active }: { active: boolean }) {
  const { t } = useI18n();

  // ── workspace ────────────────────────────────────────────────────────────
  const [workspace, setWorkspace] = useState<WorkspaceList | null>(null);
  const [workspaceError, setWorkspaceError] = useState<string | null>(null);
  const [workspaceBusy, setWorkspaceBusy] = useState(false);
  const [manualPath, setManualPath] = useState("");

  const refreshWorkspace = useCallback(async () => {
    try {
      const list = await call<WorkspaceList>("code_get_workspace");
      setWorkspace(list);
      setWorkspaceError(null);
    } catch (err) {
      setWorkspaceError(errText(err));
    }
  }, []);

  // Re-sync on mount and on every re-entry: the workspace is device state the
  // user can also change elsewhere (another mode, another app window).
  useEffect(() => {
    if (active) void refreshWorkspace();
  }, [active, refreshWorkspace]);

  const applyWorkspace = useCallback(
    async (path: string) => {
      const clean = path.trim();
      if (!clean) return;
      setWorkspaceBusy(true);
      setWorkspaceError(null);
      try {
        const next = await call<{ active: WorkspaceInfo }>("code_set_workspace", { path: clean });
        setWorkspace((prev) => ({ active: next.active, recent: prev?.recent ?? [] }));
        setManualPath("");
        await refreshWorkspace();
      } catch (err) {
        setWorkspaceError(errText(err));
      } finally {
        setWorkspaceBusy(false);
      }
    },
    [refreshWorkspace],
  );

  const pickFolder = useCallback(async () => {
    if (!runningInTauri || platform.target !== "desktop") return;
    try {
      const picked = await open({ directory: true, multiple: false, title: t("coding.pickFolder") });
      if (typeof picked === "string") await applyWorkspace(picked);
    } catch (err) {
      setWorkspaceError(errText(err));
    }
  }, [applyWorkspace, t]);

  const desktopPicker = runningInTauri && platform.target === "desktop";
  const hasWorkspace = workspace?.active != null;

  // ── tab state ────────────────────────────────────────────────────────────
  // Mode = tab: Chat is the default landing; Vibe and History are surfaces
  // over the same engine state (the run, the workers, the checkpoints).
  const [activeTab, setActiveTab] = useState<CodingTab>("chat");

  // ── agent run ────────────────────────────────────────────────────────────
  // Persisted turns of this workspace's coding session + the live run in
  // flight (one per page). The live run folds through the reducer; once its
  // snapshot lands persisted it is adopted into `turns` and the live view
  // clears — a stopped run never persists and stays live instead.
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
  /** omp's global tool-card expansion cycle (`ctrl+o`). */
  const [cardsExpanded, setCardsExpanded] = useState<CardExpansion>(null);
  const cycleCards = useCallback(() => setCardsExpanded((cur) => cycleCardExpansion(cur)), []);
  // Session browser state: the workspace's past runs, one loaded into the
  // transcript read-only while selected. A submit returns to the live view.
  const [history, setHistory] = useState<RunSummary[]>([]);
  const [viewing, setViewing] = useState<{ runId: string; goal: string } | null>(null);
  const [viewTurns, setViewTurns] = useState<TurnEntry[]>([]);
  const streamCtrl = useRef<StreamControl | null>(null);
  const stoppingRef = useRef(false);
  // The run id the next submit continues (null → the backend mints one).
  const runIdRef = useRef<string | null>(null);
  // Guard against a stale post-run refresh clobbering a newer submit.
  const runSeqRef = useRef(0);
  const turnsBeforeRunRef = useRef(0);
  const phaseRef = useRef<RunPhase>("idle");
  // The mode the in-flight (or last) run started with — a vibe run records
  // its adopted turn as the Vibe tab's result.
  const lastRunModeRef = useRef<"vibe" | undefined>(undefined);
  const [lastVibeTurnId, setLastVibeTurnId] = useState<string | null>(null);
  // ── queued follow-ups ────────────────────────────────────────────────────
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

  const workspacePath = workspace?.active?.path ?? null;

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
  // `code_vibe_workers`), so the Vibe tab shows the workers even between
  // director turns. Polled while a run is in flight.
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
      // Best-effort: the tab keeps whatever it last had.
    }
  }, [workspacePath]);

  // While a run is in flight, poll so a worker mid-loop shows as `running`
  // (the Vibe tab re-reads on entry through its own mount effect).
  useEffect(() => {
    if (phase === "idle") return;
    const timer = setInterval(() => void refreshRoster(), 2500);
    return () => clearInterval(timer);
  }, [phase, refreshRoster]);

  // And on every settle: a freshly spawned/steered worker appears the
  // moment a run lands.
  useEffect(() => {
    if (!active || phase !== "idle") return;
    void refreshRoster();
  }, [active, phase, refreshRoster]);

  // ── past runs (History tab) ──────────────────────────────────────────────
  // The list fetches on History-tab entry (the tab's mount effect calls
  // this) and on a workspace switch (the callback identity rides
  // `workspacePath`) — the browser browses the ACTIVE workspace only,
  // matching run continuation.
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

  /** Load one past run into the transcript (read-only review; the Chat tab
   *  takes over with the viewing banner). */
  const openRun = useCallback((s: RunSummary) => {
    if (phaseRef.current !== "idle") return;
    void call<CodeRunSnapshot | null>("code_get_run", { runId: s.runId })
      .then((snap) => {
        if (!snap) return;
        setViewing({ goal: s.goal, runId: s.runId });
        setViewTurns(snap.turns.map(withId));
        setActiveTab("chat");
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
      runIdRef.current = snap.runId;
      if (snap.turns.length > turnsBeforeRunRef.current) {
        const adopted = snap.turns.map(withId);
        setTurns(adopted);
        if (lastRunModeRef.current === "vibe" && adopted.length > 0) {
          setLastVibeTurnId(adopted[adopted.length - 1].id);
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

  // Key parity, scoped to this pane: `ctrl+o` cycles tool-card expansion and
  // `Escape` interrupts an in-flight run instead of leaving Coding mode.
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
        runIdRef.current = snap?.runId ?? null;
        setTurns(snap?.turns.map(withId) ?? []);
        setRecap(snap?.recap ?? null);
        setCurrentGoal(null);
        setOutcome(null);
        setViewing(null);
        setViewTurns([]);
        setLastVibeTurnId(null);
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
  // without a model call; new activity resets the timer.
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
  // phase so undo never races an in-flight run editing the same file.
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
  const [notes, setNotes] = useState<Array<{ id: string; node: ReactNode }>>([]);
  const pushNote = useCallback((node: ReactNode) => {
    setNotes((prev) => [...prev.slice(-3), { id: crypto.randomUUID(), node }]);
  }, []);
  /** omp's resume: arm the composer to CONTINUE the viewed run — the next
   *  submit reuses its run id, so the backend replays its turns as
   *  PREVIOUS TURNS context. */
  const continueRun = useCallback(() => {
    if (viewing == null || phaseRef.current !== "idle") return;
    runIdRef.current = viewing.runId;
    turnsBeforeRunRef.current = viewTurns.length;
    exitView();
    pushNote(<span className="tr-recap">{t("coding.noteContinuing", { goal: viewing.goal })}</span>);
  }, [exitView, pushNote, t, viewTurns.length, viewing]);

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

  /** Whole-workspace rollback to a checkpoint. The backend snapshots the
   *  state being discarded first (a safety point on the same chain), so
   *  this is itself undoable — one deliberate confirm step (arm, then
   *  fire, in the History tab). */
  const restoreCheckpoint = useCallback(
    async (id: string) => {
      if (phaseRef.current !== "idle" || restoring) return;
      setRestoring(id);
      setRestoreError(null);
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

  // The `/vibe <directive>` one-shot lives near `startRun` (it launches the
  // run); the command registry above needs it earlier, so the entry routes
  // through this latest-ref.
  const runVibeDirectiveRef = useRef<(directive: string) => void>(() => {});

  const commands = useMemo<CodeCommand[]>(
    () => [
      {
        name: "vibe",
        description: t("coding.cmdVibe"),
        run: (arg) => {
          if (!arg) {
            // Bare /vibe: the tab IS the mode — take the user there.
            setActiveTab("vibe");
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
    [forceRecap, makeCheckpoint, showDiff, showHelp, t, undoLastTurn],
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
  // the confirming Enter keydown lands after `compositionend`.
  const composingRef = useRef(false);
  const onCompositionStart = useCallback(() => {
    composingRef.current = true;
  }, []);
  const onCompositionEnd = useCallback(() => {
    setTimeout(() => {
      composingRef.current = false;
    }, 0);
  }, []);

  // ── transcript rows ──────────────────────────────────────────────────────
  // Every surface folds into ordered rows — persisted turns first (oldest
  // history), then the live run. TranscriptList owns tail-follow +
  // windowing; the shared row bodies come from `transcript-rows`.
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
  const persistedTools = useMemo(() => {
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
  }, [shownTurns]);

  // The newest streaming call preview, destructured so the rows memo can
  // list it as one stable dep (the reducer replaces the object per event).
  const preview = run.preview;
  const rows = useMemo<TranscriptRow[]>(() => {
    const out: TranscriptRow[] = [];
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
              <Button
                className="text-muted-foreground h-6 px-2 text-[11px]"
                onClick={exitView}
                size="sm"
                variant="ghost"
              >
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
      out.push({ content: turn.goal, id: `${turn.id}:goal`, kind: "user" });
      for (let i = 0; i < turn.tools.length; i++) {
        const entry = persistedTools.get(`${turn.id}:t${i}`);
        if (entry)
          out.push({
            content: (
              <CodeToolCard
                cardsExpanded={cardsExpanded}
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
      if (turn.answer)
        out.push({ content: <AnswerWithReport text={turn.answer} />, id: `${turn.id}:answer`, kind: "assistant" });
      if (turn.thinking) {
        out.push({
          content: <ThinkingBlock text={turn.thinking} />,
          id: `${turn.id}:thinking`,
          kind: "assistant",
        });
      }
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

    if (currentGoal) out.push({ content: currentGoal, id: "live:goal", kind: "user" });
    // Reasoning preview ABOVE what it produced (omp interleave); survives the
    // round's tool calls, cleared when the next round opens.
    if (run.thinking) {
      out.push({
        content: <ThinkingBlock text={run.thinking} />,
        id: "live:thinking",
        kind: "assistant",
      });
    }
    // Live Vibe worker trace: a mini console per worker — prose tail,
    // current tool, reasoning — replacing dead air while the worker runs its
    // full loop before the director's toolResult lands.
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
      out.push({ content: <AnswerWithReport text={run.streamText} />, id: "live:prose", kind: "assistant" });
    // The streaming call preview: a completed fence parsed while the model
    // was still typing — the pending edit, before dispatch. Cleared by the
    // real toolCall, so the running card takes over 1:1.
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
    if (run.answer) out.push({ content: <AnswerWithReport text={run.answer} />, id: "live:answer", kind: "assistant" });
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
            <span className="tr-recap-mark">※</span> <span className="tr-recap-label">{t("coding.recap")}:</span>{" "}
            {recap}
          </div>
        ),
        id: "recap",
        kind: "marker",
      });
    }
    for (const note of notes) out.push({ content: note.node, id: note.id, kind: "marker" });
    return out;
  }, [
    cardsExpanded,
    continueRun,
    currentGoal,
    exitView,
    notes,
    outcome,
    persistedTools,
    recap,
    shownTurns,
    t,
    undoFile,
    undoing,
    viewing,
    preview,
    run.answer,
    run.changedFiles,
    run.compactions,
    run.streamText,
    run.summary,
    run.thinking,
    run.tools,
    run.vibeProgress,
  ]);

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
   *  caller: the Vibe tab and `/vibe <directive>` submit "vibe". */
  const startRun = useCallback(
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

  /** One vibe directive submit — from the Vibe tab or `/vibe <directive>`:
   *  queue behind an in-flight run (the queue remembers the mode) or launch
   *  now. */
  const submitVibeDirective = useCallback(
    (text: string) => {
      if (phaseRef.current !== "idle") {
        enqueue(text, "vibe");
        return;
      }
      startRun(text, "vibe");
    },
    [enqueue, startRun],
  );

  /** omp's one-shot entry: `/vibe <directive>` submits the directive as a
   *  vibe run from the chat composer. */
  const runVibeDirective = useCallback(
    (directive: string) => {
      setInput("");
      setViewing(null);
      setViewTurns([]);
      submitVibeDirective(directive);
    },
    [submitVibeDirective],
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
    setViewing(null);
    setViewTurns([]);
    // The composer stays live while the agent works: Enter queues the
    // draft; the queue replays when this run settles.
    if (phaseRef.current !== "idle") {
      enqueue(goal);
      return;
    }
    startRun(goal);
  }, [enqueue, hasWorkspace, input, runVibeDirective, startRun]);

  /** omp `shouldSubmitOnEnter` (plus the autocomplete hook's first claim). */
  const onComposerKeyDown = useCallback(
    (e: ReactKeyboardEvent<HTMLTextAreaElement>) => {
      if (ac.handleKeyDown(e)) return;
      if (e.key !== "Enter" || e.shiftKey) return;
      if (e.nativeEvent.isComposing || composingRef.current) return;
      e.preventDefault();
      void submit();
    },
    [ac, submit],
  );

  // Settled (not user-stopped) runs replay the queue: fire the head once per
  // settle. `phase` flips back to running synchronously (phaseRef inside
  // startRun), so a re-render mid-dequeue cannot double-launch.
  const queueLength = queue.length;
  useEffect(() => {
    if (phase !== "idle" || queueLength === 0 || !hasWorkspace || !advanceRef.current) return;
    const next = queueRef.current[0];
    if (next == null) return;
    queueRef.current = queueRef.current.slice(1);
    setQueue(queueRef.current);
    startRun(next.goal, next.mode);
  }, [hasWorkspace, phase, queueLength, startRun]);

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

  const lastTurn = turns.at(-1) ?? null;
  const lastVibeTurn = lastVibeTurnId != null ? (turns.find((turn) => turn.id === lastVibeTurnId) ?? null) : null;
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
            onKeyDown={onComposerKeyDown}
            onRemoveQueued={removeQueued}
            onSubmit={() => void submit()}
            onStop={stop}
            placeholder={t("coding.composerPlaceholder")}
            queue={queue}
            rows={rows}
            scroll={scroll}
            textareaRef={textareaRef}
            undoError={undoError}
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
            workspacePath={workspacePath}
          />
        </TabsContent>

        <TabsContent className="mt-0 min-h-0 flex-1" value="history">
          <HistoryTab
            busy={busy}
            checkpoints={checkpoints}
            lastTurnFiles={lastTurn?.changedFiles ?? []}
            liveFiles={run.changedFiles}
            onOpenRun={openRun}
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
