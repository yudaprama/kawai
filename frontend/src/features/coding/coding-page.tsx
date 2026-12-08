import { useCallback, useEffect, useRef, useState } from "react";
// Static like platform/index.ts: the module resolves everywhere, only the
// native dialog CALL is gated behind runningInTauri.
import { open } from "@tauri-apps/plugin-dialog";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { Icon } from "@/components/shared/icon";
import { useI18n } from "@/hooks/use-i18n";
import { getLocale } from "@/lib/i18n";
import { call, callWithEvents, errText, respondSupervisorConfirmation, type ChatSession } from "@/lib/api";
import { streamOperation, type StreamControl } from "@/lib/stream";
import { logWarn } from "@/lib/logger";
import { platform, runningInTauri } from "@/platform";
import { initialSupervisorState, supervisorReducer } from "@/features/chat/hooks/plan-reducer";
import type { SupervisorEvent, SupervisorPlanState, SupervisorStep } from "@/features/chat/hooks/supervisor-types";
import { renderStepReport } from "@/features/workbench/components/tool-views";
import { cn } from "@/lib/utils";

/**
 * The Coding mode's center pane — fase 1 of vibe coding: pick ONE project
 * folder, then drive the `builtin.coder` agent with a goal composer. The run
 * machinery reuses the workbench's plan reducer (plan-reducer.ts folds the
 * same SupervisorEvent stream) with a minimal transcript UI: user messages,
 * step cards, and each step's tool output through `renderStepReport` — the
 * same view registry the Workbench rail uses, so the code-tools diff/read/
 * grep/glob/write cards render here unchanged.
 *
 * Fase-1 limitations (deliberate): the session label stays the office default
 * (`create_chat_session` takes no title here), the transcript is not persisted
 * to session history, and there is no plan-review gate — a submitted goal
 * plans and runs straight through (write tools still stop at their backend
 * confirmation gate, surfaced as an approve/decline card).
 */

const CODER_AGENT_ID = "builtin.coder";

interface WorkspaceInfo {
  path: string;
  label: string;
}

interface WorkspaceList {
  active: WorkspaceInfo | null;
  recent: Array<WorkspaceInfo & { lastUsedAt: number }>;
}

interface ChatEntry {
  id: string;
  role: "user" | "assistant";
  text: string;
}

/** Planning → running → stopping: one in-flight run per page. */
type RunPhase = "idle" | "planning" | "running" | "stopping";

