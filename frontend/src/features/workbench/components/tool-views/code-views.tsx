import { useState, type ReactNode } from "react";
import { Icon } from "@/components/shared/icon";
import { Pill, SectionLabel } from "./atoms";
import { fmtBytes, isRecord, toNum } from "./format";

/**
 * Vibe-coding tool views — the flat `kind`-tagged JSON envelopes the
 * `code-tools` Rust toolset emits (`crates/toolsets/code-tools/src/*`). One
 * implementation, two registrations: the Workbench step rail
 * (`tool-views/index.tsx` → `renderStepReport`) and the chat inspector
 * (`ai-elements/tool-renderers/index.tsx` → `renderToolOutput`) both point at
 * the `renderCode*` guards exported here, so a code tool's card looks the
 * same on every surface.
 */

// ── shared bits ─────────────────────────────────────────────────────────────

const CODE_BLOCK = "bg-card overflow-x-auto rounded-lg border font-mono text-xs leading-relaxed";

/** One numbered source line — the code_read file window. */
function CodeLine({ n, text }: { n: number; text: string }) {
  return (
    <div className="flex gap-3">
      <span className="text-muted-foreground w-10 shrink-0 select-none text-right tabular-nums">{n}</span>
      <span className="text-foreground whitespace-pre">{text}</span>
    </div>
  );
}

/** One unified-diff line — the code_edit card body. Added green, removed
 *  red, `@@` hunks and `---`/`+++` file headers muted, context plain. */
function DiffLine({ text }: { text: string }) {
  const cls = text.startsWith("+")
    ? "text-success bg-success/5"
    : text.startsWith("-")
      ? "text-destructive bg-destructive/5"
      : text.startsWith("@@") || text.startsWith("---") || text.startsWith("+++")
        ? "text-muted-foreground"
        : "text-foreground";
  return <div className={`${cls} whitespace-pre`}>{text.length > 0 ? text : " "}</div>;
}

/** The window note under a capped list — "…and N more" only when cut. */
function MoreNote({ shown, total, noun }: { shown: number; total: number; noun: string }) {
  if (total <= shown) return null;
  return (
    <SectionLabel>
      …and {total - shown} more {noun}
    </SectionLabel>
  );
}

// ── code_read ───────────────────────────────────────────────────────────────

interface CodeEntry {
  name: string;
  type: string;
  size: number | null;
}

/** code_read → numbered file window / directory listing / binary note. */
export function CodeReadView({ data }: { data: Record<string, unknown> }) {
  const path = typeof data.path === "string" ? data.path : "";
  const truncated = data.truncated === true;
  // Declared before the early returns below (hooks run in a fixed order).
  const [expanded, setExpanded] = useState(false);

  if (data.binary === true) {
    const bytes = toNum(data.bytes);
    return (
      <div className="space-y-2">
        <SectionLabel>
          {path} — binary file{bytes != null ? `, ${fmtBytes(bytes)}` : ""}
        </SectionLabel>
        {truncated && <Pill>truncated</Pill>}
      </div>
    );
  }

  if (data.dir === true) {
    const entries: CodeEntry[] = (Array.isArray(data.entries) ? data.entries : [])
      .filter(isRecord)
      .map((e) => ({
        name: typeof e.name === "string" ? e.name : "",
        type: typeof e.type === "string" ? e.type : "file",
        size: toNum(e.size),
      }))
      .filter((e) => e.name !== "");
    const shown = 200;
    return (
      <div className="space-y-2">
        <SectionLabel>
          {path} — {entries.length} entries
        </SectionLabel>
        <ul className={CODE_BLOCK} style={{ maxHeight: "24rem" }}>
          {entries.slice(0, shown).map((e) => (
            <li className="flex items-center gap-2 px-3 py-1" key={`${e.type}:${e.name}`}>
              <Icon className="text-muted-foreground size-3.5 shrink-0" name={e.type === "dir" ? "folder" : "file"} />
              <span className="text-foreground truncate">{e.name}</span>
              {e.type === "dir" && <span className="text-muted-foreground">/</span>}
              {e.size != null && e.type === "file" && (
                <span className="text-muted-foreground ml-auto shrink-0">{fmtBytes(e.size)}</span>
              )}
            </li>
          ))}
        </ul>
        <MoreNote shown={shown} total={entries.length} noun="entries" />
        {truncated && <Pill>truncated</Pill>}
      </div>
    );
  }

  // File window: 1-based numbered lines. Gaps are real: a windowed read
  // starts at `offset`, and a `summary` read elides bodies, so the rows are
  // rendered with their line numbers intact and an explicit marker where the
  // sequence breaks.
  const lines = (Array.isArray(data.lines) ? data.lines : [])
    .filter(isRecord)
    .map((l) => ({ n: toNum(l.n) ?? 0, text: typeof l.text === "string" ? l.text : "" }));
  const totalLines = toNum(data.totalLines);
  const summary = isRecord(data.summary) ? data.summary : null;
  const summaryApplied = summary?.applied === true;
  const language = summaryApplied && typeof summary.language === "string" ? summary.language : "";
  const elidedByStart = new Map<number, number>();
  for (const entry of Array.isArray(data.elided) ? data.elided.filter(isRecord) : []) {
    const start = toNum(entry.startLine);
    const count = toNum(entry.lines);
    if (start != null && count != null) elidedByStart.set(start, count);
  }
  const preview = 12;
  const collapsible = lines.length > preview + 1;
  const shown = expanded ? 500 : preview;
  const visibleLines = lines.slice(0, shown);
  const rows: ReactNode[] = [];
  let previous = 0;
  for (const l of visibleLines) {
    if (l.n > previous + 1) {
      const gap = elidedByStart.get(previous + 1) ?? l.n - previous - 1;
      rows.push(
        <div className="text-muted-foreground flex gap-3 px-3 py-0.5 text-[0.6875rem]" key={`gap:${previous}:${l.n}`}>
          <span className="w-10 shrink-0 text-right">⋯</span>
          <span>
            {gap} {gap === 1 ? "line" : "lines"} {summaryApplied ? "elided" : "not shown"} (L
            {previous + 1}–{l.n - 1})
          </span>
        </div>,
      );
    }
    rows.push(<CodeLine key={l.n} n={l.n} text={l.text} />);
    previous = l.n;
  }
  return (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center gap-2">
        <SectionLabel>
          {path}
          {totalLines != null ? ` — ${totalLines} lines` : ""}
          {truncated ? " — truncated" : ""}
        </SectionLabel>
        {summaryApplied && <Pill>summary</Pill>}
        {language && <Pill>{language}</Pill>}
      </div>
      <div className={CODE_BLOCK} style={{ maxHeight: expanded ? "24rem" : undefined }}>
        {rows}
      </div>
      {collapsible && !expanded ? (
        <button
          className="text-muted-foreground hover:text-foreground self-start font-mono text-[10.5px] hover:underline"
          onClick={() => setExpanded(true)}
          type="button"
        >
          ⋯ {lines.length - preview} more lines
        </button>
      ) : collapsible ? (
        <button
          className="text-muted-foreground hover:text-foreground self-start font-mono text-[10.5px] hover:underline"
          onClick={() => setExpanded(false)}
          type="button"
        >
          collapse
        </button>
      ) : null}
      <MoreNote shown={shown} total={lines.length} noun="lines" />
    </div>
  );
}

