/** Transcript windowing — the mount-window algorithm of oh-my-pi's
 * `Transcript.tsx` (see PLAN-omp-webui.md), as pure functions so tests need
 * no DOM.
 *
 * Only the last WINDOW rows mount. `pinnedStart === null` follows the tail;
 * a number pins the first mounted row so appended rows never unmount rows
 * above the reader. A pinned start above the tail clamps down to it (the
 * tail window only grows).
 */

export const TRANSCRIPT_WINDOW = 100;

/** Scroll-top distance from the top that triggers loading one earlier window. */
export const EARLIER_TRIGGER_PX = 200;

export function tailStartOf(total: number, windowSize = TRANSCRIPT_WINDOW): number {
  return Math.max(0, total - windowSize);
}

export interface TranscriptWindow {
  /** First mounted row index. */
  start: number;
  /** Rows hidden above the window (the "show N earlier" count). */
  hiddenCount: number;
}

export function computeWindow(
  total: number,
  pinnedStart: number | null,
  windowSize = TRANSCRIPT_WINDOW,
): TranscriptWindow {
  const tail = tailStartOf(total, windowSize);
  const start = pinnedStart === null ? tail : Math.min(pinnedStart, tail);
  return { start, hiddenCount: start };
}

/** The next pinned start after loading one earlier window. */
export function earlierStart(start: number, windowSize = TRANSCRIPT_WINDOW): number {
  return Math.max(0, start - windowSize);
}
