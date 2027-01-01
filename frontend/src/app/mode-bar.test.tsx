import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { ModePills } from "./mode-bar";
import { visibleAppModes } from "./modes";

/**
 * The mode bar is the app's only top-level switcher, so its contract is the
 * one thing worth pinning here: every mode stays reachable and NAMED from any
 * surface (a mode with no accessible name is a mode a screen-reader user
 * cannot find), and exactly one pill can claim to be current. The active pill
 * renders inert, so a click on it can never re-enter the mode it is already in.
 */

const bar = (active: Parameters<typeof ModePills>[0]["active"], codingAvailable = true, editorAvailable = true) =>
  renderToStaticMarkup(
    <ModePills
      active={active}
      codingAvailable={codingAvailable}
      editorAvailable={editorAvailable}
      onSelect={() => {}}
    />,
  );

describe("ModePills", () => {
  it("names the app modes so none can go missing from the switcher", () => {
    const html = bar("text");
    for (const label of ["Text", "Coding", "Image", "Video", "Editor", "Audio", "3D Model"]) {
      expect(html).toContain(`>${label}</span>`);
    }
  });

  it("hides the Coding pill when the backend feature is off", () => {
    // Release builds without the `code` cargo feature register builtin.coder
    // as unavailable (`tools: false`) — the pill must vanish, not dead-end.
    const html = bar("text", false);
    expect(html).not.toContain(">Coding</span>");
    expect(html).not.toContain('aria-label="Coding"');
    // The other modes, including the desktop-only Editor, stay when available.
    for (const label of ["Text", "Image", "Video", "Editor", "Audio", "3D Model"]) {
      expect(html).toContain(`>${label}</span>`);
    }
  });

  it("marks exactly the active mode with aria-current and renders it inert", () => {
    const html = bar("audio");
    expect(html.match(/aria-current="page"/g)).toHaveLength(1);
    expect(html).toContain("pointer-events-none");
  });

  it("gives every inactive mode an actionable, labelled button", () => {
    const html = bar("model3d");
    expect(html).toContain('aria-label="Text"');
    expect(html).toContain('aria-label="Audio"');
    // The active lane is not clickable, so it must not carry a button either.
    expect(html).not.toContain('aria-label="3D Model"');
  });

  it("shows no active mode while an asset page owns the pane", () => {
    // Lighting "Text" here would claim the Workbench is on screen when the
    // Wiki is — an asset is a different axis, not a mode.
    expect(bar(null)).not.toContain("aria-current");
  });

  it("exposes the switcher as a labelled navigation region", () => {
    expect(bar("image")).toContain('aria-label="Modes"');
  });

  it("offers the Animation lane only where the renderer exists", () => {
    // Desktop ships the local Python runtime; mobile and web do not. The
    // default argument is the live platform check, so jsdom (target "web")
    // must drop the pill with no second argument.
    expect(visibleAppModes(true, true)).toContain("animation");
    expect(visibleAppModes(true, true, true)).toContain("editor");
    expect(visibleAppModes(true, true, false)).not.toContain("editor");
    expect(visibleAppModes(true, false)).not.toContain("animation");
    expect(visibleAppModes(true)).not.toContain("animation");
    // Gating one lane never hides another.
    expect(visibleAppModes(false, false, false)).toEqual(["text", "image", "video", "audio", "model3d"]);
  });

  it("keeps the desktop-only Editor out of the rendered web bar", () => {
    const html = bar("text", true, false);
    expect(html).not.toContain(">Editor</span>");
    expect(html).not.toContain('aria-label="Editor"');
  });

  it("keeps Animation out of the rendered web bar", () => {
    const html = bar("text");
    expect(html).not.toContain(">Animation</span>");
    expect(html).not.toContain('aria-label="Animation"');
  });
});
