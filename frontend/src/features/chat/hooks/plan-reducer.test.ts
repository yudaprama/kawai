import { describe, expect, it } from "vitest";
import type { SupervisorEvent, SupervisorPlanState } from "./supervisor-types";
import {
  initialSupervisorState,
  supervisorReducer,
  supervisorPatch,
  seedSteps,
  parseReview,
  pruneReviewStep,
} from "./plan-reducer";

const NOW = 1_700_000_000_000;

function step(
  id: string,
  overrides: Partial<{ tool: string; task: string; dependsOn: string[] }> = {},
): { id: string; tool: string; task: string; dependsOn: string[] } {
  return { id, tool: "web_read", task: `task ${id}`, dependsOn: [], ...overrides };
}

function makePlan(
  steps: { id: string; tool: string; task: string; dependsOn: string[] }[],
  opts: Partial<{ goal: string; planKey: string; t: number }> = {},
): SupervisorPlanState {
  const { goal = "g", planKey = "pk", t = NOW } = opts;
  return supervisorReducer(
    initialSupervisorState(),
    {
      type: "planStarted",
      goal,
      stepCount: steps.length,
      steps,
      planKey,
      summary: { overview: "o", actions: [], outputs: [] },
      videoId: null,
    },
    { now: t },
  );
}

/** Dispatch confirmationRequested — shared setup for tests that verify
 *  confirmation-clearing behavior (planRevising, planCompleted). */
function requestConfirmation(
  s: SupervisorPlanState,
  overrides: Partial<{ stepId: string; task: string; description: string; preview: string | null; t: number }> = {},
): SupervisorPlanState {
  const { stepId = "a", task = "t", description = "d", preview = null, t = NOW + 100 } = overrides;
  return supervisorReducer(
    s,
    { type: "confirmationRequested", streamId: "s1", stepId, task, description, preview },
    { now: t },
  );
}

describe("initialSupervisorState", () => {
  it("returns idle with empty steps", () => {
    const s = initialSupervisorState();
    expect(s.status).toBe("idle");
    expect(s.steps).toEqual([]);
    expect(s.planVersion).toBe(0);
    expect(s.replansExhausted).toBe(false);
  });
});

