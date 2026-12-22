import { describe, expect, it } from "vitest";

import { SUPPORTED_LOCALES, translate } from "@/lib/i18n";

import { COMPUTER_QUICK_ACTIONS, computerQuickActionsAvailable } from "./computer-quick-actions";
import { computerNeedsSetup } from "./computer-readiness";

/**
 * The Computer lane only exists in the Tauri desktop build. The landing must
 * therefore hide its chips everywhere else — a chip that can only dead-end on
 * an unsupported error is worse than no chip. The test runtime is the web
 * target (jsdom/node has no `__TAURI_INTERNALS__`), which is exactly the
 * platform the gate has to answer for.
 */
describe("computer quick actions", () => {
  it("is desktop-gated", () => {
    expect(computerQuickActionsAvailable()).toBe(false);
  });

  it("ships the eight priority recipes with unique ids", () => {
    const ids = COMPUTER_QUICK_ACTIONS.map((a) => a.id);
    expect(ids).toEqual([
      "summarizeActiveApp",
      "tidyClipboard",
      "translateClipboard",
      "openFile",
      "fillForm",
      "moveBetweenApps",
      "tidyWindows",
      "clearNotifications",
    ]);
    expect(new Set(ids).size).toBe(ids.length);
  });

  it("resolves every label and prompt in both locales", () => {
    for (const locale of SUPPORTED_LOCALES) {
      for (const action of COMPUTER_QUICK_ACTIONS) {
        for (const key of [action.labelKey, action.promptKey]) {
          const value = translate(locale, key);
          // A missing key falls back to the key itself — that is the failure
          // this asserts against (a chip rendering `workbench.computer.…`).
          expect(value, `${locale}:${key}`).not.toBe(key);
          expect(value.trim().length).toBeGreaterThan(0);
        }
      }
    }
  });
});

/**
 * Readiness is the accessibility grant. `not_required` platforms (nothing to
 * grant) count as ready; `denied`/`unknown` are the setup case. A lane the
 * process cannot support is never nagged about.
 */
describe("computer readiness", () => {
  const base = { supported: true, platform: "macos" };
  it("needs setup when accessibility is not granted", () => {
    expect(computerNeedsSetup({ ...base, accessibility: { state: "denied", suggestion: "x" } })).toBe(true);
    expect(computerNeedsSetup({ ...base, accessibility: { state: "unknown", suggestion: null } })).toBe(true);
  });

  it("is ready when accessibility is granted or not required", () => {
    expect(computerNeedsSetup({ ...base, accessibility: { state: "granted", suggestion: null } })).toBe(false);
    expect(computerNeedsSetup({ ...base, accessibility: { state: "not_required", suggestion: null } })).toBe(false);
  });

  it("never nags when the lane is unsupported", () => {
    expect(
      computerNeedsSetup({
        supported: false,
        platform: "macos",
        accessibility: { state: "denied", suggestion: "x" },
      }),
    ).toBe(false);
  });
});
