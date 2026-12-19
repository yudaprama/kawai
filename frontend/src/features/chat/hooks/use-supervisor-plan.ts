import { useCallback, useEffect, useRef, useState } from "react";
import { nanoid } from "nanoid";

import { refreshTokenBalance } from "@/features/topup/use-token-balance";
import { call, callWithEvents, respondSupervisorConfirmation, type ChatMessage, type PendingApproval } from "@/lib/api";
import { getLocale } from "@/lib/i18n";
import { type StreamControl, streamOperation } from "@/lib/stream";
import type { UIMessage, UIMessagePart } from "@/lib/ai-types";
import { initialSupervisorState, parseReview, pruneReviewStep, supervisorReducer } from "./plan-reducer";
import type {
  PersistedPlanRecord,
  PersistedPlanStep,
  SupervisorEvent,
  SupervisorPlanState,
  SupervisorStep,
} from "./supervisor-types";
import { hydrateArtifacts, hydrateStep, planRecordInterrupted } from "./supervisor-types";

// Re-export types so existing import paths (`@/features/chat/hooks/use-supervisor-plan`) keep working.
export type {
  SupervisorEvent,
  SupervisorStatus,
  SupervisorArtifact,
  SupervisorStep,
  PlanReview,
  PlanReviewStep,
  PriorPlanVersion,
  SupervisorPlanState,
} from "./supervisor-types";

interface RunPlanOptions {
  plan: unknown;
  sessionId: number;
  agentId?: string;
  /** The user's verbatim goal — the deliverable writer answers this, not
   *  the planner's rewritten plan.goal. */
  userGoal?: string;
}

interface RunDeskOptions {
  ticker: string;
  tradeDate?: string;
  /** Selected analysts (market|social|news|fundamentals); empty = all 4. */
  analysts?: string[];
  /** Asset class chosen by the user via the landing template:
   *  "stock" (default) | "crypto" | "commodity" | "forex". Drives the
   *  backend's data sources and prompt variants — never guessed from the
   *  ticker. */
  domain?: "stock" | "crypto" | "commodity" | "forex";
}

interface RunYoutubeOptions {
  /** The video link — the backend extracts the id and fetches the transcript
   *  before the plan exists (a bad link rejects the op as an ordinary error). */
  url: string;
}

interface RunBinanceAuditOptions {
  /** Candle interval the stop fold runs on (default "4h"). */
  interval: string;
  /** Stop-distance preset: "tight" | "standard" | "wide". */
  risk: string;
  /** How many positions to klines-grade, largest |notional| first (1-500; the
   * form's "All" = 500 = whole book). */
  limit: number;
  /** Market scope: "all" (both futures markets, default) | "usdm" | "coinm". */
  market: string;
}

/** Structural narrowing of the hits: keep only symbols whose NEAREST pivot
 * level satisfies every condition (mirrors the tool's `structure_*` args and
 * is validated by the same resolver before a plan exists). */
export interface ScreenerStructureFilter {
  /** Which side of price the level must sit on. Omitted = overall nearest. */
  side?: "support" | "resistance";
  /** Max distance between price and that level, in percent (0, 100]. */
  maxDistancePct?: number;
  /** Minimum pivot touches that confirm the level (1-50). */
  minTouches?: number;
}

interface RunCryptoScreenerOptions {
  /** Which setups to scan for — one parallel pipeline step each (1-4; the
   * backend rejects unknown names and over-sized picks before a plan exists). */
  screens: string[];
  /** Market family: "spot" | "usdm" (default "usdm"). */
  universe: string;
  /** Candle interval the screens fold on (default "1d"). */
  interval: string;
  /** Exchange the scan reads: "binance" (default) | "mexc" (USDT-margined
   * futures only; hits open from the offer panel like Binance). */
  venue?: string;
  /** Hits returned per screen (1-25, default 10). */
  topN: number;
  /** How many top-liquidity symbols each scan covers (1-2000). Omitted =
   * the backend scans the ENTIRE filtered universe (~750 pairs). */
  scanSize?: number;
  /** Optional structure filter — omitted = every hit, structure only shown. */
  structure?: ScreenerStructureFilter;
}

interface RunDeepAuditOptions {
  /** The one origin to deep-audit — a bare domain gets https:// prepended server-side. */
  target: string;
  /** Token ceiling: eco (default) | balanced | aggressive. */
  budget?: string;
  /** Continue the previous run for this target from its snapshot. */
  resume?: boolean;
}

interface RunSecurityAuditOptions {
  /** The one target to audit — a bare domain gets https:// prepended server-side. */
  target: string;
  /** Active categories to fire, one sequential gated step each. Omitted =
   * the backend's default triad (xss, sqli, ssrf). */
  categories?: string[];
  /** Payload volume per parameter: "minimal" (default) | "standard" |
   * "extended" | "maximum". */
  intensity?: string;
}

