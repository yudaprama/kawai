import {
  useCallback,
  useEffect,
  useLayoutEffect,
  memo,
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
import { Dialog, DialogContent, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Input } from "@/components/ui/input";
import { Icon } from "@/components/shared/icon";
import { ReportAiButton } from "@/components/shared/report-ai-dialog";
import { useI18n } from "@/hooks/use-i18n";
import type { TranslationKey, TranslationParams } from "@/lib/i18n";
import { RECAP_IDLE_MAX_SECONDS, RECAP_IDLE_MIN_SECONDS } from "./coding-settings";
import { useCodingSettings } from "./use-coding-settings";
import { call, errText } from "@/lib/api";
import { streamOperation, type StreamControl } from "@/lib/stream";
import { platform, runningInTauri } from "@/platform";
import type { ChangedFile } from "@/features/chat/hooks/supervisor-types";
import { renderStepReport } from "@/features/workbench/components/tool-views";
import { ToolCard } from "@/components/tool-card/tool-card";
import { Badge } from "@/components/tool-card/primitives";
import { TranscriptList, type TranscriptRow } from "@/components/transcript/transcript";
import { cn } from "@/lib/utils";
import { ThinkingBlock } from "@/components/transcript/thinking-block";
import { useTranscriptScroll } from "@/components/transcript/use-transcript-scroll";
import {
  codeRunOutcome,
  codeRunReducer,
  codeTurnOutcome,
  formatClock,
  formatTokenCount,
  formatTurnDuration,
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
import { codeToolStub } from "./code-tool-stub";
import { cycleCardExpansion, partialPreviewTail, type CardExpansion } from "./card-controls";
import { deriveEditPreview } from "./code-edit-preview";
import { ToolCallPreview } from "./tool-preview";
import { ComposerSuggest } from "./composer-suggest";
import type { CodeCommand } from "./composer-commands";
import { parseVibeDirective } from "./composer-commands";
import { useComposerAutocomplete } from "./use-composer-autocomplete";
import { VibeOnboarding } from "./vibe-onboarding";
import { VibeWorkerHud, VibeWorkerLiveCard, type VibeWorkerInfo } from "./vibe-console";
import { overlayOwnsEscape } from "@/lib/esc";
import { formatRunAge, runOutcome, type RunSummary } from "./run-history";
import { useTheme } from "@/hooks/use-theme";
import { ompSkinVars } from "./omp-skin";
import { OmpMark, SendHorizontal, Square } from "./omp-icons";
import "./omp-shell.css";

/** One git checkpoint on kawai's chain (`code_git_checkpoints`). */
type CodeCheckpoint = { id: string; label: string; createdAtMs: number };

/** omp `lib/format.ts` — home-relative, middle-elided path: "~/…/src/coding". */
function shortenPath(p: string): string {
  if (p.length === 0) return "";
  let out = p.replace(/^\/(?:Users|home)\/[^/]+(?=\/|$)/, "~");
  const segs = out.split("/");
  if (segs.length > 4) out = `${segs[0]}/…/${segs.slice(-2).join("/")}`;
  return out;
}

/** omp `lib/format.ts::fmtPercent` — "73%", clamped 0–100. */
function fmtPercent(p: number): string {
  return `${Math.round(Math.min(100, Math.max(0, p)))}%`;
}

/** omp Composer textarea metrics: line-height 20px + 8px vertical padding
 *  × 2 (kept in sync with omp-shell.css). */
const LINE_PX = 20;
const PAD_Y = 16;
const MAX_ROWS = 8;

function autosize(el: HTMLTextAreaElement | null): void {
  if (!el) return;
  el.style.height = "0px";
  const max = MAX_ROWS * LINE_PX + PAD_Y;
  el.style.height = `${Math.max(LINE_PX + PAD_Y, Math.min(el.scrollHeight, max))}px`;
  el.style.overflowY = el.scrollHeight > max ? "auto" : "hidden";
}

/**
 * The Coding mode's center pane — pick ONE project folder, then run the
 * `builtin.coder` open agent loop (`code_run`): model round → tool call(s) →
 * results fed back → repeat, until the model answers in prose or a limit
 * stops it. Streamed prose lands live (`textDelta`, tool-call markup filtered
 * backend-side); each tool result folds into the transcript as a card through
 * `renderStepReport` — the same view registry the Workbench rail uses.
 *
 * The transcript PERSISTS per workspace (`code_runs` table, keyed by a run id
 * the page supplies to continue): completed turns reload on open
 * (`code_get_latest_run`) and every settled turn appends to them, so a
 * follow-up prompt starts from what the earlier turns did. A user-stopped
 * run is not persisted — it stays on screen until the next submit.
 *
 * Write tools run autonomously (no confirmation gate: leave a prompt, come
 * back to finished work) — the changed-file rail below each turn is the
 * review surface, and every row carries an Undo action (`code_revert`
 * restores the run's pre-image or deletes a created file). One run is in
 * flight per page; Enter while it runs queues the draft (omp's pending
 * dock slot) and the next run auto-starts on settle — a user stop parks
 * the queue and leaves the stopped run live.
 */

interface WorkspaceInfo {
  path: string;
  label: string;
}

interface WorkspaceList {
  active: WorkspaceInfo | null;
  recent: Array<WorkspaceInfo & { lastUsedAt: number }>;
}

/** Running → stopping: one in-flight run per page. */
/** One queued follow-up: the draft plus its own id (React key + remove target). */
type QueuedGoal = { id: string; goal: string };

/** A persisted turn plus its page-local id (React key + undo target). */
type TurnEntry = CodeRunTurn & { id: string };

const withId = (turn: CodeRunTurn): TurnEntry => ({ ...turn, id: crypto.randomUUID() });
type RunPhase = "idle" | "running" | "stopping";

export function CodingPage({ active }: { active: boolean }) {
  const { t } = useI18n();
  // The omp skin follows the app's resolved light/dark mode (the token map
  // rides inline on the page root, so the rest of the app keeps the user's
  // palette).
  const { resolvedTheme } = useTheme();

  // ── workspace ────────────────────────────────────────────────────────────
  const [workspace, setWorkspace] = useState<WorkspaceList | null>(null);
  const [workspaceError, setWorkspaceError] = useState<string | null>(null);
  const [workspaceBusy, setWorkspaceBusy] = useState(false);
  const [manualPath, setManualPath] = useState("");
  /** omp's workspace affordance moved into a header popover (sh-ws-menu). */
  const [wsMenuOpen, setWsMenuOpen] = useState(false);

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

  // omp popover behavior: a pointer outside the switcher/menu closes it.
  useEffect(() => {
    if (!wsMenuOpen) return;
    const close = (e: PointerEvent) => {
      if (e.target instanceof Element && !e.target.closest(".sh-ws-menu, .sh-ws-btn")) setWsMenuOpen(false);
    };
    document.addEventListener("pointerdown", close);
    return () => document.removeEventListener("pointerdown", close);
  }, [wsMenuOpen]);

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
  /** Journaled idle recap of the current run's newest turn (omp's recap row). */
  const [recap, setRecap] = useState<string | null>(null);
  // Device preferences for the idle recap (on/off + quiet window).
  const { settings, update } = useCodingSettings();
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [input, setInput] = useState("");
  /** omp's global tool-card expansion cycle (`ctrl+o` / toolbar button).
   *  `null` = each card's own default (failed open, settled collapsed). */
  const [cardsExpanded, setCardsExpanded] = useState<CardExpansion>(null);
  const cycleCards = useCallback(() => setCardsExpanded((cur) => cycleCardExpansion(cur)), []);
  /** omp's `/vibe` mode: a read-only director over persistent workers. */
  const [vibe, setVibe] = useState(false);
  // Session browser (omp's resume picker): the workspace's past runs, one
  // loaded into the transcript read-only while selected. A submit returns
  // to the live view.
  const [history, setHistory] = useState<RunSummary[]>([]);
  const [historyOpen, setHistoryOpen] = useState(false);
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
  // ── queued follow-ups (omp's pendingMessages dock slot) ─────────────────
  // The composer stays live while a run is in flight: Enter queues the
  // draft, and the next run starts the moment the current one settles —
  // except after a user Stop, which parks the queue until the next submit.
  const [queue, setQueue] = useState<QueuedGoal[]>([]);
  const queueRef = useRef<QueuedGoal[]>([]);
  const advanceRef = useRef(true);
  const [elapsedMs, setElapsedMs] = useState(0);
  const startedAtRef = useRef(0);

  const enqueue = useCallback((goal: string) => {
    queueRef.current = [...queueRef.current, { goal, id: crypto.randomUUID() }];
    setQueue(queueRef.current);
  }, []);

  const removeQueued = useCallback((id: string) => {
    queueRef.current = queueRef.current.filter((q) => q.id !== id);
    setQueue(queueRef.current);
  }, []);

  // Live elapsed clock for the working row; resets on each launch.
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

  // ── git checkpoints (durable per-turn rollback) ────────────────────────
  // The loop records a checkpoint on kawai's own ref after every settled
  // turn that changed files; this strip lists them and restores. Quietly
  // absent when the workspace is not a git repo (or git is not installed).
  const [checkpoints, setCheckpoints] = useState<CodeCheckpoint[]>([]);
  const [restoring, setRestoring] = useState<string | null>(null);
  const [armedRestore, setArmedRestore] = useState<string | null>(null);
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

  // ── Vibe worker HUD (omp's SubagentHud roster) ─────────────────────────
  // The live roster for the ACTIVE workspace, read through `vibe_status`. It
  // persists across runs AND app restarts (the backend hydrates it from
  // `code_vibe_workers`), so the dock shows the worker count even between
  // director turns. Polled only while a run is in flight.
  const [roster, setRoster] = useState<VibeWorkerInfo[]>([]);
  // omp's dock HUD is pinned — the roster strip starts open; users collapse it.
  const [rosterOpen, setRosterOpen] = useState(true);

  const refreshRoster = useCallback(async () => {
    if (!workspacePath) {
      setRoster([]);
      return;
    }
    try {
      const status = await call<{ workers: VibeWorkerInfo[] }>("vibe_status");
      setRoster(status.workers ?? []);
    } catch {
      // Best-effort: the HUD keeps whatever it last had.
    }
  }, [workspacePath]);

  // Re-read on workspace switch, mode toggle and every phase transition (so a
  // freshly spawned/steered worker appears the moment a run settles).
  useEffect(() => {
    if (!active) return;
    // `phase`/`vibe` are the re-run triggers, not read here.
    void phase;
    void vibe;
    void refreshRoster();
  }, [active, phase, vibe, refreshRoster]);

  // While a run is in flight, poll so a worker mid-loop shows as `running`.
  useEffect(() => {
    if (phase === "idle" || !vibe) return;
    const timer = setInterval(() => void refreshRoster(), 2500);
    return () => clearInterval(timer);
  }, [phase, vibe, refreshRoster]);

  const openHistory = useCallback(() => {
    if (phaseRef.current !== "idle") return;
    setHistoryOpen((v) => !v);
  }, []);

  // The list fetches on open (and on a workspace switch while open) — the
  // browser browses the ACTIVE workspace only, matching run continuation.
  // `workspacePath` is the trigger (referenced so the deps lint accepts it).
  useEffect(() => {
    if (!historyOpen) return;
    void workspacePath;
    let cancelled = false;
    void call<RunSummary[]>("code_list_runs", {})
      .then((rows) => {
        if (!cancelled) setHistory(rows);
      })
      .catch(() => {
        if (!cancelled) setHistory([]);
      });
    return () => {
      cancelled = true;
    };
  }, [historyOpen, workspacePath]);

  /** Load one past run into the transcript (read-only review; live view
   *  returns via the banner or the next submit). */
  const viewRun = useCallback((s: RunSummary) => {
    if (phaseRef.current !== "idle") return;
    setHistoryOpen(false);
    void call<CodeRunSnapshot | null>("code_get_run", { runId: s.runId })
      .then((snap) => {
        if (!snap) return;
        setViewing({ goal: s.goal, runId: s.runId });
        setViewTurns(snap.turns.map(withId));
      })
      .catch(() => {
        // A missing/stale row just leaves the live view in place.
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
        setTurns(snap.turns.map(withId));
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

  // omp key parity, scoped to this pane: `ctrl+o` cycles tool-card expansion
  // and `Escape` interrupts an in-flight run instead of leaving Coding mode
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
        runIdRef.current = snap?.runId ?? null;
        setTurns(snap?.turns.map(withId) ?? []);
        setRecap(snap?.recap ?? null);
        setCurrentGoal(null);
        setOutcome(null);
        setViewing(null);
        setViewTurns([]);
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

  // Idle recap (omp's idle-maintenance): once the page has been quiet for a
  // stretch after a settled turn, ask the backend for a terse recap of where
  // the session stands. It is journaled per (run, turn count) backend-side,
  // so a reload restores it without a model call; new activity resets the
  // timer and drops the stale row.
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

  // Whole-workspace rollback to a checkpoint. The backend snapshots the
  // state being discarded first (a safety point on the same chain), so this
  // is itself undoable — one deliberate confirm step (arm, then fire).
  const restoreCheckpoint = useCallback(
    async (id: string) => {
      if (phaseRef.current !== "idle" || restoring) return;
      setRestoring(id);
      setRestoreError(null);
      setArmedRestore(null);
      try {
        await call("code_git_restore", { id });
        // The workspace rolled back wholesale — every rail row describes a
        // change that no longer exists.
        runRef.current = { ...runRef.current, changedFiles: [] };
        setRun(runRef.current);
        setTurns((prev) => prev.map((entry) => ({ ...entry, changedFiles: [] })));
        await refreshCheckpoints();
      } catch (err) {
        setRestoreError(errText(err));
      } finally {
        setRestoring(null);
      }
    },
    [restoring, refreshCheckpoints],
  );

  // ── slash commands + local notes (omp's /commands and dock reports) ─────
  // The composer's `/` opens these at message start; each runs against ops
  // the page already has and lands its result as a marker row at the
  // transcript's end. Notes are page-local chatter — a workspace switch
  // clears them.
  const [notes, setNotes] = useState<Array<{ id: string; node: ReactNode }>>([]);
  const pushNote = useCallback((node: ReactNode) => {
    setNotes((prev) => [...prev.slice(-3), { id: crypto.randomUUID(), node }]);
  }, []);

  useEffect(() => {
    // Referenced so the exhaustive-deps lint accepts the trigger-only dep:
    // a workspace switch invalidates page-local notes (they reference the
    // old workspace's ops).
    void workspacePath;
    setNotes([]);
  }, [workspacePath]);
  /** omp's resume: arm the composer to CONTINUE the viewed run — the next
   *  submit reuses its run id, so the backend replays its turns as
   *  PREVIOUS TURNS context. Purely frontend: `code_run` already takes a
   *  run id and the refresh-adopt gate compares against the turn count we
   *  arm here. */
  const continueRun = useCallback(() => {
    if (viewing == null || phaseRef.current !== "idle") return;
    runIdRef.current = viewing.runId;
    turnsBeforeRunRef.current = viewTurns.length;
    exitView();
    pushNote(<span className="tr-recap">{t("coding.noteContinuing", { goal: viewing.goal })}</span>);
  }, [exitView, pushNote, t, viewTurns.length, viewing]);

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
            toggleVibe();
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
    [forceRecap, makeCheckpoint, showDiff, showHelp, t, toggleVibe, undoLastTurn],
  );

  const textareaRef = useRef<HTMLTextAreaElement | null>(null);
  const ac = useComposerAutocomplete({
    commands,
    enabled: hasWorkspace,
    setValue: setInput,
    textareaRef,
    value: input,
  });

  // omp Composer: grow the textarea with its content (capped at MAX_ROWS) —
  // the height depends on the controlled value through the DOM ref, which
  // the dependency analyzer cannot see.
  // biome-ignore lint/correctness/useExhaustiveDependencies: ref-measured autosize
  useLayoutEffect(() => {
    autosize(textareaRef.current);
  }, [input]);

  // omp's IME composition guard: the deferred reset bridges WebKit, where the
  // confirming Enter keydown lands after `compositionend` (kawai's desktop
  // shell is a WebKit view).
  const composingRef = useRef(false);
  const onCompositionStart = useCallback(() => {
    composingRef.current = true;
  }, []);
  const onCompositionEnd = useCallback(() => {
    setTimeout(() => {
      composingRef.current = false;
    }, 0);
  }, []);

  // ── transcript rows (omp transcript model) ──────────────────────────────
  // Every surface folds into ordered rows — persisted turns first (oldest
  // history), then the live run. TranscriptList owns tail-follow + windowing;
  // row kinds carry the omp layout (user raised card, plain prose, tool
  // cards, marker chips). Tool ENTRY objects are memoized so the memo'd
  // CodeToolCard re-renders only the row that actually changed.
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
    // The streaming call preview (omp parity): a completed fence parsed
    // while the model was still typing — the pending edit, before dispatch.
    // Cleared by the real toolCall, so the running card takes over 1:1.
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
    shownTurns,
    viewing,
    recap,
    run.answer,
    preview,
    run.changedFiles,
    run.compactions,
    run.streamText,
    run.summary,
    run.thinking,
    run.tools,
    run.vibeProgress,
    t,
    undoFile,
    undoing,
  ]);

  const scroll = useTranscriptScroll({
    // Streamed prose grows mid-row — the row count alone would miss it.
    followKey: busy ? run.streamText.length : 0,
    totalCount: rows.length,
  });
  // omp's activity row: only when nothing else on screen shows life.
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

  /** Launch one run for `goal` — the shared body of a composer submit and a
   *  queued follow-up auto-start. `modeOverride` lets the `/vibe <directive>`
   *  one-shot arm the mode in the same tick it launches (the `vibe` state
   *  write has not landed in this closure yet). */
  const startRun = useCallback(
    (goal: string, modeOverride?: "vibe") => {
      if (!hasWorkspace || phaseRef.current !== "idle") return;
      setOutcome(null);
      setRecap(null);
      setUndoError(null);
      stoppingRef.current = false;
      advanceRef.current = true;
      turnsBeforeRunRef.current = turns.length;
      runSeqRef.current += 1;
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
        { goal, mode: modeOverride ?? (vibe ? "vibe" : undefined), streamId, runId: runIdRef.current ?? undefined },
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
    [applyRun, finishRun, hasWorkspace, scroll.jumpToTail, setPhaseSync, turns.length, vibe],
  );

  /** omp's one-shot entry: `/vibe <directive>` arms the mode AND submits the
   *  directive as the first one — no separate toggle + send. The queued path
   *  replays through `startRun` reading the (already true) `vibe` state. */
  const runVibeDirective = useCallback(
    (directive: string) => {
      setInput("");
      setViewing(null);
      setViewTurns([]);
      setVibe(true);
      if (phaseRef.current !== "idle") {
        enqueue(directive);
        return;
      }
      startRun(directive, "vibe");
    },
    [enqueue, startRun],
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
    setViewing(null);
    setViewTurns([]);
    // omp keeps the composer live while the agent works: Enter queues the
    // draft; the queue replays when this run settles.
    if (phaseRef.current !== "idle") {
      enqueue(goal);
      return;
    }
    startRun(goal);
  }, [enqueue, hasWorkspace, input, runVibeDirective, startRun, toggleVibe]);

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
    startRun(next.goal);
  }, [hasWorkspace, phase, queueLength, startRun]);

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
            <CheckpointsStrip
              armed={armedRestore}
              checkpoints={checkpoints}
              error={restoreError}
              onArm={(id) => setArmedRestore((cur) => (cur === id ? null : id))}
              onRestore={(id) => void restoreCheckpoint(id)}
              restoring={restoring}
            />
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
                              onClick={() => viewRun(s)}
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
                </div>
              )}
              {/* Vibe onboarding banner — first time per workspace */}
              <VibeOnboarding workspacePath={workspacePath} />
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
                    onKeyDown={onComposerKeyDown}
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
    </div>
  );
}

