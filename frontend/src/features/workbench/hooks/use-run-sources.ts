/** Sources for one run, resolved from its completed `web_search`/`web_read`/
 *  `knowledge_search` steps.
 *
 *  The wire carries only a ≤2000-char preview of each step output, and a
 *  search step's JSON is far longer (every hit carries its full page), so a
 *  preview usually cannot be parsed in full — the hook fetches the complete
 *  body from `supervisor_step_results` through the caller's
 *  `loadFullOutput` and falls back to the preview while (or if) that fails.
 *  Same pattern as `useStepReport`, including the inflight guard: a
 *  StrictMode double-invoke must not fetch (or render) twice.
 *
 *  Fetched bodies are PARSED IMMEDIATELY and only the resulting cards are
 *  kept — a raw search body carries the full text of every hit (~tens of KB
 *  per step), and a long session would hold all of them at once. */

import { useEffect, useMemo, useRef, useState } from "react";

import { isSourceTool, mergeRunSources, parseRunSources, type RunSource } from "../lib/run-sources";

/** The step fields this hook reads — the live supervisor steps and the
 *  restored run-record steps both match this shape. */
export interface SourceStep {
  stepId: string;
  tool: string;
  state: string;
  /** The wire preview (≤2000 chars). */
  output?: string | null;
}

/** Preview length at which the transport starts cutting step outputs. */
const TRUNCATED_AT = 1900;
/** Newest N search/read steps per run — an old run can carry dozens. */
const MAX_SOURCE_STEPS = 8;
/** Hard cap on the rendered list. */
const MAX_SOURCES = 40;

export function useRunSources({
  steps,
  planKey,
  loadFullOutput,
  enabled = true,
}: {
  steps: SourceStep[] | undefined;
  planKey?: string | null;
  /** `(stepId, planKey) => full body` — `workbench.loadFullOutput`. */
  loadFullOutput: (stepId: string, planKey?: string) => Promise<string | null>;
  enabled?: boolean;
}): RunSource[] {
  const runKey = planKey ?? "";
  /** Parsed cards per `${runKey}|${stepId}` for steps whose body was fetched. */
  const [fetched, setFetched] = useState<Record<string, RunSource[]>>({});
  /** Keys whose output is final (preview is the whole body, or the fetch
   *  settled) — the guard that makes re-renders and StrictMode idempotent. */
  const settled = useRef<Set<string>>(new Set());
  const inflight = useRef<Set<string>>(new Set());

  const candidates = useMemo(
    () =>
      (enabled ? (steps ?? []) : [])
        .filter((step) => step.state === "completed" && isSourceTool(step.tool))
        .slice(-MAX_SOURCE_STEPS),
    [enabled, steps],
  );

  // Stable identity for the candidate set: `steps` is rebuilt on every stream
  // event, so the fetch effect must key on the ids, not the array.
  const wantedKey = candidates.map((step) => step.stepId).join("|");
  const candidatesRef = useRef(candidates);
  candidatesRef.current = candidates;
  const runKeyRef = useRef(runKey);
  runKeyRef.current = runKey;

  // Another run's bodies/keys are unreachable from this render — drop them so
  // a long session doesn't accumulate every search body it ever fetched.
  useEffect(() => {
    const prefix = `${runKey}|`;
    setFetched((prev) => {
      const keys = Object.keys(prev);
      if (keys.every((key) => key.startsWith(prefix))) return prev;
      return Object.fromEntries(keys.filter((key) => key.startsWith(prefix)).map((key) => [key, prev[key]]));
    });
    for (const key of settled.current) {
      if (!key.startsWith(prefix)) settled.current.delete(key);
    }
  }, [runKey]);

  useEffect(() => {
    if (wantedKey === "") return;
    for (const step of candidatesRef.current) {
      const taskKey = `${runKey}|${step.stepId}`;
      if (settled.current.has(taskKey) || inflight.current.has(taskKey)) continue;
      const preview = step.output ?? "";
      if (preview !== "" && preview.length < TRUNCATED_AT) {
        // The preview IS the whole output — nothing to fetch.
        settled.current.add(taskKey);
        continue;
      }
      inflight.current.add(taskKey);
      loadFullOutput(step.stepId, runKey)
        .then((full) => {
          // A run switch makes the in-flight answer useless; the new run's
          // effect fetches its own rows under its own key.
          if (runKeyRef.current !== runKey) return;
          settled.current.add(taskKey);
          if (full != null && full !== "") {
            const sources = parseRunSources(step.tool, full);
            setFetched((prev) => ({ ...prev, [taskKey]: sources }));
          }
        })
        .catch(() => {
          if (runKeyRef.current === runKey) settled.current.add(taskKey);
        })
        .finally(() => {
          inflight.current.delete(taskKey);
        });
    }
  }, [wantedKey, runKey, loadFullOutput]);

  return useMemo(() => {
    const groups = candidates.map(
      (step) => fetched[`${runKey}|${step.stepId}`] ?? parseRunSources(step.tool, step.output),
    );
    return mergeRunSources(...groups).slice(0, MAX_SOURCES);
  }, [candidates, fetched, runKey]);
}
