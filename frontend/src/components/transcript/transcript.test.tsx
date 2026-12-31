import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { TranscriptList, type TranscriptRow } from "./transcript";
import type { TranscriptScrollController } from "./use-transcript-scroll";
import { followTranscriptTail, updateTranscriptTailLock } from "./tail-follow";
import { computeWindow, earlierStart, tailStartOf, TRANSCRIPT_WINDOW } from "./window";

/**
 * Pins for the transcript mechanics ported from oh-my-pi's Transcript.tsx:
 * the window mounts the LAST 100 rows and clamps a stale pin to the tail,
 * the tail lock snaps to the bottom only while the reader is at the tail,
 * and the list renders the "show earlier" affordance only when rows are
 * hidden above the window.
 */
const render = (ui: React.ReactNode) => renderToStaticMarkup(ui);

const fakeController = (start = 0, hiddenCount = 0): TranscriptScrollController => ({
  containerRef: { current: null },
  hiddenCount,
  jumpToTail: () => {},
  onScroll: () => {},
  showEarlier: () => {},
  start,
});

const userRows = (n: number, offset = 0): TranscriptRow[] =>
  Array.from({ length: n }, (_, i) => ({
    content: `row ${offset + i}`,
    id: `r${offset + i}`,
    kind: "user",
  }));

describe("window", () => {
  it("tail start leaves at most WINDOW rows mounted", () => {
    expect(tailStartOf(250)).toBe(150);
    expect(tailStartOf(80)).toBe(0);
    expect(computeWindow(250, null)).toEqual({ start: 150, hiddenCount: 150 });
  });

  it("a stale pin clamps down to the tail window", () => {
    expect(computeWindow(250, 200)).toEqual({ start: 150, hiddenCount: 150 });
  });

  it("a pinned start keeps rows above mounted while appends land", () => {
    expect(computeWindow(250, 40)).toEqual({ start: 40, hiddenCount: 40 });
    // Appending rows moves the tail, not the pin.
    expect(computeWindow(300, 40)).toEqual({ start: 40, hiddenCount: 40 });
  });

  it("earlier steps back one window, floored at zero", () => {
    expect(earlierStart(150)).toBe(50);
    expect(earlierStart(40)).toBe(0);
    expect(TRANSCRIPT_WINDOW).toBe(100);
  });
});

describe("tail-follow", () => {
  const geometry = (scrollTop: number, scrollHeight = 1000, clientHeight = 500) => ({
    clientHeight,
    scrollHeight,
    scrollTop,
  });

  it("snaps to the bottom only while locked", () => {
    const lock = { current: true };
    const el = geometry(0);
    followTranscriptTail(el, lock);
    expect(el.scrollTop).toBe(1000);
  });

  it("does not move an unlocked scroll position", () => {
    const lock = { current: false };
    const el = geometry(120);
    followTranscriptTail(el, lock);
    expect(el.scrollTop).toBe(120);
  });

  it("force re-arms the lock", () => {
    const lock = { current: false };
    const el = geometry(120);
    followTranscriptTail(el, lock, true);
    expect(lock.current).toBe(true);
    expect(el.scrollTop).toBe(1000);
  });

  it("locks within the threshold of the bottom, unlocks beyond it", () => {
    const atTail = { current: true };
    updateTranscriptTailLock(geometry(500, 1000, 500), atTail); // exactly bottom
    expect(atTail.current).toBe(true);
    updateTranscriptTailLock(geometry(470, 1000, 500), atTail); // 30px from bottom
    expect(atTail.current).toBe(true);
    const away = { current: true };
    updateTranscriptTailLock(geometry(200, 1000, 500), away); // 300px from bottom
    expect(away.current).toBe(false);
  });
});

describe("TranscriptList", () => {
  it("mounts only the tail window and offers the earlier affordance", () => {
    const html = render(
      <TranscriptList
        controller={fakeController(50, 50)}
        earlierLabel={(hidden) => `Show ${hidden} earlier`}
        rows={userRows(150)}
      />,
    );
    expect(html.match(/tr-row--user/g)).toHaveLength(100);
    expect(html).toContain("Show 50 earlier");
    expect(html).not.toContain("row 49</");
    expect(html).toContain("row 149");
  });

  it("renders everything when the window covers all rows", () => {
    const html = render(<TranscriptList controller={fakeController(0, 0)} rows={userRows(30)} />);
    expect(html.match(/tr-row--user/g)).toHaveLength(30);
    expect(html).not.toContain("tr-earlier");
  });

  it("renders the empty state instead of rows", () => {
    const html = render(<TranscriptList controller={fakeController()} empty emptyLabel="Nothing yet" rows={[]} />);
    expect(html).toContain("tr-empty");
    expect(html).toContain("Nothing yet");
    expect(html).not.toContain("tr-row");
  });

  it("appends the shimmer activity row while working", () => {
    const html = render(
      <TranscriptList controller={fakeController()} rows={userRows(2)} working workingLabel="Running" />,
    );
    expect(html).toContain("bg-clip-text");
    expect(html).toContain("Running");
  });

  it("wraps rows with their kind class", () => {
    const rows: TranscriptRow[] = [
      { content: "hello", id: "u", kind: "user" },
      { content: <span className="probe">body</span>, id: "t", kind: "tool" },
      { content: <div className="tr-divider">folded</div>, id: "m", kind: "marker" },
    ];
    const html = render(<TranscriptList controller={fakeController()} rows={rows} />);
    expect(html).toContain("tr-row--user");
    expect(html).toContain("tr-row--tool");
    expect(html).toContain("tr-row--marker");
    expect(html).toContain("probe");
  });
});
