/** One-line tool-argument summaries — the omp `Summary` slot for the cards
 *  kawai dispatches (the code tier; see PLAN-omp-webui.md §5). Args come from
 *  the model's fence, so every field is checked defensively: spellings vary.
 *  Unknown tools fall back to the compact JSON digest in the card shell.
 */

import { isRecord } from "@/lib/utils";
import { normalizeWs, num, str, truncate } from "./util";

export interface ToolSummary {
  path?: string;
  /** 1-based first line (code_read `offset`). */
  from?: number;
  /** Inclusive last line (offset + limit − 1). */
  to?: number;
  pattern?: string;
  /** Extra qualifier shown after the anchor ("summary", the glob, …). */
  note?: string;
  /** Standalone label with no leading separator (e.g. "4 tasks"). */
  label?: string;
}

function anchorPath(args: Record<string, unknown>): string | null {
  return str(args.path) ?? str(args.file) ?? str(args.filePath);
}

function anchorPattern(args: Record<string, unknown>): string | null {
  return str(args.pattern) ?? str(args.query);
}

export function summarizeToolArgs(name: string, args: unknown): ToolSummary | null {
  if (!isRecord(args)) return null;
  switch (name) {
    case "code_read": {
      const path = anchorPath(args);
      if (path == null) return null;
      const from = num(args.offset);
      const limit = num(args.limit);
      const to = from != null && limit != null ? from + limit - 1 : null;
      return {
        path,
        from: from ?? undefined,
        to: to ?? undefined,
        note: args.summary === true ? "summary" : undefined,
      };
    }
    case "code_grep":
    case "code_ast_grep": {
      const pattern = anchorPattern(args);
      if (pattern == null) return null;
      const glob = str(args.glob);
      return { pattern, path: anchorPath(args) ?? undefined, note: glob ?? undefined };
    }
    case "code_glob": {
      const pattern = anchorPattern(args);
      return pattern == null ? null : { pattern };
    }
    case "code_outline": {
      const path = anchorPath(args);
      return path == null ? null : { path, note: str(args.lang) ?? undefined };
    }
    case "code_shell": {
      const command = str(args.command);
      if (command == null) return null;
      return { pattern: truncate(normalizeWs(command) || "…", 80) };
    }
    case "code_write":
    case "code_edit": {
      const path = anchorPath(args);
      return path == null ? null : { path };
    }
    case "code_todo": {
      const todos = Array.isArray(args.todos) ? args.todos : [];
      const active = todos.filter((t) => isRecord(t) && t.status === "in_progress").length;
      return { label: active > 0 ? `${todos.length} tasks · ${active} active` : `${todos.length} tasks` };
    }
    case "web_read": {
      const url = str(args.url);
      return url == null ? null : { label: truncate(url, 72) };
    }
    case "code_ask": {
      const question = str(args.question);
      return { label: question ? truncate(question, 72) : "clarification" };
    }
    case "code_checkpoint": {
      const label = str(args.label);
      return { label: label ? truncate(label, 60) : "restore point" };
    }
    case "code_rewind":
      return { label: "rewind workspace" };
    case "memory_save": {
      const title = str(args.title);
      return { label: title ? truncate(title, 72) : "remember" };
    }
    case "memory_search": {
      const query = str(args.query);
      return { pattern: query ? truncate(query, 72) : undefined };
    }
    case "code_ast_edit": {
      const paths = Array.isArray(args.paths) ? args.paths.filter((p): p is string => typeof p === "string") : [];
      const ops = Array.isArray(args.ops)
        ? args.ops
            .filter(isRecord)
            .map((op) => str(op.pat))
            .filter((p): p is string => p != null)
        : [];
      return {
        pattern: ops[0],
        path: paths[0],
        note: ops.length > 1 ? `${ops.length} ops` : undefined,
      };
    }
    default: {
      const path = anchorPath(args);
      const pattern = anchorPattern(args);
      if (path == null && pattern == null) return null;
      return { path: path ?? undefined, pattern: pattern ?? undefined };
    }
  }
}
