import { useCallback, useEffect, useRef, useState } from "react";
import { toast } from "sonner";

import {
  errText,
  call,
  callWithEvents,
  listPendingApprovals,
  type ChatMessage,
  type ChatSession,
  type KnowledgeFileInfo,
  type PendingApproval,
  type TopupBalance,
} from "@/lib/api";
import { isTabularExt } from "@/lib/extensions";
import { useSupervisorPlan } from "@/features/chat/hooks/use-supervisor-plan";
import type {
  ScreenerStructureFilter,
  SupervisorArtifact,
  SupervisorEvent,
  SupervisorStep,
} from "@/features/chat/hooks/use-supervisor-plan";
import { emitOpenTopup } from "@/features/topup/open-topup";
import {
  peekFreshTokenBalance,
  peekPersistedTokenBalance,
  publishTokenBalance,
  refreshTokenBalance,
} from "@/features/topup/use-token-balance";
import { hydrateStep, planRecordInterrupted, type PersistedPlanRecord } from "@/features/chat/hooks/supervisor-types";
import { getLocale, translate } from "@/lib/i18n";

// ── Derived view models ─────────────────────────────────────────────────────

// ── Follow-up composer ──────────────────────────────────────────────────────

/** Static quick-action chips shown above the composer once a run finished
 *  with a deliverable. Hardcoded by design (deterministic, zero latency,
 *  zero failure mode) — dynamic chips (Fase 3) swap in over them when the
 *  suggest_followups op answers. Clicking a chip seeds the composer with
 *  the prefix; the user completes the sentence. */
export interface FollowUpChip {
  icon: string;
  label: string;
  prefix: string;
}
export const FOLLOW_UP_CHIPS: FollowUpChip[] = [
  {
    icon: "✨",
    label: translate(getLocale(), "workbench.followUp.chips.enhance"),
    prefix: "Enhance the previous deliverable: ",
  },
  {
    icon: "➕",
    label: translate(getLocale(), "workbench.followUp.chips.expand"),
    prefix: "Expand the previous deliverable with more depth and examples: ",
  },
  {
    icon: "🎯",
    label: translate(getLocale(), "workbench.followUp.chips.moreActionable"),
    prefix: "Rewrite the previous deliverable to be more concrete and actionable: ",
  },
  {
    icon: "✂️",
    label: translate(getLocale(), "workbench.followUp.chips.shorter"),
    prefix: "Condense the previous deliverable, keep the key findings: ",
  },
  {
    icon: "✍️",
    label: translate(getLocale(), "workbench.followUp.chips.changeTone"),
    prefix: "Rewrite the previous deliverable in a different tone: ",
  },
  {
    icon: "🌐",
    label: translate(getLocale(), "workbench.followUp.chips.translate"),
    prefix: "Translate the previous deliverable to: ",
  },
];

/** The excerpt is LLM-generated content quoted verbatim into the planner's
 *  goal — a deliverable containing the block's own tags could spoof the
 *  boundary. Strip them before wrapping (decision #11). Matches every spoof
 *  shape, not just the exact tags: whitespace/case variants
 *  (`< previous-deliverable>`, `</PREVIOUS-DELIVERABLE >`), attribute-carrying
 *  openers, and a half-open tag the source itself ends with (the `$` arm).
 *  When `maxChars` is given the strip runs before AND after the cap — a slice
 *  must never ship unstripped output. */
const DELIVERABLE_TAG_RE = /<\s*\/?\s*previous-deliverable\b[^>]*(>|$)/gi;

export function sanitizeDeliverableExcerpt(excerpt: string, maxChars?: number): string {
  const stripped = excerpt.replace(DELIVERABLE_TAG_RE, "");
  const capped = maxChars == null ? stripped : stripped.slice(0, maxChars);
  return capped.replace(DELIVERABLE_TAG_RE, "");
}

const QUOTE_EXCERPT_MAX_CHARS = 800;

/** Build the goal string sent to `plan_task`: the self-describing quote
 *  block plus the user's verbatim goal. The clean goal NEVER enters here —
 *  callers keep it separate for userGoal/title/plan record (decision #10).
 *  `indirect` marks a quote whose target is NOT the immediately preceding
 *  run (explicit "build on this" pick) so the planner never mistakes it for
 *  the latest deliverable. */
export function buildQuotedGoal(opts: {
  goal: string;
  excerpt: string;
  planKey: string;
  sessionId: number;
  indirect?: boolean;
}): string {
  const excerpt = sanitizeDeliverableExcerpt(opts.excerpt, QUOTE_EXCERPT_MAX_CHARS);
  const chain = opts.indirect ? ' chain="indirect"' : "";
  return `<previous-deliverable planKey="${opts.planKey}" session="${opts.sessionId}" chars="${excerpt.length}"${chain}>\n${excerpt}\n</previous-deliverable>\n\n<user-goal>\n${opts.goal}\n</user-goal>`;
}

/** One past/current run in the desk's history list (in-memory for S1; S2
 *  persists runs to the office store for cross-restart history). */
export interface WorkbenchRun {
  id: string;
  goal: string;
  status: "running" | "completed" | "failed";
  startedAt: number;
  finishedAt?: number;
  /** Synthesized deliverable (terminal) — full text lives in the viewer. */
  outputPreview?: string;
  /** Full deliverable text (in-memory only) — backs the run journal sections
   *  (A2); full step reports still live in supervisor_step_results. */
  outputFull?: string;
  /** Plan-level failure — WHY the run failed (terminal `planFailed` events
   *  and restored failed/interrupted records). Rendered on the canvas and
   *  the history rows; `outputPreview` alone truncates to 200 chars. */
  error?: string;
  stepsDone?: number;
  stepsTotal?: number;
  /** True when THIS run was submitted with a quote of the previous run's
   *  deliverable — drives the journal's `↳ builds on` marker. */
  quoted?: boolean;
  /** Plan key — lets the journal read this run's full step reports from
   *  supervisor_step_results even after the supervisor moved on. */
  planKey?: string | null;
  /** Source video of a YouTube Video Analysis run — the canvas embeds the player
   *  from it. Copied from supervisor state at terminal, restored from the
   *  persisted plan record on reopen. */
  videoId?: string | null;
  /** Lightweight step snapshot captured at terminal state — backs the
   *  journal's step timeline. Full bodies stay in supervisor_step_results.
   *  `output` is set only on restored runs (from the persisted plan record's
   *  ≤2000-char embeds) — live runs fetch full bodies via planKey instead. */
  steps?: {
    stepId: string;
    tool: string;
    task: string;
    agent?: string;
    state: SupervisorStep["state"];
    dependsOn: string[];
    inputs?: { arg: string; fromStep: string; output: string }[];
    output?: string;
    /** Per-step artifacts + failure message — restored on reopen so the
     *  journal matches what the live rail held. */
    artifacts?: SupervisorArtifact[];
    error?: string;
  }[];
}

