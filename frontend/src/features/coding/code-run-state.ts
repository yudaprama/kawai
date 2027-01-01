/** Pure event-fold for the coding page's open agent loop (`code_run`).
 *
 *  The backend streams `CodeRunEvent`s (mirrors `logic::code_run::CodeRunEvent`
 *  in `src-tauri/src/logic/code_run.rs`): model rounds, tool calls + results,
 *  the closing answer. `streamOperation` swallows the generic `finished`
 *  terminal and routes `error` to `onError`, so the page derives its outcome
 *  from this state (round cap → stopped, answer → answered, user Stop →
 *  stopped). No React imports, no side effects — unit-testable in isolation.
 */

import type { ChangedFile } from "@/features/chat/hooks/supervisor-types";
import { appendChangedFiles } from "@/features/chat/hooks/plan-reducer";

export type CodeRunEvent =
  | { type: "started"; goal: string; maxRounds: number; tier: string }
  | { type: "round"; index: number; maxRounds: number }
  | { type: "textDelta"; text: string }
  | { type: "toolPreview"; index: number; tool: string; args: string }
  | { type: "thinking"; text: string }
  | { type: "vibeProgress"; worker: string; kind: string; text: string }
  | { type: "toolCall"; id: string; tool: string; args: string; intent?: string | null }
  | {
      type: "usage";
      inputTokens: number;
      outputTokens: number;
      contextChars: number;
      maxContextChars: number;
    }
  | { type: "toolResult"; id: string; tool: string; ok: boolean; elapsedMs: number; output: string }
  | { type: "ask"; askId: string; question: string; options: string[] }
  | { type: "answer"; text: string }
  | { type: "compacted"; summarized: number }
  | {
      type: "finished";
      stopReason: string;
      rounds: number;
      toolCalls: number;
      files: string[];
      elapsedMs: number;
      inputTokens: number;
      outputTokens: number;
    }
  | { type: "error"; message: string };

/** Internal actions the page dispatches besides the wire events: the transport
 *  settled (normal completion, or a user Stop with no terminal frame). */
export type CodeRunAction = CodeRunEvent | { type: "streamDone" };

/** A pending `code_ask` question, attached to its running tool card. */
export interface AskRequest {
  askId: string;
  question: string;
  options: string[];
}

export interface CodeToolEntry {
  id: string;
  tool: string;
  args: string;
  /** Optional 2–6-word label the model gave the call (card title). */
  intent?: string;
  state: "running" | "completed" | "failed";
  ok?: boolean;
  elapsedMs?: number;
  output?: string;
  /** The live clarification request while `code_ask` is awaiting an answer. */
  ask?: AskRequest;
}

export interface CodeRunSummary {
  stopReason: string;
  rounds: number;
  toolCalls: number;
  files: string[];
  elapsedMs: number;
  inputTokens: number;
  outputTokens: number;
}

export interface CodeRunState {
  active: boolean;
  done: boolean;
  tier: string | null;
  maxRounds: number | null;
  /** Latest round index (1-based); 0 before the first model call. */
  round: number;
  tools: CodeToolEntry[];
  /** Prose streamed live from the current round (tool-call markup filtered
   *  out backend-side). Cleared when the round settles; the final `answer`
   *  stays authoritative. */
  streamText: string;
  /** Provider reasoning preview (cloud tier) — the FULL retained tail with
   *  replace semantics (each `thinking` event carries it whole). Cleared
   *  when the next round opens; survives `toolCall`/`textDelta`/`answer` so
   *  the block stays above what it produced. */
  thinking: string;
  answer: string | null;
  changedFiles: ChangedFile[];
  /** How many times older steps were summarized to fit the context budget. */
  compactions: number;
  summary: CodeRunSummary | null;
  error: string | null;
  /** The newest round's context metering (omp's status line): cumulative
   *  provider usage plus the context size the round actually sent, against
   *  the tier's transcript budget. Replace semantics — last round wins;
   *  a new run starts null. */
  usage: {
    inputTokens: number;
    outputTokens: number;
    contextChars: number;
    maxContextChars: number;
  } | null;
  /** Streaming call preview (omp parity): the newest completed ```tool
   *  fence parsed while the model was still typing — a pending edit card
   *  fills the generation dead air. Cleared the moment the real `toolCall`
   *  (full args, post-parse) takes over, or the round ends. */
  preview: { tool: string; args: string } | null;
  /** Live Vibe worker trace (omp's inset worker card): replace semantics per
   *  worker id — the latest activity line per channel plus the client clock
   *  of the first/latest event (drives the live age clock). Cleared when
   *  that worker's `vibe_spawn`/`vibe_send` result lands. */
  vibeProgress: Record<string, VibeWorkerTrace>;
}

