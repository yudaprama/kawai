import type { ReactNode } from "react";
import { Icon } from "@/components/shared/icon";
import { Pill, SectionLabel } from "./atoms";
import { isRecord, toNum } from "./format";
import { formatTurnDuration } from "@/features/coding/code-run-state";

/**
 * Vibe director views — flat `kind`-tagged envelopes from
 * `src-tauri/src/logic/code_vibe.rs` (`vibe_spawn`/`_send`/`_wait`/`_kill`/`_list`).
 * omp's "TV wall" translated to the web card chrome: one inset console per
 * worker — identity head (state glyph · name · tier · state · turns · age),
 * the `›` brief, changed files, the answer excerpt — and a settled outcome
 * line under spawn/send.
 */

interface WorkerInfo {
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

function readWorker(raw: unknown): WorkerInfo | null {
  if (!isRecord(raw)) return null;
  const str = (k: string) => (typeof raw[k] === "string" ? (raw[k] as string) : "");
  const files = Array.isArray(raw.files) ? raw.files.filter((f): f is string => typeof f === "string") : [];
  return {
    id: str("id"),
    name: str("name"),
    tier: str("tier"),
    state: str("state"),
    turns: toNum(raw.turns) ?? 0,
    files,
    lastBrief: str("lastBrief"),
    answer: typeof raw.answer === "string" ? raw.answer : null,
    elapsedMs: toNum(raw.elapsedMs) ?? 0,
  };
}

/** The worker console card — the settled twin of the live
 *  `VibeWorkerLiveCard` (features/coding/vibe-console.tsx). */
function WorkerConsole({ worker }: { worker: WorkerInfo }) {
  const ok = worker.state === "done";
  const failed = worker.state === "failed";
  return (
    <div className="bg-muted/30 overflow-hidden rounded-md border text-xs">
      <div className="flex flex-wrap items-center gap-1.5 border-b px-2.5 py-1.5">
        <span
          aria-hidden="true"
          className={`size-1.5 shrink-0 rounded-full ${ok ? "bg-success" : failed ? "bg-destructive" : "bg-muted-foreground"}`}
        />
        <span className="text-foreground font-mono font-medium">{worker.name || worker.id}</span>
        <Pill>{worker.tier || "good"}</Pill>
        <Pill>{worker.state || "idle"}</Pill>
        <span className="text-muted-foreground ml-auto font-mono text-[10px]">
          {worker.turns} turns{worker.elapsedMs > 0 ? ` · ${formatTurnDuration(worker.elapsedMs)}` : ""}
        </span>
      </div>
      <div className="space-y-1 px-2.5 py-1.5">
        {worker.lastBrief && (
          <p className="text-muted-foreground line-clamp-2 font-mono text-[11px]" title={worker.lastBrief}>
            <span aria-hidden="true" className="text-primary">
              ›{" "}
            </span>
            {worker.lastBrief}
          </p>
        )}
        {worker.files.length > 0 && (
          <div className="flex flex-wrap gap-1">
            {worker.files.slice(0, 4).map((path) => (
              <span className="bg-muted text-foreground rounded px-1.5 py-0.5 font-mono text-[10px]" key={path}>
                {path}
              </span>
            ))}
            {worker.files.length > 4 && (
              <span className="text-muted-foreground text-[10px]">+{worker.files.length - 4} more</span>
            )}
          </div>
        )}
        {worker.answer && <p className="text-foreground line-clamp-3 whitespace-pre-wrap">{worker.answer}</p>}
      </div>
    </div>
  );
}

function WorkerRoster({ workers }: { workers: WorkerInfo[] }) {
  if (workers.length === 0) {
    return <p className="text-muted-foreground text-xs">No live workers.</p>;
  }
  return (
    <div className="space-y-1.5">
      {workers.map((w) => (
        <WorkerConsole key={w.id || w.name} worker={w} />
      ))}
    </div>
  );
}

/** `vibe_spawn` / `vibe_send` → one worker's settled turn. */
export function renderVibeWorkerTurn(parsed: unknown, kind: string): ReactNode {
  if (!isRecord(parsed) || parsed.kind !== kind) return null;
  const worker = readWorker(parsed);
  if (!worker) return null;
  const rounds = toNum(parsed.rounds);
  const verified = Array.isArray(parsed.verifiedFiles)
    ? parsed.verifiedFiles.filter((f): f is string => typeof f === "string")
    : [];
  const ok = parsed.ok === true;
  return (
    <div className="space-y-1.5">
      <div className="flex flex-wrap items-center gap-2 text-xs">
        <span className={`font-mono text-[11px] ${ok ? "text-success" : "text-destructive"}`}>
          {ok ? "✓ ok" : "✗ failed"}
        </span>
        {rounds != null && <span className="text-muted-foreground font-mono text-[10px]">{rounds} rounds</span>}
        {verified.length > 0 && (
          <span className="text-success flex items-center gap-1 font-mono text-[10px]">
            <Icon aria-hidden="true" className="size-3 shrink-0" name="check" />
            verified {verified.join(", ")}
          </span>
        )}
      </div>
      <WorkerConsole worker={worker} />
    </div>
  );
}

/** `vibe_list` / `vibe_wait` → the worker "TV wall". */
export function renderVibeRoster(parsed: unknown, kind: string): ReactNode {
  if (!isRecord(parsed) || parsed.kind !== kind) return null;
  if (!Array.isArray(parsed.workers)) return null;
  const workers = parsed.workers.map(readWorker).filter((w): w is WorkerInfo => w != null);
  const running = workers.filter((w) => w.state === "running").length;
  return (
    <div className="space-y-1.5">
      <SectionLabel>
        {workers.length} workers{running > 0 ? ` · ${running} on air` : ""}
      </SectionLabel>
      <WorkerRoster workers={workers} />
    </div>
  );
}

/** `vibe_kill` → compact receipt. */
export function renderVibeKill(parsed: unknown): ReactNode {
  if (!isRecord(parsed) || parsed.kind !== "code_vibe_kill") return null;
  return (
    <div className="flex items-center gap-1.5 text-xs">
      <Icon className="text-muted-foreground size-3.5" name="square" />
      <span className="text-foreground font-mono">{String(parsed.session ?? "")}</span>
      <Pill>{parsed.killed === true ? "stopped" : "not found"}</Pill>
    </div>
  );
}

export const renderVibeSpawn = (p: unknown): ReactNode => renderVibeWorkerTurn(p, "code_vibe_spawn");
export const renderVibeSend = (p: unknown): ReactNode => renderVibeWorkerTurn(p, "code_vibe_send");
export const renderVibeList = (p: unknown): ReactNode => renderVibeRoster(p, "code_vibe_list");
export const renderVibeWait = (p: unknown): ReactNode => renderVibeRoster(p, "code_vibe_wait");
