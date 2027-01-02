/** Result-fact stubs for the coding tier's tool cards — the omp `⎿` line.
 *
 * omp's presenters collapse a settled tool to ONE line that still carries the
 * result's headline fact (grep match counts, edit +/− stats, bash exit code).
 * kawai's card head already carries the ARGS summary (path/pattern —
 * `tool-summary.ts`); the stub carries the RESULT summary, derived from the
 * flat envelope the backend emitted (`CodeToolEntry.output`).
 *
 * Pure + defensive: the envelope JSON's spellings vary by engine version and
 * the output is the model-facing fence result, so every read is guarded — an
 * unparsable or unknown envelope returns `null` and the card stays head-only.
 * Facts stay locale-neutral devtool tokens (`12 matches`, `exit 0`), the same
 * register as the cards' elapsed badges.
 */

import { isRecord } from "@/lib/utils";
import { num, str } from "@/components/tool-card/util";

/** Added/removed line counts from a unified diff (hunk headers excluded). */
function countDiff(diff: string): { added: number; removed: number } {
  let added = 0;
  let removed = 0;
  for (const line of diff.split("\n")) {
    if (line.startsWith("+++") || line.startsWith("---")) continue;
    if (line.startsWith("+")) added += 1;
    else if (line.startsWith("-")) removed += 1;
  }
  return { added, removed };
}

