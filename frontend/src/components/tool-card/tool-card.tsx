/** Tool-card shell — port of oh-my-pi's `tool-render/ToolView.tsx` chrome
 *  (collapse, status, summary slot, partial-output tail), re-based onto
 *  kawai's tokens and wire shapes. Dispatch stays in kawai's existing
 *  registries (`renderStepReport` / `renderToolOutput`) — this module is
 *  chrome only, per PLAN-omp-webui.md.
 */
import { useState, type ReactNode } from "react";
import { PathText } from "./primitives";
import { summarizeToolArgs } from "./tool-summary";
import { argsDigest, parseArgsText, partialTail } from "./util";
import "./tool-card.css";

export type ToolCardStatus = "run" | "ok" | "err" | "pending";

export interface ToolCardProps {
  name: string;
  /** Parsed args object (summary derivation). */
  args?: unknown;
  /** Raw args text (the wire carries the model's fence args as JSON);
   *  parsed for the summary when `args` is absent, and echoed in the body. */
  argsText?: string;
  /** Explicit summary slot; derived from args when absent. */
  summary?: ReactNode;
  /** Suffix chips in the summary slot (elapsed, counts). */
  meta?: ReactNode;
  /** Tool is still executing. */
  running?: boolean;
  /** Result arrived and failed. */
  error?: boolean;
  /** Result arrived (success). Drives ok vs pending. */
  hasResult?: boolean;
  /** Human one-liner shown atop the body (`argsSummary` analog). */
  intent?: string;
  /** Streaming partial output tail while running (tail-capped 2048). */
  partial?: string;
  /** Result headline under the collapsed head — the omp `⎿` line. */
  stub?: string | null;
  defaultOpen?: boolean;
  /** Controlled open state (omp's global "expand tools" cycle). When set,
   *  overrides the card's own toggle; clicking the head hands control back
   *  via `onOpenChange`. */
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  /** Echo the raw args JSON at the top of the body. Surfaces whose body
   *  already renders structured input (the code_* views) turn this off to
   *  avoid a raw-JSON line above the human view. Defaults to true. */
  showArgs?: boolean;
  /** Always-visible region between the head and the collapsible body — for
   *  an interactive surface (e.g. the pending `code_ask` card) that must not
   *  depend on the card being expanded. */
  banner?: ReactNode;
  className?: string;
  /** Body content — the registry view (`renderStepReport` output). */
  children?: ReactNode;
}

function statusOf(running?: boolean, error?: boolean, hasResult?: boolean): ToolCardStatus {
  if (running) return "run";
  if (error) return "err";
  if (hasResult) return "ok";
  return "pending";
}

/** Summary slot: the model's call intent first (omp titles a tool box with
 *  it), then the explicit prop, the code-tier arg summary, or the compact
 *  JSON digest. */
function SummaryView({
  args,
  argsText,
  name,
  summary,
  intent,
}: {
  args?: unknown;
  argsText?: string;
  name: string;
  summary?: ReactNode;
  intent?: string;
}): ReactNode {
  const intentLabel = intent?.trim();
  const rest = summaryContent(args, argsText, name, summary);
  if (!intentLabel) return rest;
  return (
    <span className="tv-trunc">
      <span className="tv-intent-label">{intentLabel}</span>
      {rest != null && <span className="tv-faint"> · </span>}
      {rest}
    </span>
  );
}

function summaryContent(
  args: unknown,
  argsText: string | undefined,
  name: string,
  summary: ReactNode | undefined,
): ReactNode {
  if (summary != null) return <>{summary}</>;
  const parsed = args ?? parseArgsText(argsText);
  const derived = summarizeToolArgs(name, parsed);
  if (derived != null) {
    return (
      <span className="tv-trunc">
        {derived.pattern != null && <span className="tv-pattern">{derived.pattern}</span>}
        {derived.pattern != null && derived.path != null && <span className="tv-faint"> in </span>}
        {derived.path != null && <PathText from={derived.from} path={derived.path} to={derived.to} />}
        {derived.note != null && <span className="tv-faint"> · {derived.note}</span>}
        {derived.label != null && <span className="tv-faint">{derived.label}</span>}
      </span>
    );
  }
  const digest = argsDigest(argsText ?? parsed);
  return digest ? <span className="tv-muted">{digest}</span> : null;
}

export function ToolCard({
  name,
  args,
  argsText,
  summary,
  meta,
  running,
  error,
  hasResult,
  intent,
  partial,
  stub,
  defaultOpen,
  open: controlledOpen,
  onOpenChange,
  showArgs = true,
  banner,
  className,
  children,
}: ToolCardProps): ReactNode {
  // Collapse is the omp presenter model: the head carries the call summary,
  // the stub carries the result headline, the body opens on demand. Failed
  // cards default open (caller's defaultOpen) so an error is never hidden
  // behind a click.
  const [localOpen, setLocalOpen] = useState(defaultOpen ?? false);
  const open = controlledOpen ?? localOpen;

  const status = statusOf(running, error, hasResult);
  const intentLabel = intent?.trim() || undefined;
  const argsLine = argsText?.trim();
  const tail = running && !hasResult && partial ? partialTail(partial) : "";

  return (
    <div className={`tv-card${error ? " tv-card--error" : ""}${className ? ` ${className}` : ""}`}>
      <button
        aria-expanded={open}
        className="tv-head"
        onClick={() => {
          const next = !(controlledOpen ?? localOpen);
          setLocalOpen(next);
          if (controlledOpen != null) onOpenChange?.(next);
        }}
        title={intentLabel}
        type="button"
      >
        {status === "run" ? (
          <span aria-label="running" className="tv-spin" role="img" />
        ) : (
          <span aria-hidden="true" className={`tv-status tv-status--${status}`} />
        )}
        <span className="tv-name">{name}</span>
        <span className="tv-sum">
          <SummaryView args={args} argsText={argsText} intent={intent} name={name} summary={summary} />
          {meta}
        </span>
        <span aria-hidden="true" className="tv-chev" />
      </button>
      {banner ? <div className="tv-banner">{banner}</div> : null}
      {!open && stub && (
        <div className="tv-stub">
          <span aria-hidden="true" className="tv-stub-mark">
            ⎿
          </span>
          <span className="tv-stub-text">{stub}</span>
        </div>
      )}
      {open && (
        <div className="tv-body">
          {showArgs && argsLine && (
            <div className="tv-faint tv-trunc" title={argsLine}>
              {argsLine}
            </div>
          )}
          {children}
        </div>
      )}
      {tail && <pre className="tv-partial">{tail}</pre>}
    </div>
  );
}
