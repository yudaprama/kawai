/** Run journal drawer — the omp AgentDrawer visual model pointed at a
 *  WORKBENCH run (see PLAN-omp-webui.md Phase 4): goal, status chip, stats
 *  strip, and the run's steps as compact transcript rows. v1 is read-only
 *  (omp's `readOnly` drawer): step bodies load on demand from
 *  supervisor_step_results via the run's planKey, and the canvas stays the
 *  deep-dive surface — every step hands off with "see on canvas".
 */
import { useState, type ReactNode } from "react";
import { ToolCard } from "@/components/tool-card/tool-card";
import { TranscriptDrawer, DrawerStat } from "@/components/transcript/drawer";
import { TranscriptList, type TranscriptRow } from "@/components/transcript/transcript";
import { useTranscriptScroll } from "@/components/transcript/use-transcript-scroll";
import { Icon } from "@/components/shared/icon";
import { ReportAiButton } from "@/components/shared/report-ai-dialog";
import { renderStepReport } from "@/features/workbench/components/tool-views";
import type { WorkbenchRun } from "@/features/workbench/hooks/use-workbench";

export interface RunDrawerProps {
  run: WorkbenchRun;
  onClose: () => void;
  /** Full step bodies from the persisted journal (`workbench.loadFullOutput`). */
  loadFullOutput: (stepId: string, planKey?: string) => Promise<string | null>;
  /** Hand a step to the canvas report (closes the drawer upstream). */
  onOpenStep: (runId: string, stepId: string) => void;
  onOpenDeliverable: (runId: string) => void;
}

/** Context the row builder renders against — state lives in the component
 *  (per-run, reset by keying on the run id), the builder stays pure. */
export interface RunRowContext {
  bodyOf: (stepId: string) => string | null;
  bodyLoading: (stepId: string) => boolean;
  bodyFailed: (stepId: string) => boolean;
  onLoadBody: (stepId: string) => void;
  onOpenStep: (stepId: string) => void;
  onOpenDeliverable: () => void;
}

function stepRow(step: NonNullable<WorkbenchRun["steps"]>[number], ctx: RunRowContext): TranscriptRow {
  const body = ctx.bodyOf(step.stepId) ?? step.output ?? null;
  const running = step.state === "running";
  const loadFailed = ctx.bodyFailed(step.stepId);
  return {
    content: (
      <div className="w-full space-y-1">
        <ToolCard
          defaultOpen={body != null}
          error={step.state === "failed"}
          hasResult={!running}
          intent={step.task}
          name={step.agent ?? step.tool}
          running={running}
        >
          {body != null ? renderStepReport(step.tool, body) : null}
        </ToolCard>
        {/* Load/journal affordances stay OUTSIDE the collapsed card — a
            body-less row must offer them without a click first. */}
        {body == null && !running && (
          <>
            {ctx.bodyLoading(step.stepId) ? (
              <div className="tv-note">
                <Icon className="mr-1 inline size-3 animate-spin" name="loader-circle" />
                loading the full report…
              </div>
            ) : loadFailed ? (
              <div className="tv-note tv-note--err">the full report couldn't be loaded — see on canvas</div>
            ) : (
              <button className="tv-expand" onClick={() => ctx.onLoadBody(step.stepId)} type="button">
                load full report
              </button>
            )}
            {step.error != null && <div className="tv-note tv-note--err">{step.error}</div>}
          </>
        )}
        <div className="flex flex-wrap items-center gap-3">
          <button className="tv-expand" onClick={() => ctx.onOpenStep(step.stepId)} type="button">
            see on canvas ↗
          </button>
          <ReportAiButton excerpt={body ?? step.task ?? step.tool} />
        </div>
      </div>
    ),
    id: `step:${step.stepId}`,
    kind: "tool",
  };
}

/** The run folded into transcript rows — pure, unit-tested without Radix. */
export function runTranscriptRows(run: WorkbenchRun, ctx: RunRowContext): TranscriptRow[] {
  const rows: TranscriptRow[] = [{ content: run.goal, id: "goal", kind: "user" }];
  for (const step of run.steps ?? []) {
    rows.push(stepRow(step, ctx));
  }
  if (run.error) {
    rows.push({
      content: (
        <span className="tr-stop">
          <span className="tr-chip tr-chip--err">failed</span>
          <span className="tr-stop-msg">{run.error}</span>
        </span>
      ),
      id: "run-error",
      kind: "marker",
    });
  }
  if (run.outputPreview != null || run.outputFull != null) {
    rows.push({
      content: (
        <button className="tr-chip" onClick={ctx.onOpenDeliverable} type="button">
          open the deliverable ↗
        </button>
      ),
      id: "deliverable",
      kind: "assistant",
    });
  }
  return rows;
}

const STATUS: Record<WorkbenchRun["status"], { tone: "ok" | "err" | "run"; label: string }> = {
  completed: { tone: "ok", label: "Completed" },
  failed: { tone: "err", label: "Failed" },
  running: { tone: "run", label: "Running" },
};

export function RunDrawer({ run, onClose, loadFullOutput, onOpenStep, onOpenDeliverable }: RunDrawerProps): ReactNode {
  const [bodies, setBodies] = useState<Record<string, string>>({});
  const [pending, setPending] = useState<Record<string, "loading" | "failed">>({});

  const loadBody = (stepId: string) => {
    if (pending[stepId] != null || bodies[stepId] != null) return;
    setPending((prev) => ({ ...prev, [stepId]: "loading" }));
    void loadFullOutput(stepId, run.planKey ?? undefined).then((body) => {
      if (body?.trim()) {
        setBodies((prev) => ({ ...prev, [stepId]: body }));
        setPending((prev) => {
          const { [stepId]: _done, ...rest } = prev;
          return rest;
        });
      } else {
        setPending((prev) => ({ ...prev, [stepId]: "failed" }));
      }
    });
  };

  const ctx: RunRowContext = {
    bodyFailed: (stepId) => pending[stepId] === "failed",
    bodyLoading: (stepId) => pending[stepId] === "loading",
    bodyOf: (stepId) => bodies[stepId] ?? null,
    onLoadBody: loadBody,
    onOpenDeliverable: () => onOpenDeliverable(run.id),
    onOpenStep: (stepId) => onOpenStep(run.id, stepId),
  };
  const rows = runTranscriptRows(run, ctx);
  const scroll = useTranscriptScroll({ totalCount: rows.length });

  const seconds =
    run.startedAt != null ? Math.max(1, Math.round(((run.finishedAt ?? Date.now()) - run.startedAt) / 1000)) : null;
  const steps = run.steps?.length ?? 0;

  return (
    <TranscriptDrawer
      description="Run journal"
      onClose={onClose}
      open
      stats={
        <>
          <DrawerStat label={`/${run.stepsTotal ?? steps} steps`} value={run.stepsDone ?? steps} />
          {seconds != null && <DrawerStat label="elapsed" value={`${seconds}s`} />}
          {run.quoted && <DrawerStat label="builds on the previous deliverable" value="↳" />}
        </>
      }
      status={STATUS[run.status]}
      title={run.goal}
    >
      <TranscriptList
        ariaLabel="Run journal"
        controller={scroll}
        earlierLabel={(hidden) => `Show ${hidden} earlier`}
        rows={rows}
      />
    </TranscriptDrawer>
  );
}
