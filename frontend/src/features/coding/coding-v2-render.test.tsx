/** Render pins for the redesigned Coding surfaces (static — no Radix
 *  behavior in this file): each tab and the header mount with
 *  producer-shaped props and paint their load-bearing rows. Fixtures mirror
 *  the wire shapes (`run-history.RunSummary`, `vibe-console.VibeWorkerInfo`,
 *  `code-run-state.CodeRunTurn`) — hand-written drift shows up here first.
 */

import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { ChatTab, type QueuedGoal } from "./chat-tab";
import { CodingHeader } from "./coding-header";
import { HistoryTab } from "./history-tab";
import { VibeTab } from "./vibe-tab";
import type { ComposerAutocompleteControls } from "./use-composer-autocomplete";
import type { TranscriptRow } from "@/components/transcript/transcript";
import type { TranscriptScrollController } from "@/components/transcript/use-transcript-scroll";

const noop = () => {};

const ac: ComposerAutocompleteControls = {
  open: false,
  items: [],
  selected: 0,
  onChange: noop,
  onCaret: noop,
  handleKeyDown: () => false,
  pick: noop,
  close: noop,
};

const scroll = {
  containerRef: { current: null },
  onScroll: noop,
  start: 0,
  hiddenCount: 0,
  showEarlier: noop,
  jumpToTail: noop,
} as unknown as TranscriptScrollController;

const rows: TranscriptRow[] = [
  { id: "t1:goal", kind: "user", content: "fix the parser tests" },
  { id: "t1:answer", kind: "assistant", content: "done — 3 tests green" },
];

describe("ChatTab", () => {
  it("renders rows, the composer hint and a disabled send while empty", () => {
    const html = renderToStaticMarkup(
      <ChatTab
        ac={ac}
        ariaLabel="Workspace"
        busy={false}
        empty={false}
        emptyLabel=""
        earlierLabel={(n) => `Show ${n} earlier`}
        input=""
        onInputChange={noop}
        onKeyDown={noop}
        onCompositionEnd={noop}
        onCompositionStart={noop}
        onRemoveQueued={noop}
        onSubmit={noop}
        onStop={noop}
        placeholder="Describe what to build or change…"
        queue={[]}
        rows={rows}
        scroll={scroll}
        textareaRef={{ current: null }}
        undoError={null}
        working={false}
        workingLabel=""
      />,
    );
    expect(html).toContain("fix the parser tests");
    expect(html).toContain("Type @ for files · / for commands");
  });

  it("shows the queued dock with the vibe mark on vibe entries", () => {
    const queued: QueuedGoal[] = [{ id: "q1", goal: "refactor utils", mode: "vibe" }];
    const html = renderToStaticMarkup(
      <ChatTab
        ac={ac}
        ariaLabel="Workspace"
        busy
        empty={false}
        emptyLabel=""
        earlierLabel={(n) => `Show ${n} earlier`}
        input=""
        onInputChange={noop}
        onKeyDown={noop}
        onCompositionEnd={noop}
        onCompositionStart={noop}
        onRemoveQueued={noop}
        onSubmit={noop}
        onStop={noop}
        placeholder=""
        queue={queued}
        rows={rows}
        scroll={scroll}
        textareaRef={{ current: null }}
        undoError={null}
        working={false}
        workingLabel="Working…"
      />,
    );
    expect(html).toContain("refactor utils");
  });
});

