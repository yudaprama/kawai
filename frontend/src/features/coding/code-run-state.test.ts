import { describe, expect, it } from "vitest";
import {
  codeRunReducer,
  codeRunOutcome,
  codeTurnOutcome,
  formatClock,
  formatTokenCount,
  formatTurnDuration,
  initialCodeRunState,
  type CodeRunAction,
  type CodeRunState,
  type CodeRunTurn,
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
      { type: "toolCall", id: "call-3", tool: "code_ast_edit", args: "{}" },
      {
        type: "toolResult",
        id: "call-3",
        tool: "code_ast_edit",
        ok: true,
        elapsedMs: 7,
        output: JSON.stringify({
          kind: "code_ast_edit",
          files: [{ path: "src/app.tsx" }, { path: "src/lib.rs" }],
        }),
      },
    ]);
    expect(state.changedFiles).toEqual([
      { path: "new.ts", created: true },
      { path: "src/app.tsx", created: false },
      { path: "src/lib.rs", created: false },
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
        inputTokens: 1200,
        outputTokens: 300,
      },
    ]);
    expect(state.summary).toEqual({
      stopReason: "answered",
      rounds: 2,
      toolCalls: 1,
      files: ["a.ts"],
      elapsedMs: 1500,
      inputTokens: 1200,
      outputTokens: 300,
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

describe("streaming + compaction (batch 1)", () => {
  it("textDelta accumulates streamText and answer replaces it", () => {
    const state = fold([
      started(),
      { type: "round", index: 1, maxRounds: 24 },
      { type: "textDelta", text: "Working" },
      { type: "textDelta", text: " on it." },
      { type: "answer", text: "Working on it." },
    ]);
    expect(state.streamText).toBe("");
    expect(state.answer).toBe("Working on it.");
  });

  it("a new round clears the prior round's stream", () => {
    const state = fold([
      started(),
      { type: "textDelta", text: "round one prose" },
      { type: "round", index: 2, maxRounds: 24 },
    ]);
    expect(state.streamText).toBe("");
  });

  it("a tool call clears the pre-marker prose", () => {
    const state = fold([
      started(),
      { type: "textDelta", text: "Let me check" },
      { type: "toolCall", id: "call-1", tool: "code_glob", args: "{}" },
    ]);
    expect(state.streamText).toBe("");
    expect(state.tools).toHaveLength(1);
  });

  it("compacted counts summarization passes", () => {
    const state = fold([started(), { type: "compacted", summarized: 5 }, { type: "compacted", summarized: 3 }]);
    expect(state.compactions).toBe(2);
  });
});

describe("persisted turns", () => {
  const turn = {
    goal: "add a helper",
    answer: "Done — helper added.",
    error: null,
    stopReason: "answered",
    rounds: 3,
    tools: [{ tool: "code_edit", args: "{}", ok: true, elapsedMs: 8, output: "{}" }],
    changedFiles: [{ path: "src/a.ts", created: false }],
  } satisfies CodeRunTurn;

  it("codeTurnOutcome derives the same outcomes the live fold does", () => {
    expect(codeTurnOutcome(turn)).toEqual({ kind: "answered", text: "Done — helper added." });
    expect(codeTurnOutcome({ ...turn, answer: null, error: "model died" })).toEqual({
      kind: "failed",
      message: "model died",
    });
    expect(codeTurnOutcome({ ...turn, answer: null, stopReason: "maxRounds", rounds: 8 })).toEqual({
      kind: "limit",
      reason: "rounds",
      rounds: 8,
    });
  });
});

describe("thinking preview (cloud reasoning)", () => {
  it("replaces the tail and survives toolCall", () => {
    const s1 = fold([started(), { type: "thinking", text: "reading the task" }]);
    expect(s1.thinking).toBe("reading the task");
    // Replace semantics — the backend carries the full retained tail.
    const s2 = codeRunReducer(s1, { type: "thinking", text: "reading the task carefully" });
    expect(s2.thinking).toBe("reading the task carefully");
    // The block stays above the tool cards it produced.
    const s3 = codeRunReducer(s2, { type: "toolCall", id: "c1", tool: "code_glob", args: "{}" });
    expect(s3.thinking).toBe("reading the task carefully");
  });

  it("clears when the next round opens", () => {
    const s = fold([
      started(),
      { type: "thinking", text: "old round tail" },
      { type: "toolCall", id: "c1", tool: "code_glob", args: "{}" },
      { type: "toolResult", id: "c1", tool: "code_glob", ok: true, elapsedMs: 1, output: "{}" },
      { type: "round", index: 2, maxRounds: 6 },
    ]);
    expect(s.thinking).toBe("");
  });
});

describe("turn stats formatting", () => {
  it("formats token counts compactly", () => {
    expect(formatTokenCount(0)).toBe("0");
    expect(formatTokenCount(842)).toBe("842");
    expect(formatTokenCount(1200)).toBe("1.2K");
    expect(formatTokenCount(71_400)).toBe("71K");
    expect(formatTokenCount(2_400_000)).toBe("2.4M");
  });

  it("formats turn durations", () => {
    expect(formatTurnDuration(520)).toBe("520ms");
    expect(formatTurnDuration(14_900)).toBe("14.9s");
    expect(formatTurnDuration(64_000)).toBe("1m 04s");
  });
});

describe("round usage metering", () => {
  it("replaces per round and resets on a new run", () => {
    const base: CodeRunAction[] = [
      { type: "started", goal: "g", maxRounds: 4, tier: "cloud" },
      { type: "round", index: 1, maxRounds: 4 },
      { type: "usage", inputTokens: 120, outputTokens: 30, contextChars: 4000, maxContextChars: 96_000 },
    ];
    expect(fold(base).usage).toEqual({
      inputTokens: 120,
      outputTokens: 30,
      contextChars: 4000,
      maxContextChars: 96_000,
    });
    // The next round replaces the metering wholesale (cumulative totals).
    const next = fold([
      ...base,
      { type: "usage", inputTokens: 320, outputTokens: 70, contextChars: 9000, maxContextChars: 96_000 },
    ]);
    expect(next.usage?.inputTokens).toBe(320);
    // A new run starts null.
    const fresh = fold([{ type: "started", goal: "g2", maxRounds: 4, tier: "cloud" }]);
    expect(fresh.usage).toBeNull();
  });
});

describe("streaming call preview", () => {
  it("holds the newest preview, clears on toolCall, round, and answer", () => {
    const base: CodeRunAction[] = [
      { type: "started", goal: "g", maxRounds: 4, tier: "device" },
      { type: "round", index: 1, maxRounds: 4 },
      { type: "toolPreview", index: 0, tool: "code_edit", args: '{"path":"a.ts"}' },
    ];
    expect(fold(base).preview).toEqual({ tool: "code_edit", args: '{"path":"a.ts"}' });
    // A later fence replaces the held one.
    expect(fold([...base, { type: "toolPreview", index: 1, tool: "code_write", args: "{}" }]).preview?.tool).toBe(
      "code_write",
    );
    // The real dispatch clears it and opens the card.
    const dispatched = fold([
      ...base,
      { type: "toolPreview", index: 1, tool: "code_write", args: "{}" },
      { type: "toolCall", id: "call-1", tool: "code_write", args: "{}" },
    ]);
    expect(dispatched.preview).toBeNull();
    expect(dispatched.tools).toHaveLength(1);
    // A new round or the answer clears it too.
    expect(fold([...base, { type: "round", index: 2, maxRounds: 4 }]).preview).toBeNull();
    expect(fold([...base, { type: "answer", text: "done" }]).preview).toBeNull();
  });
});

describe("formatClock", () => {
  it("renders mm:ss, zero-padded, and h:mm:ss past the hour", () => {
    expect(formatClock(0)).toBe("00:00");
    expect(formatClock(83_400)).toBe("01:23");
    expect(formatClock(3_753_000)).toBe("1:02:33");
  });
});

describe("tool intent", () => {
  it("rides the toolCall and survives into the settled entry", () => {
    const state = fold([
      started(),
      { type: "toolCall", id: "call-1", tool: "code_read", args: "{}", intent: "  read the config  " },
      { type: "toolResult", id: "call-1", tool: "code_read", ok: true, elapsedMs: 3, output: "{}" },
    ]);
    expect(state.tools[0].intent).toBe("read the config");
  });

  it("an empty intent is dropped", () => {
    const state = fold([started(), { type: "toolCall", id: "call-1", tool: "code_read", args: "{}", intent: "   " }]);
    expect(state.tools[0].intent).toBeUndefined();
  });
});

describe("vibe worker progress", () => {
  it("folds the per-channel trace and clears it when the worker call settles", () => {
    const t0 = 1_000_000;
    const state = (
      [
        started("vibe"),
        { type: "vibeProgress", worker: "w1", kind: "tool", text: "code_write\nsrc/a.ts" },
        { type: "vibeProgress", worker: "w1", kind: "text", text: "wrote hello.txt" },
        { type: "vibeProgress", worker: "w2", kind: "preview", text: "code_glob" },
      ] as CodeRunAction[]
    ).reduce<CodeRunState>((s, a) => codeRunReducer(s, a, t0), initialCodeRunState());
    expect(state.vibeProgress.w1).toEqual({
      tool: "code_write",
      thinking: "",
      text: "wrote hello.txt",
      startedAtMs: t0,
      updatedAtMs: t0,
      events: 2,
    });
    expect(state.vibeProgress.w2).toEqual({
      tool: "code_glob",
      thinking: "",
      text: "",
      startedAtMs: t0,
      updatedAtMs: t0,
      events: 1,
    });
    const settled = codeRunReducer(state, {
      type: "toolResult",
      id: "c1",
      tool: "vibe_spawn",
      ok: true,
      elapsedMs: 100,
      output: "{}",
    });
    expect(settled.vibeProgress).toEqual({});
  });

  it("replaces each channel, never appends, and stamps the age clock origin once", () => {
    const t0 = 1_000_000;
    const t1 = 1_500_000;
    const state = (
      [
        { type: "vibeProgress", worker: "w1", kind: "text", text: "first" },
        { type: "vibeProgress", worker: "w1", kind: "text", text: "second" },
        { type: "vibeProgress", worker: "w1", kind: "thinking", text: "plan the edit" },
      ] as CodeRunAction[]
    ).reduce<CodeRunState>((s, a, i) => codeRunReducer(s, a, i === 0 ? t0 : t1), initialCodeRunState());
    expect(state.vibeProgress.w1.text).toBe("second");
    expect(state.vibeProgress.w1.thinking).toBe("plan the edit");
    expect(state.vibeProgress.w1.startedAtMs).toBe(t0);
    expect(state.vibeProgress.w1.updatedAtMs).toBe(t1);
    expect(state.vibeProgress.w1.events).toBe(3);
  });

  it("the tool label collapses to one capped line", () => {
    const state = fold([
      started("vibe"),
      { type: "vibeProgress", worker: "w1", kind: "tool", text: `${"x".repeat(300)}\nsecond line` },
    ]);
    expect(state.vibeProgress.w1?.tool?.length).toBeLessThanOrEqual(120);
    expect(state.vibeProgress.w1?.tool?.endsWith("…")).toBe(true);
    expect(state.vibeProgress.w1?.tool).not.toContain("second");
  });

  it("keeps a bounded tail for long streaming text", () => {
    const state = fold([started("vibe"), { type: "vibeProgress", worker: "w1", kind: "text", text: "x".repeat(3000) }]);
    expect(state.vibeProgress.w1?.text?.length).toBe(1200);
  });
});
