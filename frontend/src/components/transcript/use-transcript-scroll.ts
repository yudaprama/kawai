/** Transcript scroll controller — oh-my-pi's `Transcript.tsx` tail-lock +
 * windowing loop (see PLAN-omp-webui.md), as one reusable hook.
 *
 * Owns: the tail lock, the mounted-window pin (`pinnedStart`), the
 * "show earlier" prepend with scroll-anchor restore, and the jump-to-tail.
 * The transcript container must render its rows as DIRECT children (only
 * the `.tr-earlier` button may precede them) — the anchor restore locates
 * the first visible row among `container.children`.
 */
import { useLayoutEffect, useRef, useState, type RefObject } from "react";
import { followTranscriptTail, updateTranscriptTailLock } from "./tail-follow";
import { computeWindow, EARLIER_TRIGGER_PX, earlierStart, TRANSCRIPT_WINDOW } from "./window";

export interface TranscriptScrollController {
  containerRef: RefObject<HTMLDivElement | null>;
  onScroll: () => void;
  /** First mounted row index — rows.slice(start) mounts the window. */
  start: number;
  /** Rows hidden above the window. */
  hiddenCount: number;
  showEarlier: () => void;
  /** Re-arm the tail lock, drop the pin, snap to the bottom (new run). */
  jumpToTail: () => void;
}

export function useTranscriptScroll(options: {
  totalCount: number;
  /** Content version that should re-follow the tail while locked — e.g. the
   *  length of the streaming text (row count alone misses mid-row growth). */
  followKey?: number;
  windowSize?: number;
}): TranscriptScrollController {
  const { totalCount, followKey = 0, windowSize = TRANSCRIPT_WINDOW } = options;
  const containerRef = useRef<HTMLDivElement | null>(null);
  const lockRef = useRef(true);
  // Anchor captured before a prepend; the layout effect restores the exact
  // viewport offset against it (correct even when the same commit appends
  // live rows after the prepended window).
  const prependRef = useRef<{ anchor: Element; offset: number } | null>(null);
  const [pinnedStart, setPinnedStart] = useState<number | null>(null);

  const { start, hiddenCount } = computeWindow(totalCount, pinnedStart, windowSize);

  // Follow the tail while locked, on every content change. The deps are
  // deliberate triggers (row count + streaming growth), not data reads.
  // biome-ignore lint/correctness/useExhaustiveDependencies: totalCount/followKey are content-change triggers, not values the effect reads
  useLayoutEffect(() => {
    const el = containerRef.current;
    if (el) followTranscriptTail(el, lockRef);
  }, [totalCount, followKey]);

  // After a prepend swapped the window, restore the viewport against the
  // captured anchor row, then release it. Keyed on `start` deliberately:
  // the swap is the only event that changes it while an anchor is pending.
  // biome-ignore lint/correctness/useExhaustiveDependencies: start is the window-swap trigger, not a value the effect reads
  useLayoutEffect(() => {
    const pending = prependRef.current;
    const el = containerRef.current;
    if (!pending || !el) return;
    prependRef.current = null;
    if (!pending.anchor.isConnected) return;
    el.scrollTop += pending.anchor.getBoundingClientRect().top - el.getBoundingClientRect().top - pending.offset;
  }, [start]);

  const showEarlier = () => {
    const el = containerRef.current;
    if (el == null || start === 0 || prependRef.current != null) return;
    const top = el.getBoundingClientRect().top;
    let anchor: Element | null = null;
    for (const child of el.children) {
      if (child.classList.contains("tr-earlier")) continue;
      if (child.getBoundingClientRect().bottom > top) {
        anchor = child;
        break;
      }
    }
    if (anchor == null) return;
    prependRef.current = { anchor, offset: anchor.getBoundingClientRect().top - top };
    setPinnedStart(earlierStart(start, windowSize));
  };

  const onScroll = () => {
    const el = containerRef.current;
    if (!el) return;
    updateTranscriptTailLock(el, lockRef);
    if (lockRef.current && pinnedStart !== null) {
      // Back at the tail — drop the pin and re-trim to the tail window.
      setPinnedStart(null);
    } else if (!lockRef.current && pinnedStart === null) {
      // Left the tail — pin the first mounted row so appends never unmount
      // rows above the reader.
      setPinnedStart(start);
    }
    if (el.scrollTop <= EARLIER_TRIGGER_PX) showEarlier();
  };

  const jumpToTail = () => {
    const el = containerRef.current;
    if (!el) return;
    setPinnedStart(null);
    followTranscriptTail(el, lockRef, true);
  };

  return { containerRef, onScroll, start, hiddenCount, showEarlier, jumpToTail };
}
