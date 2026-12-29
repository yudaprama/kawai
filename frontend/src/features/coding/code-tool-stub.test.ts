import { describe, expect, it } from "vitest";

import { codeToolStub } from "./code-tool-stub";

/**
 * Pins for the tool cards' result stub (the omp `⎿` line): each code-tier
 * envelope's headline fact survives, and garbage/unknown output stays null so
 * the card keeps its head-only look instead of rendering junk.
 */
const envelope = (obj: unknown): string => JSON.stringify(obj);

describe("codeToolStub", () => {
  it("code_read: line count, dir entries, and the summary flag", () => {
    expect(codeToolStub("code_read", envelope({ totalLines: 120 }))).toBe("120 lines");
    expect(codeToolStub("code_read", envelope({ entries: [{}, {}, {}] }))).toBe("3 entries");
    expect(codeToolStub("code_read", envelope({ summary: true, totalLines: 84, elided: [1, 2] }))).toBe(
      "summary · 84 lines · 2 elided",
    );
  });

  it("code_grep: match + file counts, truncation flagged", () => {
    expect(codeToolStub("code_grep", envelope({ totalMatches: 12, filesWithMatches: 3 }))).toBe("12 matches · 3 files");
    expect(codeToolStub("code_grep", envelope({ totalMatches: 200, filesWithMatches: 9, truncated: true }))).toBe(
      "200 matches · 9 files (truncated)",
    );
  });

  it("code_edit: per-file +/− stats from the diff text, capped with +N more", () => {
    const diff = (plus: number, minus: number) =>
      [
        "@@ -1,2 +1,3 @@",
        ...Array.from({ length: plus }, () => "+added"),
        ...Array.from({ length: minus }, () => "-removed"),
        " context",
      ].join("\n");
    expect(
      codeToolStub(
        "code_edit",
        envelope({
          files: [
            { path: "src/a.ts", diff: diff(12, 3) },
            { path: "src/b.ts", diff: diff(1, 0) },
            { path: "src/c.ts", diff: diff(2, 2) },
          ],
        }),
      ),
    ).toBe("+12 −3 src/a.ts · +1 −0 src/b.ts · +1 more");
  });

  it("code_write: created flag + byte fact", () => {
    expect(codeToolStub("code_write", envelope({ stats: { bytes: 842, created: true } }))).toBe("created · 842 B");
    expect(codeToolStub("code_write", envelope({ stats: { bytes: 2048, created: false } }))).toBe("updated · 2.0 KB");
  });

  it("code_shell: exit code, timeout over exit", () => {
    expect(codeToolStub("code_shell", envelope({ exitCode: 0, ok: true }))).toBe("exit 0");
    expect(codeToolStub("code_shell", envelope({ exitCode: 1, ok: false }))).toBe("exit 1");
    expect(codeToolStub("code_shell", envelope({ exitCode: null, timedOut: true }))).toBe("timeout");
  });

  it("code_subagent: rounds, tools (count or list), files", () => {
    expect(codeToolStub("code_subagent", envelope({ rounds: 2, tools: 5, files: ["a", "b", "c"] }))).toBe(
      "2 rounds · 5 tools · 3 files",
    );
    expect(codeToolStub("code_subagent", envelope({ rounds: 1, tools: [{}, {}], files: [] }))).toBe(
      "1 rounds · 2 tools",
    );
  });

  it("non-code tools and junk output stay null", () => {
    expect(codeToolStub("media_3d_render", envelope({ ok: true }))).toBeNull();
    expect(codeToolStub("code_grep", "not json {")).toBeNull();
    expect(codeToolStub("code_grep", undefined)).toBeNull();
    expect(codeToolStub("code_grep", envelope({}))).toBeNull();
  });
});
