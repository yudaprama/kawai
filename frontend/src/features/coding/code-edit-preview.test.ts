import { describe, expect, it } from "vitest";

import { deriveEditPreview } from "./code-edit-preview";

/** Pins for the args-derived diff preview (omp's presenter model): replace
 *  edits render -/+ pairs, write renders + content, shell renders the
 *  command, and every foreign shape stays null. */
const json = (v: unknown): string => JSON.stringify(v);

describe("deriveEditPreview", () => {
  it("code_edit: edits[] pairs render -old/+new with the path", () => {
    const preview = deriveEditPreview(
      "code_edit",
      json({
        path: "src/a.ts",
        edits: [
          { old_string: "const a = 1;", new_string: "const a = 2;\nconst b = 3;" },
          { old_string: "gone", new_string: "here" },
        ],
      }),
    );
    expect(preview?.path).toBe("src/a.ts");
    expect(preview?.lines.map((l) => l.text)).toEqual([
      "-const a = 1;",
      "+const a = 2;",
      "+const b = 3;",
      "-gone",
      "+here",
    ]);
    expect(preview?.truncated).toBe(false);
  });

  it("code_edit: single old/new pair and patch-mode diff text", () => {
    const single = deriveEditPreview("code_edit", json({ path: "a", old_string: "x", new_string: "y" }));
    expect(single?.lines.map((l) => l.text)).toEqual(["-x", "+y"]);
    const patch = deriveEditPreview(
      "code_edit",
      json({ path: "a", mode: "patch", diff: "--- a\n+++ b\n@@ -1 +1 @@\n-old\n+new" }),
    );
    expect(patch?.lines.map((l) => l.text)).toContain("+new");
    expect(patch?.lines.map((l) => l.text)).toContain("@@ -1 +1 @@");
  });

  it("code_write: the whole content is added", () => {
    const preview = deriveEditPreview("code_write", json({ path: "new.rs", content: "fn main() {}\nfn x() {}" }));
    expect(preview?.path).toBe("new.rs");
    expect(preview?.lines.map((l) => l.text)).toEqual(["+fn main() {}", "+fn x() {}"]);
  });

  it("code_ast_edit: ops render -pat/+out; code_shell renders the command", () => {
    const ast = deriveEditPreview(
      "code_ast_edit",
      json({ paths: ["a.rs", "b.rs"], ops: [{ pat: "foo()", out: "bar()" }] }),
    );
    expect(ast?.path).toBe("a.rs");
    expect(ast?.lines.map((l) => l.text)).toEqual(["-foo()", "+bar()"]);
    const shell = deriveEditPreview("code_shell", json({ command: "cargo test" }));
    expect(shell?.lines.map((l) => l.text)).toEqual(["$ cargo test"]);
  });

  it("caps at 40 lines and reports the cut", () => {
    const lines = Array.from({ length: 60 }, (_, i) => `line ${i}`).join("\n");
    const preview = deriveEditPreview("code_write", json({ path: "big", content: lines }));
    expect(preview?.lines).toHaveLength(40);
    expect(preview?.truncated).toBe(true);
  });

  it("read tools and junk stay null", () => {
    expect(deriveEditPreview("code_read", json({ path: "a" }))).toBeNull();
    expect(deriveEditPreview("code_edit", "not json")).toBeNull();
    expect(deriveEditPreview("code_edit", undefined)).toBeNull();
    expect(deriveEditPreview("code_edit", json({ path: "a" }))).toBeNull();
    expect(deriveEditPreview("code_write", json({ path: "a", content: 42 }))).toBeNull();
  });
});
