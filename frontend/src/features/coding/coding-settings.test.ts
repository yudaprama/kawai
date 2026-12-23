import { describe, expect, it } from "vitest";
import {
  clampIdleSeconds,
  DEFAULT_CODING_SETTINGS,
  parseCodingSettings,
  readCodingSettings,
  writeCodingSettings,
} from "./coding-settings";

function fakeStorage(initial: Record<string, string> = {}) {
  const data = { ...initial };
  return {
    data,
    getItem: (key: string) => data[key] ?? null,
    setItem: (key: string, value: string) => {
      data[key] = value;
    },
  };
}

describe("coding settings", () => {
  it("defaults when nothing (or garbage) is stored", () => {
    expect(parseCodingSettings(null)).toEqual(DEFAULT_CODING_SETTINGS);
    expect(parseCodingSettings("not json")).toEqual(DEFAULT_CODING_SETTINGS);
    expect(parseCodingSettings("[1,2]")).toEqual(DEFAULT_CODING_SETTINGS);
    expect(readCodingSettings(fakeStorage())).toEqual(DEFAULT_CODING_SETTINGS);
  });

  it("clamps the idle window into the accepted range", () => {
    expect(clampIdleSeconds(5)).toBe(30);
    expect(clampIdleSeconds(600)).toBe(600);
    expect(clampIdleSeconds(99_999)).toBe(3600);
    expect(clampIdleSeconds(Number.NaN)).toBe(DEFAULT_CODING_SETTINGS.recapIdleSeconds);
  });

  it("round-trips through storage", () => {
    const storage = fakeStorage();
    writeCodingSettings({ recap: false, recapIdleSeconds: 90 }, storage);
    expect(readCodingSettings(storage)).toEqual({ recap: false, recapIdleSeconds: 90 });
  });

  it("repairs a partially written blob", () => {
    const storage = fakeStorage({ "kawai:coding-settings": JSON.stringify({ recap: false, recapIdleSeconds: 1 }) });
    expect(readCodingSettings(storage)).toEqual({ recap: false, recapIdleSeconds: 30 });
  });
});