// ── code_grep ───────────────────────────────────────────────────────────────

interface GrepMatch {
  file: string;
  line: number | null;
  text: string;
  before: { line: number; text: string }[];
  after: { line: number; text: string }[];
}

/** code_grep → match list (file:line + hit text), context collapsible. */
export function CodeGrepView({ data }: { data: Record<string, unknown> }) {
  const matches: GrepMatch[] = (Array.isArray(data.matches) ? data.matches : [])
    .filter(isRecord)
    .map((m) => ({
      file: typeof m.file === "string" ? m.file : "",
      line: toNum(m.line),
      text: typeof m.text === "string" ? m.text : "",
      before: ctxLines(m.before),
      after: ctxLines(m.after),
    }))
    .filter((m) => m.file !== "" || m.text !== "");
  const pattern = typeof data.pattern === "string" ? data.pattern : "";
  const filesWithMatches = toNum(data.filesWithMatches);
  const filesSearched = toNum(data.filesSearched);
  const truncated = data.truncated === true;
  const shown = 100;
  if (matches.length === 0) {
    return (
      <SectionLabel>
        {pattern ? `No matches for ${pattern}` : "No matches"}
        {filesSearched != null ? ` — searched ${filesSearched} files` : ""}
      </SectionLabel>
    );
  }
  return (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center gap-2">
        <SectionLabel>
          {matches.length} matches in {filesWithMatches ?? matches.length} files
          {filesSearched != null ? ` (searched ${filesSearched})` : ""}
        </SectionLabel>
        {pattern && <Pill>{pattern}</Pill>}
        {truncated && <Pill>truncated</Pill>}
      </div>
      <ul className="space-y-1.5">
        {matches.slice(0, shown).map((m, i) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: tool outputs may legitimately contain duplicate entries
          <li className="bg-card rounded-lg border" key={`${m.file}:${m.line}:${i}`}>
            {m.before.length + m.after.length > 0 ? (
              <details>
                <summary className="flex cursor-pointer items-center gap-2 px-3 py-1.5">
                  <span className="text-muted-foreground truncate font-mono text-[0.6875rem]">
                    {m.file}
                    {m.line != null ? `:${m.line}` : ""}
                  </span>
                  <span className="text-foreground truncate font-mono text-xs">{m.text}</span>
                </summary>
                <div className={`${CODE_BLOCK} border-t px-3 py-1.5`}>
                  {m.before.map((l) => (
                    <CodeLine key={`b${l.line}`} n={l.line} text={l.text} />
                  ))}
                  <div className="text-foreground font-medium">
                    <CodeLine n={m.line ?? 0} text={m.text} />
                  </div>
                  {m.after.map((l) => (
                    <CodeLine key={`a${l.line}`} n={l.line} text={l.text} />
                  ))}
                </div>
              </details>
            ) : (
              <div className="flex items-center gap-2 px-3 py-1.5">
                <span className="text-muted-foreground truncate font-mono text-[0.6875rem]">
                  {m.file}
                  {m.line != null ? `:${m.line}` : ""}
                </span>
                <span className="text-foreground truncate font-mono text-xs">{m.text}</span>
              </div>
            )}
          </li>
        ))}
      </ul>
      <MoreNote shown={shown} total={matches.length} noun="matches" />
    </div>
  );
}

function ctxLines(raw: unknown): { line: number; text: string }[] {
  return (Array.isArray(raw) ? raw : [])
    .filter(isRecord)
    .map((l) => ({ line: toNum(l.line) ?? 0, text: typeof l.text === "string" ? l.text : "" }));
}

// ── code_ast_grep ───────────────────────────────────────────────────────────

interface AstHit {
  file: string;
  line: number;
  endLine: number | null;
  text: string;
  textTruncated: boolean;
  before: { line: number; text: string }[];
  after: { line: number; text: string }[];
  single: [string, string][];
  multi: [string, number][];
}