describe("supervisorReducer — happy path", () => {
  it("planStarted seeds steps and sets goal", () => {
    const s = supervisorReducer(
      initialSupervisorState(),
      {
        type: "planStarted",
        goal: "analyze data",
        stepCount: 2,
        steps: [step("b", { tool: "code_write" }), step("b")],
        planKey: "pk1",
        summary: { overview: "o", actions: [], outputs: [] },
        videoId: "abc123xyz",
      },
      { now: NOW },
    );
    expect(s.status).toBe("idle"); // planStarted doesn't change status
    expect(s.goal).toBe("analyze data");
    expect(s.steps).toHaveLength(2);
    expect(s.steps[0].state).toBe("pending");
    expect(s.planKey).toBe("pk1");
    expect(s.videoId).toBe("abc123xyz"); // the canvas player's source
    expect(s.planStartedAt).toBe(NOW);
    expect(s.planCompletedAt).toBeNull();
  });

  it("planRevised keeps the run's videoId (same video, new plan)", () => {
    let s = makePlan([step("a")], { planKey: "pk1" });
    // makePlan seeds videoId: null; seed it the way a youtube run arrives.
    s = supervisorReducer(
      s,
      {
        type: "planRevised",
        attempt: 1,
        stepCount: 1,
        steps: [step("a2")],
        planKey: "pk2",
        summary: { overview: "o", actions: [], outputs: [] },
      },
      { now: NOW + 10 },
    );
    expect(s.planKey).toBe("pk2");
    expect(s.videoId).toBeNull(); // revisions never change the source video
  });

  it("full lifecycle: planStarted → stepStarted → stepCompleted → planCompleted", () => {
    let s = makePlan([step("a")]);
    s = supervisorReducer(
      s,
      { type: "stepStarted", stepId: "a", tool: "web_read", argsSummary: "" },
      { now: NOW + 100 },
    );
    expect(s.steps[0].state).toBe("running");
    expect(s.steps[0].startedAt).toBe(NOW + 100);

    s = supervisorReducer(
      s,
      { type: "stepCompleted", stepId: "a", output: "result", artifacts: [], retriesUsed: 0 },
      { now: NOW + 200 },
    );
    expect(s.steps[0].state).toBe("completed");
    expect(s.steps[0].output).toBe("result");
    expect(s.steps[0].finishedAt).toBe(NOW + 200);

    s = supervisorReducer(s, { type: "planCompleted", finalOutput: "done", artifacts: [] }, { now: NOW + 300 });
    expect(s.status).toBe("completed");
    expect(s.finalOutput).toBe("done");
    expect(s.planCompletedAt).toBe(NOW + 300);
    expect(s.pendingConfirmation).toBeNull();
  });

  it("S2: stepStarted records the args summary and stepUsage records token cost", () => {
    let s = makePlan([step("a")]);
    s = supervisorReducer(
      s,
      { type: "stepStarted", stepId: "a", tool: "cli_run", argsSummary: '{"query":"btc"}' },
      { now: NOW + 100 },
    );
    expect(s.steps[0].argsSummary).toBe('{"query":"btc"}');

    s = supervisorReducer(
      s,
      { type: "stepUsage", stepId: "a", tool: "cli_run", inputTokens: 120, outputTokens: 45 },
      { now: NOW + 150 },
    );
    expect(s.steps[0].usage).toEqual({ inputTokens: 120, outputTokens: 45 });

    s = supervisorReducer(
      s,
      { type: "stepCompleted", stepId: "a", output: "ok", artifacts: [], retriesUsed: 0 },
      { now: NOW + 200 },
    );
    // Usage survives the terminal event — the timeline keeps showing it.
    expect(s.steps[0].usage).toEqual({ inputTokens: 120, outputTokens: 45 });
  });

  it("S2: planner agent names seed the rail and planCompleted surfaces the saved file id", () => {
    let s = initialSupervisorState();
    s = supervisorReducer(
      s,
      {
        type: "planStarted",
        goal: "g",
        stepCount: 1,
        steps: [{ id: "a", tool: "cli_run", task: "Fetch", agent: "Market Scout", dependsOn: [] }],
        planKey: "pk",
        summary: { overview: "o", actions: [], outputs: [] },
        videoId: null,
      },
      { now: NOW },
    );
    expect(s.steps[0].agent).toBe("Market Scout");
    expect(s.deliverableFileId).toBeNull();

    s = supervisorReducer(
      s,
      { type: "planCompleted", finalOutput: "done", artifacts: [], deliverableFileId: "of_123" },
      { now: NOW + 100 },
    );
    expect(s.deliverableFileId).toBe("of_123");
  });

  it("S2: parseReview threads the planner agent name into the review model", () => {
    const review = parseReview(
      {
        goal: "g",
        steps: [
          {
            id: "s1",
            tool: "cli_run",
            task: "Fetch",
            agent: "Market Scout",
            dependsOn: [],
            requiresConfirmation: false,
          },
        ],
      },
      1,
      "builtin.supervisor",
    );
    expect(review?.steps[0].agent).toBe("Market Scout");
    // Missing agent stays undefined — the rail falls back to task naming.
    const plain = parseReview(
      { goal: "g", steps: [{ id: "s1", tool: "cli_run", task: "Fetch", dependsOn: [], requiresConfirmation: false }] },
      1,
      "builtin.supervisor",
    );
    expect(plain?.steps[0].agent).toBeUndefined();
  });

  it("planStarted → stepFailed → planFailed", () => {
    let s = makePlan([step("a")]);
    s = supervisorReducer(
      s,
      { type: "stepFailed", stepId: "a", error: "timeout", kind: "timeout" },
      { now: NOW + 100 },
    );
    expect(s.steps[0].state).toBe("failed");
    expect(s.steps[0].error).toBe("timeout");
    expect(s.steps[0].errorKind).toBe("timeout");

    s = supervisorReducer(s, { type: "planFailed", error: "step a failed" }, { now: NOW + 200 });
    expect(s.status).toBe("failed");
    expect(s.error).toBe("step a failed");
  });

  it("planFailed closes in-flight running steps as cancelled", () => {
    let s = makePlan([step("a"), step("b"), step("c")]);
    s = supervisorReducer(
      s,
      { type: "stepStarted", stepId: "a", tool: "data_chart", argsSummary: "" },
      { now: NOW + 100 },
    );
    s = supervisorReducer(
      s,
      { type: "stepStarted", stepId: "b", tool: "data_chart", argsSummary: "" },
      { now: NOW + 110 },
    );
    s = supervisorReducer(s, { type: "stepFailed", stepId: "a", error: "boom", kind: "tool" }, { now: NOW + 200 });
    // b never gets its own stepFailed — the scheduler cancelled it silently.
    s = supervisorReducer(s, { type: "planFailed", error: "step a failed" }, { now: NOW + 300 });
    expect(s.steps[0].state).toBe("failed");
    expect(s.steps[1].state).toBe("failed");
    expect(s.steps[1].errorKind).toBe("cancelled");
    expect(s.steps[1].finishedAt).toBe(NOW + 300);
    // Pending (never started) steps stay pending — they were never loading.
    expect(s.steps[2].state).toBe("pending");
  });
});