export interface SupervisorPlanCallbacks {
  onPlanCompleted?: (
    goal: string | null,
    output: string | null,
    /** Deliverable artifacts from planCompleted — deck hero source. */
    artifacts?: { kind: string; handle?: string; filename?: string; label?: string }[],
  ) => void;
  onPlanFailed?: (goal: string | null, error: string) => void;
  /** Terminal path that arrives WITHOUT a `planFailed` event: a user Stop
   *  ends the stream silently (`onDone`/`onError` with `stoppingRef`), a
   *  transport error kills it outright, and the review gate's Discard never
   *  starts a stream at all. Subscribers must close their run record (the
   *  workbench journal) on this — nothing else ever will. `reason` is the
   *  user-facing terminal error. */
  onPlanEnded?: (reason: string) => void;
  /** Called after a title has been generated (fire-and-forget) so the UI can
   *  reload the session list. */
  onTitleGenerated?: () => void;
}

export async function createSupervisorPlan(goal: string, sessionId: number, agentId: string): Promise<unknown> {
  return call("plan_task", { goal, sessionId, agentId });
}
// NOTE: the live path (`planAndRun`) uses `callWithEvents` instead — planning
// progress rides a Channel alongside the resolved plan. `createSupervisorPlan`
// stays for callers that only want the plan.

/** Persist one message to the session's SQLite history (best-effort). */
function sanitizeForIpc(s: string | null): string | null {
  if (!s) return s;
  // eslint-disable-next-line no-control-regex
  return s
    .replace(/\p{Cc}/gu, " ")
    .replace(/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/g, "\uFFFD");
}

async function persist(sessionId: number, role: "user" | "assistant", rawContent: string): Promise<void> {
  const content = sanitizeForIpc(rawContent) ?? rawContent;
  try {
    await call("append_chat_message", { sessionId, role, content });
  } catch (err) {
    console.error("[supervisor] persist failed:", err);
  }
}

/** Structured plan record persisted as the assistant message content so a
 *  reopened session replays the plan, not just prose. Parsed by
 *  `historyToMessages` (chat-helpers). */
export interface PersistedPlan {
  type: "supervisor-plan";
  v: 1;
  goal: string | null;
  /** Each step's wire shape is the shared persisted-step contract (also what
   *  the reader hydrates back into a live SupervisorStep). */
  steps: PersistedPlanStep[];
  output: string | null;
  /** Execution-memo key — lets a restored journal fetch FULL step bodies
   *  from supervisor_step_results (not just the ≤2000-char embeds). Absent on
   *  records written before this field existed. */
  planKey?: string | null;
  /** Deliverable artifacts (deck hero, stored files) — restored on reopen. */
  artifacts?: { kind: string; handle?: string; filename?: string; label?: string }[];
  /** Present on failed-plan records — the terminal error. */
  error?: string;
  /** True while the run is in flight: the row is appended once and updated
   *  in place per step event, then replaced by the terminal record. A row
   *  that stays partial means the run never reached a terminal event (app
   *  quit / crash) — history renders it as an interrupted run. */
  partial?: boolean;
  /** Source video of a YouTube Video Analysis run — the deliverable canvas embeds
   *  the player from it after a session reopen. Absent on every other run. */
  videoId?: string | null;
}

/** The current run's execution-memo key, kept in sync from planStarted /
 *  planRevised events — module-level because persistPlanSnapshot (also
 *  module-level) embeds it in every record. One supervisor runs at a time. */
const planKeyRef: { current: string | null } = { current: null };

/** The current run's source video (`planStarted.videoId`) — module-level
 * like planKeyRef because buildPlanSnapshot embeds it in every record. */
const videoIdRef: { current: string | null } = { current: null };

/** The current run's partial-snapshot message row (appended once, updated in
 *  place per step event) and the chain serializing those writes — a row id
 *  is never raced by a later snapshot. Module-level like planKeyRef; reset
 *  to a fresh row on planStarted/planRevised (new plan → new row). */
const partialRowRef: { current: number | null } = { current: null };
const partialWriteChainRef: { current: Promise<void> } = { current: Promise.resolve() };

function buildPlanRecord(
  goal: string | null,
  steps: SupervisorStep[],
  extra: { output: string | null; artifacts?: PersistedPlan["artifacts"]; error?: string },
  partial: boolean,
): PersistedPlan {
  return {
    type: "supervisor-plan",
    v: 1,
    goal,
    planKey: planKeyRef.current,
    steps: steps.map((s) => ({
      id: s.stepId,
      tool: s.tool,
      state: s.state,
      output: s.output,
      task: s.task,
      agent: s.agent,
      dependsOn: s.dependsOn,
      inputs: s.inputs,
      artifacts: s.artifacts.length > 0 ? s.artifacts : undefined,
      error: s.error,
    })),
    output: extra.output,
    artifacts: extra.artifacts,
    error: extra.error,
    videoId: videoIdRef.current ?? undefined,
    partial: partial || undefined,
  };
}

/** Write a plan record to session history (best-effort, never throws).
 *  PARTIAL records: appended once at the first write, then updated IN PLACE
 *  per step event — an interrupted run survives as exactly one row instead
 *  of one row per write. TERMINAL records replace the run's partial row, so
 *  a completed run leaves a single history row.
 *
 *  The TERMINAL write is the one write whose loss is user-visible forever
 *  (history then renders a finished run as "interrupted" — observed
 *  2026-10-15 on both screener runs), so it retries ONCE before giving up.
 *  A partial-snapshot loss is self-healing (the next step event rewrites the
 *  row) and is not retried. A lost terminal write is ALSO healed on restore
 *  — `planRecordInterrupted` reconciles step states — but the retry keeps
 *  the stored record truthful at the source. */
