import { describe, expect, it } from "vitest";

import { formatRunAge, runOutcome, type RunSummary } from "./run-history";

/** Pins for the session browser's pure half: compact age tokens and the
 *  outcome class the row chips color by. */
const summary = (over: Partial<RunSummary>): RunSummary => ({
  runId: "run-1",
  updatedAt: 1_000,
  goal: "fix the parser",
  turns: 2,
  toolCalls: 9,
  changedFiles: 3,
  inputTokens: 0,
  outputTokens: 0,
  elapsedMs: 0,
  stopReason: "answered",
  error: null,
  ...over,
});

describe("formatRunAge", () => {
  const now = 3_600_000; // 1h
  it("buckets into now / minutes / hours / days", () => {
    expect(formatRunAge(now, now)).toBe("now");
    expect(formatRunAge(now - 5 * 60_000, now)).toBe("5m");
    expect(formatRunAge(now - 90 * 60_000, now)).toBe("1h");
    expect(formatRunAge(now - 150 * 60_000, now)).toBe("2h");
    expect(formatRunAge(now - 26 * 3_600_000, now)).toBe("1d");
    expect(formatRunAge(now - 40 * 24 * 3_600_000, now)).toBe("40d");
  });

  it("clamps ancient runs and ignores clock skew", () => {
    expect(formatRunAge(now - 400 * 24 * 3_600_000, now)).toBe("99d");
    expect(formatRunAge(now + 10_000, now)).toBe("now");
  });
});

describe("runOutcome", () => {
  it("answered is ok, limits are limit, errors are err", () => {
    expect(runOutcome(summary({}))).toBe("ok");
    expect(runOutcome(summary({ stopReason: "maxRounds" }))).toBe("limit");
    expect(runOutcome(summary({ stopReason: "timeBudget" }))).toBe("limit");
    expect(runOutcome(summary({ stopReason: "stopped" }))).toBe("limit");
    expect(runOutcome(summary({ stopReason: "modelError", error: "boom" }))).toBe("err");
    // An error rides any stop reason — err wins.
    expect(runOutcome(summary({ stopReason: "answered", error: "late failure" }))).toBe("err");
  });
});