/** code_ast_grep → structural hits (shape match text + context + the
 *  `$NAME` / `$$$NAME` bindings when the call asked for them). */
export function CodeAstGrepView({ data }: { data: Record<string, unknown> }) {
  const hits: AstHit[] = (Array.isArray(data.matches) ? data.matches : [])
    .filter(isRecord)
    .map((m) => {
      const captures = isRecord(m.captures) ? m.captures : null;
      const singleMap = captures && isRecord(captures.single) ? captures.single : {};
      const multiMap = captures && isRecord(captures.multi) ? captures.multi : {};
      return {
        file: typeof m.file === "string" ? m.file : "",
        line: toNum(m.line) ?? 0,
        endLine: toNum(m.endLine),
        text: typeof m.text === "string" ? m.text : "",
        textTruncated: m.textTruncated === true,
        before: ctxLines(m.before),
        after: ctxLines(m.after),
        single: Object.entries(singleMap).map(([k, v]): [string, string] => [k, String(v)]),
        multi: Object.entries(multiMap).map(([k, v]): [string, number] => [k, Array.isArray(v) ? v.length : 0]),
      };
    })
    .filter((m) => m.file !== "" || m.text !== "");
  const pattern = typeof data.pattern === "string" ? data.pattern : "";
  const filesWithMatches = toNum(data.filesWithMatches);
  const filesSearched = toNum(data.filesSearched);
  const truncated = data.truncated === true;
  const warnings = (Array.isArray(data.warnings) ? data.warnings : []).filter(
    (w): w is string => typeof w === "string",
  );
  const missing = (Array.isArray(data.missingGrammars) ? data.missingGrammars : []).filter(
    (g): g is string => typeof g === "string",
  );
  const shown = 60;
  const warningList = (warnings.length > 0 || missing.length > 0) && (
    <ul className="space-y-0.5">
      {warnings.slice(0, 5).map((w, i) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: warnings may repeat
        <li className="text-muted-foreground text-xs" key={`w${i}`}>
          ⚠ {w}
        </li>
      ))}
      {missing.length > 0 && (
        <li className="text-muted-foreground text-xs">skipped (no grammar linked): {missing.join(", ")}</li>
      )}
    </ul>
  );
  if (hits.length === 0) {
    return (
      <div className="space-y-2">
        <SectionLabel>
          {pattern ? `No structural matches for ${pattern}` : "No structural matches"}
          {filesSearched != null ? ` — searched ${filesSearched} files` : ""}
        </SectionLabel>
        {pattern && <Pill>{pattern}</Pill>}
        {warningList}
      </div>
    );
  }
  return (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center gap-2">
        <SectionLabel>
          {hits.length} matches in {filesWithMatches ?? hits.length} files
          {filesSearched != null ? ` (searched ${filesSearched})` : ""}
        </SectionLabel>
        {pattern && <Pill>{pattern}</Pill>}
        {truncated && <Pill>truncated</Pill>}
      </div>
      {warningList}
      <ul className="space-y-1.5">
        {hits.slice(0, shown).map((hit, i) => {
          const textLines = hit.text.split("\n");
          const hasBody = hit.before.length + hit.after.length > 0 || hit.single.length + hit.multi.length > 0;
          const head = `${hit.file}${hit.line ? `:${hit.line}` : ""}`;
          const row = (
            <>
              <span className="text-muted-foreground truncate font-mono text-[0.6875rem]">{head}</span>
              <span className="text-foreground truncate font-mono text-xs">{textLines[0]}</span>
            </>
          );
          if (!hasBody && textLines.length === 1) {
            return (
              // biome-ignore lint/suspicious/noArrayIndexKey: hits may legitimately repeat
              <li className="flex items-center gap-2 rounded-lg border px-3 py-1.5" key={`${head}:${i}`}>
                {row}
              </li>
            );
          }
          return (
            // biome-ignore lint/suspicious/noArrayIndexKey: hits may legitimately repeat
            <li className="bg-card rounded-lg border" key={`${head}:${i}`}>
              <details>
                <summary className="flex cursor-pointer items-center gap-2 px-3 py-1.5">{row}</summary>
                <div className={`${CODE_BLOCK} border-t px-3 py-1.5`}>
                  {hit.before.map((l) => (
                    <div className="opacity-60" key={`b${l.line}`}>
                      <CodeLine n={l.line} text={l.text} />
                    </div>
                  ))}
                  {textLines.map((text, index) => (
                    // biome-ignore lint/suspicious/noArrayIndexKey: match text repeats verbatim
                    <CodeLine key={`m${index}`} n={hit.line + index} text={text} />
                  ))}
                  {hit.after.map((l) => (
                    <div className="opacity-60" key={`a${l.line}`}>
                      <CodeLine n={l.line} text={l.text} />
                    </div>
                  ))}
                </div>
                {(hit.single.length > 0 || hit.multi.length > 0 || hit.textTruncated) && (
                  <div className="flex flex-wrap items-center gap-1.5 px-3 py-1.5">
                    {hit.single.map(([name, value]) => (
                      <Pill key={`s:${name}`}>
                        ${name} = {value}
                      </Pill>
                    ))}
                    {hit.multi.map(([name, count]) => (
                      <Pill key={`m:${name}`}>
                        $$${name} · {count} {count === 1 ? "node" : "nodes"}
                      </Pill>
                    ))}
                    {hit.textTruncated && <Pill>text cut</Pill>}
                  </div>
                )}
              </details>
            </li>
          );
        })}
      </ul>
      <MoreNote shown={shown} total={hits.length} noun="matches" />
    </div>
  );
}