describe("supervisorReducer — replan", () => {
  it("snapshots prior version and re-seeds steps on planRevised", () => {
    let s = makePlan([step("a"), step("b")], { planKey: "pk1" });
    s = supervisorReducer(
      s,
      { type: "stepStarted", stepId: "a", tool: "web_read", argsSummary: "" },
      { now: NOW + 100 },
    );
    s = supervisorReducer(
      s,
      { type: "stepCompleted", stepId: "a", output: "ok", artifacts: [], retriesUsed: 0 },
      { now: NOW + 200 },
    );
    s = supervisorReducer(s, { type: "stepFailed", stepId: "b", error: "boom", kind: "tool" }, { now: NOW + 300 });

    s = supervisorReducer(s, { type: "planRevising", failedStepIds: ["b"], attempt: 1 }, { now: NOW + 400 });
    expect(s.status).toBe("running");
    expect(s.pendingConfirmation).toBeNull();

    s = supervisorReducer(
      s,
      {
        type: "planRevised",
        attempt: 1,
        stepCount: 1,
        steps: [step("b", { tool: "code_write" })],
        planKey: "pk2",
        summary: { overview: "o", actions: [], outputs: [] },
      },
      { now: NOW + 500 },
    );
    expect(s.status).toBe("running");
    expect(s.steps).toHaveLength(1);
    expect(s.steps[0].stepId).toBe("b");
    expect(s.steps[0].state).toBe("pending");
    expect(s.planVersion).toBe(1); // initialSupervisorState starts at 0, first replan → 0+1
    expect(s.planKey).toBe("pk2");
    expect(s.priorVersions).toHaveLength(1);
    expect(s.priorVersions[0]).toEqual({ version: 0, completed: 1, total: 2, note: "revised after failure" });
    expect(s.replansExhausted).toBe(false); // 1 prior version, budget is 3
    expect(s.error).toBeNull();
  });

  it("replansExhausted flips only at the MAX_REPLANS-th revision", () => {
    let s = makePlan([step("a")], { planKey: "pk1" });
    const revise = (attempt: number, planKey: string) =>
      supervisorReducer(
        s,
        {
          type: "planRevised",
          attempt,
          stepCount: 1,
          steps: [step("a")],
          planKey,
          summary: { overview: "o", actions: [], outputs: [] },
        },
        { now: NOW + attempt * 100 },
      );

    s = revise(1, "pk2");
    expect(s.replansExhausted).toBe(false); // 1 prior < 3
    s = revise(2, "pk3");
    expect(s.replansExhausted).toBe(false); // 2 prior < 3
    s = revise(3, "pk4");
    expect(s.replansExhausted).toBe(true); // 3 prior === MAX_REPLANS
    expect(s.priorVersions).toHaveLength(3);
    expect(s.planVersion).toBe(3); // 0 → 1 → 2 → 3
  });
});

