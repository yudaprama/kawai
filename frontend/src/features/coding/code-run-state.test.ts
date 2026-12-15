import { describe, expect, it } from "vitest";
import {
  codeRunReducer,
  codeRunOutcome,
  initialCodeRunState,
  type CodeRunAction,
  type CodeRunState,
} from "./code-run-state";

function fold(actions: CodeRunAction[]): CodeRunState {
  return actions.reduce<CodeRunState>((state, action) => codeRunReducer(state, action), initialCodeRunState());
}

function started(tier = "cloud", maxRounds = 24): CodeRunAction {
  return { type: "started", goal: "fix the bug", maxRounds, tier };
}

describe("codeRunReducer", () => {
  it("started resets a previous run and opens the new one", () => {
    const prev: CodeRunState = {
      ...initialCodeRunState(),
      round: 5,
      tools: [{ id: "call-1", tool: "code_read", args: "{}", state: "completed" }],
      answer: "old",
      changedFiles: [{ path: "a.ts", created: false }],
    };
    const next = codeRunReducer(prev, started("device", 8));
    expect(next.active).toBe(true);
    expect(next.done).toBe(false);
    expect(next.tier).toBe("device");
    expect(next.maxRounds).toBe(8);
    expect(next.round).toBe(0);
    expect(next.tools).toEqual([]);
    expect(next.answer).toBeNull();
    expect(next.changedFiles).toEqual([]);
  });

  it("round follows the event's index and cap", () => {
    const state = fold([started(), { type: "round", index: 2, maxRounds: 24 }]);
    expect(state.round).toBe(2);
    expect(state.maxRounds).toBe(24);
  });

  it("toolCall creates a running entry and toolResult settles it", () => {
    const state = fold([
      started(),
      { type: "toolCall", id: "call-1", tool: "code_glob", args: '{"pattern":"*.ts"}' },
      {
        type: "toolResult",
        id: "call-1",
        tool: "code_glob",
        ok: true,
        elapsedMs: 12,
        output: '{"kind":"code_glob","matches":["a.ts"]}',
      },
    ]);
    expect(state.tools).toHaveLength(1);
    expect(state.tools[0]).toMatchObject({
      id: "call-1",
      tool: "code_glob",
      state: "completed",
      ok: true,
      elapsedMs: 12,
    });
    expect(state.tools[0].args).toBe('{"pattern":"*.ts"}');
  });

  it("a failed tool result is recorded as failed, not fatal", () => {
    const state = fold([
      started(),
      { type: "toolCall", id: "call-1", tool: "code_edit", args: '{"path":"../x"}' },
      { type: "toolResult", id: "call-1", tool: "code_edit", ok: false, elapsedMs: 3, output: "ERROR: nope" },
    ]);
    expect(state.tools[0].state).toBe("failed");
    expect(state.tools[0].output).toBe("ERROR: nope");
  });

  it("changed files fold from write/edit envelopes, deduped in first-seen order", () => {
    const state = fold([
      started(),
      { type: "toolCall", id: "call-1", tool: "code_write", args: "{}" },
      {
        type: "toolResult",
        id: "call-1",
        tool: "code_write",
        ok: true,
        elapsedMs: 4,
        output: JSON.stringify({ kind: "code_write", path: "new.ts", stats: { created: true } }),
      },
      { type: "toolCall", id: "call-2", tool: "code_edit", args: "{}" },
      {
        type: "toolResult",
        id: "call-2",
        tool: "code_edit",
        ok: true,
        elapsedMs: 5,
        output: JSON.stringify({
          kind: "code_edit",
          files: [{ path: "new.ts" }, { path: "src/app.tsx" }],
        }),
      },
    ]);
    expect(state.changedFiles).toEqual([
      { path: "new.ts", created: true },
      { path: "src/app.tsx", created: false },
    ]);
  });

  it("answer is kept and streamDone settles without error", () => {
    const state = fold([started(), { type: "answer", text: "Done." }, { type: "streamDone" }]);
    expect(state.answer).toBe("Done.");
    expect(state.done).toBe(true);
    expect(state.active).toBe(false);
    expect(state.error).toBeNull();
  });

  it("error is terminal and carries the message", () => {
    const state = fold([started(), { type: "error", message: "no LLM available" }]);
    expect(state.done).toBe(true);
    expect(state.active).toBe(false);
    expect(state.error).toBe("no LLM available");
  });

  it("finished records the summary", () => {
    const state = fold([
      started(),
      { type: "answer", text: "ok" },
      {
        type: "finished",
        stopReason: "answered",
        rounds: 2,
        toolCalls: 1,
        files: ["a.ts"],
        elapsedMs: 1500,
      },
    ]);
    expect(state.summary).toEqual({
      stopReason: "answered",
      rounds: 2,
      toolCalls: 1,
      files: ["a.ts"],
      elapsedMs: 1500,
    });
    expect(state.done).toBe(true);
  });
});

describe("codeRunOutcome", () => {
  it("is null while the run is in flight", () => {
    const state = fold([started(), { type: "round", index: 1, maxRounds: 24 }]);
    expect(codeRunOutcome(state, false)).toBeNull();
  });

  it("answered when an answer arrived", () => {
    const state = fold([started(), { type: "answer", text: "Done." }, { type: "streamDone" }]);
    expect(codeRunOutcome(state, false)).toEqual({ kind: "answered", text: "Done." });
  });

  it("stopped when the user pressed Stop even if an answer exists", () => {
    const state = fold([started(), { type: "answer", text: "partial" }, { type: "streamDone" }]);
    expect(codeRunOutcome(state, true)).toEqual({ kind: "stopped" });
  });

  it("rounds limit when the round cap was reached without an answer", () => {
    const state = fold([started("device", 8), { type: "round", index: 8, maxRounds: 8 }, { type: "streamDone" }]);
    expect(codeRunOutcome(state, false)).toEqual({ kind: "limit", reason: "rounds", rounds: 8 });
  });

  it("time limit when the stream ended without an answer short of the cap", () => {
    const state = fold([started(), { type: "round", index: 3, maxRounds: 24 }, { type: "streamDone" }]);
    expect(codeRunOutcome(state, false)).toEqual({ kind: "limit", reason: "time", rounds: 3 });
  });

  it("failed carries the error message", () => {
    const state = fold([started(), { type: "error", message: "boom" }]);
    expect(codeRunOutcome(state, false)).toEqual({ kind: "failed", message: "boom" });
  });
});