/** Per-turn stats footer row (`14.9s · 71K tok this turn`), omp's footer
 *  line; hidden when neither duration nor usage is known. */
function statsRow(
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

/** Stop/marker row: a status chip, optionally with the failure message. */
function stopRow(id: string, tone: "err" | "warn", label: string, message?: string): TranscriptRow {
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

/** Assistant prose with the report affordance every generated answer carries. */
function AnswerWithReport({ text }: { text: string }) {
  return (
    <>
      {text}
      <ReportAiButton excerpt={text} />
    </>
  );
}

/** One tool round on the omp-borrowed card chrome: derived summary +
 *  elapsed chip in the header, raw fence args and the registry report
 *  (`renderStepReport`) in the body. Settled cards collapse to head +
 *  result stub — the omp presenter model (head = call summary, stub =
 *  envelope headline fact) — and only failures open by default. Memoized
 *  on the entry identity: a streaming token re-render skips every settled
 *  card in the window. */
const CodeToolCard = memo(function CodeToolCard({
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
       * preview — write-ish tools show their args-derived diff until the
       * result replaces it with the real report. */}
      {pendingPreview != null ? (
        <ToolCallPreview args={entry.args} previewLabel={previewLabel} tool={entry.tool} />
      ) : entry.output ? (
        renderStepReport(entry.tool, entry.output)
      ) : null}
      {entry.output ? <ReportAiButton excerpt={entry.output} /> : null}
    </ToolCard>
  );
});

/** Short local time for a checkpoint row. */
function fmtCheckpointTime(ms: number): string {
  const date = new Date(ms);
  return Number.isNaN(date.getTime()) ? "" : date.toLocaleString(undefined, { dateStyle: "short", timeStyle: "short" });
}

/** The git checkpoint strip: the durable per-turn rollback points the loop
 *  records on kawai's own ref after every settled run. Empty (and hidden)
 *  outside a git repo — the feature is quietly absent, not an error. */
function CheckpointsStrip({
  checkpoints,
  onRestore,
  restoring,
  armed,
  onArm,
  error,
}: {
  checkpoints: CodeCheckpoint[];
  onRestore: (id: string) => void;
  restoring: string | null;
  armed: string | null;
  onArm: (id: string) => void;
  error: string | null;
}) {
  const { t } = useI18n();
  if (checkpoints.length === 0 && !error) return null;
  return (
    <div className="bg-card mx-auto w-full max-w-3xl rounded-lg border px-3 py-2">
      <p className="text-muted-foreground text-[11px] font-medium uppercase tracking-wide">{t("coding.checkpoints")}</p>
      {error && (
        <p className="text-destructive mt-1 text-xs" role="alert">
          {t("coding.restoreFailed")}: {error}
        </p>
      )}
      <ul className="mt-1 space-y-0.5">
        {checkpoints.map((cp) => (
          <li key={cp.id} className="flex items-center justify-between gap-2">
            <span className="min-w-0 flex-1 truncate text-xs" title={cp.label}>
              <span className="text-foreground">{cp.label}</span>
              <span className="text-muted-foreground ml-2 font-mono text-[10px]">
                {fmtCheckpointTime(cp.createdAtMs)}
              </span>
            </span>
            <Button
              variant="ghost"
              size="sm"
              className="h-6 shrink-0 px-2 text-[11px]"
              disabled={restoring !== null}
              onClick={() => (armed === cp.id ? onRestore(cp.id) : onArm(cp.id))}
            >
              {restoring === cp.id ? (
                <Icon name="loader-circle" className="size-3 animate-spin" />
              ) : armed === cp.id ? (
                t("coding.restoreConfirm")
              ) : (
                t("coding.restore")
              )}
            </Button>
          </li>
        ))}
      </ul>
    </div>
  );
}

/** The changed-file review rail, shared by the live run and persisted turns.
 *  Enhanced: collapsible (5 default), preview button, armed Undo. */
function ChangedFilesRail({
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
      <div className="border border-border rounded-lg bg-card p-3 space-y-2">
        {/* Header */}
        <div className="flex items-center justify-between">
          <h4 className="text-sm font-semibold text-foreground">
            {t("coding.changedFiles")} ({files.length})
          </h4>
          {hasMore && (
            <Button
              variant="ghost"
              size="sm"
              onClick={() => setExpanded(!expanded)}
              className="text-xs text-muted-foreground hover:text-foreground h-6 px-2"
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
              <div key={file.path} className="flex items-center gap-2 px-2 py-1.5 hover:bg-muted/50 rounded group">
                <Icon
                  name={file.created ? "file-plus" : "file-text"}
                  className={cn("size-4 shrink-0", file.created ? "text-success" : "text-warning")}
                />
                <div className="flex-1 min-w-0">
                  <div className="flex items-baseline gap-1.5">
                    <span className="text-foreground font-medium text-sm truncate">{fileName}</span>
                    <span className="text-muted-foreground text-xs">
                      ({file.created ? t("coding.created") : t("coding.modified")})
                    </span>
                  </div>
                  {dirPath && <div className="text-muted-foreground text-xs font-mono truncate">{dirPath}</div>}
                </div>
                <Button
                  variant="ghost"
                  size="sm"
                  className="shrink-0 opacity-0 group-hover:opacity-100 transition-opacity h-7 px-2 text-xs"
                  onClick={() => void loadPreview(file.path)}
                >
                  <Icon name="file" className="size-3.5 mr-1" />
                  {t("coding.preview")}
                </Button>
                {onUndo && (
                  <Button
                    variant="ghost"
                    size="sm"
                    className="shrink-0 h-7 px-2 text-xs"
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
        <DialogContent className="max-w-4xl max-h-[80vh]">
          <DialogHeader>
            <DialogTitle className="font-mono text-sm truncate">{previewFile}</DialogTitle>
          </DialogHeader>
          {previewLoading && (
            <div className="flex items-center justify-center py-12">
              <Icon name="loader-circle" className="size-6 animate-spin text-muted-foreground" />
            </div>
          )}
          {previewError && <div className="text-destructive text-sm py-4">{previewError}</div>}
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