/** One live Vibe worker's folded trace — the channels `VibeProgress` streams
 *  (`text`/`tool`/`preview`/`thinking`), replace semantics per channel. */
export interface VibeWorkerTrace {
  /** Latest tool/preview label — the worker's current activity. */
  tool: string;
  /** Latest reasoning tail (backend-capped). */
  thinking: string;
  /** Latest prose tail (capped 1200). */
  text: string;
  /** Client clock of the first event (the age clock's origin). */
  startedAtMs: number;
  /** Client clock of the latest event. */
  updatedAtMs: number;
  /** Events seen — a liveness measure beyond the three tails. */
  events: number;
}

/** First non-empty line, whitespace-collapsed, `…`-capped — the one-line
 *  activity label under a worker card (the streamed `tool` intent is prose). */
export function oneLineLabel(text: string, max = 120): string {
  const line =
    text
      .split("\n")
      .map((l) => l.trim())
      .find((l) => l.length > 0) ?? "";
  return line.length > max ? `${line.slice(0, max - 1)}…` : line;
}

export function initialCodeRunState(): CodeRunState {
  return {
    active: false,
    done: false,
    tier: null,
    maxRounds: null,
    round: 0,
    tools: [],
    streamText: "",
    thinking: "",
    answer: null,
    changedFiles: [],
    compactions: 0,
    summary: null,
    error: null,
    preview: null,
    vibeProgress: {},
    usage: null,
  };
}