export interface TimelineRow {
  id: string;
  kind: "tool" | "step" | "failed" | "planner";
  /** Wall-clock label (mm:ss since plan start). */
  at: string;
  agent: string;
  detail: string;
}

/** Agent display name: the planner's authored `agent` name when present,
 *  else the human task, de-gritted. Falls back to the tool name; never shows
 *  raw step ids like "s2" as the primary label. */
export function agentName(step: SupervisorStep): string {
  return (step.agent || step.task || step.tool || step.stepId).trim();
}

/** The virtual post-plan synthesis step is rendered as a dedicated rail row,
 *  not a phase member (it runs after ALL phases). The step arrives with
 *  tool = the chosen writer ("deliverable_writer" or "deck_writer"), keyed
 *  by the reserved step id `__deliverable` — match on that id so the deck
 *  writer variant is excluded from phases too (it has no dependencies and
 *  would otherwise land in phase 1). */
export const DELIVERABLE_STEP_ID = "__deliverable";
export const DELIVERABLE_TOOL = "deliverable_writer";
export function isDeliverableStep(s: SupervisorStep): boolean {
  return s.stepId === DELIVERABLE_STEP_ID || s.tool === DELIVERABLE_TOOL;
}

/** One run at a time — the same gate every submit path enforces. A second
 *  submit that slips through would append a phantom "running" record that
 *  never starts and never errors. Throws so the caller's remaining steps
 *  (and its follow-up/quote arming) stay untouched for the retry.
 *
 *  `planning` is a status of its own: `plan_task` leaves `status` at its idle
 *  value and only sets `planning`, so a status-only guard let a submit during
 *  the planning round through (the same trap `selectSession` guards against).
 *  The launch that follows is then a silent no-op — `streamCtrl` is already
 *  set — leaving an orphan run record and user message behind. */
function ensureIdleRun(
  supervisor: { status: string; planning: unknown },
  setSessionError: (msg: string) => void,
): void {
  if (supervisor.planning != null || ["running", "stopping", "awaitingConfirmation"].includes(supervisor.status)) {
    const msg = "A run is already in progress — stop it or wait for it to finish before submitting.";
    setSessionError(msg);
    throw new Error(msg);
  }
}

/** The fixed pipelines' shared launch tail: append the run record, fire the
 *  caller's navigation hook (opts.onStart), persist the user goal into the
 *  session transcript, hand off to the supervisor stream, then re-read the
 *  balance — the debit already happened inside preflightRun. */
function launchFixedRun(
  beginRun: (goal: string, quoted: boolean) => void,
  goal: string,
  sid: number,
  launch: (sid: number) => void,
  opts?: { onStart?: () => void },
): void {
  beginRun(goal, false);
  opts?.onStart?.();
  void call("append_chat_message", { sessionId: sid, role: "user", content: goal }).catch(() => {});
  launch(sid);
  void refreshTokenBalance();
}

/** Waves (dispatch order from `dependsOn`) — same derivation the plan card
 *  uses, kept local so the workbench owns its view model. The deliverable
 *  step is excluded (it has no dependencies and would otherwise land in
 *  phase 1). */
export function computePhases(steps: SupervisorStep[]): SupervisorStep[][] {
  const planSteps = steps.filter((s) => !isDeliverableStep(s));
  const waveOf = new Map<string, number>();
  const byId = new Map(planSteps.map((s) => [s.stepId, s]));
  const depth = (s: SupervisorStep): number => {
    const cached = waveOf.get(s.stepId);
    if (cached != null) return cached;
    const deps = (s.dependsOn ?? []).map((d) => byId.get(d)).filter((dep): dep is SupervisorStep => dep != null);
    const w = deps.length === 0 ? 1 : Math.max(...deps.map(depth)) + 1;
    waveOf.set(s.stepId, w);
    return w;
  };
  const waves = new Map<number, SupervisorStep[]>();
  for (const s of planSteps) {
    const w = depth(s);
    const bucket = waves.get(w) ?? [];
    bucket.push(s);
    waves.set(w, bucket);
  }
  const sortedWaves = [...waves.keys()].sort((a, b) => a - b);
  return sortedWaves.map((w) => waves.get(w) ?? []);
}

// ── Hook ────────────────────────────────────────────────────────────────────

/** The workbench controller `useWorkbench()` returns. Named here (the owning
 *  module) so consumers import the contract instead of inlining `ReturnType`. */
export type WorkbenchController = ReturnType<typeof useWorkbench>;

