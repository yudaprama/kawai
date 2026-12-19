/** Pure event-fold reducer for the supervisor plan — the first actually testable hook.
 *
 *  All SupervisorEvent → SupervisorPlanState transitions live here as pure
 *  functions. The hook (`use-supervisor-plan.ts`) only wires I/O (persist,
 *  streaming, callbacks) around this reducer. This file has ZERO React imports
 *  and ZERO side effects, so it can be unit-tested without a renderer.
 */

import { hydrateArtifacts, hydrateSummary } from "./supervisor-types";
import type {
  SupervisorEvent,
  SupervisorPlanState,
  SupervisorStep,
  PlanSummaryInfo,
  ChangedFile,
} from "./supervisor-types";

export type {
  SupervisorEvent,
  SupervisorStatus,
  SupervisorStep,
  SupervisorArtifact,
  PlanReview,
  PlanReviewStep,
  PlanSummaryInfo,
  PriorPlanVersion,
  SupervisorPlanState,
} from "./supervisor-types";

// ── Pure helpers ────────────────────────────────────────────────────────────

/** Failure-triggered revision budget — mirrors `supervisor::MAX_REPLANS`, so
 *  the rail's "replans exhausted" hint flips exactly when the backend stops
 *  repairing. Keep the two in sync. */
export const MAX_REPLANS = 3;

/** Seed the tracked plan structure from planStarted/planRevised wire steps —
 *  every step starts pending with no artifacts. */
export function seedSteps(
  steps: {
    id: string;
    tool: string;
    task: string;
    agent?: string | null;
    dependsOn: string[];
    inputs?: { arg: string; fromStep: string; output: string }[];
  }[],
): SupervisorStep[] {
  return steps.map((s) => ({
    stepId: s.id,
    tool: s.tool,
    task: s.task,
    agent: s.agent ?? undefined,
    dependsOn: s.dependsOn,
    inputs: s.inputs ?? [],
    state: "pending" as const,
    artifacts: [],
  }));
}

/** Parse a validated `plan_task` result into the review model. Steps the
 *  supervisor cannot dispatch are filtered exactly like the composition root
 *  filters them from the executing registry. Must stay in sync with
 *  `supervisor::NON_DISPATCHABLE_TOOLS`. */
const NON_DISPATCHABLE_REVIEW_TOOLS: string[] = [
  "deep_write",
  "draft_document",
  "plan_task",
  "plan_revise",
  "artifact_recall",
];

export interface PlanReviewInput {
  plan: unknown;
  sessionId: number;
  agentId: string;
}

export function parseReview(plan: unknown, sessionId: number, agentId: string) {
  if (typeof plan !== "object" || plan == null) return null;
  const p = plan as {
    goal?: unknown;
    summary?: { overview?: unknown; actions?: unknown; outputs?: unknown };
    steps?: {
      id?: unknown;
      tool?: unknown;
      task?: unknown;
      agent?: unknown;
      dependsOn?: unknown;
      requiresConfirmation?: unknown;
    }[];
  };
  if (typeof p.goal !== "string" || !Array.isArray(p.steps)) return null;
  const summary: PlanSummaryInfo | null =
    typeof p.summary === "object" &&
    p.summary != null &&
    typeof (p.summary as { overview?: unknown }).overview === "string"
      ? {
          overview: (p.summary as { overview: string }).overview,
          actions: Array.isArray((p.summary as { actions?: unknown }).actions)
            ? ((p.summary as { actions: unknown[] }).actions.filter((a) => typeof a === "string") as string[])
            : [],
          outputs: Array.isArray((p.summary as { outputs?: unknown }).outputs)
            ? ((p.summary as { outputs: unknown[] }).outputs.filter((o) => typeof o === "string") as string[])
            : [],
        }
      : null;
  const steps: import("./supervisor-types").PlanReviewStep[] = [];
  for (const s of p.steps) {
    if (typeof s.id !== "string") continue;
    if (typeof s.tool === "string" && NON_DISPATCHABLE_REVIEW_TOOLS.includes(s.tool)) continue;
    const rawAgent = s.agent;
    steps.push({
      id: s.id,
      tool: typeof s.tool === "string" ? s.tool : "",
      task: typeof s.task === "string" ? s.task : "",
      agent: typeof rawAgent === "string" ? rawAgent : undefined,
      dependsOn: Array.isArray(s.dependsOn) ? s.dependsOn.filter((d): d is string => typeof d === "string") : [],
      inputs: parseInputBindings((s as { inputs?: unknown }).inputs),
      requiresConfirmation: s.requiresConfirmation === true,
    });
  }
  if (steps.length === 0) return null;
  return { plan, goal: p.goal, summary, steps, sessionId, agentId } as import("./supervisor-types").PlanReview;
}