export function codeRunReducer(state: CodeRunState, action: CodeRunAction, now: number = Date.now()): CodeRunState {
  switch (action.type) {
    case "started":
      return {
        ...initialCodeRunState(),
        active: true,
        tier: action.tier,
        maxRounds: action.maxRounds,
      };
    case "round":
      // A new model call started — its stream replaces any prior one, and
      // the prior round's reasoning preview goes with it.
      return {
        ...state,
        round: action.index,
        maxRounds: action.maxRounds,
        streamText: "",
        thinking: "",
        preview: null,
      };
    case "toolPreview":
      // Streaming preview while the fence types — last completed fence
      // wins; the real toolCall clears it.
      return { ...state, preview: { tool: action.tool, args: action.args } };
    case "usage":
      // Replace — each event carries the run's cumulative totals.
      return {
        ...state,
        usage: {
          inputTokens: action.inputTokens,
          outputTokens: action.outputTokens,
          contextChars: action.contextChars,
          maxContextChars: action.maxContextChars,
        },
      };
    case "thinking":
      // Replace, never append — the backend carries the full retained tail.
      return { ...state, thinking: action.text };
    case "vibeProgress": {
      // omp's worker card channels: `tool`/`preview` set the activity line,
      // `thinking`/`text` replace their own tails. Replace — never append.
      const prev = state.vibeProgress[action.worker];
      return {
        ...state,
        vibeProgress: {
          ...state.vibeProgress,
          [action.worker]: {
            tool: action.kind === "tool" || action.kind === "preview" ? oneLineLabel(action.text) : (prev?.tool ?? ""),
            thinking: action.kind === "thinking" ? action.text : (prev?.thinking ?? ""),
            text: action.kind === "text" ? action.text.slice(-1200) : (prev?.text ?? ""),
            startedAtMs: prev?.startedAtMs ?? now,
            updatedAtMs: now,
            events: (prev?.events ?? 0) + 1,
          },
        },
      };
    }
    case "textDelta":
      return { ...state, streamText: state.streamText + action.text };
    case "toolCall": {
      // The reply turned out to be a call — any pre-marker prose goes with
      // the round; the cards carry the substance.
      const intent = action.intent?.trim();
      const entry: CodeToolEntry = {
        id: action.id,
        tool: action.tool,
        args: action.args,
        ...(intent ? { intent } : {}),
        state: "running",
      };
      const existing = state.tools.findIndex((t) => t.id === action.id);
      const tools = [...state.tools];
      if (existing >= 0) {
        tools[existing] = { ...tools[existing], ...entry };
      } else {
        tools.push(entry);
      }
      return { ...state, tools, streamText: "", preview: null };
    }
    case "toolResult": {
      const idx = state.tools.findIndex((t) => t.id === action.id);
      const prior = idx >= 0 ? state.tools[idx] : undefined;
      const updated: CodeToolEntry = {
        id: action.id,
        tool: action.tool,
        args: prior?.args ?? "",
        ...(prior?.intent ? { intent: prior.intent } : {}),
        state: action.ok ? "completed" : "failed",
        ok: action.ok,
        elapsedMs: action.elapsedMs,
        output: action.output,
        ...(prior?.ask ? { ask: prior.ask } : {}),
      };
      const tools = [...state.tools];
      if (idx >= 0) {
        tools[idx] = updated;
      } else {
        tools.push(updated);
      }
      return {
        ...state,
        tools,
        changedFiles: appendChangedFiles(state.changedFiles, action.output),
        ...(action.tool === "vibe_spawn" || action.tool === "vibe_send" ? { vibeProgress: {} } : {}),
      };
    }
    case "ask": {
      // The Ask event is emitted from inside the running `code_ask` tool call
      // (dispatch is sequential for non-read-only tools), so it pairs with
      // the newest running code_ask entry.
      const idx = (() => {
        for (let i = state.tools.length - 1; i >= 0; i--) {
          const t = state.tools[i];
          if (t?.tool === "code_ask" && t.state === "running") return i;
        }
        return -1;
      })();
      if (idx < 0) return state;
      const tools = [...state.tools];
      tools[idx] = {
        ...tools[idx],
        ask: { askId: action.askId, question: action.question, options: action.options },
      };
      return { ...state, tools };
    }
    case "answer":
      return { ...state, answer: action.text, streamText: "", preview: null };
    case "compacted":
      return { ...state, compactions: state.compactions + 1 };
    case "finished":
      return {
        ...state,
        active: false,
        done: true,
        answer: state.answer,
        summary: {
          stopReason: action.stopReason,
          rounds: action.rounds,
          toolCalls: action.toolCalls,
          files: action.files,
          elapsedMs: action.elapsedMs,
          inputTokens: action.inputTokens ?? 0,
          outputTokens: action.outputTokens ?? 0,
        },
        vibeProgress: {},
      };
    case "error":
      return { ...state, active: false, done: true, error: action.message, vibeProgress: {} };
    case "streamDone":
      return { ...state, active: false, done: true };
  }
}

/** The result of a settled run, derived from the folded state. `null` while
 *  the run is still in flight. */
export type CodeRunOutcome =
  | { kind: "answered"; text: string }
  | { kind: "stopped" }
  | { kind: "limit"; reason: "rounds" | "time"; rounds: number }
  | { kind: "failed"; message: string };

/** `stopped` records that the user pressed Stop (the backend drops the stream
 *  without a terminal frame on cancel). */
export function codeRunOutcome(state: CodeRunState, stopped: boolean): CodeRunOutcome | null {
  if (!state.done) return null;
  if (state.error) return { kind: "failed", message: state.error };
  if (stopped || state.summary?.stopReason === "cancelled") return { kind: "stopped" };
  if (state.answer) return { kind: "answered", text: state.answer };
  const rounds = state.summary?.rounds ?? state.round;
  const hitCap = state.summary?.stopReason === "maxRounds" || (state.maxRounds != null && rounds >= state.maxRounds);
  return { kind: "limit", reason: hitCap ? "rounds" : "time", rounds };
}

// ── persisted run history (`code_get_latest_run`) ─────────────────────────