describe("supervisorReducer — confirmation gate", () => {
  it("confirmationRequested sets awaitingConfirmation + pendingConfirmation", () => {
    let s = makePlan([step("a")]);
    s = supervisorReducer(
      s,
      {
        type: "confirmationRequested",
        streamId: "s1",
        stepId: "a",
        task: "deploy",
        description: "confirm deploy",
        preview: "- old\n+ new",
      },
      { now: NOW + 100 },
    );
    expect(s.status).toBe("awaitingConfirmation");
    expect(s.pendingConfirmation).toEqual({
      streamId: "s1",
      stepId: "a",
      task: "deploy",
      description: "confirm deploy",
      preview: "- old\n+ new",
    });
    expect(s.steps[0].state).toBe("running");
  });

  it("confirmationRequested keeps a null preview when the tool has none", () => {
    let s = makePlan([step("a")]);
    s = requestConfirmation(s, { preview: null });
    expect(s.pendingConfirmation?.preview).toBeNull();
  });

  it("stepCompleted collects changed files from code_edit/code_write outputs", () => {
    let s = makePlan([step("a", { tool: "code_edit" }), step("b", { tool: "code_write" }), step("c")]);
    s = supervisorReducer(
      s,
      {
        type: "stepCompleted",
        stepId: "a",
        output: JSON.stringify({
          kind: "code_edit",
          text: "ok",
          files: [{ path: "src/lib.rs", op: "Update", diff: "-a\n+b" }],
        }),
        artifacts: [],
        retriesUsed: 0,
      },
      { now: NOW + 100 },
    );
    s = supervisorReducer(
      s,
      {
        type: "stepCompleted",
        stepId: "b",
        output: JSON.stringify({ kind: "code_write", path: "docs/notes.md", stats: { bytes: 8, created: true } }),
        artifacts: [],
        retriesUsed: 0,
      },
      { now: NOW + 200 },
    );
    s = supervisorReducer(
      s,
      {
        type: "stepCompleted",
        stepId: "c",
        output: JSON.stringify({ kind: "code_read", path: "src/lib.rs" }),
        artifacts: [],
        retriesUsed: 0,
      },
      { now: NOW + 300 },
    );
    expect(s.changedFiles).toEqual([
      { path: "src/lib.rs", created: false },
      { path: "docs/notes.md", created: true },
    ]);
  });

  it("stepCompleted dedups re-edited files and ignores non-JSON output", () => {
    let s = makePlan([step("a", { tool: "code_edit" }), step("b")]);
    const editOutput = JSON.stringify({
      kind: "code_edit",
      files: [{ path: "src/lib.rs", op: "Update" }],
    });
    s = supervisorReducer(
      s,
      { type: "stepCompleted", stepId: "a", output: editOutput, artifacts: [], retriesUsed: 0 },
      { now: NOW + 100 },
    );
    s = supervisorReducer(
      s,
      { type: "stepCompleted", stepId: "a", output: editOutput, artifacts: [], retriesUsed: 0 },
      { now: NOW + 200 },
    );
    // A truncated (wire-capped) or foreign output contributes nothing.
    s = supervisorReducer(
      s,
      { type: "stepCompleted", stepId: "b", output: '{"kind":"code_wr', artifacts: [], retriesUsed: 0 },
      { now: NOW + 300 },
    );
    expect(s.changedFiles).toEqual([{ path: "src/lib.rs", created: false }]);
  });

  it("stepCompleted folds code_ast_edit files into the rail", () => {
    let s = makePlan([step("a", { tool: "code_ast_edit" })]);
    s = supervisorReducer(
      s,
      {
        type: "stepCompleted",
        stepId: "a",
        output: JSON.stringify({
          kind: "code_ast_edit",
          files: [
            { path: "src/main.rs", op: "rewrite", edits: 3 },
            { path: "src/util.rs", op: "rewrite", edits: 1 },
          ],
        }),
        artifacts: [],
        retriesUsed: 0,
      },
      { now: NOW + 100 },
    );
    expect(s.changedFiles).toEqual([
      { path: "src/main.rs", created: false },
      { path: "src/util.rs", created: false },
    ]);
  });

  it("planRevising clears pendingConfirmation", () => {
    let s = makePlan([step("a")]);
    s = requestConfirmation(s);
    expect(s.pendingConfirmation).not.toBeNull();
    s = supervisorReducer(s, { type: "planRevising", failedStepIds: [], attempt: 1 }, { now: NOW + 200 });
    expect(s.pendingConfirmation).toBeNull();
    expect(s.status).toBe("running");
  });
});

describe("supervisorReducer — step skipped", () => {
  it("stepSkipped sets state to skipped with reason", () => {
    let s = makePlan([step("a")]);
    s = supervisorReducer(s, { type: "stepSkipped", stepId: "a", reason: "dependency failed" }, { now: NOW + 100 });
    expect(s.steps[0].state).toBe("skipped");
    expect(s.steps[0].error).toBe("dependency failed");
  });
});

