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
  | { type: "toolCall"; id: string; tool: string; args: string }
  | { type: "toolResult"; id: string; tool: string; ok: boolean; elapsedMs: number; output: string }
  | { type: "answer"; text: string }
  | { type: "finished"; stopReason: string; rounds: number; toolCalls: number; files: string[]; elapsedMs: number }
  | { type: "error"; message: string };

/** Internal actions the page dispatches besides the wire events: the transport
 *  settled (normal completion, or a user Stop with no terminal frame). */
export type CodeRunAction = CodeRunEvent | { type: "streamDone" };

export interface CodeToolEntry {
  id: string;
  tool: string;
  args: string;
  state: "running" | "completed" | "failed";
  ok?: boolean;
  elapsedMs?: number;
  output?: string;
}

export interface CodeRunSummary {
  stopReason: string;
  rounds: number;
  toolCalls: number;
  files: string[];
  elapsedMs: number;
}

export interface CodeRunState {
  active: boolean;
  done: boolean;
  tier: string | null;
  maxRounds: number | null;
  /** Latest round index (1-based); 0 before the first model call. */
  round: number;
  tools: CodeToolEntry[];
  answer: string | null;
  changedFiles: ChangedFile[];
  summary: CodeRunSummary | null;
  error: string | null;
}

export function initialCodeRunState(): CodeRunState {
  return {
    active: false,
    done: false,
    tier: null,
    maxRounds: null,
    round: 0,
    tools: [],
    answer: null,
    changedFiles: [],
    summary: null,
    error: null,
  };
}

export function codeRunReducer(state: CodeRunState, action: CodeRunAction): CodeRunState {
  switch (action.type) {
    case "started":
      return {
        ...initialCodeRunState(),
        active: true,
        tier: action.tier,
        maxRounds: action.maxRounds,
      };
    case "round":
      return { ...state, round: action.index, maxRounds: action.maxRounds };
    case "toolCall": {
      const entry: CodeToolEntry = { id: action.id, tool: action.tool, args: action.args, state: "running" };
      const existing = state.tools.findIndex((t) => t.id === action.id);
      if (existing >= 0) {
        const tools = [...state.tools];
        tools[existing] = { ...tools[existing], ...entry };
        return { ...state, tools };
      }
      return { ...state, tools: [...state.tools, entry] };
    }
    case "toolResult": {
      const idx = state.tools.findIndex((t) => t.id === action.id);
      const updated: CodeToolEntry = {
        id: action.id,
        tool: action.tool,
        args: idx >= 0 ? state.tools[idx].args : "",
        state: action.ok ? "completed" : "failed",
        ok: action.ok,
        elapsedMs: action.elapsedMs,
        output: action.output,
      };
      const tools = [...state.tools];
      if (idx >= 0) {
        tools[idx] = updated;
      } else {
        tools.push(updated);
      }
      return { ...state, tools, changedFiles: appendChangedFiles(state.changedFiles, action.output) };
    }
    case "answer":
      return { ...state, answer: action.text };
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
        },
      };
    case "error":
      return { ...state, active: false, done: true, error: action.message };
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
