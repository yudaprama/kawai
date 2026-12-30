/** Pure token parsing + the command registry shape for the Coding composer's
 * omp-style autocomplete. `/` at MESSAGE START opens the command list (omp
 * runs commands at the composer's start); `@` anywhere opens a workspace
 * file lookup backed by the `code_files` op. The async half lives in the
 * hook (`use-composer-autocomplete.ts`) — this module is the deterministic
 * part the tests pin.
 */

export interface CodeCommand {
  /** Slug after the `/` (`undo`). */
  name: string;
  /** One-line what-it-does (i18n'd when the page builds the list). */
  description: string;
  /** The text after the command token in the input ("" when bare). A command
   *  that consumes the text (`/vibe <directive>`) returns `true` and owns the
   *  composer content — the popup then skips its own clear. */
  run: (arg: string) => unknown;
}

/** omp's `/vibe <directive>`: the command ENTERS the mode and submits the
 *  directive in one line. Bare `/vibe` (trailing whitespace only) is the
 *  toggle. `null` when the input is not a vibe command at all (`/vibes` is
 *  a different word, not a typo of this one). */
export function parseVibeDirective(input: string): { kind: "toggle" } | { kind: "directive"; text: string } | null {
  const goal = input.trim();
  if (!goal.startsWith("/vibe")) return null;
  const rest = goal.slice("/vibe".length);
  if (rest.length > 0 && !/^\s/.test(rest)) return null;
  const directive = rest.trim();
  return directive ? { kind: "directive", text: directive } : { kind: "toggle" };
}

export type ComposerToken =
  | { mode: "none" }
  | { mode: "command"; fragment: string; start: number; end: number }
  | { mode: "file"; fragment: string; start: number; end: number };

export type ComposerSuggestion = { kind: "command"; command: CodeCommand } | { kind: "file"; path: string };

/** The autocomplete token at `caret`: the whitespace-delimited word the
 *  caret sits in. Empty token (caret on whitespace) → none. */
export function parseComposerToken(value: string, caret: number): ComposerToken {
  const at = Math.min(Math.max(caret, 0), value.length);
  let start = at;
  while (start > 0 && !/\s/.test(value[start - 1] ?? "")) start -= 1;
  let end = start;
  while (end < value.length && !/\s/.test(value[end] ?? "")) end += 1;
  const token = value.slice(start, end);
  if (start === 0 && token.startsWith("/")) {
    return { mode: "command", fragment: token.slice(1), start, end };
  }
  if (token.startsWith("@")) {
    return { mode: "file", fragment: token.slice(1), start, end };
  }
  return { mode: "none" };
}

/** Prefix match on the command slug; empty fragment shows every command. */
export function filterCommands(commands: CodeCommand[], fragment: string): CodeCommand[] {
  const q = fragment.trim().toLowerCase();
  if (!q) return commands;
  return commands.filter((c) => c.name.toLowerCase().startsWith(q));
}

/** Replace the `@…` token `[start, end)` with the picked path plus a
 *  trailing space; returns the new text and where the caret lands. */
export function applyFileToken(
  value: string,
  start: number,
  end: number,
  path: string,
): { text: string; caret: number } {
  const rest = value.slice(end);
  // Keep the author's own spacing: no separator when the text after the
  // token already starts with whitespace.
  const sep = /^\s/.test(rest) ? "" : " ";
  const text = `${value.slice(0, start)}${path}${sep}${rest}`;
  return { text, caret: start + path.length + sep.length };
}