// ── code_outline ────────────────────────────────────────────────────────────

interface OutlineEntry {
  name: string;
  symbolType: string;
  signature: string;
  startLine: number | null;
  endLine: number | null;
  exported: boolean;
  public: boolean;
  members: OutlineEntry[];
}

function outlineEntries(raw: unknown): OutlineEntry[] {
  return (Array.isArray(raw) ? raw : []).filter(isRecord).map((entry) => ({
    name: typeof entry.name === "string" ? entry.name : "",
    symbolType: typeof entry.symbolType === "string" ? entry.symbolType : "",
    signature: typeof entry.signature === "string" ? entry.signature : "",
    startLine: toNum(entry.startLine),
    endLine: toNum(entry.endLine),
    exported: entry.exported === true,
    public: entry.public === true,
    members: outlineEntries(entry.members),
  }));
}

/** code_outline → the file's declaration skeleton (items + their members). */
export function CodeOutlineView({ data }: { data: Record<string, unknown> }) {
  const items = outlineEntries(data.items);
  const path = typeof data.path === "string" ? data.path : "";
  const language = typeof data.language === "string" ? data.language : "";
  const totalLines = toNum(data.totalLines);
  const importsOmitted = toNum(data.importsOmitted);
  const truncated = data.truncated === true;
  const note = typeof data.note === "string" ? data.note : "";
  const shown = 200;
  const lineRange = (start: number | null, end: number | null) =>
    start == null ? "" : end != null && end !== start ? `L${start}–${end}` : `L${start}`;
  if (items.length === 0) {
    return (
      <div className="space-y-2">
        <SectionLabel>{path ? `${path} — no declarations` : "No declarations"}</SectionLabel>
        {note && <p className="text-muted-foreground text-xs">{note}</p>}
      </div>
    );
  }
  return (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center gap-2">
        <SectionLabel>
          {path} — {items.length} {items.length === 1 ? "declaration" : "declarations"}
          {totalLines != null ? ` of ${totalLines} lines` : ""}
        </SectionLabel>
        {language && <Pill>{language}</Pill>}
        {importsOmitted != null && importsOmitted > 0 && <Pill>{importsOmitted} imports omitted</Pill>}
        {truncated && <Pill>truncated</Pill>}
      </div>
      <ul className="bg-card overflow-hidden rounded-lg border">
        {items.slice(0, shown).map((item, i) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: outlines may repeat a name across impls
          <li className="border-b last:border-b-0" key={`${item.name}:${i}`}>
            <div className="flex flex-wrap items-center gap-2 px-3 py-1.5">
              {item.symbolType && <Pill>{item.symbolType}</Pill>}
              <span className="text-foreground truncate font-mono text-xs font-medium">{item.name}</span>
              {item.signature && (
                <span className="text-muted-foreground truncate font-mono text-[0.6875rem]">{item.signature}</span>
              )}
              <span className="text-muted-foreground ml-auto shrink-0 font-mono text-[0.625rem]">
                {lineRange(item.startLine, item.endLine)}
              </span>
            </div>
            {item.members.length > 0 && (
              <div className="space-y-0.5 px-3 pb-1.5 pl-8">
                {item.members.slice(0, 12).map((member, j) => (
                  // biome-ignore lint/suspicious/noArrayIndexKey: member names may repeat
                  <div className="flex flex-wrap items-center gap-2" key={`${member.name}:${j}`}>
                    <span
                      className={
                        member.public
                          ? "text-foreground truncate font-mono text-[0.6875rem]"
                          : "text-muted-foreground truncate font-mono text-[0.6875rem]"
                      }
                    >
                      {member.name}
                    </span>
                    <span className="text-muted-foreground ml-auto shrink-0 font-mono text-[0.625rem]">
                      {lineRange(member.startLine, member.endLine)}
                    </span>
                  </div>
                ))}
                <MoreNote shown={12} total={item.members.length} noun="members" />
              </div>
            )}
          </li>
        ))}
      </ul>
      <MoreNote shown={shown} total={items.length} noun="declarations" />
    </div>
  );
}

// ── code_glob ───────────────────────────────────────────────────────────────

/** code_glob → matched path list with sizes. */
export function CodeGlobView({ data }: { data: Record<string, unknown> }) {
  const files = (Array.isArray(data.files) ? data.files : [])
    .filter(isRecord)
    .map((f) => ({
      path: typeof f.path === "string" ? f.path : "",
      size: toNum(f.size),
    }))
    .filter((f) => f.path !== "");
  const pattern = typeof data.pattern === "string" ? data.pattern : "";
  const truncated = data.truncated === true;
  const shown = 200;
  if (files.length === 0) {
    return <SectionLabel>{pattern ? `No files match ${pattern}` : "No files match"}</SectionLabel>;
  }
  return (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center gap-2">
        <SectionLabel>{files.length} files</SectionLabel>
        {pattern && <Pill>{pattern}</Pill>}
        {truncated && <Pill>truncated</Pill>}
      </div>
      <ul className={CODE_BLOCK} style={{ maxHeight: "24rem" }}>
        {files.slice(0, shown).map((f) => (
          <li className="flex items-center gap-3 px-3 py-1" key={f.path}>
            <span className="text-foreground truncate">{f.path}</span>
            {f.size != null && <span className="text-muted-foreground ml-auto shrink-0">{fmtBytes(f.size)}</span>}
          </li>
        ))}
      </ul>
      <MoreNote shown={shown} total={files.length} noun="files" />
    </div>
  );
}

// ── code_edit ───────────────────────────────────────────────────────────────

