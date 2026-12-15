/** Shared UI primitives for the tool-card module — ported from oh-my-pi's
 * `tool-render/parts.tsx`, trimmed to what kawai consumes (no highlight.js
 * seam, no result-block images, no agent drill-down yet — see
 * PLAN-omp-webui.md §6). Every card body composes these instead of inventing
 * new CSS — see tool-card.css for the `tv-` classes.
 */

import { useDeferredValue, useMemo, useState, type ReactNode } from "react";
import { replaceTabs, shortenPath, stripAnsi } from "./util";

export type Tone = "accent" | "ok" | "err" | "warn";

/** Inline chip. Renders nothing for empty content. */
export function Badge({ children, tone }: { children: ReactNode; tone?: Tone }): ReactNode {
  if (children == null || children === "" || children === false) return null;
  return <span className={`tv-badge${tone ? ` tv-badge--${tone}` : ""}`}>{children}</span>;
}

/** Chip row; falsy items are skipped. Usable inline (summaries) and in bodies. */
export function Badges({ items }: { items: ReadonlyArray<ReactNode> }): ReactNode {
  const visible = items.filter((item) => item != null && item !== "" && item !== false);
  if (visible.length === 0) return null;
  return (
    <span className="tv-badges">
      {visible.map((item, i) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: chips are positional, items carry no stable identity
        <Badge key={i}>{item}</Badge>
      ))}
    </span>
  );
}

/** File path with optional `:start-end` line range or raw selector suffix. */
export function PathText({
  path,
  from,
  to,
  sel,
}: {
  path: string;
  from?: number | null;
  to?: number | null;
  sel?: string | null;
}): ReactNode {
  let range = "";
  if (from != null || to != null) {
    const start = from ?? 1;
    range = to != null ? `:${start}-${to}` : `:${start}`;
  }
  return (
    <span className="tv-path">
      {shortenPath(path)}
      {range && <span className="tv-lines">{range}</span>}
      {sel && <span className="tv-lines">:{sel}</span>}
    </span>
  );
}

/** Key/value grid. */
export function KvGrid({ children }: { children: ReactNode }): ReactNode {
  return <div className="tv-kv">{children}</div>;
}

export function Kv({ k, children }: { k: ReactNode; children: ReactNode }): ReactNode {
  if (children == null || children === "" || children === false) return null;
  return (
    <>
      <span className="tv-kv-key">{k}</span>
      <span className="tv-kv-val">{children}</span>
    </>
  );
}

export interface OutputProps {
  text: string;
  /** Lines shown before collapsing behind a "more" affordance. */
  maxLines?: number;
  /** Render in error color. */
  error?: boolean;
  /** "code": horizontal scroll, inset bg. "plain": soft-wrapped. */
  variant?: "code" | "plain";
  /** Uppercase mini-title above the block. */
  title?: string;
  /** Drop the inset background (inline in flow). */
  bare?: boolean;
}

/**
 * Expandable text block — the workhorse for command output, file previews,
 * search results. Tabs are widened, ANSI escapes stripped.
 */
export function Output({ text, maxLines = 10, error, variant = "plain", title, bare }: OutputProps): ReactNode {
  const [expanded, setExpanded] = useState(false);
  const clean = useMemo(() => replaceTabs(stripAnsi(text)).replace(/\n+$/, ""), [text]);
  const lines = useMemo(() => clean.split("\n"), [clean]);
  const collapsible = lines.length > maxLines + 1;
  const shown = collapsible && !expanded ? lines.slice(0, maxLines).join("\n") : clean;
  const classes = ["tv-pre"];
  if (variant === "plain") classes.push("tv-pre--wrap");
  if (error) classes.push("tv-pre--error");
  if (bare) classes.push("tv-pre--bare");
  return (
    <div className="tv-out">
      {title && <div className="tv-out-title">{title}</div>}
      <pre className={classes.join(" ")}>{shown}</pre>
      {collapsible && (
        <button type="button" className="tv-expand" onClick={() => setExpanded((v) => !v)}>
          {expanded ? "collapse" : `⋯ ${lines.length - maxLines} more lines`}
        </button>
      )}
    </div>
  );
}

/** Source-code block: inset background, no soft wrap, optional title chip. */
export function CodeBlock({
  code,
  title,
  maxLines = 14,
}: {
  code: string;
  title?: string;
  maxLines?: number;
}): ReactNode {
  if (!code) return null;
  return <Output text={code} maxLines={maxLines} variant="code" title={title} />;
}

/** Callout block. */
export function Note({ tone, children }: { tone?: "err" | "warn" | "ok"; children: ReactNode }): ReactNode {
  if (children == null || children === "" || children === false) return null;
  return <div className={`tv-note${tone ? ` tv-note--${tone}` : ""}`}>{children}</div>;
}

/** Labeled row inside a `.tv-list`. */
export function Row({ k, children }: { k?: ReactNode; children: ReactNode }): ReactNode {
  return (
    <div className="tv-row">
      {k != null && k !== "" && <span className="tv-row-key">{k}</span>}
      <span className="tv-row-val">{children}</span>
    </div>
  );
}

/** Marker for arguments that arrived with the wrong JSON type. */
export function InvalidArg({ what }: { what?: string }): ReactNode {
  return <span className="tv-err-text">[invalid {what ?? "arg"}]</span>;
}

/**
 * Unified-diff-ish block: `+` rows added, `-` rows removed, `@@` hunk headers
 * faint, blank rows render as `…` gaps (non-contiguous regions). The diff
 * text re-classes lazily (deferred) so a huge diff never blocks the card
 * that just landed.
 */
export function DiffBlock({ diff, maxLines = 80 }: { diff: string; maxLines?: number }): ReactNode {
  const [expanded, setExpanded] = useState(false);
  const deferred = useDeferredValue(diff);
  const lines = useMemo(() => replaceTabs(stripAnsi(deferred)).replace(/\n+$/, "").split("\n"), [deferred]);
  const collapsible = lines.length > maxLines + 1;
  const shown = collapsible && !expanded ? lines.slice(0, maxLines) : lines;
  return (
    <div className="tv-out">
      <div className="tv-diff">
        {shown.map((line, i) => {
          let cls = "";
          if (line.trim().length === 0) cls = "--gap";
          else if (line.startsWith("+")) cls = "--add";
          else if (line.startsWith("-")) cls = "--del";
          else if (line.startsWith("@@")) cls = "--hunk";
          return (
            // biome-ignore lint/suspicious/noArrayIndexKey: diff rows are positional lines, duplicates expected
            <div key={i} className={`tv-diff-row${cls ? ` tv-diff-row${cls}` : ""}`}>
              {line.trim().length === 0 ? "…" : line}
            </div>
          );
        })}
      </div>
      {collapsible && (
        <button type="button" className="tv-expand" onClick={() => setExpanded((v) => !v)}>
          {expanded ? "collapse" : `⋯ ${lines.length - maxLines} more lines`}
        </button>
      )}
    </div>
  );
}