export function CodingPage({ active }: { active: boolean }) {
  const { t } = useI18n();

  // ── workspace ────────────────────────────────────────────────────────────
  const [workspace, setWorkspace] = useState<WorkspaceList | null>(null);
  const [workspaceError, setWorkspaceError] = useState<string | null>(null);
  const [workspaceBusy, setWorkspaceBusy] = useState(false);
  const [manualPath, setManualPath] = useState("");

  const refreshWorkspace = useCallback(async () => {
    try {
      const list = await call<WorkspaceList>("code_get_workspace");
      setWorkspace(list);
      setWorkspaceError(null);
    } catch (err) {
      setWorkspaceError(errText(err));
    }
  }, []);

  // Re-sync on mount and on every re-entry: the workspace is device state the
  // user can also change elsewhere (another mode, another app window).
  useEffect(() => {
    if (active) void refreshWorkspace();
  }, [active, refreshWorkspace]);

  const applyWorkspace = useCallback(
    async (path: string) => {
      const clean = path.trim();
      if (!clean) return;
      setWorkspaceBusy(true);
      setWorkspaceError(null);
      try {
        const next = await call<{ active: WorkspaceInfo }>("code_set_workspace", { path: clean });
        setWorkspace((prev) => ({ active: next.active, recent: prev?.recent ?? [] }));
        setManualPath("");
        await refreshWorkspace();
      } catch (err) {
        setWorkspaceError(errText(err));
      } finally {
        setWorkspaceBusy(false);
      }
    },
    [refreshWorkspace],
  );

  const pickFolder = useCallback(async () => {
    if (!runningInTauri || platform.target !== "desktop") return;
    try {
      const picked = await open({ directory: true, multiple: false, title: t("coding.pickFolder") });
      if (typeof picked === "string") await applyWorkspace(picked);
    } catch (err) {
      setWorkspaceError(errText(err));
    }
  }, [applyWorkspace, t]);

  const desktopPicker = runningInTauri && platform.target === "desktop";
  const hasWorkspace = workspace?.active != null;

  // ── agent run ────────────────────────────────────────────────────────────
  const [messages, setMessages] = useState<ChatEntry[]>([]);
  const [runState, setRunState] = useState<SupervisorPlanState>(() => initialSupervisorState());
  const [phase, setPhase] = useState<RunPhase>("idle");
  const [runError, setRunError] = useState<string | null>(null);
  const [input, setInput] = useState("");
  const sessionIdRef = useRef<number | null>(null);
  const streamIdRef = useRef<string | null>(null);
  const streamCtrl = useRef<StreamControl | null>(null);

  const fold = useCallback((event: SupervisorEvent) => {
    setRunState((prev) => supervisorReducer(prev, event));
  }, []);

  // Teardown cancels the in-flight stream so the backend stops executing (and
  // billing) steps whose events have nowhere to land — same contract as the
  // workbench hook.
  useEffect(
    () => () => {
      streamCtrl.current?.cancel();
      streamCtrl.current = null;
    },
    [],
  );

  const finishRun = useCallback(() => {
    streamCtrl.current = null;
    streamIdRef.current = null;
    setPhase("idle");
  }, []);

  const stop = useCallback(() => {
    const ctrl = streamCtrl.current;
    if (!ctrl) return;
    ctrl.cancel();
    setPhase("stopping");
  }, []);

  const respond = useCallback(
    async (approved: boolean) => {
      const current = runState.pendingConfirmation;
      const streamId = streamIdRef.current;
      if (!current || !streamId) return;
      try {
        await respondSupervisorConfirmation(streamId, current.stepId, approved);
      } catch (err) {
        // The gate is already gone (run cancelled / resolved elsewhere) —
        // re-sending cannot succeed; drop the card either way.
        logWarn("coding.respond", errText(err));
      }
      setRunState((prev) => ({ ...prev, pendingConfirmation: null, status: "running" }));
    },
    [runState.pendingConfirmation],
  );

  const submit = useCallback(async () => {
    const goal = input.trim();
    if (!goal || phase !== "idle" || !hasWorkspace) return;
    setInput("");
    setMessages((prev) => [...prev, { id: crypto.randomUUID(), role: "user", text: goal }]);
    setRunError(null);
    setPhase("planning");
    try {
      let sid = sessionIdRef.current;
      if (sid == null) {
        const session = await call<ChatSession>("create_chat_session");
        sid = session.id;
        sessionIdRef.current = sid;
      }
      // Planning progress rides callWithEvents' Channel on desktop; fase 1
      // ignores the rounds and only needs the resolved plan (web answers the
      // same plan with no events).
      const plan = await callWithEvents<unknown, SupervisorEvent>(
        "plan_task",
        { goal, sessionId: sid, agentId: CODER_AGENT_ID, language: getLocale() },
        () => {},
      );
      const streamId = crypto.randomUUID();
      streamIdRef.current = streamId;
      setRunState(initialSupervisorState());
      setPhase("running");
      streamCtrl.current = streamOperation<SupervisorEvent>(
        "execute_supervisor_plan",
        { plan, sessionId: sid, agentId: CODER_AGENT_ID, userGoal: goal, language: getLocale(), streamId },
        {
          onEvent: (event) => {
            fold(event);
            // Domain-terminal events settle the stream without onDone —
            // the phase resets here.
            if (event.type === "planCompleted" || event.type === "planFailed") finishRun();
          },
          onDone: finishRun,
          onError: (err) => {
            setRunError(err.message);
            finishRun();
          },
          isTerminal: (event) => event.type === "planCompleted" || event.type === "planFailed",
        },
        streamId,
      );
    } catch (err) {
      // plan_task / session creation failed — nothing streamed yet.
      setMessages((prev) => [...prev, { id: crypto.randomUUID(), role: "assistant", text: errText(err) }]);
      setPhase("idle");
    }
  }, [finishRun, fold, hasWorkspace, input, phase]);

  const busy = phase !== "idle";
  const confirmation = phase === "running" ? runState.pendingConfirmation : null;

  // ── render ───────────────────────────────────────────────────────────────

  const recent = workspace?.recent ?? [];

  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col">
      {/* workspace card */}
      <div className="bg-background space-y-2 border-b px-4 py-3">
        <div className="flex items-center gap-2">
          <span className="text-muted-foreground text-xs font-medium tracking-wide uppercase">
            {t("coding.workspace")}
          </span>
          <span
            className={cn("truncate font-mono text-xs", hasWorkspace ? "text-foreground" : "text-muted-foreground")}
            title={workspace?.active?.path}
          >
            {workspace?.active?.path ?? t("coding.workspaceEmpty")}
          </span>
          {desktopPicker ? (
            <Button
              className="ml-auto shrink-0"
              disabled={workspaceBusy}
              onClick={() => void pickFolder()}
              size="sm"
              variant="outline"
            >
              <Icon className="size-3.5" name="folder-open" />
              {t("coding.pickFolder")}
            </Button>
          ) : null}
        </div>
        {!desktopPicker && (
          <div className="flex items-center gap-2">
            <span className="text-muted-foreground text-xs">{t("coding.needsDesktop")}</span>
            <Input
              className="h-7 flex-1 font-mono text-xs"
              onChange={(e) => setManualPath(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") void applyWorkspace(manualPath);
              }}
              placeholder={t("coding.pathPlaceholder")}
              value={manualPath}
            />
            <Button
              disabled={workspaceBusy || !manualPath.trim()}
              onClick={() => void applyWorkspace(manualPath)}
              size="sm"
              variant="outline"
            >
              {t("coding.applyPath")}
            </Button>
          </div>
        )}
        {recent.length > 0 && (
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="text-muted-foreground text-xs">{t("coding.recent")}</span>
            {recent.slice(0, 6).map((r) => (
              <button
                className={cn(
                  "bg-muted text-muted-foreground hover:text-foreground rounded-full px-2 py-0.5 font-mono text-[0.625rem] transition-colors",
                  r.path === workspace?.active?.path && "text-foreground bg-accent",
                )}
                key={r.path}
                onClick={() => void applyWorkspace(r.path)}
                title={r.path}
                type="button"
              >
                {r.label}
              </button>
            ))}
          </div>
        )}
        {workspaceError && (
          <p className="text-destructive font-mono text-xs" role="alert">
            {t("coding.loadFailed")}: {workspaceError}
          </p>
        )}
      </div>

      {/* transcript */}
      <div className="min-h-0 flex-1 overflow-y-auto px-4 py-4">
        {!hasWorkspace ? (
          <div className="bg-card text-muted-foreground mx-auto mt-16 max-w-md space-y-2 rounded-lg border p-6 text-center text-sm">
            <Icon className="text-muted-foreground mx-auto size-8" name="folder-open" />
            <p>{t("coding.noWorkspaceHint")}</p>
          </div>
        ) : (
          <div className="mx-auto max-w-3xl space-y-3">
            {messages.map((m) =>
              m.role === "user" ? (
                <div className="flex justify-end" key={m.id}>
                  <div className="bg-card text-foreground max-w-[80%] rounded-lg border px-3 py-2 text-sm whitespace-pre-wrap">
                    {m.text}
                  </div>
                </div>
              ) : (
                <div className="text-muted-foreground max-w-[80%] text-sm whitespace-pre-wrap" key={m.id}>
                  {m.text}
                </div>
              ),
            )}

            {/* live plan steps — the same reducer output the workbench rail folds */}
            {runState.summary && phase !== "idle" && (
              <p className="text-muted-foreground text-sm">{runState.summary.overview}</p>
            )}
            {runState.steps.map((step) => (
              <StepCard key={step.stepId} step={step} />
            ))}

            {/* changed-file rail — what this run touched on disk */}
            {runState.changedFiles.length > 0 && (
              <div className="bg-card rounded-lg border px-3 py-2">
                <p className="text-muted-foreground text-[11px] font-medium uppercase tracking-wide">
                  {t("coding.changedFiles")}
                </p>
                <ul className="mt-1 space-y-0.5">
                  {runState.changedFiles.map((file) => (
                    <li key={file} className="text-foreground font-mono text-xs break-all">
                      {file}
                    </li>
                  ))}
                </ul>
              </div>
            )}

            {runState.finalOutput && (
              <div className="bg-card text-foreground rounded-lg border px-3 py-2 text-sm whitespace-pre-wrap">
                {runState.finalOutput}
              </div>
            )}
            {phase === "idle" && runState.status === "failed" && runState.error && (
              <p className="text-destructive font-mono text-xs" role="alert">
                {t("coding.failed")}: {runState.error}
              </p>
            )}
            {runError && (
              <p className="text-destructive font-mono text-xs" role="alert">
                {runError}
              </p>
            )}
            {busy && (
              <div className="text-muted-foreground flex items-center gap-2 text-xs">
                <Icon className="text-primary size-3.5 animate-spin" name="loader-circle" />
                {phase === "planning"
                  ? t("coding.planning")
                  : phase === "stopping"
                    ? t("coding.stopped")
                    : t("coding.running")}
              </div>
            )}

            {/* confirmation gate — code_edit/code_write stop here before touching disk */}
            {confirmation && (
              <div className="bg-card space-y-2 rounded-lg border border-amber-500/40 p-3">
                <p className="text-foreground text-sm font-medium">{t("coding.confirmationTitle")}</p>
                <p className="text-muted-foreground text-xs">{confirmation.task}</p>
                <p className="text-muted-foreground font-mono text-xs break-words">{confirmation.description}</p>
                {confirmation.preview && (
                  <div className="space-y-1">
                    <p className="text-muted-foreground text-[11px] font-medium uppercase tracking-wide">
                      {t("coding.proposedChanges")}
                    </p>
                    <pre className="bg-muted/50 text-foreground max-h-64 overflow-auto rounded-md border p-2 font-mono text-[11px] leading-relaxed whitespace-pre-wrap">
                      {confirmation.preview}
                    </pre>
                  </div>
                )}
                <div className="flex gap-2">
                  <Button onClick={() => void respond(true)} size="sm">
                    {t("coding.approve")}
                  </Button>
                  <Button onClick={() => void respond(false)} size="sm" variant="outline">
                    {t("coding.decline")}
                  </Button>
                </div>
              </div>
            )}
          </div>
        )}
      </div>

      {/* composer */}
      {hasWorkspace && (
        <div className="bg-background border-t px-4 py-3">
          <div className="mx-auto mb-1.5 flex max-w-3xl items-center justify-between">
            {/* Context chip: WHERE edits will land must always be visible
                while the composer is live — misdirected edits are the worst
                failure of a coding agent. Click re-picks on desktop. */}
            <button
              className={cn(
                "hover:bg-accent flex max-w-[75%] items-center gap-1.5 rounded-md px-2 py-1 text-left",
                "text-muted-foreground hover:text-foreground text-xs transition-colors",
              )}
              onClick={() => desktopPicker && void pickFolder()}
              title={workspace?.active?.path}
              type="button"
            >
              <Icon className="size-3.5 shrink-0" name="folder" />
              <span className="truncate font-mono">{workspace?.active?.label}</span>
              {desktopPicker && <span aria-hidden="true">⌄</span>}
            </button>
            {busy && (
              <span className="text-muted-foreground flex items-center gap-1.5 text-xs">
                <Icon className="size-3.5 animate-spin" name="loader-circle" />
                {t("coding.running")}
              </span>
            )}
          </div>
          <div className="mx-auto flex max-w-3xl items-end gap-2">
            <Textarea
              className="min-h-9 flex-1 resize-none"
              disabled={busy}
              onChange={(e) => setInput(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.shiftKey) {
                  e.preventDefault();
                  void submit();
                }
              }}
              placeholder={t("coding.composerPlaceholder")}
              rows={1}
              value={input}
            />
            {busy ? (
              <Button onClick={stop} size="sm" variant="outline">
                <Icon className="size-3.5" name="square" />
                {t("coding.stop")}
              </Button>
            ) : (
              <Button disabled={!input.trim()} onClick={() => void submit()} size="sm">
                <Icon className="size-3.5" name="send" />
                {t("coding.send")}
              </Button>
            )}
          </div>
        </div>
      )}
    </div>
  );
}