interface EditFile {
  path: string;
  op: string;
  diff: string;
  firstChangedLine: number | null;
  warnings: string[];
  parseRegressed: boolean;
}

/** One edited file's diff card — header (path + op + warning pills) over the
 *  unified-diff body. Multi-file edits render one card per file. */
export function EditFileCard({ file }: { file: EditFile }) {
  const diffLines = file.diff.split("\n");
  // The `@@ -l,n +l,n @@` header carries the true start; firstChangedLine is
  // the fallback for diffs that arrive without hunks (single-block rewrites).
  const hunkStart = (() => {
    const h = diffLines.find((l) => l.startsWith("@@"));
    const m = h?.match(/\+(\d+)/);
    return m ? Number(m[1]) : null;
  })();
  let cursor = hunkStart ?? file.firstChangedLine ?? 0;
  return (
    <div className="bg-card space-y-1.5 rounded-lg border p-3">
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-foreground truncate font-mono text-xs font-medium" title={file.path}>
          {file.path}
        </span>
        {file.op && <Pill>{file.op}</Pill>}
        {file.parseRegressed && <Pill tone="down">parse regressed</Pill>}
        {file.firstChangedLine != null && (
          <span className="text-muted-foreground ml-auto shrink-0 font-mono text-[0.625rem]">
            L{file.firstChangedLine}
          </span>
        )}
      </div>
      {file.warnings.length > 0 && (
        <ul className="space-y-0.5">
          {file.warnings.map((w) => (
            <li className="text-muted-foreground text-xs" key={w}>
              ⚠ {w}
            </li>
          ))}
        </ul>
      )}
      <div className={`${CODE_BLOCK} px-3 py-2`}>
        {diffLines.map((line, i) => {
          const isRemoval = line.startsWith("-") && !line.startsWith("---");
          const isHunk = line.startsWith("@@");
          const isHeader = line.startsWith("---") || line.startsWith("+++");
          // Number only the NEW file's lines (additions + context), counted
          // from the hunk header (or firstChangedLine when no hunks arrive).
          // Removals carry the old file's numbering — blank there, and the
          // hunk header already anchors the reader.
          let lineno: number | null = null;
          if (cursor > 0 && !isRemoval && !isHunk && !isHeader) {
            lineno = cursor;
            cursor += 1;
          }
          return (
            // biome-ignore lint/suspicious/noArrayIndexKey: a diff repeats identical text lines verbatim
            <div className="flex gap-3" key={`${i}:${line.slice(0, 40)}`}>
              <span className="text-muted-foreground w-10 shrink-0 select-none text-right tabular-nums">
                {lineno ?? ""}
              </span>
              <span className="grow">
                <DiffLine text={line} />
              </span>
            </div>
          );
        })}
      </div>
    </div>
  );
}

/** code_edit → one diff card per edited file. */
export function CodeEditView({ data }: { data: Record<string, unknown> }) {
  const files: EditFile[] = (Array.isArray(data.files) ? data.files : [])
    .filter(isRecord)
    .map((f) => ({
      path: typeof f.path === "string" ? f.path : "",
      op: typeof f.op === "string" ? f.op : "",
      diff: typeof f.diff === "string" ? f.diff : "",
      firstChangedLine: toNum(f.firstChangedLine),
      warnings: Array.isArray(f.warnings) ? f.warnings.filter((w): w is string => typeof w === "string") : [],
      parseRegressed: f.parseRegressed === true,
    }))
    .filter((f) => f.path !== "" || f.diff !== "");
  if (files.length === 0) return null;
  return (
    <div className="space-y-2">
      <SectionLabel>
        {files.length} {files.length === 1 ? "file edited" : "files edited"}
      </SectionLabel>
      {files.map((f, i) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: tool outputs may legitimately contain duplicate entries
        <EditFileCard file={f} key={`${f.path}:${i}`} />
      ))}
    </div>
  );
}

// ── code_ast_edit ───────────────────────────────────────────────────────────

/** code_ast_edit → per-file rewrite diffs; files[] shares code_edit's
 *  per-file shape, so the cards are the same EditFileCard rows. */
export function CodeAstEditView({ data }: { data: Record<string, unknown> }) {
  const files: EditFile[] = (Array.isArray(data.files) ? data.files : [])
    .filter(isRecord)
    .map((f) => ({
      path: typeof f.path === "string" ? f.path : "",
      op: typeof f.op === "string" ? f.op : "",
      diff: typeof f.diff === "string" ? f.diff : "",
      firstChangedLine: toNum(f.firstChangedLine),
      warnings: Array.isArray(f.warnings) ? f.warnings.filter((w): w is string => typeof w === "string") : [],
      parseRegressed: f.parseRegressed === true,
    }))
    .filter((f) => f.path !== "");
  if (files.length === 0) return null;
  const edits = toNum(data.totalEdits);
  const limitReached = data.limitReached === true;
  return (
    <div className="space-y-2">
      <SectionLabel>
        {files.length} {files.length === 1 ? "file rewritten" : "files rewritten"}
        {edits != null && edits > 0 ? ` · ${edits} ${edits === 1 ? "edit" : "edits"}` : ""}
        {limitReached ? " · limit reached" : ""}
      </SectionLabel>
      {files.map((f, i) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: tool outputs may legitimately contain duplicate entries
        <EditFileCard file={f} key={`${f.path}:${i}`} />
      ))}
    </div>
  );
}

export function renderCodeAstEdit(parsed: unknown): ReactNode {
  return isRecord(parsed) && parsed.kind === "code_ast_edit" ? <CodeAstEditView data={parsed} /> : null;
}

