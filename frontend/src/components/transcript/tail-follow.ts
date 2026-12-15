/** Transcript tail-follow — verbatim port of oh-my-pi's
 * `collab-web/src/components/transcript/Transcript.tsx` tail lock (see
 * PLAN-omp-webui.md). Pure geometry: works on any object carrying the three
 * scroll offsets, so tests need no DOM.
 *
 * The lock means "the reader is at the tail": while locked, every content
 * change snaps the scroll position to the bottom; scrolling up past the
 * threshold (40px) releases it, scrolling back to the tail re-arms it.
 */

export interface ScrollGeometry {
  scrollTop: number;
  readonly scrollHeight: number;
  readonly clientHeight: number;
}

export interface TailLock {
  current: boolean;
}

/** Distance from the bottom within which the reader counts as "at the tail". */
export const TAIL_LOCK_THRESHOLD_PX = 40;

/** Snap to the tail while locked. `force` re-arms the lock first (new run,
 *  explicit jump). */
export function followTranscriptTail(el: ScrollGeometry, lock: TailLock, force = false): void {
  if (force) lock.current = true;
  if (lock.current) el.scrollTop = el.scrollHeight;
}

/** Re-evaluate the lock from the current scroll position. */
export function updateTranscriptTailLock(el: ScrollGeometry, lock: TailLock): void {
  lock.current = el.scrollHeight - el.scrollTop - el.clientHeight <= TAIL_LOCK_THRESHOLD_PX;
}
