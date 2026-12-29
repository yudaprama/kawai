import { describe, expect, it } from "vitest";

import {
  clampHeadTrim,
  clampMove,
  clampTransform,
  clampTailTrim,
  keyAt,
  snapToFrame,
  tickStep,
  wrapRotation,
  type TrimBounds,
} from "./compose-timeline";

const clip = (over: Partial<TrimBounds> = {}): TrimBounds => ({
  start: 2,
  seconds: 10,
  sourceIn: 0,
  speed: 1,
  ...over,
});

describe("clampHeadTrim", () => {
  it("lets a cut into the head through", () => {
    expect(clampHeadTrim(5, clip())).toBe(5);
  });

  it("stops the clip at the timeline start when the source offset is unknown", () => {
    expect(clampHeadTrim(-5, clip({ sourceIn: null, speed: null }))).toBe(-2);
  });

  it("refuses to extend the head when the window already opens the file", () => {
    // sourceIn 0: no source exists before the window, so the head may only
    // be cut into, never pulled left.
    expect(clampHeadTrim(-5, clip({ sourceIn: 0 }))).toBe(0);
  });

  it("stops the extension at the source start", () => {
    // The window opens 8s into a clip placed at 20s: the head may stretch
    // 8s left, no further (the source runs out before the timeline does).
    expect(clampHeadTrim(-10, clip({ start: 20, sourceIn: 8, speed: 1 }))).toBe(-8);
  });

  it("scales the source bound by the pace", () => {
    // At 2x, one timeline second consumes two source seconds.
    expect(clampHeadTrim(-4, clip({ sourceIn: 2, speed: 2 }))).toBe(-1);
  });

  it("keeps the minimum length", () => {
    expect(clampHeadTrim(50, clip())).toBe(9.9);
  });

  it("ignores source bounds it cannot know", () => {
    expect(clampHeadTrim(-5, clip({ sourceIn: null, speed: null }))).toBe(-2);
  });
});

describe("clampTailTrim", () => {
  it("lets an extension through", () => {
    expect(clampTailTrim(2, clip(), null)).toBe(2);
  });

  it("stops the extension at the source's end", () => {
    // A 10s clip cut whole from a 12s file may only grow by 2s.
    expect(clampTailTrim(5, clip(), 12)).toBe(2);
  });

  it("accounts for the source already consumed", () => {
    // A 3s window opening 8s into a 12s file has 1s of source behind it.
    expect(clampTailTrim(5, clip({ sourceIn: 8, seconds: 3 }), 12)).toBe(1);
  });

  it("leaves stills unbounded", () => {
    expect(clampTailTrim(600, clip({ sourceIn: 0, speed: 1 }), null)).toBe(600);
  });

  it("keeps the minimum length on a cut down", () => {
    expect(clampTailTrim(-20, clip(), 100)).toBe(-9.9);
  });

  it("falls back to the minimum length when the pace is keyed", () => {
    expect(clampTailTrim(-20, clip({ sourceIn: 0, speed: null }), 12)).toBe(-9.9);
  });
});

describe("clampMove", () => {
  it("moves by the delta", () => {
    expect(clampMove(3, 2.5)).toBe(5.5);
  });

  it("never goes before zero", () => {
    expect(clampMove(1, -4)).toBe(0);
  });
});

describe("tickStep", () => {
  it("picks the smallest step keeping the ruler readable", () => {
    expect(tickStep(0.2)).toBe(0.25);
    expect(tickStep(5)).toBe(0.5);
    expect(tickStep(60)).toBe(5);
    expect(tickStep(300)).toBe(30);
  });

  it("caps at the largest step", () => {
    expect(tickStep(10_000)).toBe(600);
  });
});

describe("snapToFrame", () => {
  it("snaps to the frame grid", () => {
    expect(snapToFrame(1.2345, 30)).toBeCloseTo(1.2333, 4);
    expect(snapToFrame(0.02, 30)).toBeCloseTo(1 / 30, 6);
    expect(snapToFrame(0.016, 30)).toBe(0);
  });

  it("passes through when there is no rate", () => {
    expect(snapToFrame(1.2345, 0)).toBe(1.2345);
  });
});

describe("wrapRotation", () => {
  it("wraps into (-180, 180]", () => {
    expect(wrapRotation(190)).toBe(-170);
    expect(wrapRotation(-181)).toBe(179);
    expect(wrapRotation(180)).toBe(180);
    expect(wrapRotation(-180)).toBe(180);
    expect(wrapRotation(90)).toBe(90);
  });
});

describe("keyAt", () => {
  const keys = [
    { property: "offsetX", at: 0.5, value: 1 },
    { property: "scale", at: 0.5, value: 2 },
    { property: "offsetX", at: 1.5, value: 3 },
  ];

  it("finds the key of one number within the hair", () => {
    expect(keyAt(keys, "offsetX", 0.5 + 0.0005)?.value).toBe(1);
    expect(keyAt(keys, "scale", 0.5 - 0.0009)?.value).toBe(2);
  });

  it("tells the numbers apart at the same moment", () => {
    expect(keyAt(keys, "scale", 0.5)?.property).toBe("scale");
  });

  it("misses outside the hair", () => {
    expect(keyAt(keys, "offsetX", 0.505)).toBeUndefined();
    expect(keyAt(keys, "opacity", 0.5)).toBeUndefined();
  });
});

describe("clampTransform", () => {
  it("holds offsets to ±3 and the scale to the doc's range", () => {
    expect(clampTransform("offsetX", 5)).toBe(3);
    expect(clampTransform("offsetY", -9)).toBe(-3);
    expect(clampTransform("scale", 0.01)).toBe(0.05);
    expect(clampTransform("scale", 20)).toBe(8);
  });

  it("wraps rotation and holds opacity to 0–1", () => {
    expect(clampTransform("rotation", 400)).toBe(40);
    expect(clampTransform("opacity", 5)).toBe(1);
    expect(clampTransform("opacity", -1)).toBe(0);
  });
});
