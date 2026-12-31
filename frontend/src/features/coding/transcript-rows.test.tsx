/** Chat transcript parity pins: user/assistant rows carry omp's gutter labels,
 *  and prose renders through the markdown seam (never raw markdown text). */

import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { buildTranscriptRows } from "./transcript-rows";
import type { CodeRunState } from "./code-run-state";
import type { TranslationKey } from "@/lib/i18n";

const t = (key: TranslationKey) => {
  const table: Partial<Record<TranslationKey, string>> = {
    "coding.gutterHost": "host",
    "coding.gutterAgent": "agent",
    "coding.failed": "Failed",
    "coding.limitRounds": "Round limit",
    "coding.limitTime": "Time limit",
    "coding.stopped": "Stopped",
    "coding.recap": "Recap",
    "coding.compacted": "Compacted",
    "coding.previewing": "Pending change",
    "coding.turnStats": "{time} · {tokens} tok",
    "coding.turnStatsTimeOnly": "{time}",
    "coding.viewingPast": "Viewing",
    "coding.continueHere": "Continue",
    "coding.backToLive": "Back",
  };
  return table[key] ?? key;
};

const emptyRun: CodeRunState = {
  active: false,
  done: true,
  tier: null,
  maxRounds: null,
  round: 0,
  tools: [],
  streamText: "",
  thinking: "",
  answer: "**done** — 3 tests green",
  changedFiles: [],
  compactions: 0,
  summary: null,
  error: null,
  usage: null,
  preview: null,
  vibeProgress: {},
};

describe("coding chat transcript rows", () => {
  it("labels user and assistant rows and renders prose as markdown", () => {
    const rows = buildTranscriptRows({
      t,
      shownTurns: [
        {
          id: "t1",
          goal: "fix the **parser** tests",
          answer: "**done** — 3 tests green",
          error: null,
          stopReason: "answered",
          rounds: 1,
          tools: [],
          changedFiles: [],
          elapsedMs: 1200,
          inputTokens: 100,
          outputTokens: 50,
        },
      ],
      viewing: null,
      continueRun: () => {},
      exitView: () => {},
      persistedTools: new Map(),
      cardsExpanded: null,
      setCardsExpanded: () => {},
      undoFile: async () => {},
      undoing: null,
      currentGoal: null,
      run: emptyRun,
      preview: null,
      outcome: null,
      recap: null,
      notes: [],
    });

    const goal = rows.find((r) => r.id === "t1:goal");
    const answer = rows.find((r) => r.id === "t1:answer");
    expect(goal?.gutter).toBe("host");
    expect(answer?.gutter).toBe("agent");
    expect(renderToStaticMarkup(goal?.content)).toContain("fix the **parser** tests");
    const answerHtml = renderToStaticMarkup(answer?.content);
    expect(answerHtml).toContain('class="tr-md"');
    expect(answerHtml).toContain("**done** — 3 tests green");
    expect(answerHtml).toContain("Report AI output");
  });
});