// ── code_write ──────────────────────────────────────────────────────────────

/** code_write → created/updated card with byte counts. */
export function CodeWriteView({ data }: { data: Record<string, unknown> }) {
  const stats = isRecord(data.stats) ? data.stats : {};
  const bytes = toNum(stats.bytes);
  const created = stats.created === true;
  const previousBytes = toNum(data.previousBytes);
  return (
    <div className="bg-card flex items-center gap-3 rounded-lg border px-3 py-2">
      <Icon
        className={created ? "text-success size-5 shrink-0" : "text-muted-foreground size-5 shrink-0"}
        name="file-plus-2"
      />
      <div className="min-w-0 flex-1">
        <div className="text-foreground text-sm">{created ? "File created" : "File updated"}</div>
        {previousBytes != null && !created && (
          <div className="text-muted-foreground text-xs">
            {fmtBytes(previousBytes)} → {bytes != null ? fmtBytes(bytes) : "—"}
          </div>
        )}
      </div>
      {bytes != null && (
        <span className="text-muted-foreground shrink-0 font-mono text-[0.6875rem]">{fmtBytes(bytes)}</span>
      )}
    </div>
  );
}

// ── code_shell ──────────────────────────────────────────────────────────────

/** ms → `10ms` / `1.2s` for the shell footer. */
function fmtDuration(ms: number): string {
  return ms < 1000 ? `${Math.round(ms)}ms` : `${(ms / 1000).toFixed(1)}s`;
}

/** One output stream excerpt — the code_shell stdout/stderr block, previewed
 *  to its first lines and expandable in place (omp's Output affordance). */
function ShellStream({ label, text, error }: { label: string; text: string; error?: boolean }) {
  const [expanded, setExpanded] = useState(false);
  const preview = 12;
  const lines = text.replace(/\n+$/, "").split("\n");
  const collapsible = lines.length > preview + 1;
  const visible = collapsible && !expanded ? lines.slice(0, preview) : lines;
  return (
    <div className="space-y-1">
      <SectionLabel>{label}</SectionLabel>
      <div className={`${CODE_BLOCK} max-h-96 overflow-y-auto px-3 py-2`}>
        {visible.map((line, i) => (
          <div
            // biome-ignore lint/suspicious/noArrayIndexKey: command output repeats identical text lines verbatim
            key={`${i}:${line.slice(0, 40)}`}
            className={error ? "text-destructive whitespace-pre" : "text-foreground whitespace-pre"}
          >
            {line.length > 0 ? line : " "}
          </div>
        ))}
      </div>
      {collapsible && (
        <button
          className="text-muted-foreground hover:text-foreground self-start font-mono text-[10.5px] hover:underline"
          onClick={() => setExpanded((v) => !v)}
          type="button"
        >
          {expanded ? "collapse" : `⋯ ${lines.length - preview} more lines`}
        </button>
      )}
    </div>
  );
}

/** code_shell → the command line, captured stdout/stderr excerpts (expandable
 *  previews, truncation notice) and a status/time footer. */
export function CodeShellView({ data }: { data: Record<string, unknown> }) {
  const command = typeof data.command === "string" ? data.command : "";
  if (command === "") return null;
  const ok = data.ok === true;
  const exitCode = toNum(data.exitCode);
  const timedOut = data.timedOut === true;
  const truncated = data.truncated === true;
  const stdout = typeof data.stdout === "string" ? data.stdout : "";
  const stderr = typeof data.stderr === "string" ? data.stderr : "";
  const durationMs = toNum(data.durationMs);
  return (
    <div className="space-y-2">
      <div className="tv-cmd bg-card rounded-lg border px-3 py-2">
        <span className="tv-cmd-prompt">$</span>
        <span className="tv-cmd-text text-xs">{command}</span>
      </div>
      {stdout !== "" && <ShellStream label="stdout" text={stdout} />}
      {stderr !== "" && <ShellStream error label="stderr" text={stderr} />}
      <div className="text-muted-foreground flex flex-wrap items-center gap-2 font-mono text-[10.5px]">
        {timedOut ? (
          <Pill tone="down">timeout</Pill>
        ) : exitCode != null ? (
          <Pill tone={exitCode === 0 ? "neutral" : "down"}>exit {exitCode}</Pill>
        ) : (
          <Pill tone={ok ? "neutral" : "down"}>{ok ? "ok" : "failed"}</Pill>
        )}
        {durationMs != null && <span>{fmtDuration(durationMs)}</span>}
        {truncated && <span className="text-warning">output truncated</span>}
      </div>
    </div>
  );
}

export function renderCodeShell(parsed: unknown): ReactNode {
  return isRecord(parsed) && parsed.kind === "code_shell" ? <CodeShellView data={parsed} /> : null;
}

// ── code_subagent ───────────────────────────────────────────────────────────

/** code_subagent → the child run's answer, the files it changed and the
 *  isolated diff. The real workspace was never touched; the diff is a
 *  proposal the parent replays through the normal edit tools. */