/** Parse a step's raw `inputs` bindings into the display shape. The review
 *  wire (TaskPlan serialization) is object-form: {"arg": {"fromStep": …,
 *  "output": …}}. Tolerant of junk; junk entries are dropped, never fail. */
function parseInputBindings(raw: unknown): { arg: string; fromStep: string; output: string }[] {
  if (typeof raw !== "object" || raw === null || Array.isArray(raw)) return [];
  return Object.entries(raw as Record<string, unknown>)
    .filter(([, ref]) => {
      if (typeof ref !== "object" || ref === null) return false;
      const r = ref as Record<string, unknown>;
      return typeof r.fromStep === "string" && typeof r.output === "string";
    })
    .map(([arg, ref]) => ({
      arg,
      fromStep: (ref as { fromStep: string }).fromStep,
      output: (ref as { output: string }).output,
    }));
}

/** Remove a step from the review model — steps that (transitively) depended
 *  on it are pruned too: the scheduler would skip them anyway (dependency on
 *  a non-completed step), so removing keeps the reviewed contract honest. */
export function pruneReviewStep(
  review: import("./supervisor-types").PlanReview,
  stepId: string,
): import("./supervisor-types").PlanReview {
  const doomed = new Set<string>([stepId]);
  let grew = true;
  while (grew) {
    grew = false;
    for (const s of review.steps) {
      if (doomed.has(s.id)) continue;
      if (s.dependsOn.some((d) => doomed.has(d))) {
        doomed.add(s.id);
        grew = true;
      }
    }
  }
  const steps = review.steps.filter((s) => !doomed.has(s.id));
  const plan =
    typeof review.plan === "object" && review.plan != null
      ? {
          ...review.plan,
          steps: (review.plan as { steps?: unknown[] }).steps?.filter(
            (s) => typeof s === "object" && s != null && !doomed.has((s as { id?: unknown }).id as string),
          ),
        }
      : review.plan;
  return { ...review, steps, plan };
}

// ── Initial state ───────────────────────────────────────────────────────────

export function initialSupervisorState(): SupervisorPlanState {
  return {
    status: "idle" as const,
    goal: null,
    summary: null,
    steps: [],
    videoId: null,
    planning: null,
    toolProgress: {},
    planStartedAt: null,
    planCompletedAt: null,
    pendingConfirmation: null,
    changedFiles: [],
    finalOutput: null,
    artifacts: [],
    deliverableFileId: null,
    error: null,
    review: null,
    planVersion: 0,
    planKey: null,
    priorVersions: [],
    replansExhausted: false,
    revising: null,
  };
}

// ── Changed-file rail ────────────────────────────────────────────────────────

/** Rail cap: a run that re-edits one file in many steps must not grow the
 *  array without bound (dedup usually keeps this tiny). */
const MAX_CHANGED_FILES = 64;

/** Workspace paths a completed code tool touched, read off its step-completed
 *  output envelope. `code_edit` and `code_ast_edit` list per-file paths in
 *  `files`; `code_write` names its target in `path` and whether it CREATED
 *  the file in `stats.created` (undo deletes created files instead of
 *  restoring). Anything else (truncated or foreign output — the wire caps
 *  step output at 2000 chars) contributes nothing. */