/** One plan step — status header over the step's tool report card. */
function StepCard({ step }: { step: SupervisorStep }) {
  const stateIcon =
    step.state === "running"
      ? "loader-circle"
      : step.state === "completed"
        ? "check"
        : step.state === "failed"
          ? "x"
          : step.state === "skipped"
            ? "skip-forward"
            : "circle-dashed";
  return (
    <div className="bg-card space-y-2 rounded-lg border p-3">
      <div className="flex items-center gap-2">
        <Icon
          className={cn(
            "size-3.5 shrink-0",
            step.state === "running" && "text-primary animate-spin",
            step.state === "completed" && "text-success",
            step.state === "failed" && "text-destructive",
            (step.state === "pending" || step.state === "skipped") && "text-muted-foreground",
          )}
          name={stateIcon}
        />
        <span className="text-foreground min-w-0 truncate text-sm">{step.task || step.tool}</span>
        <span className="text-muted-foreground ml-auto shrink-0 font-mono text-[0.625rem]">{step.tool}</span>
      </div>
      {step.argsSummary && (
        <p className="text-muted-foreground truncate font-mono text-[0.625rem]">{step.argsSummary}</p>
      )}
      {step.state === "failed" && step.error && <p className="text-destructive text-xs">{step.error}</p>}
      {/* Completed steps fold their tool envelope into the shared report
          registry — code_read/grep/glob/edit/write cards render here exactly
          as on the workbench rail. */}
      {step.state === "completed" && step.output ? renderStepReport(step.tool, step.output) : null}
    </div>
  );
}
