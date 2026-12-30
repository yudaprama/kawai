import { describe, expect, it } from "vitest";
import { PARTIAL_TAIL_MAX, cycleCardExpansion, partialPreviewTail } from "./card-controls";

describe("cycleCardExpansion", () => {
  it("cycles default → all expanded → all collapsed → default", () => {
    expect(cycleCardExpansion(null)).toBe(true);
    expect(cycleCardExpansion(true)).toBe(false);
    expect(cycleCardExpansion(false)).toBeNull();
  });
});

describe("partialPreviewTail", () => {
  it("returns null when there is no preview", () => {
    expect(partialPreviewTail(null)).toBeNull();
    expect(partialPreviewTail({ path: null, lines: [], truncated: false })).toBeNull();
  });

  it("renders the args-derived diff lines and flags line truncation", () => {
    expect(
      partialPreviewTail({
        path: "a.ts",
        lines: [
          { id: "l0", text: "+let x = 1;" },
          { id: "l1", text: "-let x = 0;" },
        ],
        truncated: true,
      }),
    ).toBe("+let x = 1;\n-let x = 0;\n…");
  });

  it("caps long previews at PARTIAL_TAIL_MAX with an overflow marker", () => {
    const line = `+${"a".repeat(3000)}`;
    const out = partialPreviewTail({ path: null, lines: [{ id: "l0", text: line }], truncated: false });
    expect(out).not.toBeNull();
    expect(out?.length).toBe(PARTIAL_TAIL_MAX);
    expect(out?.endsWith("…")).toBe(true);
  });
});