export function useWorkbench() {
  const [runs, setRuns] = useState<WorkbenchRun[]>([]);
  const [sessionId, setSessionId] = useState<number | null>(null);
  const [sessionError, setSessionError] = useState<string | null>(null);
  // Last goal submitted through the composer — feeds ArrowUp recall in both
  // composer mounts (the draft itself clears on submit).
  const [lastUserText, setLastUserText] = useState<string | null>(null);
  // Follow-up intent (Fase 2): explicit UI state, never regex. True only via
  // chip click or the "include quote" suggestion; reset after every submit.
  const [followUp, setFollowUp] = useState(false);
  // Explicit quote target ("build on this"): when set, the follow-up quote
  // is sourced from THIS run instead of the live supervisor state — the
  // follow-up may reference any past run, not just the latest. Cleared at
  // submit (pinned before the planner starts) and on terminal/session reset.
  const [quoteTarget, setQuoteTarget] = useState<WorkbenchRun | null>(null);
  // True when the current/last run was submitted with a quote — drives the
  // previous-run rail (Fase 4). Ephemeral like everything here.
  const [quotedLastRun, setQuotedLastRun] = useState(false);
  // Dynamic chips (Fase 3): empty = show the static ones. Best-effort swap
  // after `finished`; failures keep the static chips silently.
  const [dynamicChips, setDynamicChips] = useState<string[]>([]);

  // ── Attached knowledge files (composer chips) ────────────────────────────
  // Files the user imported through the composer's attachment menu ride the
  // run as session_files: they show as chips above the composer with a
  // spinner while background RAG indexing runs, and `run()` associates their
  // ids with the (lazy) session before the planner starts. State is local +
  // hydrated from knowledge_list so reopening a session restores its files.
  const [attachedFiles, setAttachedFiles] = useState<KnowledgeFileInfo[]>([]);
  const attachedRef = useRef<KnowledgeFileInfo[]>([]);
  useEffect(() => {
    attachedRef.current = attachedFiles;
  }, [attachedFiles]);

  /** Re-read index status for the attached ids from the library (RAG
   *  indexing moves indexing → ready/failed in the background). */
  const refreshAttachedStatuses = useCallback(async () => {
    if (attachedRef.current.length === 0) return;
    try {
      const all = await call<KnowledgeFileInfo[]>("knowledge_list");
      setAttachedFiles((prev) =>
        prev.flatMap((f) => {
          const fresh = all.find((x) => x.id === f.id);
          if (fresh) return [fresh];
          // Gone from the library (deleted elsewhere): a still-indexing chip
          // must NOT keep its stale status — `anyIndexing` would stay true and
          // the poll below would re-read the whole library every 2.5s forever.
          return f.status === "indexing" ? [] : [f];
        }),
      );
    } catch {
      // keep local state — the poll retries while anything is indexing
    }
  }, []);

  /** Attach imported files (office_import_file results) to the upcoming run.
   *  Non-tabular files were just handed to background RAG indexing by the
   *  import flow — seeded as `indexing` (unless the caller supplied a real
   *  status) until the first status refresh. */
  const attachFiles = useCallback(
    (files: (Pick<KnowledgeFileInfo, "id" | "originalName" | "ext"> & Partial<KnowledgeFileInfo>)[]) => {
      if (files.length === 0) return;
      setAttachedFiles((prev) => {
        const byId = new Map(prev.map((f) => [f.id, f]));
        for (const nf of files) {
          if (byId.has(nf.id)) continue;
          byId.set(nf.id, {
            id: nf.id,
            originalName: nf.originalName,
            ext: nf.ext,
            bytes: nf.bytes ?? 0,
            createdAt: nf.createdAt ?? Math.floor(Date.now() / 1000),
            status: nf.status ?? (isTabularExt(nf.ext) ? "ready" : "indexing"),
            chunks: nf.chunks ?? 0,
            error: nf.error ?? null,
            inSession: nf.inSession ?? false,
            raw: nf.raw ?? null,
          });
        }
        return [...byId.values()];
      });
      void refreshAttachedStatuses();
    },
    [refreshAttachedStatuses],
  );

  // Track session id for removeAttachedFile best-effort cleanup (see below).
  const sessionIdRef = useRef<number | null>(null);

  /** Detach: drop the chip locally and (when a session exists) remove the
   *  server-side association. Best-effort — the chip never blocks on it. */
  const removeAttachedFile = useCallback((file: KnowledgeFileInfo) => {
    setAttachedFiles((prev) => prev.filter((f) => f.id !== file.id));
    const sid = sessionIdRef.current;
    if (sid != null) {
      void call("knowledge_forget", { sessionId: sid, fileIds: [file.id] }).catch(() => {});
    }
  }, []);

  // Hydrate on session change: chips for a reopened session come from the
  // server's session_files. MERGE (never replace) — imports made before the
  // lazy session existed are pending attach and must survive this effect.
  useEffect(() => {
    sessionIdRef.current = sessionId;
    if (sessionId == null) return;
    let cancelled = false;
    void call<KnowledgeFileInfo[]>("knowledge_list", { sessionId })
      .then((files) => {
        if (cancelled) return;
        setAttachedFiles((prev) => {
          const byId = new Map(prev.map((f) => [f.id, f]));
          for (const f of files) if (f.inSession && !byId.has(f.id)) byId.set(f.id, f);
          return [...byId.values()];
        });
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [sessionId]);

  // Poll while anything is indexing — chips flip to their final state.
  const anyIndexing = attachedFiles.some((f) => f.status === "indexing");
  useEffect(() => {
    if (!anyIndexing) return;
    const t = setInterval(() => void refreshAttachedStatuses(), 2500);
    return () => clearInterval(t);
  }, [anyIndexing, refreshAttachedStatuses]);

  // Deck artifact of the current/last run — set DIRECTLY from the
  // planCompleted callback (the same handler whose output text provably
  // renders) and from the restored persisted record, NOT through the
  // reducer — the deck hero must not depend on any other state chain.
  const [deck, setDeck] = useState<{
    handle: string;
    filename?: string;
    label?: string;
  } | null>(null);
  const pickDeck = useCallback((artifacts?: { kind: string; handle?: string; filename?: string; label?: string }[]) => {
    const first = artifacts?.find(
      (a) => a.kind === "file" && a.handle != null && (a.filename ?? "").toLowerCase().endsWith(".html"),
    );
    if (first == null || first.handle == null) {
      setDeck(null);
      return;
    }
    setDeck({ handle: first.handle, filename: first.filename, label: first.label });
  }, []);

  /** Close the CURRENT journal row on a terminal signal that arrives WITHOUT
   *  a `planFailed` event — a user Stop (stream end after `stoppingRef`), a
   *  transport error, or a Discard at the review gate (see `onPlanEnded`).
   *  Guarded on `last.status === "running"` so exactly the just-appended row
   *  flips, exactly once. The signal itself is the proof this run terminated
   *  — never a `supervisor.status` read, which still shows the PREVIOUS
   *  run's "completed" while the new run is planning (the run record appends
   *  at submit, before `planAndRun` seeds anything). */
  const failLastRun = useCallback((error: string) => {
    setRuns((prev) =>
      prev.map((r, i) =>
        i === prev.length - 1 && r.status === "running"
          ? { ...r, status: "failed", finishedAt: Date.now(), outputPreview: error.slice(0, 200), error }
          : r,
      ),
    );
  }, []);

  const supervisor = useSupervisorPlan({
    onPlanCompleted: (goal, output, artifacts) => {
      pickDeck(artifacts);
      setRuns((prev) =>
        prev.map((r, i) =>
          i === prev.length - 1 && r.status === "running"
            ? {
                ...r,
                status: "completed",
                finishedAt: Date.now(),
                outputPreview: output?.slice(0, 200) ?? r.outputPreview,
                outputFull: output ?? r.outputFull,
              }
            : r,
        ),
      );
      void goal;
    },
    onPlanFailed: (goal, error) => {
      failLastRun(error);
      void goal;
    },
    // Stop / transport end / Discard: terminal without a planFailed event.
    onPlanEnded: failLastRun,
  });
  // Session reopen: rehydrate EVERY persisted plan record (goal, steps,
  // deliverable, deck artifacts) so the deliverable viewer — including the
  // deck hero — works without re-running, and a multi-run session shows ALL
  // its runs in the journal (oldest → newest). The supervisor state + deck
  // come from the NEWEST record. In-memory runs stay untouched when a live
  // run owns the canvas. Revision snapshots ("superseded by revision #n")
  // are excluded — they belong to a run that also has its own final record.
  const restoredSessionRef = useRef<number | null>(null);
  useEffect(() => {
    if (sessionId == null || restoredSessionRef.current === sessionId) return;
    restoredSessionRef.current = sessionId;
    let cancelled = false;
    void (async () => {
      try {
        const rows = await call<ChatMessage[]>("list_chat_messages", {
          sessionId,
          archived: false,
        });
        if (cancelled) return;
        const found: { rowId: number; createdAt: number; record: PersistedPlanRecord }[] = [];
        for (const row of rows) {
          if (row.role !== "assistant" || !row.content.startsWith("{")) continue;
          try {
            const record = JSON.parse(row.content) as PersistedPlanRecord;
            if (record.type !== "supervisor-plan" || !Array.isArray(record.steps)) continue;
            if (typeof record.error === "string" && record.error.startsWith("superseded by revision")) continue;
            found.push({ rowId: row.id, createdAt: row.createdAt ?? Math.floor(Date.now() / 1000), record });
          } catch {
            // not a plan record — skip
          }
        }
        if (found.length === 0) return;
        const newest = found[found.length - 1];
        // A run parked at a confirmation gate survives the restart as a
        // pending-approval row. Restore it INTO the supervisor state so the
        // reopen offers the decision instead of only an interrupted run —
        // and the card answers it through the resume op, because the gate's
        // sender died with the process. A parked row is always the session's
        // newest run: any later fresh run supersedes (clears) it server-side.
        let parked: PendingApproval | undefined;
        try {
          const approvals = await listPendingApprovals(sessionId);
          if (cancelled) return;
          parked = approvals[0];
        } catch (err) {
          console.error("[workbench] pending approvals restore:", errText(err));
        }
        supervisor.restorePersisted(newest.record, sessionId, parked);
        pickDeck(newest.record.artifacts);
        // The canvas only mounts the deliverable viewer when runs is
        // non-empty — seed one completed run per record so a reopened
        // session shows its full journal (incl. the deck hero of the last).
        // Steps come straight from the record (id/tool/task/state/dependsOn
        // + ≤2000-char output embeds); task/dependsOn/planKey are absent on
        // records written before those fields existed — they fall back to
        // tool/[]/null respectively. A restored planKey lets "see report"
        // fetch the FULL step body from supervisor_step_results.
        const runSteps = (f: (typeof found)[number]) => f.record.steps?.map(hydrateStep) ?? [];
        // A partial record with every step completed is a FINISHED run whose
        // terminal write was lost — restore it completed, not failed
        // (planRecordInterrupted carries the evidence rule).
        const interrupted = (f: (typeof found)[number]) => planRecordInterrupted(f.record.steps, f.record.partial);
        setRuns((prev) =>
          prev.length > 0
            ? prev // a live run owns the canvas — never clobber it
            : found.map((f) => ({
                id: `restored-${f.rowId}`,
                goal: f.record.goal ?? "(restored run)",
                status: f.record.error || interrupted(f) ? ("failed" as const) : ("completed" as const),
                // The record's write time — when the run actually terminated
                // (the DB row's created_at), not the moment of restoration.
                startedAt: f.createdAt * 1000,
                finishedAt: f.createdAt * 1000,
                outputPreview: (f.record.output ?? "").slice(0, 500),
                outputFull: f.record.output ?? undefined,
                // A failed plan record carries the terminal error; an
                // interrupted one never reached a terminal event.
                error: f.record.error ?? (interrupted(f) ? "Run interrupted before completion." : undefined),
                planKey: f.record.planKey ?? null,
                videoId: f.record.videoId ?? null,
                steps: runSteps(f),
                stepsDone: f.record.steps?.filter((s) => s.state === "completed").length ?? 0,
                stepsTotal: f.record.steps?.length ?? 0,
              })),
        );
        // A record whose terminal write was lost carries `output: null` even
        // though the run FINISHED (planRecordInterrupted reconciled its
        // status above) — so the restored deliverable canvas would show
        // nothing while the step reports and the screener/audit offers (which
        // read supervisor_step_results directly) render fine. Heal it: fetch
        // the deliverable writer's full body for the run's planKey and fill
        // outputFull, so the summary, Copy, and Export all come back.
        for (const f of found) {
          const finished = !interrupted(f) && !(f.record.error ?? "");
          const hasBody = !!(f.record.output ?? "").trim();
          const deliverableDone = (f.record.steps ?? []).some(
            (s) => s.id === "__deliverable" && s.state === "completed",
          );
          if (!finished || hasBody || !deliverableDone || f.record.planKey == null) continue;
          const planKey: string = f.record.planKey;
          void (async () => {
            try {
              const body = await call<string>("supervisor_step_output", {
                sessionId,
                planKey,
                stepId: "__deliverable",
              });
              if (!body?.trim()) return;
              setRuns((prev) =>
                prev.map((r) =>
                  r.id === `restored-${f.rowId}` && !r.outputFull
                    ? { ...r, outputFull: body, outputPreview: body.slice(0, 500) }
                    : r,
                ),
              );
            } catch (err) {
              console.error("[workbench] deliverable body restore:", errText(err));
            }
          })();
        }
      } catch (err) {
        console.error("[workbench] plan restore:", errText(err));
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [sessionId, supervisor.restorePersisted, pickDeck]);

  // Composer is unlocked only when no run is active (config-first, locked
  // during a run) — see PLAN-workbench.md. `planning` counts: `plan_task`
  // leaves `status` idle, so a status-only check left the composer unlocked
  // over a live planning round (same trap as `ensureIdleRun`).
  const composing =
    supervisor.planning == null &&
    !["running", "stopping", "awaitingConfirmation", "reviewing"].includes(supervisor.status);

  /** A deliverable is quotable when the last run finished complete with a
   *  deliverable, its full output, and the planKey lookup key for agents to
   *  read the full body via session_step_results. */
  const canFollowUp =
    supervisor.status === "completed" &&
    supervisor.finalOutput != null &&
    supervisor.finalOutput.trim() !== "" &&
    supervisor.planKey != null &&
    sessionId != null;

  // Fase 3: statis-first swap. When a deliverable becomes quotable, spawn
  // the suggest_followups one-shot in the background; on success swap the
  // chips, on any failure the static chips stay. A new run clears them.
  useEffect(() => {
    const output = supervisor.finalOutput;
    if (
      supervisor.status !== "completed" ||
      output == null ||
      output.trim() === "" ||
      supervisor.planKey == null ||
      sessionId == null
    ) {
      setDynamicChips([]);
      return;
    }
    let cancelled = false;
    void call<string[]>("suggest_followups", {
      excerpt: output.slice(0, 2000),
      sessionId,
    })
      .then((chips) => {
        if (cancelled || !Array.isArray(chips)) return;
        const clean = chips.filter((c) => typeof c === "string" && c.trim() !== "").slice(0, 4);
        if (clean.length > 0) setDynamicChips(clean);
      })
      .catch(() => {}); // static chips remain — no error surface (decision #2)
    return () => {
      cancelled = true;
    };
  }, [supervisor.status, supervisor.finalOutput, supervisor.planKey, sessionId]);

  // Journal capture: when the current/last run reaches a terminal state,
  // snapshot its steps + planKey into the run record — the supervisor state
  // itself is single-run and gets wiped by the next planAndRun.
  const terminal = supervisor.status === "completed" || supervisor.status === "failed";
  useEffect(() => {
    if (!terminal) return;
    setRuns((prev) => {
      if (prev.length === 0) return prev;
      const last = prev[prev.length - 1];
      if (last.planKey === supervisor.planKey && last.steps != null) return prev;
      return prev.map((r, i) =>
        i === prev.length - 1
          ? {
              ...r,
              planKey: supervisor.planKey,
              videoId: supervisor.videoId,
              steps: supervisor.steps.map((s) => ({
                stepId: s.stepId,
                tool: s.tool,
                task: s.task,
                agent: s.agent,
                state: s.state,
                dependsOn: s.dependsOn,
                inputs: s.inputs,
                artifacts: s.artifacts,
                error: s.error,
              })),
            }
          : r,
      );
    });
  }, [terminal, supervisor.planKey, supervisor.steps, supervisor.videoId]);

  /** Shared submit pre-flight for every workbench run: clears the previous
   *  gate failure, then the Fase 0a balance gate — ONE
   *  balance read per submit attempt. FAIL-CLOSED: zero tokens AND an
   *  unreadable balance both block the run — an error means the worker cannot
   *  bill it, so it must not silently proceed. It sits before every run-state
   *  mutation so a blocked submit leaves the composer/badges untouched, and
   *  it THROWS: the composer keeps its draft (PromptInput clears only on
   *  resolution) and the page never leaves the landing; `setSessionError`
   *  carries the reason under the composer. The authoritative gate is the
   *  same read inside `supervisor::plan_task`; this one is UX only. Then the
   *  lazy session create (sessions are created on the first run; workbench
   *  runs live in their own session so chat history stays chat). Returns the
   *  session id. */
  const preflightRun = useCallback(
    async (sessionTitle: string, failPrefix: string): Promise<number> => {
      // A fresh attempt clears the previous gate failure.
      setSessionError(null);

      // Fast path: the rail chip / Top Up page already holds a fresh balance —
      // skip the 337ms gate read entirely. Cold cache falls through to the
      // read (fail-closed); the server-side gate in `plan_task` stays the
      // enforcement either way. When the READ fails (offline), the last
      // persisted snapshot keeps the submit alive — the server gate applies
      // the same snapshot + ledger grace and still rejects if the credit is
      // exhausted, so this can only defer a rejection, never bypass one.
      const cached = peekFreshTokenBalance();
      let tokens: number;
      let readFromWorker = true;
      if (cached != null) {
        tokens = cached;
        // A cache-served value may be an offline-republished snapshot or an
        // optimistic estimate — it is not a worker read; never re-persist it.
        readFromWorker = false;
      } else {
        try {
          ({ tokens } = await call<TopupBalance>("topup_balance"));
        } catch (err) {
          const offline = peekPersistedTokenBalance();
          if (offline != null) {
            // Re-publish for the chip WITHOUT persisting — the snapshot's
            // `at` is the last real worker read and its freshness must not
            // reset on every offline submit.
            tokens = offline.tokens;
            readFromWorker = false;
            toast(translate(getLocale(), "topup.toasts.offlineCached"));
          } else {
            const msg = translate(getLocale(), "topup.toasts.unreadable", { error: errText(err) });
            toast(msg);
            throw new Error(msg);
          }
        }
      }
      // The gate's read doubles as the shared chip's freshest PRE-debit
      // value — it lands before `plan_task` debits, so the run below
      // re-reads once it resolves.
      publishTokenBalance(tokens, readFromWorker);
      if (tokens <= 0) {
        const msg = translate(getLocale(), "topup.toasts.exhausted");
        toast(msg);
        emitOpenTopup();
        throw new Error(msg);
      }
      let sid = sessionId;
      if (sid == null) {
        try {
          const s = await call<ChatSession>("create_chat_session", { title: sessionTitle });
          sid = s.id;
          setSessionId(s.id);
        } catch (err) {
          const msg = `${failPrefix} — ${errText(err)}`;
          setSessionError(msg);
          throw new Error(msg);
        }
      }
      return sid;
    },
    [sessionId],
  );

  /** All gates passed — consume the follow-up/quote arming, clear the deck
   *  (a new run gets its own), and append the run record. Called AFTER every
   *  gate so a blocked submit leaves the arming intact for the retry. */
  const beginRun = useCallback((goal: string, quoted: boolean) => {
    setFollowUp(false);
    setQuoteTarget(null);
    setQuotedLastRun(quoted);
    setDeck(null); // a new run — its own deck (if any) replaces the hero
    setRuns((prev) => [
      ...prev,
      {
        id: `${Date.now()}`,
        goal,
        status: "running",
        startedAt: Date.now(),
        quoted,
      },
    ]);
  }, []);

  const run = useCallback(
    async (
      goal: string,
      fileIds?: string[],
      opts?: {
        quote?: boolean;
        /** Invoked the moment the run REALLY starts — every gate passed, the
         *  run record is about to append. The page moves off the landing HERE,
         *  never at submit time: a blocked submit leaves the user (and their
         *  draft) exactly where they were. */
        onStart?: () => void;
      },
    ) => {
      const trimmed = goal.trim();
      if (!trimmed) return;
      // One run at a time: the composer stays EDITABLE while a run executes
      // (drafting), but a submit during run/stopping/confirmation rejects
      // with the reason — the draft survives for the retry (PromptInput
      // clears only on resolution).
      ensureIdleRun(supervisor, setSessionError);
      setLastUserText(trimmed);
      // Pin the explicit target BEFORE any await — the planner must quote
      // exactly what the user armed, not whatever completes later.
      const target = quoteTarget;
      const targetUsable =
        target != null && target.status === "completed" && target.outputFull != null && target.planKey != null;
      const quote = opts?.quote === true || targetUsable;
      // Balance gate + lazy session — the shared fail-closed pre-flight.
      const sid = await preflightRun(`Desk: ${trimmed.slice(0, 72)}`, "Couldn't start the run");
      // Knowledge files attached via the composer's @ menu AND files
      // imported through the composer (auto-attach chips) scope this run's
      // knowledge_search to the desk session (same contract as chat).
      // Awaited so the session_files rows are committed before the planner
      // starts — otherwise the first steps' knowledge_search can miss the
      // files that were just mentioned. Failure blocks the run: a goal that
      // depends on attached files must not silently run without them.
      const attachIds = [...new Set([...attachedFiles.map((f) => f.id), ...(fileIds ?? [])])];
      if (attachIds.length) {
        try {
          await call("knowledge_add_to_session", { sessionId: sid, fileIds: attachIds });
        } catch (err) {
          const msg = `Couldn't attach the mentioned files to the run — ${errText(err)}`;
          setSessionError(msg);
          throw new Error(msg);
        }
      }
      // All gates passed — consume the follow-up/quote arming + append the
      // run record here, AFTER the gates, so a blocked submit leaves them
      // intact for the retry. All referenced files consumed — the composer
      // shows a clean slate.
      beginRun(trimmed, quote);
      setAttachedFiles([]);
      // The run is really starting — the page's navigation (landing → run
      // view) rides this callback, batched with the setRuns above.
      opts?.onStart?.();
      // Quoted vs clean (decision #10): the planner receives the quote block
      // + goal; userGoal, the runs list, and all persisted records keep the
      // clean verbatim form. Quote source: the pinned quoteTarget when armed
      // (explicit "build on this" — any past run with a deliverable), else
      // the live supervisor state (immediate predecessor) — the full
      // deliverable, uncapped (STEP_EVENT_OUTPUT_MAX_CHARS only bounds
      // per-step events, not planCompleted.final_output).
      const quoteable = quote && sid != null && (targetUsable || (canFollowUp && supervisor.planKey != null));
      const lastCompletedId = [...runs].reverse().find((r) => r.status === "completed")?.id;
      const indirect = targetUsable && target.id !== lastCompletedId;
      const quotedGoal = !quoteable
        ? trimmed
        : targetUsable
          ? buildQuotedGoal({
              goal: trimmed,
              excerpt: target.outputFull ?? "",
              planKey: target.planKey ?? "",
              sessionId: sid ?? 0,
              indirect,
            })
          : buildQuotedGoal({
              goal: trimmed,
              excerpt: supervisor.finalOutput ?? "",
              planKey: supervisor.planKey ?? "",
              sessionId: sid ?? 0,
            });
      try {
        await supervisor.planAndRun(quotedGoal, sid, "auto", trimmed);
      } finally {
        // The Fase 0b usage debit lands INSIDE `plan_task` (before
        // planAndRun resolves) — re-read so the rail chip shows the
        // POST-debit balance even when the run throws after the debit.
        void refreshTokenBalance();
      }
    },
    [attachedFiles, supervisor, canFollowUp, quoteTarget, runs, preflightRun, beginRun],
  );

  /** Stock Research: run the FIXED stock-research
   *  pipeline for one ticker. Same client mechanics as `run()` — balance
   *  gate (fail-closed), lazy session — but no planner, no review gate, no
   *  quote: the desk builds its own plan server-side and streams the same
   *  SupervisorEvent lifecycle, so rail/canvas/reports render it unchanged. */
  const runDesk = useCallback(
    async (
      ticker: string,
      tradeDate?: string,
      analysts?: string[],
      domain?: "stock" | "crypto" | "commodity" | "forex",
      opts?: {
        /** Same contract as `run()`'s — fires once every gate passed, right
         *  before the run record appends; the page navigates from here. */
        onStart?: () => void;
      },
    ) => {
      ensureIdleRun(supervisor, setSessionError);
      const sym = ticker.trim().toUpperCase();
      if (!sym) return;
      const assetClass = domain ?? "stock";
      // Balance gate + lazy session — the shared fail-closed pre-flight.
      const sid = await preflightRun(
        `${assetClass === "crypto" ? "Crypto" : assetClass === "commodity" ? "Commodity" : assetClass === "forex" ? "Forex" : "Stock"} Research: ${sym}${tradeDate ? ` · ${tradeDate}` : ""}`.slice(
          0,
          80,
        ),
        "Couldn't start the analysis",
      );
      // All gates passed — consume the follow-up/quote arming after them so
      // a blocked submit leaves both intact for the retry.
      const goal = `Analyze ${sym}${tradeDate ? ` as of ${tradeDate}` : ""} — full ${assetClass === "crypto" ? "crypto" : assetClass === "commodity" ? "commodity" : assetClass === "forex" ? "forex" : "stock"}-research pipeline`;
      launchFixedRun(
        beginRun,
        goal,
        sid,
        (s) => supervisor.runDesk({ ticker: sym, tradeDate, analysts, domain: assetClass }, s),
        opts,
      );
    },
    [supervisor, preflightRun, beginRun],
  );

  /** YouTube Video Analysis: one link in, the FIXED
   *  pipeline out. Same client mechanics as `runDesk` — balance gate
   *  (fail-closed), lazy session — but no planner, no review gate: the
   *  backend fetches the transcript and builds the plan, then streams the
   *  same SupervisorEvent lifecycle, so rail/canvas/reports render it
   *  unchanged. */
  const runYoutube = useCallback(
    async (
      url: string,
      opts?: {
        /** Same contract as `run()`'s — fires once every gate passed, right
         *  before the run record appends; the page navigates from here. */
        onStart?: () => void;
      },
    ) => {
      ensureIdleRun(supervisor, setSessionError);
      const link = url.trim();
      if (!link) return;
      // Balance gate + lazy session — the shared fail-closed pre-flight.
      const sid = await preflightRun(`YouTube: ${link}`.slice(0, 80), "Couldn't start the analysis");
      // All gates passed — consume the follow-up/quote arming after them so
      // a blocked submit leaves both intact for the retry.
      const goal = `YouTube video analysis — ${link}`.slice(0, 140);
      launchFixedRun(beginRun, goal, sid, (s) => supervisor.runYoutube({ url: link }, s), opts);
    },
    [supervisor, preflightRun, beginRun],
  );

  /** Futures Risk Audit: the FIXED audit pipeline over the user's open
   * Binance futures positions. Same client mechanics as `runYoutube` — balance
   * gate (fail-closed), lazy session, no planner, no review gate: the backend
   * builds the plan and streams the same SupervisorEvent lifecycle, so
   * rail/canvas/reports render it unchanged. */
  const runBinanceAudit = useCallback(
    async (
      interval: string,
      risk: string,
      limit: number,
      market: string,
      opts?: {
        /** Same contract as `run()`'s — fires once every gate passed, right
         * before the run record appends; the page navigates from here. */
        onStart?: () => void;
      },
    ) => {
      ensureIdleRun(supervisor, setSessionError);
      // Balance gate + lazy session — the shared fail-closed pre-flight.
      const sid = await preflightRun(
        `Futures risk audit — ${interval}/${risk}`.slice(0, 80),
        "Couldn't start the audit",
      );
      // All gates passed — consume the follow-up/quote arming after them so
      // a blocked submit leaves both intact for the retry.
      const scope = market === "all" ? "" : ` — ${market.toUpperCase()} only`;
      const goal =
        limit >= 500
          ? `Futures risk audit — ${interval} candles, ${risk} stops, the whole book${scope}`.slice(0, 140)
          : `Futures risk audit — ${interval} candles, ${risk} stops, top ${limit} positions${scope}`.slice(0, 140);
      launchFixedRun(
        beginRun,
        goal,
        sid,
        (s) => supervisor.runBinanceAudit({ interval, risk, limit, market }, s),
        opts,
      );
    },
    [supervisor, preflightRun, beginRun],
  );

  /** Futures Risk Audit (MEXC): the SAME fixed audit pipeline over the user's
   * open MEXC futures positions. MEXC has a single USDT-margined family, so
   * there is no `market` scope to pass — and the run's goal names the venue,
   * so a reopened session never confuses it with a Binance audit. */
  const runMexcAudit = useCallback(
    async (
      interval: string,
      risk: string,
      limit: number,
      opts?: {
        onStart?: () => void;
      },
    ) => {
      ensureIdleRun(supervisor, setSessionError);
      const sid = await preflightRun(
        `Futures risk audit (MEXC) — ${interval}/${risk}`.slice(0, 80),
        "Couldn't start the audit",
      );
      const goal =
        limit >= 500
          ? `Futures risk audit (MEXC) — ${interval} candles, ${risk} stops, the whole book`.slice(0, 140)
          : `Futures risk audit (MEXC) — ${interval} candles, ${risk} stops, top ${limit} positions`.slice(0, 140);
      launchFixedRun(beginRun, goal, sid, (s) => supervisor.runMexcAudit({ interval, risk, limit }, s), opts);
    },
    [supervisor, preflightRun, beginRun],
  );

  /** Trading Performance: run the FIXED performance pipeline — sync Binance
   *  futures fills into the ledger, then read the books back for a period
   *  (win rate, per-pair PnL, fees, integrity gate). Same client mechanics as
   *  `runBinanceAudit` — balance gate (fail-closed), lazy session, no planner,
   *  no string routing: the backend builds the plan deterministically and
   *  streams the same SupervisorEvent lifecycle, so rail/canvas render it
   *  unchanged. The write step still gates on user confirmation. */
  const runTradingPerformance = useCallback(
    async (
      period: string,
      opts?: {
        /** Venue to review — omitted means EVERY exchange's fills. */
        venue?: "binance" | "mexc";
        /** Same contract as `run()`'s — fires once every gate passed, right
         * before the run record appends; the page navigates from here. */
        onStart?: () => void;
      },
    ) => {
      ensureIdleRun(supervisor, setSessionError);
      // Named in the session title and the goal line, so a MEXC-only review
      // is never confused with an all-venue one after the run.
      const label = opts?.venue ? ` — ${opts.venue}` : "";
      const sid = await preflightRun(
        `Trading performance — ${period}${label}`.slice(0, 80),
        "Couldn't start the performance review",
      );
      const goal = `Trading performance review — ${period}${label}`.slice(0, 140);
      launchFixedRun(
        beginRun,
        goal,
        sid,
        (s) => supervisor.runTradingPerformance({ period, venue: opts?.venue }, s),
        opts,
      );
    },
    [supervisor, preflightRun, beginRun],
  );

  /** Monthly Close: the FIXED accounting close over one period — collect the
   *  period's transactions, four statements, integrity gate, GSTR-1 export.
   *  Same client mechanics; the export sits behind the gate. */
  const runMonthlyClose = useCallback(
    async (
      period: string,
      opts?: {
        onStart?: () => void;
      },
    ) => {
      ensureIdleRun(supervisor, setSessionError);
      const sid = await preflightRun(`Monthly close — ${period}`.slice(0, 80), "Couldn't start the monthly close");
      const goal = `Monthly close — ${period}`.slice(0, 140);
      launchFixedRun(beginRun, goal, sid, (s) => supervisor.runMonthlyClose({ period }, s), opts);
    },
    [supervisor, preflightRun, beginRun],
  );

  /** Crypto Screener: the FIXED multi-screen pipeline over Binance public
   * market data — one parallel scan per selected screen, then the deliverable
   * writer. Same client mechanics as `runBinanceAudit` — balance gate
   * (fail-closed), lazy session, no planner, no review gate: the backend
   * builds the plan and streams the same SupervisorEvent lifecycle, so
   * rail/canvas/reports render it unchanged. Keyless endpoints, so unlike
   * the audit there is no credential pre-check. */
  const runScreener = useCallback(
    async (
      screens: string[],
      universe: string,
      interval: string,
      venue: string,
      topN: number,
      scanSize: number | undefined,
      structure: ScreenerStructureFilter | undefined,
      opts?: {
        /** Same contract as `run()`'s — fires once every gate passed, right
         * before the run record appends; the page navigates from here. */
        onStart?: () => void;
      },
    ) => {
      // One run at a time — ensureIdleRun. A second submit that slips
      // through would be dropped silently by runCryptoScreener (streamCtrl
      // already busy): a phantom run that never starts and never errors.
      ensureIdleRun(supervisor, setSessionError);
      // Balance gate + lazy session — the shared fail-closed pre-flight.
      const sid = await preflightRun(
        `Crypto screener — ${universe}/${interval}`.slice(0, 80),
        "Couldn't start the screener",
      );
      // All gates passed — consume the follow-up/quote arming after them so
      // a blocked submit leaves both intact for the retry.
      // Structure narrowing belongs in the run record: a 3-hit list and a
      // 30-hit list are the same market only if the filter is stated.
      const narrowing = structure
        ? [
            structure.side,
            structure.maxDistancePct != null ? `≤${structure.maxDistancePct}%` : null,
            structure.minTouches != null ? `≥${structure.minTouches} touches` : null,
          ]
            .filter(Boolean)
            .join(" ")
        : "";
      const goal =
        `Crypto screener — ${venue === "mexc" ? "MEXC" : "Binance"} ${universe} ${interval} candles: ${screens.join(", ")}${
          narrowing ? ` · structure: ${narrowing}` : ""
        }`.slice(0, 140);
      launchFixedRun(
        beginRun,
        goal,
        sid,
        (s) => supervisor.runCryptoScreener({ screens, universe, interval, venue, topN, scanSize, structure }, s),
        opts,
      );
    },
    [supervisor, preflightRun, beginRun],
  );

  /** Security Audit: the FIXED pipeline over one target — passive recon,
   *  then one auto-approved active scan per selected category
   *  (sequential). Same client mechanics as the screener (balance gate,
   *  lazy session, no planner round); scans run straight through — the
   *  tool gate is off server-side (`requires_confirmation = false`). */
  const runSecurityAudit = useCallback(
    async (
      target: string,
      categories: string[] | undefined,
      intensity: string | undefined,
      opts?: {
        onStart?: () => void;
      },
    ) => {
      const host = (() => {
        try {
          return new URL(target).host;
        } catch {
          return target;
        }
      })();
      ensureIdleRun(supervisor, setSessionError);
      const sid = await preflightRun(`Security audit — ${host}`.slice(0, 80), "Couldn't start the security audit");
      const goal = `Security audit — ${host}${categories?.length ? ` · ${categories.join(", ")}` : ""}`.slice(0, 140);
      launchFixedRun(
        beginRun,
        goal,
        sid,
        (s) => supervisor.runSecurityAudit({ target, categories, intensity }, s),
        opts,
      );
    },
    [supervisor, preflightRun, beginRun],
  );

  /** NeuroSploit Deep Audit: the confirmation-gated heavy lane. Same client
   *  mechanics as the fast security audit (balance gate, lazy session), but
   *  a single 5–45 min engagement with a token ceiling quoted up front. */
  const runDeepAudit = useCallback(
    async (target: string, budget: string | undefined, resume: boolean, opts?: { onStart?: () => void }) => {
      const host = (() => {
        try {
          return new URL(target).host;
        } catch {
          return target;
        }
      })();
      const sid = await preflightRun(`Deep audit — ${host}`.slice(0, 80), "Couldn't start the deep audit");
      const label =
        `Deep audit — ${host}${budget && budget !== "eco" ? ` · ${budget}` : ""}${resume ? " · resume" : ""}`.slice(
          0,
          140,
        );
      launchFixedRun(beginRun, label, sid, (s) => supervisor.runDeepAudit({ target, budget, resume }, s), opts);
    },
    [supervisor, preflightRun, beginRun],
  );

  /** Open a past session in the workbench: clears the in-memory runs and
   *  points sessionId at the picked session — the restore effect below then
   *  rehydrates the latest persisted plan record (runs + deliverable + deck).
   *  No-op while a run is in flight — INCLUDING the planning round: `plan_task`
   *  leaves `status` at its idle value and only sets `planning`, so guarding on
   *  status alone let a switch mid-plan file the finished run under the session
   *  the user had just left. */
  const selectSession = useCallback(
    (id: number) => {
      if (supervisor.status === "running" || supervisor.status === "stopping") return;
      if (supervisor.planning) return;
      if (sessionId === id) return;
      setRuns([]);
      setDeck(null);
      setSessionError(null);
      setFollowUp(false);
      setQuotedLastRun(false);
      setQuoteTarget(null);
      setDynamicChips([]);
      setSessionId(id);
    },
    [supervisor.status, supervisor.planning, sessionId],
  );

  /** The just-started run's goal lands in `runs` via `run()`; keep the latest
   *  running entry's step tally fresh for the history list. */
  const syncLatestRun = useCallback((steps: SupervisorStep[]) => {
    setRuns((prev) => {
      if (prev.length === 0 || prev[prev.length - 1].status !== "running") return prev;
      const last = prev[prev.length - 1];
      if (last.stepsTotal === steps.length && last.stepsDone === steps.filter((s) => s.state !== "pending").length)
        return prev;
      return prev.map((r, i) =>
        i === prev.length - 1
          ? { ...r, stepsTotal: steps.length, stepsDone: steps.filter((s) => s.state !== "pending").length }
          : r,
      );
    });
  }, []);

  /** Full body of a step's output, from the persisted supervisor_step_results
   *  (the wire preview is capped at 2000 chars). Pass `planKey` to read a
   *  PAST run's step (the journal); omit it for the current run. Pass "" for
   *  records without a planKey — the backend's session-scope fallback (newest
   *  rows for that step id, still user-scoped). Null when nothing is running
   *  yet or the fetch fails — caller keeps the preview. */
  const loadFullOutput = useCallback(
    async (stepId: string, planKey?: string): Promise<string | null> => {
      const key = planKey ?? supervisor.planKey;
      if (sessionId == null || key == null) {
        console.warn("[workbench] supervisor_step_output skipped:", { sessionId, planKey: key, stepId });
        return null;
      }
      try {
        return await call<string>("supervisor_step_output", {
          sessionId,
          planKey: key,
          stepId,
        });
      } catch (err) {
        console.error("[workbench] supervisor_step_output:", errText(err));
        return null;
      }
    },
    [sessionId, supervisor.planKey],
  );

  /** Ask a follow-up question about a specific step result.
   *  Streams a 1-step mini-plan with the explain_step_result tool; resolves
   *  with the explanation text once the stream closes, and THROWS with the
   *  failure reason (billing gate, transport, StepNotFound) — resolves null
   *  only when the stream closes without an answer.
   *  `planKeyOverride` reads a PAST run's step (its own plan key); omit it
   *  for the active run. */
  const askAboutResult = useCallback(
    async (stepId: string, question: string, planKeyOverride?: string): Promise<string | null> => {
      const planKey = planKeyOverride ?? supervisor.planKey;
      if (!planKey || sessionId == null) {
        console.warn("[workbench] askAboutResult skipped:", { planKey, sessionId });
        return null;
      }
      let answer: string | null = null;
      // Billing-gate failures ride `planFailed` as an EVENT (the execution
      // gate yields, not throws): capture and rethrow so the inline ask UI
      // renders the real reason ("Token habis", "Jatah offline habis", …)
      // instead of a generic retry line.
      let failure: string | null = null;
      try {
        await callWithEvents<void, SupervisorEvent>(
          "ask_about_step_result",
          { sessionId, planKey, stepId, question, streamId: `ask-${stepId}-${Date.now()}` },
          (event) => {
            if (event.type === "stepCompleted" && event.stepId === "explain") {
              // ≤2000-char wire preview — fallback only.
              if (answer == null) answer = event.output;
            } else if (event.type === "planCompleted") {
              // Raw-writer mini-plan: final_output is the FULL explanation.
              answer = event.finalOutput ?? answer;
            } else if (event.type === "planFailed") {
              failure = event.error;
            }
          },
        );
      } catch (err) {
        failure = errText(err);
      }
      if (failure != null) throw new Error(failure);
      return answer;
    },
    [sessionId, supervisor.planKey],
  );

  /** "Fresh session" (the ONLY reset): the next run gets a fresh session and
   *  recalls nothing from these runs. Named for what it actually does.
   *  Returns the detached session id so callers can offer a Reopen toast
   *  (nothing is deleted — the session stays in Sessions). */
  const startNewSession = useCallback((): number | null => {
    const previous = sessionIdRef.current;
    // Clear the restore guard so re-opening the PREVIOUS session later
    // rehydrates its records instead of silently skipping the fetch.
    restoredSessionRef.current = null;
    setSessionId(null);
    setSessionError(null);
    setRuns([]);
    setDeck(null);
    setFollowUp(false);
    setQuotedLastRun(false);
    setQuoteTarget(null);
    setDynamicChips([]);
    setAttachedFiles([]);
    // Reset supervisor to idle so the form is enabled for the new session
    supervisor.reset();
    return previous;
  }, [supervisor]);

  return {
    supervisor,
    runs,
    deck,
    sessionId,
    sessionError,
    /** Set the reason a submit was rejected — the page sets it BEFORE
     *  throwing, because PromptInput swallows rejections: the `role="alert"`
     *  line under the composer is the only surface that reaches. */
    setSessionError,
    lastUserText,
    composing,
    run,
    runDesk,
    runYoutube,
    runBinanceAudit,
    runMexcAudit,
    runTradingPerformance,
    runMonthlyClose,
    runScreener,
    runSecurityAudit,
    runDeepAudit,
    selectSession,
    syncLatestRun,
    loadFullOutput,
    followUp,
    setFollowUp,
    quotedLastRun,
    canFollowUp,
    dynamicChips,
    quoteTarget,
    setQuoteTarget,
    startNewSession,
    /** Ask a follow-up question about a specific step result. */
    askAboutResult,
    // ── Attached knowledge files (composer chips) ─────────────────────────
    /** Session-attached knowledge files — rendered as chips above the
     *  composer. Status is hydrated from the library list and polled while
     *  any file is indexing. */
    attachedFiles,
    /** Attach imported files to the upcoming run (optimistic — immediately
     *  shows chips, `run()` commits them to the session). */
    attachFiles,
    /** Detach: removes the chip locally and (when a session exists) drops
     *  the server-side association. */
    removeAttachedFile,
  };
}