export function changedFiles(output: string): ChangedFile[] {
  let parsed: unknown;
  try {
    parsed = JSON.parse(output);
  } catch {
    return [];
  }
  if (!parsed || typeof parsed !== "object" || !("kind" in parsed)) return [];
  const record = parsed as Record<string, unknown>;
  if (record.kind === "code_write") {
    if (typeof record.path === "string" && record.path) {
      const stats = record.stats;
      const created =
        typeof stats === "object" && stats !== null && "created" in stats
          ? (stats as Record<string, unknown>).created === true
          : false;
      return [{ path: record.path, created }];
    }
    return [];
  }
  if ((record.kind === "code_edit" || record.kind === "code_ast_edit") && Array.isArray(record.files)) {
    const files: ChangedFile[] = [];
    for (const file of record.files) {
      if (
        file &&
        typeof file === "object" &&
        "path" in file &&
        typeof (file as Record<string, unknown>).path === "string" &&
        (file as Record<string, unknown>).path
      ) {
        files.push({ path: (file as Record<string, unknown>).path as string, created: false });
      }
    }
    return files;
  }
  return [];
}

/** Fold one step output into the rail list: dedup, first-appearance order. */
export function appendChangedFiles(existing: ChangedFile[], output: string): ChangedFile[] {
  const fresh = changedFiles(output).filter((file) => !existing.some((e) => e.path === file.path));
  if (fresh.length === 0 || existing.length >= MAX_CHANGED_FILES) return existing;
  return [...existing, ...fresh].slice(0, MAX_CHANGED_FILES);
}

// ── Pure upsert ─────────────────────────────────────────────────────────────

function upsertStepPure(
  steps: SupervisorStep[],
  stepId: string,
  seed: Partial<SupervisorStep>,
  next: Partial<SupervisorStep>,
): SupervisorStep[] {
  const copy = [...steps];
  const idx = copy.findIndex((s) => s.stepId === stepId);
  if (idx >= 0) {
    copy[idx] = { ...copy[idx], ...seed, ...next };
  } else {
    copy.push({
      stepId,
      tool: "",
      task: "",
      dependsOn: [],
      state: "running",
      artifacts: [],
      ...seed,
      ...next,
    });
  }
  return copy;
}

// ── Pure reducer ────────────────────────────────────────────────────────────

/** Options for deterministic testing — `now` defaults to Date.now(). */
export interface ReducerOptions {
  now?: number;
}

/** Pure fold: SupervisorPlanState × SupervisorEvent → SupervisorPlanState.
 *  No I/O, no refs, no callbacks — just state. */