function writePlanRecord(sessionId: number, record: PersistedPlan): void {
  const content = sanitizeForIpc(JSON.stringify(record)) ?? JSON.stringify(record);
  const write = (): Promise<void> => {
    if (record.partial) {
      if (partialRowRef.current == null) {
        return call<ChatMessage>("append_chat_message", {
          sessionId,
          role: "assistant",
          content,
        }).then((row) => {
          partialRowRef.current = typeof row?.id === "number" ? row.id : null;
        });
      }
      return call("update_chat_message", {
        sessionId,
        messageId: partialRowRef.current,
        content,
      }).then(() => {});
    }
    const rowId = partialRowRef.current;
    partialRowRef.current = null;
    if (rowId != null) {
      // Put the id back when the update fails: the terminal retry below calls
      // `write()` again, and a null ref made it APPEND a second row while the
      // stale partial row stayed behind (the run then renders twice — once
      // "interrupted", once complete).
      return call("update_chat_message", { sessionId, messageId: rowId, content })
        .then(() => {})
        .catch((err) => {
          if (partialRowRef.current == null) partialRowRef.current = rowId;
          throw err;
        });
    }
    return call("append_chat_message", { sessionId, role: "assistant", content }).then(() => {});
  };
  const terminal = !record.partial;
  partialWriteChainRef.current = partialWriteChainRef.current.then(write).catch(async (err) => {
    if (terminal) {
      // One retry — the row is the run's permanent history.
      try {
        await write();
        return;
      } catch (retryErr) {
        err = retryErr;
      }
    }
    console.error("[supervisor] plan record persist failed:", err);
  });
}

/** Persist the structured plan record (goal + per-step states). Embedded
 *  outputs are the wire previews (≤2000 chars each) — full results live in
 *  plan progress panel / supervisor_step_results (reachable via the record's
 *  planKey) / artifacts, not in chat history. */
function persistPlanSnapshot(
  sessionId: number,
  goal: string | null,
  steps: SupervisorStep[],
  extra: { output: string | null; artifacts?: PersistedPlan["artifacts"]; error?: string },
): void {
  writePlanRecord(sessionId, buildPlanRecord(goal, steps, extra, false));
}

/** The supervisor controller — the live plan state (steps, planning, review
 *  gate, deliverable) plus its actions (approve/reject, approvePlan/cancelPlan,
 *  stop, resume). Consumers import this name instead of deriving it from the
 *  hook signature at their call site. */
export type SupervisorController = ReturnType<typeof useSupervisorPlan>;

