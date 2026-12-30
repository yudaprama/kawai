/** Pure card-chrome controls for the Coding transcript — omp's global tool
 *  expansion cycle (`ctrl+o`) and the bounded live partial tail (`tv-partial`).
 *  Deterministic so the tests pin the exact transitions/caps.
 */

import type { EditPreview } from "./code-edit-preview";

/** omp's `ctrl+o` cycle: per-card default → all expanded → all collapsed →
 *  per-card default (and repeat). A `null` state never forces a card. */
export type CardExpansion = boolean | null;

export const PARTIAL_TAIL_MAX = 2048;

export function cycleCardExpansion(current: CardExpansion): CardExpansion {
  if (current === null) return true;
  if (current === true) return false;
  return null;
}

/** The args-derived diff preview as a bounded live tail while a write-ish
 *  tool runs (before its result lands). Mirrors omp's `tv-partial`: a head
 *  tail capped at 2048 chars, with an overflow marker rather than a silent cut. */
export function partialPreviewTail(preview: EditPreview | null): string | null {
  if (preview == null || preview.lines.length === 0) return null;
  const full = preview.lines.map((line) => line.text).join("\n");
  if (full.length <= PARTIAL_TAIL_MAX) return preview.truncated ? `${full}\n…` : full;
  const cut = full.slice(0, PARTIAL_TAIL_MAX - 1);
  return `${cut}…`;
}