export function CodeSubagentView({ data }: { data: Record<string, unknown> }) {
  const answer = typeof data.answer === "string" ? data.answer : null;
  const diff = typeof data.diff === "string" ? data.diff : "";
  const truncated = data.diffTruncated === true;
  const backend = typeof data.backend === "string" ? data.backend : null;
  const rounds = toNum(data.rounds);
  const elapsed = toNum(data.elapsedMs);
  const error = typeof data.error === "string" ? data.error : null;
  const note = typeof data.note === "string" ? data.note : null;
  const ok = data.ok === true;
  const files = (Array.isArray(data.files) ? data.files : [])
    .filter(isRecord)
    .map((f) => ({
      path: typeof f.path === "string" ? f.path : "",
      op: typeof f.op === "string" ? f.op : "",
    }))
    .filter((f) => f.path !== "");
  return (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center gap-2">
        <Icon className={ok ? "text-success size-4 shrink-0" : "text-destructive size-4 shrink-0"} name="bot" />
        <span className="text-foreground text-sm font-medium">Subagent</span>
        {backend && <Pill>{backend}</Pill>}
        {rounds != null && <Pill>{rounds} rounds</Pill>}
        {elapsed != null && (
          <span className="text-muted-foreground ml-auto shrink-0 font-mono text-[0.625rem]">
            {(elapsed / 1000).toFixed(1)}s
          </span>
        )}
      </div>
      {answer && <div className="text-foreground text-sm whitespace-pre-wrap">{answer}</div>}
      {error && <div className="text-destructive text-xs">{error}</div>}
      {files.length > 0 && (
        <div className="flex flex-wrap gap-1.5">
          {files.map((f) => (
            <Pill key={`${f.path}:${f.op}`} tone={f.op === "removed" ? "down" : f.op === "added" ? "up" : "neutral"}>
              {f.path} · {f.op}
            </Pill>
          ))}
        </div>
      )}
      {diff !== "" && (
        <div className={`${CODE_BLOCK} px-3 py-2`}>
          {diff.split("\n").map((line, i) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: a diff repeats identical text lines verbatim
            <DiffLine key={`${i}:${line.slice(0, 40)}`} text={line} />
          ))}
        </div>
      )}
      {truncated && <SectionLabel>diff dipotong</SectionLabel>}
      {note && <SectionLabel>{note}</SectionLabel>}
    </div>
  );
}

// ── registry guards ─────────────────────────────────────────────────────────

/** Kind-checking wrappers for both view registries: foreign payloads return
 *  null (→ heuristic fallback) instead of half-rendering. */
// ── code_todo ────────────────────────────────────────────────────────────────

interface TodoRow {
  content: string;
  status: "pending" | "in_progress" | "completed" | "cancelled" | string;
  priority: "high" | "medium" | "low" | string;
}

/** Status glyph for one task row. */
function TodoStatusIcon({ status }: { status: string }) {
  if (status === "completed") return <Icon className="text-success mt-0.5 size-4 shrink-0" name="circle-check" />;
  if (status === "in_progress")
    return <Icon className="text-primary mt-0.5 size-4 shrink-0 animate-pulse" name="circle-dot" />;
  if (status === "cancelled") return <Icon className="text-muted-foreground/60 mt-0.5 size-4 shrink-0" name="x" />;
  return <Icon className="text-muted-foreground/50 mt-0.5 size-4 shrink-0" name="circle" />;
}

/** code_todo → the agent's plan: progress bar + status rows. The list is the
 *  whole replacement list, so this card always shows the current plan. */
export function CodeTodoView({ data }: { data: Record<string, unknown> }) {
  const todos: TodoRow[] = (Array.isArray(data.todos) ? data.todos : [])
    .filter(isRecord)
    .map((t) => ({
      content: typeof t.content === "string" ? t.content : "",
      status: typeof t.status === "string" ? t.status : "pending",
      priority: typeof t.priority === "string" ? t.priority : "medium",
    }))
    .filter((t) => t.content !== "");
  if (todos.length === 0) return null;

  const completed = todos.filter((t) => t.status === "completed").length;
  const total = todos.length;
  const pct = total > 0 ? Math.round((completed / total) * 100) : 0;

  return (
    <div className="space-y-2">
      <div className="flex items-center gap-2">
        <SectionLabel>Tasks</SectionLabel>
        <span className="text-muted-foreground ml-auto font-mono text-[10.5px] tabular-nums">
          {completed}/{total} · {pct}%
        </span>
      </div>
      <div className="bg-muted h-1 w-full overflow-hidden rounded-full">
        <div className="bg-primary h-full rounded-full transition-[width] duration-300" style={{ width: `${pct}%` }} />
      </div>
      <ul className="space-y-0.5">
        {todos.map((todo, i) => {
          const done = todo.status === "completed";
          const cancelled = todo.status === "cancelled";
          return (
            <li
              // biome-ignore lint/suspicious/noArrayIndexKey: a todo list has no stable id and rows are replaced wholesale
              key={i}
              className="hover:bg-muted/50 flex items-start gap-2 rounded-md px-1.5 py-1"
            >
              <TodoStatusIcon status={todo.status} />
              <span
                className={`min-w-0 flex-1 text-xs leading-5 ${
                  done
                    ? "text-muted-foreground line-through"
                    : cancelled
                      ? "text-muted-foreground/70 line-through"
                      : "text-foreground"
                }`}
              >
                {todo.content}
              </span>
              {todo.priority === "high" && !done && !cancelled && <Pill tone="down">high</Pill>}
            </li>
          );
        })}
      </ul>
    </div>
  );
}

export function renderCodeTodo(parsed: unknown): ReactNode {
  return isRecord(parsed) && parsed.kind === "code_todo" ? <CodeTodoView data={parsed} /> : null;
}

// ── code_ask ─────────────────────────────────────────────────────────────────

