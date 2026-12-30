import { describe, expect, it } from "vitest";

import {
  applyFileToken,
  filterCommands,
  parseComposerToken,
  parseVibeDirective,
  type CodeCommand,
} from "./composer-commands";

/** omp's `/vibe <directive>` parse: the command enters the mode AND submits
 *  the directive in one line; bare `/vibe` is the toggle; anything else is
 *  not a vibe command at all. */
describe("parseVibeDirective", () => {
  it("a directive after the command becomes the text to submit", () => {
    expect(parseVibeDirective("/vibe fix the parser tests")).toEqual({
      kind: "directive",
      text: "fix the parser tests",
    });
    expect(parseVibeDirective("  /vibe   migrate the config  ")).toEqual({
      kind: "directive",
      text: "migrate the config",
    });
    expect(parseVibeDirective("/vibe\nmulti\nline")).toEqual({ kind: "directive", text: "multi\nline" });
  });

  it("bare /vibe (whitespace only) is the toggle", () => {
    expect(parseVibeDirective("/vibe")).toEqual({ kind: "toggle" });
    expect(parseVibeDirective("  /vibe  ")).toEqual({ kind: "toggle" });
  });

  it("anything else is not a vibe command", () => {
    expect(parseVibeDirective("fix the parser")).toBeNull();
    expect(parseVibeDirective("/undo")).toBeNull();
    expect(parseVibeDirective("/vibes fix it")).toBeNull();
    expect(parseVibeDirective("")).toBeNull();
  });
});

/** Pins for the composer autocomplete's deterministic half: the token the
 *  caret sits in decides command vs file vs none; `/` only opens at message
 *  start; the token boundaries are whitespace. */
describe("parseComposerToken", () => {
  it("opens command mode only when / starts the message", () => {
    expect(parseComposerToken("/und", 4)).toEqual({ mode: "command", fragment: "und", start: 0, end: 4 });
    expect(parseComposerToken("fix /und", 8)).toEqual({ mode: "none" });
    expect(parseComposerToken("/", 1)).toEqual({ mode: "command", fragment: "", start: 0, end: 1 });
  });

  it("closes the token at whitespace, so a space after / ends command mode", () => {
    expect(parseComposerToken("/undo fix the bug", 7)).toEqual({ mode: "none" });
    // caret back inside the first word re-opens it (the token is the whole word)
    expect(parseComposerToken("/undo fix", 3)).toEqual({ mode: "command", fragment: "undo", start: 0, end: 5 });
  });

  it("opens file mode at @ anywhere, fragment after the @", () => {
    expect(parseComposerToken("read @src/ma", 12)).toEqual({ mode: "file", fragment: "src/ma", start: 5, end: 12 });
    expect(parseComposerToken("read @", 6)).toEqual({ mode: "file", fragment: "", start: 5, end: 6 });
    expect(parseComposerToken("email me @", 10)).toEqual({ mode: "file", fragment: "", start: 9, end: 10 });
  });

  it("caret on whitespace or empty input is none", () => {
    expect(parseComposerToken("", 0)).toEqual({ mode: "none" });
    expect(parseComposerToken("a b", 1)).toEqual({ mode: "none" });
    expect(parseComposerToken("a b", 3)).toEqual({ mode: "none" });
  });
});

describe("filterCommands", () => {
  const commands: CodeCommand[] = [
    { name: "undo", description: "u", run: () => {} },
    { name: "diff", description: "d", run: () => {} },
    { name: "recap", description: "r", run: () => {} },
  ];

  it("empty fragment shows everything; prefix filters case-insensitively", () => {
    expect(filterCommands(commands, "")).toHaveLength(3);
    expect(filterCommands(commands, "un").map((c) => c.name)).toEqual(["undo"]);
    expect(filterCommands(commands, "UN").map((c) => c.name)).toEqual(["undo"]);
    expect(filterCommands(commands, "x")).toEqual([]);
  });
});

describe("applyFileToken", () => {
  it("replaces the @token with the path + trailing space and moves the caret", () => {
    const applied = applyFileToken("read @src/ma carefully", 5, 12, "src/main.rs");
    // the author's own space after the token is kept — no separator added
    expect(applied.text).toBe("read src/main.rs carefully");
    expect(applied.caret).toBe(16);
  });

  it("works when the token is the whole input", () => {
    const applied = applyFileToken("@R", 0, 2, "README.md");
    expect(applied.text).toBe("README.md ");
    expect(applied.caret).toBe(10);
  });
});
