import { useCallback, useEffect, memo, useMemo, useRef, useState } from "react";
// Static like platform/index.ts: the module resolves everywhere, only the
// native dialog CALL is gated behind runningInTauri.
import { open } from "@tauri-apps/plugin-dialog";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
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
import { ThinkingBlock } from "@/components/transcript/thinking-block";
import { useTranscriptScroll } from "@/components/transcript/use-transcript-scroll";
import { cn } from "@/lib/utils";
import {
  codeRunOutcome,
  codeRunReducer,
  codeTurnOutcome,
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

/** One git checkpoint on kawai's chain (`code_git_checkpoints`). */
type CodeCheckpoint = { id: string; label: string; createdAtMs: number };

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
 * flight per page.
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

/** A persisted turn plus its page-local id (React key + undo target). */
type TurnEntry = CodeRunTurn & { id: string };

const withId = (turn: CodeRunTurn): TurnEntry => ({ ...turn, id: crypto.randomUUID() });
type RunPhase = "idle" | "running" | "stopping";

export function CodingPage({ active }: { active: boolean }) {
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
  const streamCtrl = useRef<StreamControl | null>(null);
  const stoppingRef = useRef(false);
  // The run id the next submit continues (null → the backend mints one).
  const runIdRef = useRef<string | null>(null);
  // Guard against a stale post-run refresh clobbering a newer submit.
  const runSeqRef = useRef(0);
  const turnsBeforeRunRef = useRef(0);
  const phaseRef = useRef<RunPhase>("idle");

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
    ctrl.cancel();
    setPhaseSync("stopping");
  }, [setPhaseSync]);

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

  // ── transcript rows (omp transcript model) ──────────────────────────────
  // Every surface folds into ordered rows — persisted turns first (oldest
  // history), then the live run. TranscriptList owns tail-follow + windowing;
  // row kinds carry the omp layout (user raised card, plain prose, tool
  // cards, marker chips). Tool ENTRY objects are memoized so the memo'd
  // CodeToolCard re-renders only the row that actually changed.
  const busy = phase !== "idle";
  const tierLabel =
    run.tier === "device" ? t("coding.tierDevice") : run.tier === "cloud" ? t("coding.tierCloud") : null;

  const persistedTools = useMemo(() => {
    const map = new Map<string, CodeToolEntry>();
    for (const turn of turns) {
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
  }, [turns]);

  const rows = useMemo<TranscriptRow[]>(() => {
    const out: TranscriptRow[] = [];
    for (const turn of turns) {
      out.push({ content: turn.goal, id: `${turn.id}:goal`, kind: "user" });
      for (let i = 0; i < turn.tools.length; i++) {
        const entry = persistedTools.get(`${turn.id}:t${i}`);
        if (entry) out.push({ content: <CodeToolCard entry={entry} />, id: entry.id, kind: "tool" });
      }
      if (turn.changedFiles.length > 0) {
        out.push({
          content: (
            <ChangedFilesRail
              files={turn.changedFiles}
              onUndo={(file) => void undoFile(file, turn.id)}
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
    for (const entry of run.tools) {
      out.push({ content: <CodeToolCard entry={entry} />, id: `live:t${entry.id}`, kind: "tool" });
    }
    if (run.streamText)
      out.push({ content: <AnswerWithReport text={run.streamText} />, id: "live:prose", kind: "assistant" });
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
    return out;
  }, [
    currentGoal,
    outcome,
    persistedTools,
    recap,
    run.answer,
    run.changedFiles,
    run.compactions,
    run.streamText,
    run.summary,
    run.thinking,
    run.tools,
    t,
    turns,
    undoFile,
    undoing,
  ]);

  const scroll = useTranscriptScroll({
    // Streamed prose grows mid-row — the row count alone would miss it.
    followKey: busy ? run.streamText.length : 0,
    totalCount: rows.length,
  });
  // omp's activity row: only when nothing else on screen shows life.
  const showShimmer = busy && !run.streamText && !run.tools.some((entry) => entry.state === "running");
  const workingLabel = [
    phase === "stopping" ? t("coding.stopped") : t("coding.running"),
    run.round > 0 && run.maxRounds != null ? t("coding.round", { index: run.round, max: run.maxRounds }) : null,
    tierLabel,
  ]
    .filter(Boolean)
    .join(" · ");

  const submit = useCallback(() => {
    const goal = input.trim();
    if (!goal || phaseRef.current !== "idle" || !hasWorkspace) return;
    setInput("");
    setOutcome(null);
    setRecap(null);
    setUndoError(null);
    stoppingRef.current = false;
    turnsBeforeRunRef.current = turns.length;
    runSeqRef.current += 1;
    setCurrentGoal(goal);
    runRef.current = initialCodeRunState();
    setRun(runRef.current);
    setPhaseSync("running");
    // A new run opens at its tail (omp re-arms on connect).
    scroll.jumpToTail();
    const streamId = crypto.randomUUID();
    streamCtrl.current = streamOperation<CodeRunEvent>(
      "code_run",
      { goal, streamId, runId: runIdRef.current ?? undefined },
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
  }, [applyRun, finishRun, hasWorkspace, input, scroll.jumpToTail, setPhaseSync, turns.length]);

  // ── render ───────────────────────────────────────────────────────────────

  const recent = workspace?.recent ?? [];

  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col">
      {/* workspace card */}
      <div className="bg-background space-y-2 border-b px-4 py-3">
        <div className="flex items-center gap-2">
          <span className="text-muted-foreground text-xs font-medium tracking-wide uppercase">
            {t("coding.workspace")}
          </span>
          <span
            className={cn("truncate font-mono text-xs", hasWorkspace ? "text-foreground" : "text-muted-foreground")}
            title={workspace?.active?.path}
          >
            {workspace?.active?.path ?? t("coding.workspaceEmpty")}
          </span>
          {desktopPicker ? (
            <Button
              className="ml-auto shrink-0"
              disabled={workspaceBusy}
              onClick={() => void pickFolder()}
              size="sm"
              variant="outline"
            >
              <Icon className="size-3.5" name="folder-open" />
              {t("coding.pickFolder")}
            </Button>
          ) : null}
        </div>
        {!desktopPicker && (
          <div className="flex items-center gap-2">
            <span className="text-muted-foreground text-xs">{t("coding.needsDesktop")}</span>
            <Input
              className="h-7 flex-1 font-mono text-xs"
              onChange={(e) => setManualPath(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") void applyWorkspace(manualPath);
              }}
              placeholder={t("coding.pathPlaceholder")}
              value={manualPath}
            />
            <Button
              disabled={workspaceBusy || !manualPath.trim()}
              onClick={() => void applyWorkspace(manualPath)}
              size="sm"
              variant="outline"
            >
              {t("coding.applyPath")}
            </Button>
          </div>
        )}
        {recent.length > 0 && (
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="text-muted-foreground text-xs">{t("coding.recent")}</span>
            {recent.slice(0, 6).map((r) => (
              <button
                className={cn(
                  "bg-muted text-muted-foreground hover:text-foreground rounded-full px-2 py-0.5 font-mono text-[0.625rem] transition-colors",
                  r.path === workspace?.active?.path && "text-foreground bg-accent",
                )}
                key={r.path}
                onClick={() => void applyWorkspace(r.path)}
                title={r.path}
                type="button"
              >
                {r.label}
              </button>
            ))}
          </div>
        )}
        {workspaceError && (
          <p className="text-destructive font-mono text-xs" role="alert">
            {t("coding.loadFailed")}: {workspaceError}
          </p>
        )}
      </div>

      {/* transcript — the omp transcript model: ordered rows, tail-follow,
          windowed mounting with a "show earlier" affordance */}
      {!hasWorkspace ? (
        <div className="min-h-0 flex-1 overflow-y-auto px-4 py-4">
          <div className="bg-card text-muted-foreground mx-auto mt-16 max-w-md space-y-2 rounded-lg border p-6 text-center text-sm">
            <Icon className="text-muted-foreground mx-auto size-8" name="folder-open" />
            <p>{t("coding.noWorkspaceHint")}</p>
          </div>
        </div>
      ) : (
        <TranscriptList
          ariaLabel={t("coding.workspace")}
          className="mx-auto min-h-0 w-full max-w-3xl flex-1"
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

      {/* composer */}
      {hasWorkspace && (
        <div className="bg-background border-t px-4 py-3">
          <div className="mx-auto mb-1.5 flex max-w-3xl items-center justify-between">
            {/* Context chip: WHERE edits will land must always be visible
                while the composer is live — misdirected edits are the worst
                failure of a coding agent. Click re-picks on desktop. */}
            <button
              className={cn(
                "hover:bg-accent flex max-w-[75%] items-center gap-1.5 rounded-md px-2 py-1 text-left",
                "text-muted-foreground hover:text-foreground text-xs transition-colors",
              )}
              onClick={() => desktopPicker && void pickFolder()}
              title={workspace?.active?.path}
              type="button"
            >
              <Icon className="size-3.5 shrink-0" name="folder" />
              <span className="truncate font-mono">{workspace?.active?.label}</span>
              {desktopPicker && <span aria-hidden="true">⌄</span>}
            </button>
            <span className="flex items-center gap-1.5">
              {busy && (
                <span className="text-muted-foreground flex items-center gap-1.5 text-xs">
                  <Icon className="size-3.5 animate-spin" name="loader-circle" />
                  {t("coding.running")}
                </span>
              )}
              <Button
                aria-expanded={settingsOpen}
                aria-label={t("coding.settings")}
                className="text-muted-foreground hover:text-foreground"
                onClick={() => setSettingsOpen((v) => !v)}
                size="sm"
                title={t("coding.settings")}
                variant="ghost"
              >
                <Icon className="size-3.5" name="settings" />
              </Button>
            </span>
          </div>
          {settingsOpen && (
            <div className="bg-card mx-auto mb-1.5 flex max-w-3xl flex-wrap items-center gap-x-4 gap-y-2 rounded-md border px-3 py-2 text-xs">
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
          <div className="mx-auto flex max-w-3xl items-end gap-2">
            <Textarea
              className="min-h-9 flex-1 resize-none"
              disabled={busy}
              onChange={(e) => setInput(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.shiftKey) {
                  e.preventDefault();
                  void submit();
                }
              }}
              placeholder={t("coding.composerPlaceholder")}
              rows={1}
              value={input}
            />
            {busy ? (
              <Button onClick={stop} size="sm" variant="outline">
                <Icon className="size-3.5" name="square" />
                {t("coding.stop")}
              </Button>
            ) : (
              <Button disabled={!input.trim()} onClick={() => void submit()} size="sm">
                <Icon className="size-3.5" name="send" />
                {t("coding.send")}
              </Button>
            )}
          </div>
        </div>
      )}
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
 *  (`renderStepReport`) in the body. A card that mounted running opens when
 *  it settles; persisted (already-settled) cards render expanded. Memoized
 *  on the entry identity: a streaming token re-render skips every settled
 *  card in the window. */
const CodeToolCard = memo(function CodeToolCard({ entry }: { entry: CodeToolEntry }) {
  return (
    <ToolCard
      argsText={entry.args}
      defaultOpen={entry.state !== "running"}
      error={entry.state === "failed"}
      hasResult={entry.state !== "running"}
      intent={entry.intent}
      meta={entry.elapsedMs != null ? <Badge>{`${entry.elapsedMs} ms`}</Badge> : undefined}
      name={entry.tool}
      running={entry.state === "running"}
    >
      {entry.output ? renderStepReport(entry.tool, entry.output) : null}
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

/** The changed-file review rail, shared by the live run and persisted turns. */
function ChangedFilesRail({
  files,
  onUndo,
  undoing,
}: {
  files: Array<ChangedFile | CodeRunChangedFile>;
  onUndo: (file: ChangedFile | CodeRunChangedFile) => void;
  undoing: string | null;
}) {
  const { t } = useI18n();
  return (
    <div className="bg-card rounded-lg border px-3 py-2">
      <p className="text-muted-foreground text-[11px] font-medium uppercase tracking-wide">
        {t("coding.changedFiles")}
      </p>
      <ul className="mt-1 space-y-0.5">
        {files.map((file) => (
          <li key={file.path} className="flex items-center justify-between gap-2">
            <span className="text-foreground font-mono text-xs break-all">
              {file.path}
              {file.created && (
                <span className="text-muted-foreground ml-1.5 font-sans text-[10px] uppercase">
                  {t("coding.createdFile")}
                </span>
              )}
            </span>
            <Button
              variant="ghost"
              size="sm"
              className="h-6 shrink-0 px-2 text-[11px]"
              disabled={undoing !== null}
              onClick={() => onUndo(file)}
            >
              {undoing === file.path ? <Icon name="loader-circle" className="size-3 animate-spin" /> : t("coding.undo")}
            </Button>
          </li>
        ))}
      </ul>
    </div>
  );
}
