/** The session browser's pure half (omp's resume picker, kawai shapes): the
 *  wire type mirrored from `logic::code_run::CodeRunSummary` plus the
 *  formatting helpers the list rows share. Facts stay locale-neutral
 *  devtool tokens (`3m`, `12 tools`), the same register as the cards.
 */

export interface RunSummary {
  runId: string;
  /** Row `updated_at` (ms epoch) — the list orders by it. */
  updatedAt: number;
  /** The first turn's goal (what started the run). */
  goal: string;
  turns: number;
  toolCalls: number;
  changedFiles: number;
  inputTokens: number;
  outputTokens: number;
  elapsedMs: number;
  /** `answered` | `maxRounds` | `timeBudget` | `modelError` | `stopped`. */
  stopReason: string;
  error: string | null;
}

/** Compact age token for a list row: `now`, `3m`, `2h`, `5d`, `21d`. */
export function formatRunAge(updatedAt: number, now: number): string {
  const delta = Math.max(0, now - updatedAt);
  const minutes = Math.floor(delta / 60_000);
  if (minutes < 1) return "now";
  if (minutes < 60) return `${minutes}m`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours}h`;
  const days = Math.floor(hours / 24);
  return `${Math.min(days, 99)}d`;
}

/** The row's outcome class: the last turn's stop reason decides. */
export function runOutcome(s: Pick<RunSummary, "stopReason" | "error">): "ok" | "err" | "limit" {
  if (s.error != null || s.stopReason === "modelError") return "err";
  if (s.stopReason === "maxRounds" || s.stopReason === "timeBudget" || s.stopReason === "stopped") return "limit";
  return "ok";
}
