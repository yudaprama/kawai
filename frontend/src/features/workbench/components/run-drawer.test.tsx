import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { runTranscriptRows, type RunRowContext } from "./run-drawer";
import type { WorkbenchRun } from "@/features/workbench/hooks/use-workbench";

/**
 * Pins for the run journal drawer's row fold (pure — no Radix in this file):
 * a run becomes goal → per-step tool rows → failure marker → deliverable
 * hand-off, and a step row's body is the loaded report when present, the
 * persisted embed otherwise, and a load affordance when neither exists.
 */
const noop = () => {};
const ctx: RunRowContext = {
  bodyFailed: () => false,
  bodyLoading: () => false,
  bodyOf: () => null,
  onLoadBody: noop,
  onOpenDeliverable: noop,
  onOpenStep: noop,
};

const baseRun: WorkbenchRun = {
  id: "r1",
  goal: "ship the feature",
  status: "completed",
  startedAt: 1,
  outputPreview: "done text",
  steps: [
    { stepId: "s1", tool: "code_read", task: "read the config", state: "completed", dependsOn: [] },
    {
      stepId: "s2",
      tool: "code_edit",
      task: "patch it",
      state: "failed",
      dependsOn: [],
      error: "apply conflict",
    },
  ],
};

describe("runTranscriptRows", () => {
  it("folds goal, steps and the deliverable hand-off into rows", () => {
    const rows = runTranscriptRows(baseRun, ctx);
    expect(rows.map((r) => r.kind)).toEqual(["user", "tool", "tool", "assistant"]);
    expect(rows[0].content).toBe("ship the feature");
    expect(rows[1].id).toBe("step:s1");
    expect(rows[2].id).toBe("step:s2");
    expect(rows[3].id).toBe("deliverable");
  });

  it("adds a failure marker for a plan-level error", () => {
    const rows = runTranscriptRows({ ...baseRun, status: "failed", error: "budget blew" }, ctx);
    expect(rows.map((r) => r.kind)).toEqual(["user", "tool", "tool", "marker", "assistant"]);
    const html = renderToStaticMarkup(<>{rows[3].content}</>);
    expect(html).toContain("budget blew");
    expect(html).toContain("tr-chip--err");
  });

  it("offers the load affordance when no body exists, and the report when one does", () => {
    const rows = runTranscriptRows(baseRun, ctx);
    const empty = renderToStaticMarkup(<>{rows[1].content}</>);
    expect(empty).toContain("load full report");
    expect(empty).toContain("see on canvas");

    const loaded = runTranscriptRows(baseRun, {
      ...ctx,
      // A generic key/value envelope — the heuristic fallback renders its
      // entries visibly in static markup.
      bodyOf: (stepId) => (stepId === "s1" ? '{"summary":"loaded report body"}' : null),
    });
    const withBody = renderToStaticMarkup(loaded[1].content);
    expect(withBody).toContain("loaded report body");
    expect(withBody).toContain('aria-expanded="true"');
    expect(withBody).not.toContain("load full report");
  });

  it("shows the persisted embed without a load affordance", () => {
    const run: WorkbenchRun = {
      ...baseRun,
      steps: [{ stepId: "s1", tool: "code_read", task: "read", state: "completed", dependsOn: [], output: "{}" }],
    };
    const rows = runTranscriptRows(run, ctx);
    const html = renderToStaticMarkup(<>{rows[1].content}</>);
    expect(html).not.toContain("load full report");
  });

  it("surfaces a failed step's error outside the collapsed card", () => {
    const rows = runTranscriptRows(baseRun, ctx);
    const html = renderToStaticMarkup(rows[2].content);
    expect(html).toContain("apply conflict");
    expect(html).toContain("tv-note--err");
    expect(html).toContain("load full report");
  });
});
