/** Vibe director console (omp's TV wall + pinned subagents HUD, web form).
 *
 *  Two surfaces share the visual language:
 *  - `VibeWorkerLiveCard` — the in-transcript mini console for a worker whose
 *    `vibe_spawn`/`vibe_send` call is still in flight: identity head with a
 *    live age clock, then the `›` prose tail, the current tool line and the
 *    reasoning tail. Fed by the folded `VibeWorkerTrace`.
 *  - `VibeWorkerHud` — the pinned roster strip above the composer (omp's
 *    dock HUD): always visible while Vibe mode is armed or workers exist,
 *    one row per persistent worker with its state glyph.
 */

import { useEffect, useState } from "react";

import { Icon } from "@/components/shared/icon";
import { Badge } from "@/components/ui/badge";
import { cn } from "@/lib/utils";
import { formatClock, type VibeWorkerTrace } from "./code-run-state";
import { useI18n } from "@/hooks/use-i18n";

/** One live worker's inset console. Ticks its own age clock once a second —
 *  the transcript rows memo stays stable while only the clock moves. The
 *  worker's name rides separately (it is the trace record's key). */
export function VibeWorkerLiveCard({ name, trace }: { name: string; trace: VibeWorkerTrace }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, []);
  const tail = (text: string, lines: number) => text.split("\n").slice(-lines).join("\n").trim();
  const age = Math.max(0, now - trace.startedAtMs);
  return (
    <div className="bg-muted/30 overflow-hidden rounded-md border text-[11px]">
      <div className="flex items-center gap-2 border-b px-2.5 py-1.5">
        <span aria-hidden="true" className="bg-primary size-1.5 animate-pulse rounded-full" />
        <span className="text-foreground font-mono font-medium">{name}</span>
        <span
          className="text-muted-foreground ml-auto font-mono text-[10px] tabular-nums"
          title={`${trace.events} events`}
        >
          {formatClock(age)}
        </span>
      </div>
      <div className="space-y-1 px-2.5 py-1.5 font-mono">
        {trace.text && (
          <p className="text-muted-foreground line-clamp-2 whitespace-pre-wrap break-words">
            <span aria-hidden="true" className="text-primary">
              ›{" "}
            </span>
            {tail(trace.text, 2)}
          </p>
        )}
        {trace.tool && (
          <p className="text-foreground/80 flex items-center gap-1.5 truncate">
            <Icon aria-hidden="true" className="text-muted-foreground size-3 shrink-0" name="wrench" />
            {trace.tool}
          </p>
        )}
        {trace.thinking && (
          <p className="text-muted-foreground/70 line-clamp-2 whitespace-pre-wrap break-words italic">
            {tail(trace.thinking, 2)}
          </p>
        )}
      </div>
    </div>
  );
}

/** One persistent worker (`vibe_status`) — the HUD roster row. */
export interface VibeWorkerInfo {
  id: string;
  name: string;
  tier: string;
  state: string;
  turns: number;
  files: string[];
  lastBrief: string;
  answer: string | null;
  elapsedMs: number;
}

/** The state glyph for a roster row — icon instead of dot for clarity. */
export function stateIcon(state: string): string {
  if (state === "running") return "loader-circle";
  if (state === "done") return "check-circle";
  if (state === "failed") return "x-circle";
  return "circle";
}

export function stateIconClass(state: string): string {
  if (state === "running") return "text-primary animate-spin";
  if (state === "done") return "text-success";
  if (state === "failed") return "text-destructive";
  return "text-muted-foreground";
}

/** Simplify tier labels: fast → Quick, good → Deep */
export function simplifyTier(tier: string): string {
  if (tier === "fast") return "Quick";
  if (tier === "good") return "Deep";
  return tier;
}

/** The pinned roster strip (omp's dock HUD): a `Workers · N running` head
 *  row that is always visible while armed or populated, expanding to one
 *  row per worker. The live per-worker detail lives in the transcript
 *  cards; this is the between-runs picture. */
export function VibeWorkerHud({
  workers,
  open,
  onToggle,
}: {
  workers: VibeWorkerInfo[];
  open: boolean;
  onToggle: () => void;
}) {
  const { t } = useI18n();
  const running = workers.filter((w) => w.state === "running").length;
  return (
    <div className="mx-auto mb-1.5 max-w-3xl">
      <button
        aria-expanded={open}
        className="hover:bg-accent flex w-full items-center gap-2 rounded-md border px-2.5 py-1.5 text-xs transition-colors"
        onClick={onToggle}
        title={t("coding.workers")}
        type="button"
      >
        <Icon className={cn("size-3.5", running > 0 ? "text-primary" : "text-muted-foreground")} name="bot" />
        <span className="text-foreground font-medium">{t("coding.workers")}</span>
        {running > 0 ? (
          <span className="text-primary font-mono text-[10px]">{t("coding.workersRunning", { count: running })}</span>
        ) : (
          workers.length > 0 && (
            <span className="text-muted-foreground font-mono text-[10px]">{t("coding.workersIdle")}</span>
          )
        )}
        <span aria-hidden="true" className="text-muted-foreground ml-auto font-mono text-[10px]">
          {open ? "▾" : "▸"}
        </span>
      </button>
      {open &&
        (workers.length === 0 ? (
          <p className="text-muted-foreground px-2.5 py-1.5 text-xs">{t("coding.workersEmpty")}</p>
        ) : (
          <ul className="mt-1 max-h-48 overflow-y-auto space-y-0.5">
            {workers.map((w) => (
              <li className="flex items-center gap-2 px-2.5 py-1.5 text-xs hover:bg-muted/50 rounded" key={w.id}>
                <Icon
                  className={cn("size-4 shrink-0", stateIconClass(w.state))}
                  name={stateIcon(w.state)}
                  aria-label={w.state}
                />
                <span className="text-foreground shrink-0 font-mono">{w.name}</span>
                <Badge variant="outline" className="text-[10px] px-1.5 py-0">
                  {simplifyTier(w.tier)}
                </Badge>
                <span className="text-muted-foreground min-w-0 flex-1 truncate" title={w.lastBrief}>
                  {w.lastBrief}
                </span>
                <span className="text-muted-foreground shrink-0 font-mono text-[10px]">
                  {w.turns} turns · {w.files.length} files
                </span>
              </li>
            ))}
          </ul>
        ))}
    </div>
  );
}