/** `842 B`, `12.4 KB`, `3.1 MB` — the write card's byte fact. */
function fmtBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / (1024 * 1024)).toFixed(1)} MB`;
}

/** `+12 −3 src/a.ts · +1 −0 src/b.ts · +2 more` — per-file diff stats,
 *  capped at two files before a `+N more` tail. */
function diffFilesStub(files: unknown): string | null {
  if (!Array.isArray(files)) return null;
  const parts: string[] = [];
  for (const f of files.slice(0, 2)) {
    if (!isRecord(f)) continue;
    const path = str(f.path) ?? "";
    const { added, removed } = countDiff(str(f.diff) ?? "");
    if (added === 0 && removed === 0) {
      if (path) parts.push(path);
      continue;
    }
    parts.push(`+${added} −${removed}${path ? ` ${path}` : ""}`);
  }
  if (parts.length === 0) return null;
  const rest = files.length - Math.min(files.length, 2);
  if (rest > 0) parts.push(`+${rest} more`);
  return parts.join(" · ");
}

/** One settled tool call's result headline, or `null` when nothing derivable. */
export function codeToolStub(tool: string, output: string | undefined): string | null {
  if (!output) return null;
  let envelope: unknown;
  try {
    envelope = JSON.parse(output);
  } catch {
    return null;
  }
  if (!isRecord(envelope)) return null;
  const truncated = envelope.truncated === true ? " (truncated)" : "";

  switch (tool) {
    case "code_read": {
      const lines = num(envelope.totalLines);
      const entries = Array.isArray(envelope.entries) ? envelope.entries.length : null;
      const parts: string[] = [];
      if (envelope.summary === true) parts.push("summary");
      if (lines != null) parts.push(`${lines} lines`);
      else if (entries != null) parts.push(`${entries} entries`);
      if (envelope.elided !== true && Array.isArray(envelope.elided) && envelope.elided.length > 0)
        parts.push(`${envelope.elided.length} elided`);
      return parts.length > 0 ? parts.join(" · ") + truncated : null;
    }
    case "code_outline": {
      const items = Array.isArray(envelope.items) ? envelope.items.length : null;
      if (items == null) return null;
      const imports = envelope.importsOmitted === true ? " · imports elided" : "";
      return `${items} symbols${imports}${truncated}`;
    }
    case "code_grep": {
      const matches = num(envelope.totalMatches);
      const files = num(envelope.filesWithMatches);
      if (matches == null && files == null) return null;
      const parts: string[] = [];
      if (matches != null) parts.push(`${matches} matches`);
      if (files != null) parts.push(`${files} files`);
      return parts.join(" · ") + truncated;
    }
    case "code_glob": {
      const files = Array.isArray(envelope.files) ? envelope.files.length : null;
      return files != null ? `${files} files${truncated}` : null;
    }
    case "code_ast_grep": {
      const matches = num(envelope.matches);
      const files = num(envelope.filesWithMatches);
      if (matches == null) return null;
      return files != null ? `${matches} matches · ${files} files${truncated}` : `${matches} matches${truncated}`;
    }
    case "code_edit":
      return diffFilesStub(envelope.files);
    case "code_ast_edit": {
      const edits = num(envelope.totalEdits);
      const files = num(envelope.filesChanged);
      const perFile = diffFilesStub(envelope.files);
      const parts: string[] = [];
      if (edits != null) parts.push(`${edits} edits`);
      if (files != null) parts.push(`${files} files`);
      if (perFile != null) parts.push(perFile);
      return parts.length > 0 ? parts.join(" · ") + truncated : null;
    }
    case "code_write": {
      const stats = isRecord(envelope.stats) ? envelope.stats : null;
      if (!stats) return null;
      const bytes = num(stats.bytes);
      const created = stats.created === true;
      const size = bytes != null ? fmtBytes(bytes) : null;
      const parts: string[] = [created ? "created" : "updated"];
      if (size) parts.push(size);
      return parts.join(" · ");
    }
    case "code_shell": {
      if (envelope.timedOut === true) return "timeout";
      const exit = num(envelope.exitCode);
      return exit != null ? `exit ${exit}` : null;
    }
    case "web_search": {
      const count = num(envelope.count) ?? (Array.isArray(envelope.hits) ? envelope.hits.length : null);
      const engine = str(envelope.engine);
      if (count == null && engine == null) return null;
      return [count != null ? `${count} results` : null, engine].filter(Boolean).join(" · ");
    }
    case "web_read": {
      const chars = num(envelope.chars);
      const engine = str(envelope.engine);
      const parts = [chars != null ? `${chars} chars` : null, engine].filter(Boolean);
      return parts.length > 0 ? parts.join(" · ") : null;
    }
    case "code_ask": {
      const answer = str(envelope.answer);
      return answer ? `“${answer.length > 80 ? `${answer.slice(0, 79)}…` : answer}”` : null;
    }
    case "code_checkpoint": {
      const label = str(envelope.label);
      const id = str(envelope.id);
      return label ?? (id ? id.slice(0, 10) : "checkpoint saved");
    }
    case "code_rewind": {
      const files = Array.isArray(envelope.files) ? envelope.files : [];
      const removed = files.filter((f) => isRecord(f) && f.action === "removed").length;
      return files.length > 0
        ? `${files.length} file${files.length === 1 ? "" : "s"} restored${removed > 0 ? ` · ${removed} removed` : ""}`
        : "workspace rewound";
    }
    case "code_todo": {
      const todos = Array.isArray(envelope.todos) ? envelope.todos : [];
      if (todos.length === 0) return null;
      const done = todos.filter((t) => isRecord(t) && t.status === "completed").length;
      const active = todos.filter((t) => isRecord(t) && t.status === "in_progress").length;
      const parts = [`${done}/${todos.length} done`];
      if (active > 0) parts.push(`${active} active`);
      return parts.join(" · ");
    }
    case "code_subagent": {
      const rounds = num(envelope.rounds);
      const tools =
        typeof envelope.tools === "number"
          ? envelope.tools
          : Array.isArray(envelope.tools)
            ? envelope.tools.length
            : null;
      const files = Array.isArray(envelope.files) ? envelope.files.length : null;
      const parts: string[] = [];
      if (rounds != null) parts.push(`${rounds} rounds`);
      if (tools != null) parts.push(`${tools} tools`);
      if (files != null && files > 0) parts.push(`${files} files`);
      return parts.length > 0 ? parts.join(" · ") : null;
    }
    default:
      return null;
  }
}
