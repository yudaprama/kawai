import type { TranslationKey } from "@/lib/i18n";
import { platform } from "@/platform";

/**
 * The app's top-level surfaces — the `ModeBar` row every screen carries.
 *
 * One axis, not two: `text` IS the Workbench (goal composer + deliverable),
 *  `coding` is the vibe-coding page (workspace picker + agent chat), the media
 *  modes are generation lanes, and `editor` is the desktop timeline. Assets (Wiki, Wallet, Top Up,
 * Connections…) are a separate, deeper layer reached from the account
 * cluster — they are deliberately NOT modes.
 */
export const APP_MODES = ["text", "coding", "image", "video", "editor", "animation", "audio", "model3d"] as const;
export type AppMode = (typeof APP_MODES)[number];

/** The animation lane renders with a local Python runtime, which only the
 *  desktop build ships — mobile and web must not offer a pill that can only
 *  dead-end on an unsupported error. */
export const animationAvailable = (): boolean => platform.target === "desktop";

/** Modes the bar actually shows. Two lanes are feature-gated end to end:
 *  `coding` needs the backend's `builtin.coder` (the bar must not light a
 *  pill whose whole surface would be a dead end), and `animation` needs the
 *  desktop-only local renderer. Release builds without the code feature and
 *  every web/mobile build therefore show a narrower bar. */
export const visibleAppModes = (
  codingAvailable: boolean,
  animationsAvailable: boolean = animationAvailable(),
  editorAvailable: boolean = platform.target === "desktop",
): readonly AppMode[] =>
  APP_MODES.filter(
    (mode) =>
      (mode !== "coding" || codingAvailable) &&
      (mode !== "animation" || animationsAvailable) &&
      (mode !== "editor" || editorAvailable),
  );

/** The five generation lanes — `AppMode` minus the Workbench and Coding. */
export const MEDIA_MODES = ["image", "video", "animation", "audio", "model3d"] as const;
export type MediaMode = (typeof MEDIA_MODES)[number];

export const isMediaMode = (mode: AppMode): mode is MediaMode => (MEDIA_MODES as readonly string[]).includes(mode);

/** Lucide icon per mode. */
export const MODE_ICON: Record<AppMode, string> = {
  text: "type",
  coding: "code",
  image: "image",
  video: "video",
  editor: "film",
  animation: "clapperboard",
  audio: "music",
  model3d: "box",
};

/**
 * Display name per mode. The `audio` lane generates music AND sound effects
 * (sonilo's `soundEffect` operation), so the bar says "Audio" while the lane
 * keeps its `music` id — that id is baked into its localStorage keys and op
 * names, and renaming it would orphan every saved result.
 */
export const MODE_LABEL: Record<AppMode, TranslationKey> = {
  text: "modeBar.text",
  coding: "modeBar.coding",
  image: "modeBar.image",
  video: "modeBar.video",
  editor: "modeBar.editor",
  animation: "modeBar.animation",
  audio: "modeBar.audio",
  model3d: "modeBar.model3d",
};