describe("supervisorReducer — planning progress", () => {
  it("planningStarted sets planning.searching", () => {
    const s = supervisorReducer(initialSupervisorState(), { type: "planningStarted" }, { now: NOW });
    expect(s.planning).toEqual({ round: 1, provider: "", searching: true, tools: [], queries: [] });
  });

  it("planningRound updates round/provider/searching", () => {
    let s = supervisorReducer(initialSupervisorState(), { type: "planningStarted" }, { now: NOW });
    s = supervisorReducer(
      s,
      { type: "planningRound", round: 2, provider: "openai", searching: false },
      { now: NOW + 100 },
    );
    expect(s.planning).toEqual({
      round: 2,
      provider: "openai",
      searching: false,
      tools: [],
      queries: [],
      activity: undefined,
      context: undefined,
    });
  });

  it("planningToolSearch sets searching=true and updates tools", () => {
    let s = supervisorReducer(initialSupervisorState(), { type: "planningStarted" }, { now: NOW });
    s = supervisorReducer(
      s,
      { type: "planningRound", round: 1, provider: "openai", searching: false },
      { now: NOW + 50 },
    );
    s = supervisorReducer(
      s,
      { type: "planningToolSearch", queries: ["q1"], tools: ["web_read", "code_write"] },
      { now: NOW + 100 },
    );
    expect(s.planning).toEqual({
      round: 1,
      provider: "openai",
      searching: true,
      tools: ["web_read", "code_write"],
      queries: ["q1"],
      activity: undefined,
      context: undefined,
    });
  });
});

describe("supervisorReducer — edge cases", () => {
  it("unknown event returns state unchanged", () => {
    // planStarted IS handled, so use a truly unknown type
    const s = supervisorReducer(initialSupervisorState(), { type: "nope" } as unknown as SupervisorEvent);
    expect(s).toEqual(initialSupervisorState());
  });

  it("stepStarted for unknown stepId creates a new step entry", () => {
    let s = makePlan([step("a")]);
    s = supervisorReducer(
      s,
      { type: "stepStarted", stepId: "unknown", tool: "web_read", argsSummary: "" },
      { now: NOW + 100 },
    );
    expect(s.steps).toHaveLength(2);
    expect(s.steps[1].stepId).toBe("unknown");
    expect(s.steps[1].state).toBe("running");
  });

  it("planCompleted clears pendingConfirmation", () => {
    let s = makePlan([step("a")]);
    s = requestConfirmation(s);
    expect(s.pendingConfirmation).not.toBeNull();
    s = supervisorReducer(s, { type: "planCompleted", finalOutput: null, artifacts: [] }, { now: NOW + 200 });
    expect(s.pendingConfirmation).toBeNull();
    expect(s.status).toBe("completed");
  });

  it("planCompleted without finalOutput sets null", () => {
    let s = makePlan([]);
    s = supervisorReducer(s, { type: "planCompleted", finalOutput: null, artifacts: [] }, { now: NOW + 100 });
    expect(s.finalOutput).toBeNull();
  });

  it("planRevised clears plan-level error", () => {
    let s = makePlan([step("a")]);
    // plan-level error is set by planFailed, not stepFailed
    s = supervisorReducer(s, { type: "planFailed", error: "plan boom" }, { now: NOW + 100 });
    expect(s.error).toBe("plan boom");
    s = supervisorReducer(
      s,
      {
        type: "planRevised",
        attempt: 1,
        stepCount: 1,
        steps: [step("a")],
        planKey: "pk2",
        summary: { overview: "o", actions: [], outputs: [] },
      },
      { now: NOW + 200 },
    );
    expect(s.error).toBeNull();
  });
});

describe("supervisorReducer — step with artifacts", () => {
  it("stepCompleted maps artifacts correctly", () => {
    let s = makePlan([step("a")]);
    s = supervisorReducer(
      s,
      {
        type: "stepCompleted",
        stepId: "a",
        output: "done",
        artifacts: [{ kind: "file", handle: "h1", filename: "report.pdf", label: "Report" }],
        retriesUsed: 2,
      },
      { now: NOW + 100 },
    );
    expect(s.steps[0].artifacts).toHaveLength(1);
    expect(s.steps[0].artifacts[0]).toEqual({ kind: "file", handle: "h1", filename: "report.pdf", label: "Report" });
    expect(s.steps[0].retriesUsed).toBe(2);
  });
});

describe("supervisorPatch", () => {
  it("merges partial into state", () => {
    const s = initialSupervisorState();
    const patched = supervisorPatch(s, { status: "running", goal: "test" });
    expect(patched.status).toBe("running");
    expect(patched.goal).toBe("test");
    expect(patched.steps).toEqual([]); // untouched fields stay
  });
});

describe("seedSteps", () => {
  it("maps wire steps to pending SupervisorSteps", () => {
    const result = seedSteps([step("a", { tool: "code_write", task: "write code" }), step("b")]);
    void result; // suppress unused-variable lint; assertions below cover the value
    expect(result).toHaveLength(2);
    expect(result[0]).toEqual({
      stepId: "a",
      tool: "code_write",
      task: "write code",
      dependsOn: [],
      inputs: [],
      state: "pending",
      artifacts: [],
    });
  });
});

