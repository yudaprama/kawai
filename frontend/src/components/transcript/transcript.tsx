/** Transcript list — the row model + windowing shell of oh-my-pi's
 * `Transcript.tsx` (see PLAN-omp-webui.md). Mechanics live in
 * `use-transcript-scroll`; this component renders the scroller, the
 * "show earlier" affordance, row wrappers, the shimmer row and the empty
 * state. Row CONTENT is the consumer's (the adapters map each surface's
 * event union onto rows) — kawai renders tool bodies through its own
 * registries, user turns as raised cards (omp layout), answers as plain
 * prose rows.
 */
import type { ReactNode } from "react";
import { Shimmer } from "@/components/ai-elements/shimmer";
import { cn } from "@/lib/utils";
import type { TranscriptScrollController } from "./use-transcript-scroll";
import "./transcript.css";

export type TranscriptRowKind = "user" | "assistant" | "tool" | "custom" | "marker";

export interface TranscriptRow {
  id: string;
  kind: TranscriptRowKind;
  /** Optional gutter label (omp shows host/agent); empty renders the omp
   *  indentation column only. */
  gutter?: string;
  content: ReactNode;
}

export interface TranscriptListProps {
  rows: TranscriptRow[];
  /** The scroll controller from `useTranscriptScroll` (same totalCount). */
  controller: TranscriptScrollController;
  /** Show the pulsing activity row (no other live content visible). */
  working?: boolean;
  workingLabel?: string;
  /** Show the empty state instead of rows. */
  empty?: boolean;
  emptyLabel?: ReactNode;
  /** Fully-formed label for the earlier button, e.g. `t("…", { count })`. */
  earlierLabel?: (hiddenCount: number) => string;
  className?: string;
  ariaLabel?: string;
}

export function TranscriptList({
  rows,
  controller,
  working,
  workingLabel,
  empty,
  emptyLabel,
  earlierLabel,
  className,
  ariaLabel,
}: TranscriptListProps): ReactNode {
  const { containerRef, onScroll, start, hiddenCount, showEarlier } = controller;
  const visible = start === 0 ? rows : rows.slice(start);
  return (
    <div aria-label={ariaLabel} className={cn("tr-root", className)} onScroll={onScroll} ref={containerRef} role="log">
      {empty ? (
        <div className="tr-empty">{emptyLabel}</div>
      ) : (
        <>
          {start > 0 && (
            <button className="tr-earlier" onClick={showEarlier} type="button">
              {earlierLabel ? earlierLabel(hiddenCount) : `Show ${hiddenCount} earlier`}
            </button>
          )}
          {visible.map((row) => (
            <div className={`tr-row tr-row--${row.kind}`} key={row.id}>
              <div className="tr-gutter">{row.gutter ?? ""}</div>
              <div className="tr-body">{row.content}</div>
            </div>
          ))}
          {working && (
            <div className="tr-row tr-row--assistant">
              <div className="tr-gutter" />
              <div className="tr-body">
                <Shimmer duration={1.4}>{workingLabel ?? ""}</Shimmer>
              </div>
            </div>
          )}
        </>
      )}
    </div>
  );
}
