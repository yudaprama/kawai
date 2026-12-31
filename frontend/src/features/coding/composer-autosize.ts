/** omp Composer textarea metrics: line-height 20px + 8px vertical padding
 *  × 2 (kept in sync with omp-shell.css and the Chat tab's input). The
 *  height depends on the controlled value through the DOM ref, which the
 *  dependency analyzer cannot see — call this from a layout effect keyed on
 *  the textarea's value. */
export const COMPOSER_LINE_PX = 20;
export const COMPOSER_PAD_Y = 16;
export const COMPOSER_MAX_ROWS = 8;

export function autosizeComposer(el: HTMLTextAreaElement | null): void {
  if (!el) return;
  el.style.height = "0px";
  const max = COMPOSER_MAX_ROWS * COMPOSER_LINE_PX + COMPOSER_PAD_Y;
  el.style.height = `${Math.max(COMPOSER_LINE_PX + COMPOSER_PAD_Y, Math.min(el.scrollHeight, max))}px`;
  el.style.overflowY = el.scrollHeight > max ? "auto" : "hidden";
}