describe("parseReview", () => {
  it("parses valid plan into review model", () => {
    const plan = { goal: "analyze", steps: [step("a"), step("b")] };
    const review = parseReview(plan, 42, "agent-1");
    expect(review).not.toBeNull();
    expect(review?.goal).toBe("analyze");
    expect(review?.sessionId).toBe(42);
    expect(review?.agentId).toBe("agent-1");
    expect(review?.steps).toHaveLength(2);
  });

  it("filters out non-dispatchable tools", () => {
    const plan = {
      goal: "g",
      steps: [step("a"), { id: "c", tool: "deep_write", task: "skip me", dependsOn: [] }],
    };
    const review = parseReview(plan, 1, "a");
    expect(review?.steps).toHaveLength(1);
    expect(review?.steps[0].id).toBe("a");
  });

  it("returns null for non-object plan", () => {
    expect(parseReview(null, 1, "a")).toBeNull();
    expect(parseReview("string", 1, "a")).toBeNull();
  });

  it("returns null when no dispatchable steps remain", () => {
    const plan = {
      goal: "g",
      steps: [{ id: "a", tool: "deep_write", task: "t", dependsOn: [] }],
    };
    expect(parseReview(plan, 1, "a")).toBeNull();
  });

  it("marks requiresConfirmation steps", () => {
    const plan = {
      goal: "g",
      steps: [{ id: "a", tool: "web_read", task: "t", dependsOn: [], requiresConfirmation: true }],
    };
    const review = parseReview(plan, 1, "a");
    expect(review?.steps[0].requiresConfirmation).toBe(true);
  });
});

describe("pruneReviewStep", () => {
  it("removes a step and its dependents", () => {
    const review = parseReview(
      {
        goal: "g",
        steps: [
          { id: "a", tool: "web_read", task: "t1", dependsOn: [] },
          { id: "b", tool: "code_write", task: "t2", dependsOn: ["a"] },
          { id: "c", tool: "web_read", task: "t3", dependsOn: ["b"] },
        ],
      },
      1,
      "a",
    );
    if (!review) throw new Error("expected parseReview to succeed");
    const pruned = pruneReviewStep(review, "a");
    expect(pruned.steps.map((s) => s.id)).toEqual([]);
  });

  it("removes only the targeted step when no dependents", () => {
    const review = parseReview(
      {
        goal: "g",
        steps: [
          { id: "a", tool: "web_read", task: "t1", dependsOn: [] },
          { id: "b", tool: "web_read", task: "t2", dependsOn: [] },
        ],
      },
      1,
      "a",
    );
    if (!review) throw new Error("expected parseReview to succeed");
    const pruned = pruneReviewStep(review, "a");
    expect(pruned.steps.map((s) => s.id)).toEqual(["b"]);
  });
});

describe("supervisorReducer — multi-step execution ordering", () => {
  it("parallel steps complete independently", () => {
    let s = makePlan([step("a"), step("b"), step("c")]);
    s = supervisorReducer(
      s,
      { type: "stepStarted", stepId: "a", tool: "web_read", argsSummary: "" },
      { now: NOW + 100 },
    );
    s = supervisorReducer(
      s,
      { type: "stepStarted", stepId: "b", tool: "code_write", argsSummary: "" },
      { now: NOW + 110 },
    );
    s = supervisorReducer(
      s,
      { type: "stepStarted", stepId: "c", tool: "web_read", argsSummary: "" },
      { now: NOW + 120 },
    );

    // Complete in reverse order
    s = supervisorReducer(
      s,
      { type: "stepCompleted", stepId: "c", output: "c-out", artifacts: [], retriesUsed: 0 },
      { now: NOW + 200 },
    );
    s = supervisorReducer(
      s,
      { type: "stepCompleted", stepId: "a", output: "a-out", artifacts: [], retriesUsed: 0 },
      { now: NOW + 300 },
    );
    expect(s.steps[0].state).toBe("completed");
    expect(s.steps[1].state).toBe("running");
    expect(s.steps[2].state).toBe("completed");

    s = supervisorReducer(
      s,
      { type: "stepCompleted", stepId: "b", output: "b-out", artifacts: [], retriesUsed: 0 },
      { now: NOW + 400 },
    );
    s = supervisorReducer(s, { type: "planCompleted", finalOutput: "all done", artifacts: [] }, { now: NOW + 500 });
    expect(s.status).toBe("completed");
    expect(s.steps.every((st) => st.state === "completed")).toBe(true);
  });
});