export function supervisorReducer(
  state: SupervisorPlanState,
  event: SupervisorEvent,
  opts: ReducerOptions = {},
): SupervisorPlanState {
  const now = opts.now ?? Date.now();
  switch (event.type) {
    case "planStarted": {
      const steps = seedSteps(event.steps);
      return {
        ...state,
        goal: event.goal,
        summary: hydrateSummary(event.summary),
        videoId: event.videoId ?? null,
        steps,
        planStartedAt: now,
        planCompletedAt: null,
        planKey: event.planKey,
        deliverableFileId: null,
      };
    }
    case "stepStarted": {
      const steps = upsertStepPure(
        state.steps,
        event.stepId,
        { tool: event.tool },
        { state: "running", startedAt: now, argsSummary: event.argsSummary || undefined },
      );
      return { ...state, steps };
    }
    case "stepUsage": {
      // Per-step token cost — the transparency layer's usage row.
      const steps = upsertStepPure(
        state.steps,
        event.stepId,
        {},
        { usage: { inputTokens: event.inputTokens, outputTokens: event.outputTokens } },
      );
      return { ...state, steps };
    }
    case "toolProgress": {
      // Latest line per step, capped: harness text can contain provider
      // error bodies, so keep it out of logs and bound the stored size.
      const line = event.line.slice(0, 240);
      return {
        ...state,
        toolProgress: { ...state.toolProgress, [event.stepId]: line },
      };
    }
    case "confirmationRequested": {
      const steps = upsertStepPure(state.steps, event.stepId, { task: event.task }, { state: "running" });
      return {
        ...state,
        steps,
        status: "awaitingConfirmation",
        pendingConfirmation: {
          streamId: event.streamId,
          stepId: event.stepId,
          task: event.task,
          description: event.description,
          preview: event.preview ?? null,
        },
      };
    }
    case "stepCompleted": {
      const steps = upsertStepPure(
        state.steps,
        event.stepId,
        {},
        {
          state: "completed",
          output: event.output,
          retriesUsed: event.retriesUsed,
          finishedAt: now,
          artifacts: hydrateArtifacts(event.artifacts),
        },
      );
      return { ...state, steps, changedFiles: appendChangedFiles(state.changedFiles, event.output) };
    }
    case "stepFailed": {
      const steps = upsertStepPure(
        state.steps,
        event.stepId,
        {},
        { state: "failed", error: event.error, errorKind: event.kind, finishedAt: now },
      );
      return { ...state, steps };
    }
    case "stepSkipped": {
      const steps = upsertStepPure(state.steps, event.stepId, {}, { state: "skipped", error: event.reason });
      return { ...state, steps };
    }
    case "planRevising": {
      return { ...state, status: "running", pendingConfirmation: null, revising: { attempt: event.attempt } };
    }
    case "planRevised": {
      const priorCompleted = state.steps.filter((s) => s.state === "completed").length;
      const priorVersion = state.planVersion;
      const priorVersions = [
        ...state.priorVersions,
        {
          version: priorVersion,
          completed: priorCompleted,
          total: state.steps.length,
          note: `revised after failure`,
        },
      ];
      const steps = seedSteps(event.steps);
      return {
        ...state,
        status: "running",
        steps,
        error: null,
        summary: hydrateSummary(event.summary),
        planVersion: priorVersion + 1,
        planKey: event.planKey,
        priorVersions,
        replansExhausted: priorVersions.length >= MAX_REPLANS,
        revising: null,
      };
    }
    case "planCompleted": {
      return {
        ...state,
        status: "completed",
        pendingConfirmation: null,
        revising: null,
        finalOutput: event.finalOutput ?? null,
        artifacts: hydrateArtifacts(event.artifacts),
        deliverableFileId: event.deliverableFileId ?? null,
        planCompletedAt: now,
      };
    }
    case "planFailed": {
      // The scheduler cancels in-flight steps silently when the plan fails
      // (no per-step terminal event arrives) — close them out here or their
      // rail rows spin forever.
      const steps = state.steps.map((s) =>
        s.state === "running"
          ? { ...s, state: "failed" as const, error: event.error, errorKind: "cancelled", finishedAt: now }
          : s,
      );
      return {
        ...state,
        steps,
        status: "failed",
        pendingConfirmation: null,
        error: event.error,
        planCompletedAt: now,
        revising: null,
      };
    }
    // ── planning progress (plan_task) ───────────────────────────────────────
    case "planningStarted": {
      return {
        ...state,
        planning: {
          round: 1,
          provider: "",
          searching: true,
          tools: [],
          queries: [],
        },
      };
    }
    case "planningRound": {
      return {
        ...state,
        planning: {
          round: event.round,
          provider: event.provider,
          searching: event.searching,
          tools: state.planning?.tools ?? [],
          queries: state.planning?.queries ?? [],
          activity: state.planning?.activity,
          context: state.planning?.context,
        },
      };
    }
    case "planningToolSearch": {
      return {
        ...state,
        planning: {
          round: state.planning?.round ?? 0,
          provider: state.planning?.provider ?? "",
          searching: true,
          tools: event.tools,
          queries: event.queries.length > 0 ? event.queries : (state.planning?.queries ?? []),
          activity: state.planning?.activity,
          context: state.planning?.context,
        },
      };
    }
    case "planningActivity": {
      if (!state.planning) return state;
      return {
        ...state,
        planning: { ...state.planning, activity: event.text },
      };
    }
    case "planningContext": {
      if (!state.planning) return state;
      return {
        ...state,
        planning: {
          ...state.planning,
          context: {
            persona: event.persona,
            memories: event.memories,
            skills: event.skills,
            files: event.files,
          },
        },
      };
    }
    // Exhaustiveness guard: every `SupervisorEvent` variant must be handled
    // above. `event` narrows to `never` here, so an unhandled variant fails
    // `tsc` instead of being silently dropped at runtime.
    default: {
      const _unhandled: never = event;
      void _unhandled;
      return state;
    }
  }
}

/** Apply a partial patch via the reducer — for non-event transitions
 *  (initial run reset, review gate, cancel, etc.). Kept here so tests can
 *  assert the initial/reset shape matches the reducer's contract. */
export function supervisorPatch(
  state: SupervisorPlanState,
  partial: Partial<SupervisorPlanState>,
): SupervisorPlanState {
  return { ...state, ...partial };
}
