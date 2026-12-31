/** Pins for the Coding UI flag (pure — storage injected): the redesigned page
 *  is the default, an unknown stored value reads as the default, the value
 *  round-trips, and every write notifies the store's subscribers (App-level
 *  remount + in-page toggles must all see the flip).
 */

import { describe, expect, it, vi } from "vitest";

import { readCodingUi, subscribe, writeCodingUi } from "./coding-ui-flag";

function fakeStorage(initial: Record<string, string> = {}): Storage {
  const map = new Map(Object.entries(initial));
  return {
    getItem: (key) => map.get(key) ?? null,
    setItem: (key, value) => void map.set(key, value),
    clear: () => void map.clear(),
    key: () => null,
    length: 0,
    removeItem: (key) => void map.delete(key),
  };
}

const KEY = "kawai:coding-ui";

describe("coding ui flag", () => {
  it("defaults to the redesigned page when nothing is stored", () => {
    expect(readCodingUi(fakeStorage())).toBe("v2");
  });

  it("reads an unknown stored value as the default", () => {
    expect(readCodingUi(fakeStorage({ [KEY]: "omp" }))).toBe("v2");
  });

  it("round-trips both directions", () => {
    const store = fakeStorage();
    writeCodingUi("classic", store);
    expect(readCodingUi(store)).toBe("classic");
    writeCodingUi("v2", store);
    expect(readCodingUi(store)).toBe("v2");
  });

  it("notifies subscribers on every write", () => {
    const store = fakeStorage();
    const listener = vi.fn();
    const unsubscribe = subscribe(listener);
    try {
      writeCodingUi("classic", store);
      writeCodingUi("v2", store);
      expect(listener).toHaveBeenCalledTimes(2);
    } finally {
      unsubscribe();
    }
  });
});