export function useSupervisorPlan(callbacks?: SupervisorPlanCallbacks) {
  const [state, setState] = useState<SupervisorPlanState>(() => initialSupervisorState());
  const [messages, setMessages] = useState<UIMessage[]>([]);

  const streamCtrl = useRef<StreamControl | null>(null);
  /** Monotonic stream generation. A stream that was stopped (or superseded by
   *  a reset) keeps delivering events until the backend finishes its
   *  cooperative cancel — every handler below drops anything from an older
   *  generation so a late event can never fold into the NEXT run's state. */
  const streamGenRef = useRef(0);
  const streamIdRef = useRef<string>("");
  /** The session a RESTORED plan record belongs to — set by restorePersisted,
   *  cleared by any live stream. A restored gate has no live stream to answer
   *  through, so approve/reject resumes the stored plan in this session. */
  const restoredSessionRef = useRef<number | null>(null);
  const goalRef = useRef<string | null>(null);
  /** The user's verbatim goal — captured before the planner can rewrite it;
   *  rides execute_supervisor_plan as `userGoal` for the deliverable writer. */
  const userGoalRef = useRef<string | null>(null);
  const stepsRef = useRef<SupervisorStep[]>([]);
  /** True between Stop being clicked and the terminal event arriving — the
   *  backend cancels cooperatively (active steps finish first), so the panel
   *  must say "stopping", not "failed", until the stream ends. */
  const stoppingRef = useRef(false);
  // Resume: re-execute the LAST plan verbatim. Same plan JSON → same plan key
  // → the supervisor serves already-completed steps from its persisted
  // ExecutionMemo seed and only re-runs what failed or never ran.
  const lastPlanRef = useRef<{
    plan: unknown;
    sessionId: number;
    agentId: string;
    /** The user's verbatim goal — a resume must answer the SAME words the
     *  original submit did, not the planner-rewritten `plan.goal`. */
    userGoal?: string;
  } | null>(null);

  // Unmount is a teardown, not a pause: cancel the in-flight stream so the
  // backend stops executing (and billing) steps whose events have nowhere to
  // land. The page itself stays MOUNTED across asset/media navigation (App
  // hides it instead of unmounting, so a live run keeps folding there), which
  // leaves sign-out and app teardown as the only unmounts — and both must not
  // leave a run billing in the background. Orphaning the generation also
  // makes a late event unable to fold into the next mount's state.
  useEffect(
    () => () => {
      streamGenRef.current += 1;
      streamCtrl.current?.cancel();
      streamCtrl.current = null;
    },
    [],
  );

  // Keep stepsRef in sync with state.steps for persist snapshots.
  const dispatch = useCallback((event: SupervisorEvent) => {
    setState((prev) => {
      const next = supervisorReducer(prev, event);
      stepsRef.current = next.steps;
      if (event.type === "planStarted") goalRef.current = event.goal;
      if (event.type === "planStarted") videoIdRef.current = event.videoId;
      if (event.type === "planStarted" || event.type === "planRevised") {
        planKeyRef.current = event.planKey;
        // New plan → its progress snapshot is a NEW history row.
        partialRowRef.current = null;
      }
      return next;
    });
  }, []);

  const patch = useCallback((partial: Partial<SupervisorPlanState>) => {
    setState((prev) => {
      const next = { ...prev, ...partial };
      stepsRef.current = next.steps;
      return next;
    });
  }, []);

  /** Shared stream body for EVERY supervisor client: the planner-driven
   *  execute_supervisor_plan, the Stock Research's run_stock_research, and
   *  the YouTube Video Analysis op run_youtube_analysis.
   *  Same SupervisorEvent pipeline, persistence, and terminal handling. */
  const startStream = useCallback(
    (payload: Record<string, unknown>, sessionId: number, op = "execute_supervisor_plan") => {
      const gen = ++streamGenRef.current;
      const streamId = crypto.randomUUID();
      streamIdRef.current = streamId;
      // A live stream owns the gates from here on — a restored approval can
      // no longer be answered (a fresh run supersedes the parked rows
      // server-side too).
      restoredSessionRef.current = null;
      goalRef.current = null;
      userGoalRef.current = null;
      planKeyRef.current = null;
      videoIdRef.current = null;

      setState({
        ...initialSupervisorState(),
        status: "running",
        planVersion: 1,
      });
      stepsRef.current = [];
      stoppingRef.current = false;

      const assistantId = nanoid();
      let parts: UIMessagePart[] = [];
      const syncAssistant = () => {
        setMessages((prev) => {
          const exists = prev.some((m) => m.id === assistantId);
          const message: UIMessage = {
            id: assistantId,
            role: "assistant",
            parts: [...parts],
          };
          return exists ? prev.map((m) => (m.id === assistantId ? message : m)) : [...prev, message];
        });
      };
      streamCtrl.current = streamOperation<SupervisorEvent>(
        op,
        {
          ...payload,
          streamId,
        },
        {
          onEvent: (ev) => {
            if (gen !== streamGenRef.current) return; // stale stream
            // Terminal events need side-effect handling plus reducer.
            switch (ev.type) {
              case "planRevised": {
                // Snapshot the superseded plan's progress BEFORE re-seeding —
                // history then shows what v1 accomplished before the revision.
                const prior = stepsRef.current;
                persistPlanSnapshot(sessionId, goalRef.current, prior, {
                  output: null,
                  error: `superseded by revision #${ev.attempt}`,
                });
                dispatch(ev);
                break;
              }
              case "planCompleted": {
                streamCtrl.current = null;
                dispatch(ev);
                // Persist after reducer applied — read from next snapshot via ref.
                // Use timeout to read updated ref (synchronous dispatch already updated it).
                // Instead, persist using the current stepsRef which will be the OLD steps
                // before reducer's seed? For planCompleted we want current steps.
                // The reducer doesn't change steps on planCompleted, so stepsRef is still accurate.
                persistPlanSnapshot(sessionId, goalRef.current, stepsRef.current, {
                  output: ev.finalOutput ?? null,
                  artifacts: hydrateArtifacts(ev.artifacts),
                });
                parts = parts.map((p) =>
                  p.type === "text" && p.state === "streaming" ? { ...p, state: "done" as const } : p,
                );
                if (ev.finalOutput) {
                  parts = [...parts, { type: "text", text: ev.finalOutput, state: "done" as const }];
                }
                syncAssistant();
                callbacks?.onPlanCompleted?.(goalRef.current, ev.finalOutput ?? null, hydrateArtifacts(ev.artifacts));
                void call("generate_session_title", { sessionId })
                  .catch(() => {})
                  .finally(() => callbacks?.onTitleGenerated?.());
                break;
              }
              case "planFailed": {
                streamCtrl.current = null;
                dispatch(ev);
                parts = parts.map((p) =>
                  p.type === "text" && p.state === "streaming" ? { ...p, state: "done" as const } : p,
                );
                syncAssistant();
                persistPlanSnapshot(sessionId, goalRef.current, stepsRef.current, {
                  output: null,
                  error: ev.error,
                });
                callbacks?.onPlanFailed?.(goalRef.current, ev.error);
                break;
              }
              default: {
                if (ev.type === "planStarted") {
                  parts = [{ type: "text", text: `Goal: ${ev.goal}`, state: "streaming" as const }];
                  syncAssistant();
                }
                dispatch(ev);
                // Progress snapshot: appended once at planStarted, updated in
                // place on every step lifecycle event — an interrupted run
                // leaves exactly one partial row behind.
                if (
                  ev.type === "planStarted" ||
                  ev.type === "stepStarted" ||
                  ev.type === "stepCompleted" ||
                  ev.type === "stepFailed" ||
                  ev.type === "stepSkipped"
                ) {
                  writePlanRecord(
                    sessionId,
                    buildPlanRecord(goalRef.current, stepsRef.current, { output: null }, true),
                  );
                }
                break;
              }
            }
          },
          onDone: () => {
            if (gen !== streamGenRef.current) return; // stale stream
            streamCtrl.current = null;

            const wasStopping = stoppingRef.current;
            if (wasStopping) {
              // A user stop surfaces as stream end (no planFailed arrives) —
              // finalize the partial row so history shows a stopped run, not
              // an interrupted one.
              persistPlanSnapshot(sessionId, goalRef.current, stepsRef.current, {
                output: null,
                error: "Plan stopped.",
              });
              // …and tell the subscriber the run is terminal: the workbench
              // journal's row would otherwise spin as "running" forever.
              callbacks?.onPlanEnded?.("Plan stopped.");
            }
            setState((prev) => {
              if (stoppingRef.current) {
                stoppingRef.current = false;
                return { ...prev, status: "failed", error: "Plan stopped.", pendingConfirmation: null };
              }
              return prev.status === "running" || prev.status === "awaitingConfirmation"
                ? {
                    ...prev,
                    status: prev.status === "awaitingConfirmation" ? prev.status : "completed",
                    pendingConfirmation: null,
                  }
                : prev;
            });
          },
          onError: (err) => {
            if (gen !== streamGenRef.current) return; // stale stream
            streamCtrl.current = null;
            const wasStopping = stoppingRef.current;
            stoppingRef.current = false;
            const message = wasStopping ? "Plan stopped." : err.message;
            // Finalize the partial row — a transport error is terminal, and
            // in-flight steps close failed exactly like the rail state.
            persistPlanSnapshot(
              sessionId,
              goalRef.current,
              stepsRef.current.map((s) =>
                s.state === "running" ? { ...s, state: "failed" as const, error: message } : s,
              ),
              { output: null, error: message },
            );
            setState((prev) => ({
              ...prev,
              status: "failed",
              pendingConfirmation: null,
              error: message,
              // Close in-flight steps — no terminal step events arrive on a
              // transport error, so their rail rows would spin forever.
              steps: prev.steps.map((s) =>
                s.state === "running" ? { ...s, state: "failed" as const, error: message, errorKind: "cancelled" } : s,
              ),
            }));
            void persist(sessionId, "assistant", `Plan error: ${err.message}`);
            // Terminal with NO planFailed event (a transport error, or a Stop
            // that surfaced as one) — the journal row must not spin forever.
            callbacks?.onPlanEnded?.(message);
          },
          // The supervisor's terminal variants. Declaring them keeps the
          // command future's resolution from firing `onDone` a second time
          // after a normal completion — `onDone` is reserved for a stream
          // that ends WITHOUT a terminal event (a user Stop).
          isTerminal: (ev) => ev.type === "planCompleted" || ev.type === "planFailed",
        },
        streamId,
      );
    },
    [dispatch, callbacks],
  );

  const runPlan = useCallback(
    (options: RunPlanOptions) => {
      if (streamCtrl.current) return;
      lastPlanRef.current = {
        plan: options.plan,
        sessionId: options.sessionId,
        agentId: options.agentId ?? "",
        userGoal: options.userGoal,
      };
      startStream(
        {
          plan: options.plan,
          sessionId: options.sessionId,
          agentId: options.agentId,
          userGoal: options.userGoal,
          // The deliverable's output language. A planner-driven / template-
          // routed plan answers the CLIENT's goal, so unlike the fixed
          // pipelines (whose server-side builders compose their own rule)
          // the locale has to ride the execute call itself.
          language: getLocale(),
        },
        options.sessionId,
      );
    },
    [startStream],
  );

  /** Stock Research: execute the FIXED stock-research
   *  pipeline — no planner, no review gate. Streams the same SupervisorEvent
   *  lifecycle as runPlan, so the Workbench rail/deliverable/reports render
   *  it unchanged. The caller has already persisted the user message and
   *  resolved the session. */
  const runDesk = useCallback(
    (options: RunDeskOptions, sessionId: number) => {
      if (streamCtrl.current) return;
      startStream(
        {
          sessionId,
          ticker: options.ticker,
          tradeDate: options.tradeDate ?? "",
          analysts: options.analysts ?? [],
          domain: options.domain ?? "stock",
          // In-app language → pipeline output language (resolved server-side).
          language: getLocale(),
        },
        sessionId,
        "run_stock_research",
      );
    },
    [startStream],
  );

  /** YouTube Video Analysis: execute the FIXED analysis
   *  pipeline — no planner, no review gate. Streams the same SupervisorEvent
   *  lifecycle as runPlan, so the Workbench rail/deliverable/reports render
   *  it unchanged. The caller has already persisted the user message and
   *  resolved the session. */
  const runYoutube = useCallback(
    (options: RunYoutubeOptions, sessionId: number) => {
      if (streamCtrl.current) return;
      startStream(
        {
          sessionId,
          url: options.url,
          // In-app language → pipeline output language (resolved server-side).
          language: getLocale(),
        },
        sessionId,
        "run_youtube_analysis",
      );
    },
    [startStream],
  );

  /** Futures Risk Audit: execute the FIXED risk-audit pipeline over the
   * user's open Binance futures positions — no planner, no review gate.
   * Streams the same SupervisorEvent lifecycle as runPlan, so the Workbench
   * rail/deliverable/reports render it unchanged. The caller has already
   * persisted the user message and resolved the session. */
  const runBinanceAudit = useCallback(
    (options: RunBinanceAuditOptions, sessionId: number) => {
      if (streamCtrl.current) return;
      startStream(
        {
          sessionId,
          interval: options.interval,
          risk: options.risk,
          limit: options.limit,
          market: options.market,
          // In-app language → report language (resolved server-side).
          language: getLocale(),
        },
        sessionId,
        "run_binance_risk_audit",
      );
    },
    [startStream],
  );

  const runMexcAudit = useCallback(
    (options: { interval: string; risk: string; limit: number }, sessionId: number) => {
      if (streamCtrl.current) return;
      startStream(
        {
          sessionId,
          interval: options.interval,
          risk: options.risk,
          limit: options.limit,
          // In-app language → report language (resolved server-side).
          language: getLocale(),
        },
        sessionId,
        "run_mexc_risk_audit",
      );
    },
    [startStream],
  );

  /** Trading Performance: execute the FIXED performance pipeline — sync
   *  futures fills into the ledger, then read the books back as a
   *  period review (win rate, per-pair PnL, fees, integrity gate). `venue`
   *  scopes the run to one exchange; omitting it reads every venue's fills.
   *  Same fixed-plan contract as the audit: no planner round, no string
   *  routing, merged-catalog registry. The write step still gates on
   *  confirmation. */
  const runTradingPerformance = useCallback(
    (options: { period: string; venue?: "binance" | "mexc" }, sessionId: number) => {
      if (streamCtrl.current) return;
      startStream(
        {
          sessionId,
          period: options.period,
          // Venue is OPTIONAL: omitting the field reads every exchange's
          // fills, so an all-venue review stays the default.
          ...(options.venue ? { venue: options.venue } : {}),
          // In-app language → report language (resolved server-side).
          language: getLocale(),
        },
        sessionId,
        "run_trading_performance",
      );
    },
    [startStream],
  );

  /** Monthly Close: the FIXED accounting close over one period — collect the
   *  period's transactions, four statements, integrity gate, GSTR-1 export. */
  const runMonthlyClose = useCallback(
    (options: { period: string }, sessionId: number) => {
      if (streamCtrl.current) return;
      startStream(
        {
          sessionId,
          period: options.period,
          // In-app language → report language (resolved server-side).
          language: getLocale(),
        },
        sessionId,
        "run_monthly_close",
      );
    },
    [startStream],
  );

  /** Crypto Screener: execute the FIXED screener pipeline — one parallel
   * `crypto_screener` step per selected screen, then the built-in deliverable
   * writer. No planner, no review gate, keyless public market data. Streams
   * the same SupervisorEvent lifecycle as runPlan, so the Workbench
   * rail/deliverable/reports render it unchanged. */
  const runCryptoScreener = useCallback(
    (options: RunCryptoScreenerOptions, sessionId: number) => {
      if (streamCtrl.current) return;
      startStream(
        {
          sessionId,
          screens: options.screens,
          universe: options.universe,
          interval: options.interval,
          venue: options.venue,
          topN: options.topN,
          scanSize: options.scanSize,
          structure: options.structure,
          // In-app language → report language (resolved server-side).
          language: getLocale(),
        },
        sessionId,
        "run_crypto_screener",
      );
    },
    [startStream],
  );

  /** Security Audit: execute the FIXED pipeline — passive recon, then ONE
   *  active scan per selected category, strictly sequential. `security_scan`
   *  is auto-approved (`requires_confirmation = false`), so the steps run
   *  straight through: the scan itself fires as soon as its predecessor
   *  completes, no per-step approval pause. Streams the same
   *  SupervisorEvent lifecycle as runPlan, so the Workbench renders it
   *  unchanged. */
  const runSecurityAudit = useCallback(
    (options: RunSecurityAuditOptions, sessionId: number) => {
      if (streamCtrl.current) return;
      startStream(
        {
          sessionId,
          target: options.target,
          ...(options.categories ? { categories: options.categories } : {}),
          ...(options.intensity ? { intensity: options.intensity } : {}),
          // In-app language → report language (resolved server-side).
          language: getLocale(),
        },
        sessionId,
        "run_security_audit",
      );
    },
    [startStream],
  );

  /** NeuroSploit Deep Audit: the FIXED heavy lane — one autonomous
   *  multi-model engagement behind the executor's confirmation gate. */
  const runDeepAudit = useCallback(
    (options: RunDeepAuditOptions, sessionId: number) => {
      if (streamCtrl.current) return;
      startStream(
        {
          sessionId,
          target: options.target,
          ...(options.budget ? { budget: options.budget } : {}),
          ...(options.resume ? { resume: true } : {}),
          language: getLocale(),
        },
        sessionId,
        "run_neurosploit_audit",
      );
    },
    [startStream],
  );

  const planAndRun = useCallback(
    async (goal: string, sessionId: number, agentId: string, userGoal?: string) => {
      const cleanGoal = userGoal ?? goal;
      const userMessage: UIMessage = {
        id: nanoid(),
        role: "user",
        parts: [{ type: "text", text: cleanGoal, state: "done" as const }],
      };
      setMessages((prev) => [...prev, userMessage]);
      void persist(sessionId, "user", cleanGoal);

      patch({ planning: { round: 0, provider: "", searching: true, tools: [], queries: [] } });
      userGoalRef.current = cleanGoal;
      let plan: unknown;
      try {
        plan = await callWithEvents<unknown, SupervisorEvent>(
          "plan_task",
          // `language` feeds ONLY the template router's output-language slot —
          // a composer-routed fixed pipeline renders in the user's language
          // exactly like its landing form does. The planner ignores it.
          { goal, sessionId, agentId, language: getLocale() },
          (ev) => {
            dispatch(ev);
          },
        );
      } catch (err) {
        const message = err instanceof Error ? err.message : String(err);
        patch({ status: "failed", error: message, planning: null });
        void persist(sessionId, "assistant", `Plan error: ${message}`);
        callbacks?.onPlanFailed?.(cleanGoal, message);
        return;
      } finally {
        // The Fase 0b usage debit lands INSIDE `plan_task` (supervisor.rs —
        // the composition root both transports share), so the balance has
        // already moved by the time this call settles. Re-read HERE instead
        // of waiting for the whole run to finish: the rail chip drops the
        // moment the plan resolves, even while steps are still executing.
        // Runs on the failure path too — a ledger INSERT that fails after
        // the balance UPDATE still moved the balance (fail-closed to the
        // plan, but not to the user's shown saldo). One event-driven read
        // per run, no polling.
        void refreshTokenBalance();
      }
      const review = parseReview(plan, sessionId, agentId);
      if (review == null) {
        // `goal` is the quoted envelope (user text + the prior deliverable);
        // synthesis must answer the user's own words, exactly like the review
        // path does — the quote is planner/context input only.
        runPlan({ plan, sessionId, agentId, userGoal: cleanGoal });
        return;
      }
      patch({ status: "reviewing", review, error: null, planning: null });
    },
    [runPlan, patch, dispatch, callbacks],
  );

  /** Review gate: execute the plan exactly as reviewed. The goal rides the
   *  ref — it was captured at planAndRun, before the planner possibly rewrote
   *  plan.goal, and the deliverable must answer the USER's words. */
  const approvePlan = useCallback(() => {
    const review = state.review;
    if (!review || streamCtrl.current) return;
    runPlan({
      plan: review.plan,
      sessionId: review.sessionId,
      agentId: review.agentId,
      userGoal: userGoalRef.current ?? undefined,
    });
  }, [runPlan, state.review]);

  /** Review gate: discard the plan without executing anything. */
  const cancelPlan = useCallback(() => {
    // No stream ever ran for this plan, so no planFailed event will close
    // the run row the workbench appended at submit — surface the discard as
    // terminal, or its journal chip spins forever.
    callbacks?.onPlanEnded?.("Plan discarded.");
    patch({ status: "idle", review: null, error: null });
  }, [patch, callbacks]);

  /** Review gate: remove one step — transitively dependent steps are pruned
   *  with it (they could never run once their source is gone). */
  const removeStep = useCallback((stepId: string) => {
    setState((prev) => (prev.review ? { ...prev, review: pruneReviewStep(prev.review, stepId) } : prev));
  }, []);

  const respond = useCallback(
    async (approved: boolean) => {
      const current = state.pendingConfirmation;
      if (!current) return;
      // A RESTORED run has no live stream: its gate lives in the DB, not in
      // this process. Answering it resumes the stored plan through
      // `resume_supervisor_run` (the decision is recorded server-side first,
      // so the resumed run never parks on this gate again) —
      // `respond_supervisor_confirmation` only reaches a gate THIS process is
      // parked on, and its sender died with the old run.
      const restoreSession = restoredSessionRef.current;
      if (!streamCtrl.current && restoreSession != null) {
        startStream(
          {
            sessionId: restoreSession,
            planKey: current.planKey,
            stepId: current.stepId,
            approved,
          },
          restoreSession,
          "resume_supervisor_run",
        );
        return;
      }
      try {
        await respondSupervisorConfirmation(streamIdRef.current, current.stepId, approved);
        patch({ pendingConfirmation: null, status: "running" });
      } catch (err) {
        // The gate is already gone — the run was cancelled, the backend
        // restarted, or the entry was resolved elsewhere. Re-sending cannot
        // succeed, and leaving the card up parks the composer behind a
        // decision nobody is waiting for.
        console.error("[supervisor] confirmation response failed:", err);
        patch({ pendingConfirmation: null, status: stoppingRef.current ? "stopping" : "running" });
      }
    },
    [patch, startStream, state.pendingConfirmation],
  );

  const stop = useCallback(() => {
    const ctrl = streamCtrl.current;
    if (!ctrl) return;
    stoppingRef.current = true;
    ctrl.cancel();
    // Keep `streamCtrl` set: cancellation is cooperative (in-flight steps
    // finish first), so the run IS still in flight until `onDone`/`onError`
    // clears it. Nulling here made `runPlan`/`resume`/`selectSession` believe
    // the run was over and let a new stream start under the old one's events.
    patch({ status: "stopping", pendingConfirmation: null });
  }, [patch]);

  const clearMessages = useCallback(() => setMessages([]), []);

  const resume = useCallback(() => {
    const last = lastPlanRef.current;
    if (!last || streamCtrl.current) return;
    runPlan({
      plan: last.plan,
      sessionId: last.sessionId,
      agentId: last.agentId,
      // The deliverable must still answer the user's words: `startStream`
      // clears `userGoalRef`, and `plan.goal` is the planner's rewrite.
      userGoal: last.userGoal,
    });
  }, [runPlan]);

  /** Rehydrate terminal state from a persisted supervisor-plan record
   *  (session reopen). Artifacts ride along so the deliverable viewer can
   *  render the deck hero; planKey stays null — the viewer reads the run
   *  record's own planKey, or falls back to the session-scope step_output
   *  read for records without one. No-op mid-run. */
  const restorePersisted = useCallback(
    (record: PersistedPlanRecord, sessionId?: number, pending?: PendingApproval) => {
      if (streamCtrl.current) return;
      // Hydrate through the shared contract — same task names, same
      // dependsOn-derived phases, non-terminal states stay pending, so a
      // restored rail matches the live-run rail field for field.
      const steps = (record.steps ?? []).map(hydrateStep);
      // A partial record with every step completed is a FINISHED run whose
      // terminal write was lost — restore it completed, not failed
      // (planRecordInterrupted carries the evidence rule).
      const interrupted = planRecordInterrupted(record.steps, record.partial);
      // A run parked at a confirmation gate survives a restart as a
      // pending-approval row: the gate is decided by RESUMING the stored plan
      // (`resume_supervisor_run`), not by answering an in-memory sender. The
      // row carries the plan key; the session it re-streams into is this one.
      const parked = pending ?? null;
      if (parked) restoredSessionRef.current = sessionId ?? null;
      patch({
        status: parked ? "awaitingConfirmation" : record.error || interrupted ? "failed" : "completed",
        goal: record.goal ?? null,
        videoId: record.videoId ?? null,
        steps,
        finalOutput: record.output ?? null,
        artifacts: hydrateArtifacts(record.artifacts),
        error: parked ? null : (record.error ?? (interrupted ? "Run interrupted before completion." : null)),
        pendingConfirmation: parked
          ? {
              streamId: "",
              stepId: parked.stepId,
              planKey: parked.planKey,
              task: parked.task,
              description: parked.description,
              preview: parked.preview,
            }
          : null,
        planCompletedAt: Date.now(),
      });
      // The same lost write also empties the CANVAS: the deliverable body is
      // the record's `output`, and the offer panels render fine beside an
      // empty deliverable because they read supervisor_step_results
      // directly. Heal it the same way — the writer's full body is still
      // stored under the run's planKey. Fills only a restored, still-empty
      // deliverable; a live run (stream in flight) is rejected above and a
      // non-completed status never matches the guard below.
      const deliverableDone = (record.steps ?? []).some((s) => s.id === "__deliverable" && s.state === "completed");
      if (
        sessionId == null ||
        record.planKey == null ||
        (record.output ?? "").trim() !== "" ||
        record.error != null ||
        !deliverableDone
      ) {
        return;
      }
      const planKey: string = record.planKey;
      void call<string>("supervisor_step_output", {
        sessionId,
        planKey,
        stepId: "__deliverable",
      })
        .then((body) => {
          if (!body?.trim()) return;
          setState((prev) =>
            prev.status === "completed" && prev.finalOutput == null ? { ...prev, finalOutput: body } : prev,
          );
        })
        .catch((err) => console.error("[supervisor] deliverable body restore:", err));
    },
    [patch],
  );

  const reset = useCallback(() => {
    // Abandon any in-flight stream: cancel it server-side (it would otherwise
    // keep running with no UI to land in) and orphan it, so a late event from
    // it can never fold into the fresh state this reset establishes.
    streamCtrl.current?.cancel();
    streamCtrl.current = null;
    streamGenRef.current += 1;
    setState(initialSupervisorState());
    setMessages([]);
    streamIdRef.current = "";
    goalRef.current = null;
    userGoalRef.current = null;
    stepsRef.current = [];
    stoppingRef.current = false;
    lastPlanRef.current = null;
    planKeyRef.current = null;
    videoIdRef.current = null;
    restoredSessionRef.current = null;
  }, []);

  return {
    ...state,
    messages,
    clearMessages,
    runPlan,
    runDesk,
    runYoutube,
    runBinanceAudit,
    runMexcAudit,
    runTradingPerformance,
    runMonthlyClose,
    runCryptoScreener,
    runSecurityAudit,
    runDeepAudit,
    planAndRun,
    resume,
    approvePlan,
    cancelPlan,
    removeStep,
    restorePersisted,
    reset,
    approve: () => respond(true),
    reject: () => respond(false),
    stop,
  };
}