/** code_ask settled envelope → the question and the user's answer. */
export function CodeAskView({ data }: { data: Record<string, unknown> }) {
  const question = typeof data.question === "string" ? data.question : "";
  const answer = typeof data.answer === "string" ? data.answer : "";
  const options = Array.isArray(data.options) ? data.options.filter((o): o is string => typeof o === "string") : [];
  return (
    <div className="space-y-1.5">
      <div className="flex items-start gap-2">
        <Icon className="text-primary mt-0.5 size-4 shrink-0" name="message-square-question" />
        <p className="text-foreground text-sm font-medium whitespace-pre-wrap">{question}</p>
      </div>
      {options.length > 0 && (
        <div className="flex flex-wrap gap-1 pl-6">
          {options.map((o) => (
            <Pill key={o}>{o}</Pill>
          ))}
        </div>
      )}
      {answer && (
        <div className="border-primary/25 bg-primary/5 ml-6 rounded-md border px-2.5 py-1.5">
          <p className="text-foreground text-sm whitespace-pre-wrap">{answer}</p>
        </div>
      )}
    </div>
  );
}

export function renderCodeAsk(parsed: unknown): ReactNode {
  return isRecord(parsed) && parsed.kind === "code_ask" ? <CodeAskView data={parsed} /> : null;
}

// ── code_checkpoint / code_rewind ─────────────────────────────────────────────

/** Short checkpoint id for cards: git hashes are long; show the first 10. */
function shortId(id: unknown): string {
  return typeof id === "string" ? id.slice(0, 10) : "";
}

/** code_checkpoint → the saved restore point label + short id. */
export function CodeCheckpointView({ data }: { data: Record<string, unknown> }) {
  const id = shortId(data.id);
  const label = typeof data.label === "string" ? data.label : "";
  return (
    <div className="flex flex-wrap items-center gap-2">
      <Pill tone="up">
        <Icon className="mr-1 inline size-3" name="bookmark" />
        checkpoint
      </Pill>
      {label && <span className="text-foreground text-xs font-medium">{label}</span>}
      {id && <code className="text-muted-foreground font-mono text-[10.5px]">{id}</code>}
    </div>
  );
}

interface RewindFile {
  path: string;
  action: string;
}

/** code_rewind → target, safety point and every restored/removed file. */
export function CodeRewindView({ data }: { data: Record<string, unknown> }) {
  const restoredTo = shortId(data.restoredTo);
  const safetyId = shortId(data.safetyId);
  const files: RewindFile[] = Array.isArray(data.files)
    ? data.files
        .filter(isRecord)
        .map((f) => ({
          path: typeof f.path === "string" ? f.path : "",
          action: typeof f.action === "string" ? f.action : "restored",
        }))
        .filter((f) => f.path !== "")
    : [];
  const removed = files.filter((f) => f.action === "removed").length;
  return (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center gap-2">
        <Pill tone="down">
          <Icon className="mr-1 inline size-3" name="undo-2" />
          rewind
        </Pill>
        {restoredTo && <code className="text-muted-foreground font-mono text-[10.5px]">→ {restoredTo}</code>}
        <Pill>
          {files.length} file{files.length === 1 ? "" : "s"}
          {removed > 0 ? ` · ${removed} removed` : ""}
        </Pill>
        {safetyId && (
          <span
            className="text-muted-foreground ml-auto font-mono text-[10px]"
            title="Safety checkpoint of the discarded state"
          >
            safety {safetyId}
          </span>
        )}
      </div>
      {files.length > 0 && (
        <ul className={`${CODE_BLOCK} max-h-60 space-y-0.5 overflow-y-auto px-3 py-2`}>
          {files.map((file) => (
            <li className="flex items-center gap-2 text-xs" key={file.path}>
              <Icon
                className={`size-3.5 shrink-0 ${file.action === "removed" ? "text-destructive" : "text-success"}`}
                name={file.action === "removed" ? "file-minus" : "history"}
              />
              <span className="truncate font-mono">{file.path}</span>
              <span className="text-muted-foreground ml-auto shrink-0 text-[10px]">{file.action}</span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

export function renderCodeCheckpoint(parsed: unknown): ReactNode {
  return isRecord(parsed) && parsed.kind === "code_checkpoint" ? <CodeCheckpointView data={parsed} /> : null;
}

export function renderCodeRewind(parsed: unknown): ReactNode {
  return isRecord(parsed) && parsed.kind === "code_rewind" ? <CodeRewindView data={parsed} /> : null;
}

export function renderCodeRead(parsed: unknown): ReactNode {
  return isRecord(parsed) && parsed.kind === "code_read" ? <CodeReadView data={parsed} /> : null;
}

export function renderCodeGrep(parsed: unknown): ReactNode {
  return isRecord(parsed) && parsed.kind === "code_grep" ? <CodeGrepView data={parsed} /> : null;
}

export function renderCodeAstGrep(parsed: unknown): ReactNode {
  return isRecord(parsed) && parsed.kind === "code_ast_grep" ? <CodeAstGrepView data={parsed} /> : null;
}

export function renderCodeOutline(parsed: unknown): ReactNode {
  return isRecord(parsed) && parsed.kind === "code_outline" ? <CodeOutlineView data={parsed} /> : null;
}

export function renderCodeGlob(parsed: unknown): ReactNode {
  return isRecord(parsed) && parsed.kind === "code_glob" ? <CodeGlobView data={parsed} /> : null;
}

export function renderCodeEdit(parsed: unknown): ReactNode {
  return isRecord(parsed) && parsed.kind === "code_edit" ? <CodeEditView data={parsed} /> : null;
}

export function renderCodeWrite(parsed: unknown): ReactNode {
  return isRecord(parsed) && parsed.kind === "code_write" ? <CodeWriteView data={parsed} /> : null;
}

export function renderCodeSubagent(parsed: unknown): ReactNode {
  return isRecord(parsed) && parsed.kind === "code_subagent" ? <CodeSubagentView data={parsed} /> : null;
}
