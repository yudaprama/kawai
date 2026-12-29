/** The pending edit's diff, derived from a tool call's args — the omp
 *  presenter model: the CALL is the preview. Used twice: while the fence
 *  streams in (`toolPreview` events, before dispatch) and while the write
 *  tool runs (the card's args, before its result lands).
 *
 *  Pure + defensive: the model authors the args JSON, so every read is
 *  guarded and any shape that doesn't fit returns `null` (the card stays
 *  head-only). Lines carry unified-diff markers (`-`/`+`) that the preview
 *  card colors; the count is capped and the overflow reported.
 */

import { isRecord } from "@/lib/utils";

export interface EditPreview {
  /** Workspace-relative target (null when the args don't name one). */
  path: string | null;
  /** Diff lines: `-old`, `+new`, or plain context. `id` is the render key
   *  (position-based — lines are append-only per derivation, so it is
   *  stable within one preview's lifetime). */
  lines: Array<{ id: string; text: string }>;
  /** True when lines were cut at the cap — `…and N more`. */
  truncated: boolean;
}

const MAX_LINES = 40;

function pushLines(out: string[], text: unknown, marker: "+" | "-"): void {
  if (typeof text !== "string" || text.length === 0) return;
  for (const line of text.split("\n")) out.push(`${marker}${line}`);
}

/** Per-op label for ast_edit — the pattern is the identity, not a diff. */
function pushOp(out: string[], op: unknown): void {
  if (!isRecord(op)) return;
  const pat = typeof op.pat === "string" ? op.pat : "";
  const replacement = typeof op.out === "string" ? op.out : "";
  pushLines(out, pat, "-");
  pushLines(out, replacement, "+");
}

/** The preview for a write-ish tool call, or null for reads/unknown shapes. */
export function deriveEditPreview(tool: string, argsText: string | undefined): EditPreview | null {
  if (!argsText) return null;
  let args: unknown;
  try {
    args = JSON.parse(argsText);
  } catch {
    return null;
  }
  if (!isRecord(args)) return null;
  const paths = Array.isArray(args.paths) ? args.paths : null;
  const path = typeof args.path === "string" ? args.path : typeof paths?.[0] === "string" ? paths[0] : null;
  const out: string[] = [];

  switch (tool) {
    case "code_edit": {
      const edits = Array.isArray(args.edits) ? args.edits : null;
      const oldText = typeof args.old_string === "string" ? args.old_string : null;
      const newText = typeof args.new_string === "string" ? args.new_string : null;
      if (edits != null) {
        for (const edit of edits) {
          if (!isRecord(edit)) continue;
          pushLines(out, edit.old_string, "-");
          pushLines(out, edit.new_string, "+");
        }
      } else if (oldText != null || newText != null) {
        pushLines(out, oldText, "-");
        pushLines(out, newText, "+");
      } else if (typeof args.diff === "string") {
        // patch/apply_patch modes: the patch text already carries markers.
        for (const line of args.diff.split("\n")) out.push(line);
      } else {
        return null;
      }
      break;
    }
    case "code_write": {
      if (typeof args.content !== "string") return null;
      pushLines(out, args.content, "+");
      break;
    }
    case "code_ast_edit": {
      const ops = Array.isArray(args.ops) ? args.ops : null;
      if (ops == null) return null;
      for (const op of ops) pushOp(out, op);
      break;
    }
    case "code_shell": {
      if (typeof args.command !== "string") return null;
      out.push(`$ ${args.command}`);
      break;
    }
    default:
      return null;
  }
  if (out.length === 0) return null;
  return {
    path,
    lines: out.slice(0, MAX_LINES).map((text, i) => ({ id: `l${i}`, text })),
    truncated: out.length > MAX_LINES,
  };
}
