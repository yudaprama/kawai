/** The Chat tab — the full transcript (persisted turns + the live run) over
 *  the composer. Row assembly lives with the page (it owns the undo targets
 *  and the view state); this component owns the composer surface: the
 *  autosizing textarea with its autocomplete popup, the queued follow-up
 *  dock and the Send/Stop pair. Queued entries remember their mode — a Vibe
 *  directive queued behind a normal run replays as Vibe (the ⚡ mark).
 */

import { useLayoutEffect, type KeyboardEvent as ReactKeyboardEvent, type RefObject } from "react";

import { Button } from "@/components/ui/button";
import { Icon } from "@/components/shared/icon";
import { useI18n } from "@/hooks/use-i18n";
import { ComposerSuggest } from "./composer-suggest";
import { TranscriptList, type TranscriptRow } from "@/components/transcript/transcript";
import type { TranscriptScrollController } from "@/components/transcript/use-transcript-scroll";
import type { ComposerAutocompleteControls } from "./use-composer-autocomplete";
import { cn } from "@/lib/utils";

/** One queued follow-up: the draft, its own id (React key + remove target)
 *  and the mode it will run with (`vibe` when submitted as a directive). */
export interface QueuedGoal {
  id: string;
  goal: string;
  mode?: "vibe";
}

/** omp Composer textarea metrics: line-height 20px + 8px vertical padding
 *  × 2. The height depends on the controlled value through the DOM ref. */
const LINE_PX = 20;
const PAD_Y = 16;
const MAX_ROWS = 8;

function autosize(el: HTMLTextAreaElement | null): void {
  if (!el) return;
  el.style.height = "0px";
  const max = MAX_ROWS * LINE_PX + PAD_Y;
  el.style.height = `${Math.max(LINE_PX + PAD_Y, Math.min(el.scrollHeight, max))}px`;
  el.style.overflowY = el.scrollHeight > max ? "auto" : "hidden";
}

export interface ChatTabProps {
  rows: TranscriptRow[];
  scroll: TranscriptScrollController;
  busy: boolean;
  working: boolean;
  workingLabel: string;
  empty: boolean;
  emptyLabel: string;
  earlierLabel: (hiddenCount: number) => string;
  ariaLabel: string;
  undoError: string | null;
  // composer
  input: string;
  onInputChange: (value: string) => void;
  textareaRef: RefObject<HTMLTextAreaElement | null>;
  ac: ComposerAutocompleteControls;
  onKeyDown: (e: ReactKeyboardEvent<HTMLTextAreaElement>) => void;
  onCompositionStart: () => void;
  onCompositionEnd: () => void;
  placeholder: string;
  onSubmit: () => void;
  onStop: () => void;
  queue: QueuedGoal[];
  onRemoveQueued: (id: string) => void;
}

export function ChatTab({
  rows,
  scroll,
  busy,
  working,
  workingLabel,
  empty,
  emptyLabel,
  earlierLabel,
  ariaLabel,
  undoError,
  input,
  onInputChange,
  textareaRef,
  ac,
  onKeyDown,
  onCompositionStart,
  onCompositionEnd,
  placeholder,
  onSubmit,
  onStop,
  queue,
  onRemoveQueued,
}: ChatTabProps) {
  const { t } = useI18n();

  // omp Composer: grow the textarea with its content (capped at MAX_ROWS) —
  // the height depends on the controlled value through the DOM ref, which
  // the dependency analyzer cannot see.
  // biome-ignore lint/correctness/useExhaustiveDependencies: ref-measured autosize
  useLayoutEffect(() => {
    autosize(textareaRef.current);
  }, [input]);

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <TranscriptList
        ariaLabel={ariaLabel}
        className="min-h-0 w-full flex-1"
        controller={scroll}
        earlierLabel={earlierLabel}
        empty={empty}
        emptyLabel={emptyLabel}
        rows={rows}
        working={working}
        workingLabel={workingLabel}
      />
      {undoError && (
        <p className="text-destructive px-4 pb-1 font-mono text-xs" role="alert">
          {t("coding.undoFailed")}: {undoError}
        </p>
      )}

      {/* composer */}
      <div className="border-t px-4 pt-2 pb-3">
        {queue.length > 0 && (
          <div className="bg-muted/40 mx-auto mb-2 w-full max-w-3xl rounded-lg border px-3 py-2">
            <p className="text-muted-foreground text-[11px] font-medium tracking-wide uppercase">
              {t("coding.queued")} · {queue.length}
            </p>
            <ul className="mt-1 space-y-0.5">
              {queue.map((q) => (
                <li className="flex items-center gap-2 text-xs" key={q.id}>
                  {q.mode === "vibe" && <Icon aria-hidden="true" className="text-primary size-3 shrink-0" name="zap" />}
                  <span className="min-w-0 flex-1 truncate">{q.goal}</span>
                  <Button
                    aria-label={t("coding.removeQueued")}
                    className="size-6"
                    onClick={() => onRemoveQueued(q.id)}
                    size="icon"
                    variant="ghost"
                  >
                    <Icon className="size-3" name="x" />
                  </Button>
                </li>
              ))}
            </ul>
          </div>
        )}
        <div className="relative mx-auto w-full max-w-3xl">
          {ac.open && (
            <ComposerSuggest
              emptyLabel={t("coding.noFiles")}
              items={ac.items}
              onPick={ac.pick}
              selected={ac.selected}
            />
          )}
          <div className="bg-card rounded-xl border shadow-sm">
            <textarea
              className="placeholder:text-muted-foreground w-full resize-none bg-transparent px-3 pt-2.5 pb-1 text-sm outline-none"
              onChange={(e) => {
                onInputChange(e.currentTarget.value);
                ac.onChange(e.currentTarget.value, e.currentTarget.selectionStart ?? 0);
              }}
              onCompositionEnd={onCompositionEnd}
              onCompositionStart={onCompositionStart}
              onKeyDown={onKeyDown}
              onSelect={(e) => ac.onCaret(e.currentTarget.selectionStart ?? 0)}
              placeholder={placeholder}
              ref={textareaRef}
              rows={1}
              spellCheck={false}
              value={input}
            />
            <div className="flex items-center justify-between px-3 pb-2">
              <span
                className={cn("text-muted-foreground text-xs", busy && queue.length > 0 && "text-primary font-medium")}
              >
                {busy && queue.length > 0 ? `${t("coding.queued")} ×${queue.length}` : t("coding.composerHint")}
              </span>
              {busy ? (
                <Button onClick={onStop} size="sm" title={t("coding.stop")} variant="outline">
                  <Icon className="size-3.5" name="square" />
                  {t("coding.stop")}
                </Button>
              ) : (
                <Button disabled={!input.trim()} onClick={onSubmit} size="sm" title={t("coding.send")}>
                  <Icon className="size-3.5" name="send" />
                  {t("coding.send")}
                </Button>
              )}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