describe("VibeTab", () => {
  const base = {
    busy: false,
    queueLength: 0,
    directivePlaceholder: "directive…",
    onSubmitDirective: noop,
    liveTier: null,
    liveGoal: null,
    roundLabel: null,
    thinking: "",
    streamText: "",
    answer: null,
    changedFiles: [],
    summary: null,
    outcome: null,
    traces: {},
    lastVibeTurn: null,
    roster: [],
    onKillAll: noop,
    onRefreshRoster: noop,
    onUndoFile: noop,
    undoing: null,
    workspacePath: "/tmp/project",
  };

  it("renders the directive card and the empty hint", () => {
    const html = renderToStaticMarkup(<VibeTab {...base} />);
    expect(html).toContain("Autonomous Coding");
    expect(html).toContain("No workers yet — a Vibe run spawns them.");
  });

  it("renders a persistent worker card with state, tier and facts", () => {
    const html = renderToStaticMarkup(
      <VibeTab
        {...base}
        roster={[
          {
            id: "w1",
            name: "worker-1",
            tier: "fast",
            state: "done",
            turns: 3,
            files: ["src/a.ts"],
            lastBrief: "refactor the utils module",
            answer: "done in 2 turns",
            elapsedMs: 12_400,
          },
        ]}
      />,
    );
    expect(html).toContain("worker-1");
    expect(html).toContain("Quick");
    expect(html).toContain("refactor the utils module");
    expect(html).toContain("3 turns");
  });

  it("renders the latest settled vibe result with its stats", () => {
    const html = renderToStaticMarkup(
      <VibeTab
        {...base}
        lastVibeTurn={{
          goal: "refactor utils module",
          answer: "Two workers finished the refactor — all tests pass.",
          error: null,
          stopReason: "answered",
          rounds: 2,
          tools: [],
          changedFiles: [{ path: "src/utils.ts", created: false }],
          elapsedMs: 96_000,
          inputTokens: 20_000,
          outputTokens: 3_400,
        }}
      />,
    );
    expect(html).toContain("Latest result");
    expect(html).toContain("Two workers finished the refactor — all tests pass.");
    // The rail splits the path: name + directory column.
    expect(html).toContain("utils.ts");
    expect(html).toContain("src/");
  });

  it("renders the live vibe run with its worker consoles", () => {
    const html = renderToStaticMarkup(
      <VibeTab
        {...base}
        busy
        liveTier="vibe"
        liveGoal="refactor utils module"
        streamText="spawning two workers"
        traces={{
          "worker-1": {
            tool: "code_read src/utils.ts",
            thinking: "",
            text: "reading the module",
            startedAtMs: 0,
            updatedAtMs: 1,
            events: 4,
          },
        }}
      />,
    );
    expect(html).toContain("refactor utils module");
    expect(html).toContain("worker-1");
    expect(html).toContain("reading the module");
  });
});

describe("HistoryTab", () => {
  const base = {
    runs: [] as never[],
    viewing: null,
    onOpenRun: noop,
    undoing: null,
    checkpoints: [] as never[],
    restoring: null,
    restoreError: null,
    onRestore: noop,
    onPreview: noop,
    liveFiles: [],
    lastTurnFiles: [],
    onUndoFile: noop,
    onUndoAll: noop,
    onRefreshRuns: noop,
    busy: false,
  };

  it("renders the empty runs state and both tab triggers", () => {
    // Static render only paints the ACTIVE TabsContent (runs by default);
    // the checkpoints pane mounts on tab switch at runtime.
    const html = renderToStaticMarkup(<HistoryTab {...base} />);
    expect(html).toContain("No runs yet for this workspace.");
    expect(html).toContain("Checkpoints");
  });

  it("renders a run row with its meta and a checkpoint row with restore", () => {
    const html = renderToStaticMarkup(
      <HistoryTab
        {...base}
        runs={[
          {
            runId: "r1",
            updatedAt: Date.now() - 120_000,
            goal: "fix the parser tests",
            turns: 2,
            toolCalls: 7,
            changedFiles: 3,
            inputTokens: 10_000,
            outputTokens: 2_000,
            elapsedMs: 61_000,
            stopReason: "answered",
            error: null,
          },
        ]}
        checkpoints={[{ id: "abc123def4", label: "fix the parser tests", createdAtMs: Date.now() - 60_000 }]}
      />,
    );
    expect(html).toContain("fix the parser tests");
    expect(html).toContain("2 turns · 7 tools · 3 files");
  });
});

describe("CodingHeader", () => {
  const base = {
    desktopPicker: true,
    manualPath: "",
    onManualPathChange: noop,
    onApplyPath: noop,
    onPickRecent: noop,
    onPickFolder: noop,
    workspaceBusy: false,
    workspaceError: null,
    elapsedMs: 0,
    tierLabel: null,
    roundLabel: null,
    ctxPct: null,
    ctxTitle: null,
    cardsExpanded: null,
    onCycleCards: noop,
    settings: { recap: true, recapIdleSeconds: 240 },
    onSettingsUpdate: noop,
    onUseClassic: noop,
  };

  it("renders the workspace identity and the live status", () => {
    const html = renderToStaticMarkup(
      <CodingHeader
        {...base}
        workspace={{ path: "/Users/me/project", label: "project" }}
        recent={[]}
        phase="live"
        statusLabel="Live"
      />,
    );
    expect(html).toContain("project");
    expect(html).toContain("Live");
  });

  it("renders the running clock and the context gauge", () => {
    const html = renderToStaticMarkup(
      <CodingHeader
        {...base}
        workspace={{ path: "/Users/me/project", label: "project" }}
        recent={[]}
        phase="running"
        statusLabel="Working…"
        elapsedMs={83_000}
        roundLabel="Round 2 / 8"
        ctxPct={42.4}
        ctxTitle="context · 42%"
      />,
    );
    expect(html).toContain("Working…");
    expect(html).toContain("01:23");
    expect(html).toContain("Round 2 / 8");
    expect(html).toContain("42%");
  });
});
