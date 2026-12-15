/** Pure helpers for the tool-card module — ported from oh-my-pi's
 * `tool-render/util.ts`, trimmed to what kawai consumes (no highlight.js
 * seam — kawai's code rendering goes through shiki in the registries; no
 * result-block helpers — kawai tool outputs are strings). No DOM, no React.
 */

/** String passthrough; anything else (including null/undefined) → null. */
export function str(value: unknown): string | null {
  return typeof value === "string" ? value : null;
}

export function num(value: unknown): number | null {
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

/** Collapse all whitespace runs to single spaces (for one-line summaries). */
export function normalizeWs(s: string): string {
  return s.replace(/\s+/g, " ").trim();
}

export function truncate(s: string, maxLen = 100): string {
  return s.length <= maxLen ? s : `${s.slice(0, maxLen)}…`;
}

export function replaceTabs(s: string): string {
  return s.replace(/\t/g, "   ");
}

/** Replace `/Users/<x>` / `/home/<x>` prefixes with `~` for display. */
export function shortenPath(p: string): string {
  return p.replace(/^\/(?:Users|home)\/[^/]+(?=\/|$)/, "~");
}

// Control Sequence Introducer + OSC escapes — ANSI output IS control
// sequences; stripping them is the point of the helper.
// biome-ignore lint/suspicious/noControlCharactersInRegex: escapes are literal control codes by definition
const ANSI_RE = /\x1b(?:\[[0-9;?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\))/g;

export function stripAnsi(s: string): string {
  return s.replace(ANSI_RE, "");
}

/** Compact one-line JSON digest of arbitrary args (generic summary fallback). */
export function argsDigest(args: unknown, maxLen = 96): string {
  if (args == null) return "";
  let text: string;
  if (typeof args === "string") {
    text = args;
  } else {
    try {
      text = JSON.stringify(args);
    } catch {
      text = String(args);
    }
  }
  return truncate(normalizeWs(text), maxLen);
}

/** Parse a raw args string (the wire carries the model's fence args as JSON
 *  text); returns null for absent or unparseable text. */
export function parseArgsText(text: string | undefined): unknown {
  if (text == null) return undefined;
  const trimmed = text.trim();
  if (!trimmed.startsWith("{") && !trimmed.startsWith("[")) return undefined;
  try {
    return JSON.parse(trimmed) as unknown;
  } catch {
    return undefined;
  }
}

/** Streaming partial-output tail: ANSI-stripped, tabs widened, capped to the
 *  LAST 2048 chars with a leading ellipsis (omp `tv-partial` behavior). */
export const PARTIAL_TAIL_CHARS = 2048;

export function partialTail(text: string): string {
  const clean = stripAnsi(replaceTabs(text));
  return clean.length > PARTIAL_TAIL_CHARS ? `…${clean.slice(-PARTIAL_TAIL_CHARS)}` : clean;
}