/** Mirrors `logic::code_run::CodeRunToolRecord`. */
export interface CodeRunToolRecord {
  tool: string;
  args: string;
  ok: boolean;
  elapsedMs: number;
  output: string;
  /** Optional call intent. Older persisted turns lack the field. */
  intent?: string;
}

/** Mirrors `logic::code_run::ChangedFileInfo` (created decides the revert mode). */
export interface CodeRunChangedFile {
  path: string;
  created: boolean;
}

/** One completed run inside a coding session — mirrors `logic::code_run::CodeRunTurn`. */
export interface CodeRunTurn {
  goal: string;
  answer: string | null;
  error: string | null;
  stopReason: string;
  rounds: number;
  tools: CodeRunToolRecord[];
  changedFiles: CodeRunChangedFile[];
  /** The last round's provider reasoning preview (cloud tier). Older
   *  persisted turns lack the field — absent reads as no thinking. */
  thinking?: string;
  /** Provider-reported token usage over the turn's model calls. Older
   *  persisted turns lack the field — absent reads as zero. */
  inputTokens?: number;
  outputTokens?: number;
  /** Wall-clock turn duration. Older persisted turns lack the field. */
  elapsedMs?: number;
}

/** Mirrors `logic::code_run::CodeRunSnapshot` — the newest persisted run for a workspace. */
export interface CodeRunSnapshot {
  runId: string;
  workspaceRoot: string;
  turns: CodeRunTurn[];
  /** Journaled idle recap for the current turn count, when one was generated. */
  recap?: string | null;
}

/** Running → stopping: one in-flight run per page. */
export type RunPhase = "idle" | "running" | "stopping";

/** A persisted turn plus its page-local id (React key + undo target). */
export type TurnEntry = CodeRunTurn & { id: string };

export const withId = (turn: CodeRunTurn): TurnEntry => ({ ...turn, id: crypto.randomUUID() });

/** One past run loaded into the transcript for read-only review. */
export interface ViewingRun {
  runId: string;
  goal: string;
}

/** omp `lib/format.ts::fmtPercent` — "73%", clamped 0–100. */
export function fmtPercent(p: number): string {
  return `${Math.round(Math.min(100, Math.max(0, p)))}%`;
}

/** Compact token count (`71K`, `1.2K`, `842`) for the turn-stats footer. */
export function formatTokenCount(n: number): string {
  if (n < 1000) return String(n);
  if (n < 10_000) return `${(n / 1000).toFixed(1).replace(/\.0$/, "")}K`;
  if (n < 1_000_000) return `${Math.round(n / 1000)}K`;
  return `${(n / 1_000_000).toFixed(1).replace(/\.0$/, "")}M`;
}

/** Turn duration (`14.9s`, `1m 04s`) for the turn-stats footer. */
export function formatTurnDuration(ms: number): string {
  if (ms < 1000) return `${Math.max(0, Math.round(ms))}ms`;
  if (ms < 60_000) return `${(ms / 1000).toFixed(1)}s`;
  const totalSec = Math.round(ms / 1000);
  const m = Math.floor(totalSec / 60);
  const s = totalSec % 60;
  return `${m}m ${String(s).padStart(2, "0")}s`;
}

/** Live elapsed clock (`01:23`, `1:02:33`) for the composer's working row. */
export function formatClock(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const s = total % 60;
  const m = Math.floor(total / 60) % 60;
  const h = Math.floor(total / 3600);
  const mm = String(m).padStart(2, "0");
  const ss = String(s).padStart(2, "0");
  return h > 0 ? `${h}:${mm}:${ss}` : `${mm}:${ss}`;
}

/** The settled outcome of a PERSISTED turn, derived the same way the live
 *  fold derives it (`codeRunOutcome`) — error → failed, answer → answered,
 *  else a limit stop. */
export function codeTurnOutcome(turn: CodeRunTurn): CodeRunOutcome {
  if (turn.error) return { kind: "failed", message: turn.error };
  if (turn.answer) return { kind: "answered", text: turn.answer };
  return { kind: "limit", reason: turn.stopReason === "maxRounds" ? "rounds" : "time", rounds: turn.rounds };
}
