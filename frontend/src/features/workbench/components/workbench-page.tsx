import { Icon } from "@/components/shared/icon";
import { useCallback, useEffect, useRef, useState } from "react";

import { ChatComposer } from "@/features/chat/components/chat-composer";
import type { RecentRun } from "@/lib/api";
import { RecentRuns } from "@/features/workbench/components/recent-runs";
import { isDeliverableStep, useWorkbench } from "@/features/workbench/hooks/use-workbench";
import type { WorkbenchRun } from "@/features/workbench/hooks/use-workbench";
import { nextBackStep } from "@/features/workbench/lib/back";
import type { ScreenerStructureFilter } from "@/features/chat/hooks/use-supervisor-plan";
import { logInfo } from "@/lib/logger";
import { overlayOwnsEscape } from "@/lib/esc";
import { toast } from "sonner";

import { StockResearchForm } from "./analysis-desk-form";
import { DeliverableViewer, EMPTY_RUNS_HINT, PastRunCanvas, RunHistory, RunSwitcher } from "./deliverable-viewer";
import type { CanvasView } from "./deliverable-viewer";
import { ComputerQuickActions } from "./computer-quick-actions";
import { ComputerReadiness } from "./computer-readiness";
import { ComposerQuoteBadge, FollowUpChips } from "./follow-up-composer";
import { GoalComposer } from "./goal-composer";
import {
  GoalTemplates,
  placeholderForTemplate,
  templateOpensAudit,
  templateOpensDesk,
  templateOpensScreener,
  templateOpensBookClose,
  templateOpensTradingPerformance,
  templateOpensSecurityAudit,
  templateOpensYoutube,
} from "./goal-templates";
import type { GoalTemplateId } from "./goal-templates";
import { ProgressRail, RunHistoryRail } from "./progress-rail";
import { RunDrawer } from "./run-drawer";
import { YoutubeAnalysisForm } from "./youtube-analysis-form";
import { BinanceAuditForm, type AuditVenue } from "./binance-audit-form";
import { CryptoScreenerForm } from "./crypto-screener-form";
import { BookCloseForm } from "./book-close-form";
import { TradingPerformanceForm, type TradingVenue } from "./trading-performance-form";
import { SecurityAuditForm } from "./security-audit-form";
import { DeepAuditForm } from "./deep-audit-form";
import { emitOpenTopup } from "@/features/topup/open-topup";
import { TokenBalanceChip } from "@/features/topup/token-balance-chip";
import { useI18n } from "@/hooks/use-i18n";

/** What the workbench did with a back press, for App's hardware-back
 *  arbitration. `none` = nothing left to close on this page (App may exit);
 *  `busy` = a run owns the screen, so App must consume the press instead of
 *  backgrounding the app on a back the UI itself refuses. */
export type WorkbenchBackResult = "consumed" | "busy" | "none";

// ── Sessions button ─────────────────────────────────────────────────────────

/** Opens the shared SessionHistoryDialog (App owns the dialog state).
 *  Rendered in the landing top bar, the run-switcher row, and (icon-only)
 *  the mobile run strip — the landing recents strip no longer carries it,
 *  so it must not disappear once the session has runs. */
function SessionsButton({ onOpen, iconOnly = false }: { onOpen: () => void; iconOnly?: boolean }) {
  const { t } = useI18n();
  return (
    <button
      type="button"
      onClick={onOpen}
      title={t("sessionSwitcher.browseSessionsHint")}
      aria-label={t("sessionSwitcher.openHistory")}
      className="text-muted-foreground hover:bg-[var(--tea-color-bg-secondary-default)] hover:text-foreground hit-44 inline-flex items-center gap-1.5 rounded-lg px-2 py-1 font-mono text-[0.625rem] tracking-wider uppercase transition-colors"
    >
      <Icon name="history" className="size-3.5" />
      {!iconOnly && "Sessions"}
    </button>
  );
}

// ── Page ────────────────────────────────────────────────────────────────────

export interface WorkbenchPageProps {
  /** Whether the workbench owns the center pane right now. The page stays
   *  MOUNTED while an asset page or a media lane is shown (a live run must
   *  keep folding), so its window-level listeners — Esc-to-stop, the mobile
   *  rail auto-open — are gated on this instead of on the mount. */
  active?: boolean;
  /** Knowledge integration for the composer's @ menu + image drop. */
  onImageToKnowledge: (dataUrl: string, name: string) => Promise<string[]>;
  /** Import file handler — returns the imported office files (for auto-attach). */
  onAddFiles?: () => Promise<{ id: string; originalName: string; ext: string }[] | undefined> | undefined;
  onAddLink?: () => void;
  /** Open the session-history dialog (same modal as Cmd/Ctrl+K). */
  onOpenSessions?: () => void;
  /** App-owned: the session dialog is open — the landing recents list
   *  refetches when it closes (renames/deletes happened underneath). */
  sessionsOpen?: boolean;
  /** App-owned ref: on mount the page publishes its `selectSession` here so
   *  the App-level session dialog can target the WORKBENCH's session state
   *  (the workbench keeps its own sessions, separate from the chat hook). */
  sessionSelectorRef?: React.MutableRefObject<((id: number) => void) | null>;
  /** App-owned ref: on mount the page publishes its new-session handler here
   *  so the App-level "New" shortcut (Cmd/Ctrl+N) can reset the
   *  WORKBENCH — resetting the chat hook alone is invisible on this surface. */
  newSessionRef?: React.MutableRefObject<(() => void) | null>;
  /** App-owned ref: while mounted the page publishes its back handler here —
   *  App's Android hardware-back arbitration calls it. It walks the page's own
   *  back stack (mobile progress rail → run view → landing) and answers what is
   *  left for App to do (`WorkbenchBackResult`). */
  backRef?: React.MutableRefObject<(() => WorkbenchBackResult) | null>;
  /** App-owned ref: on mount the page publishes its attachFiles here so the
   *  App-level LinkDialog can auto-attach a freshly imported YouTube
   *  transcript as a composer chip (same UX as the file-import auto-attach). */
  attachFilesRef?: React.MutableRefObject<
    ((files: { id: string; originalName: string; ext: string }[]) => void) | null
  >;
  /** App-owned: reports whether a plan is in flight (planning, running,
   *  stopping, awaiting confirmation, under review). The chat hook's own
   *  status is always "ready" — execution lives here — so this is the only
   *  signal the app-level guards (Cmd/Ctrl+N, the session dialog's
   *  destructive actions) can stand down on. */
  onBusyChange?: (busy: boolean) => void;
}

/** The kawai Workbench — the work-centric primary surface (PLAN-workbench.md).
 *  Left: a single sidebar — progress phases + Messages & Tools timeline, with
 *  the goal composer pinned at the bottom. Right: the deliverable. Results
 *  never enter chat. */
export function WorkbenchPage({
  active = true,
  onImageToKnowledge,
  onAddFiles,
  onAddLink,
  onOpenSessions,
  sessionsOpen = false,
  sessionSelectorRef,
  newSessionRef,
  backRef,
  attachFilesRef,
  onBusyChange,
}: WorkbenchPageProps) {
  const { t } = useI18n();
  const workbench = useWorkbench();
  const { supervisor } = workbench;

  // Publish selectSession upward while mounted (App owns the dialog).
  useEffect(() => {
    if (sessionSelectorRef == null) return;
    sessionSelectorRef.current = workbench.selectSession;
    return () => {
      sessionSelectorRef.current = null;
    };
  }, [sessionSelectorRef, workbench.selectSession]);
  // Publish attachFiles upward while mounted (App owns the LinkDialog — a
  // successful YouTube import attaches the transcript chip through this ref).
  useEffect(() => {
    if (attachFilesRef == null) return;
    attachFilesRef.current = workbench.attachFiles;
    return () => {
      attachFilesRef.current = null;
    };
  }, [attachFilesRef, workbench.attachFiles]);
  // Home = the landing composer, which always starts a FRESH session (the
  // run view's own composer is where you continue the current one).
  const [home, setHome] = useState(true);
  // Landing recents: refetch when a run lands its plan record (the edge
  // below) and when the sessions dialog closes (rename/delete underneath —
  // that edge flips RecentRuns' `open` prop via `sessionsOpen`).
  const [recentKey, setRecentKey] = useState(0);
  const runWasInFlight = useRef(false);
  useEffect(() => {
    const inFlight = ["running", "stopping", "awaitingConfirmation", "reviewing"].includes(supervisor.status);
    if (runWasInFlight.current && !inFlight) setRecentKey((k) => k + 1);
    runWasInFlight.current = inFlight;
  }, [supervisor.status]);
  // A cross-session pick opens AFTER its records rehydrate: the effect below
  // waits for the picked session's runs to land, then opens that run's report
  // (restored run ids are `restored-<message rowId>` — exact match on rowId).
  const pendingPickRow = useRef<number | null>(null);
  // Canvas navigation (canvas policy):
  // view = which run + which document is on the right pane. null = the first
  // run hasn't produced anything yet. The canvas NEVER moves on its own
  // except twice per run: (1) when the new run's FIRST content lands, it
  // switches to that run once; (2) when the deliverable lands, it switches
  // to "final" once — and only if the user hasn't manually navigated.
  const [view, setView] = useState<CanvasView | null>(null);
  const [stealAllowed, setStealAllowed] = useState(true);
  const autoSwitchedRun = useRef<string | null>(null);
  const activeRunId = workbench.runs.at(-1)?.id ?? null;
  // supervisor.planStartedAt captured at submit. While planStartedAt still
  // equals this baseline, the supervisor state BELONGS to the previous run
  // (planning reuses it until planStarted fires) — the canvas must treat the
  // active run as "not seeded yet" and never read steps/finalOutput as its.
  const planStartedBaseline = useRef<number | null>(null);
  const seededForActiveRun =
    supervisor.planStartedAt != null && supervisor.planStartedAt !== planStartedBaseline.current;
  // A run is in flight or planning, but the supervisor hasn't been seeded by
  // planStarted yet — rail AND canvas must treat the supervisor state as the
  // previous run's, never as the new run's progress. NOTE: during planning
  // `supervisor.status` still reads "completed" (the previous run's terminal
  // state) — the reliable in-planning signal is `supervisor.planning != null`.
  const runInFlight = ["running", "stopping", "awaitingConfirmation"].includes(supervisor.status);
  const planningUnseeded =
    !seededForActiveRun && (supervisor.planning != null || runInFlight || supervisor.status === "reviewing");

  // Publish "a plan is in flight" upward (App owns the guards that must stand
  // down: Cmd/Ctrl+N and the session dialog's delete/archive/select). Planning
  // counts — `status` still reads the PREVIOUS run's terminal value until
  // planStarted, so `planning` is the reliable in-planning signal.
  const runBusy = supervisor.planning != null || runInFlight || supervisor.status === "reviewing";
  useEffect(() => {
    onBusyChange?.(runBusy);
  }, [onBusyChange, runBusy]);
  // Leaving the Workbench (asset page, media lane) unmounts it — and its
  // teardown cancels the run — so the app must not keep believing one runs.
  useEffect(() => () => onBusyChange?.(false), [onBusyChange]);

  /** User-initiated navigation — cancels the deliverable steal. */
  const userPick = useCallback((runId: string, doc: string) => {
    setStealAllowed(false);
    setView({ runId, doc });
  }, []);

  // Auto-switch ONCE per run: only AFTER the supervisor has seeded the new
  // run (planStarted) and its first content lands. During planning the
  // supervisor still carries the PREVIOUS run's steps/output — those must
  // never count as the new run's content.
  useEffect(() => {
    if (activeRunId == null || autoSwitchedRun.current === activeRunId) return;
    if (!seededForActiveRun) return;
    const hasContent = supervisor.finalOutput != null || supervisor.steps.some((s) => s.output != null);
    if (!hasContent) return;
    autoSwitchedRun.current = activeRunId;
    const firstReport = supervisor.steps.find(
      (s) => !isDeliverableStep(s) && s.output != null && (s.state === "completed" || s.state === "failed"),
    );
    logInfo("workbench", "auto-switch to new run", { runId: activeRunId });
    setView({ runId: activeRunId, doc: supervisor.finalOutput != null ? "final" : (firstReport?.stepId ?? "final") });
  }, [activeRunId, seededForActiveRun, supervisor.finalOutput, supervisor.steps]);

  // Steal ONCE: when the NEW run's deliverable lands (finalOutput null →
  // value AFTER seeding) and the user hasn't navigated manually since
  // submit, show it. While unseeded, keep syncing the baseline so run 1's
  // stale finalOutput is never mistaken for run 2's.
  const prevFinal = useRef<string | null>(null);
  useEffect(() => {
    if (!seededForActiveRun) {
      prevFinal.current = supervisor.finalOutput;
      return;
    }
    const arrived = supervisor.finalOutput != null && prevFinal.current == null;
    prevFinal.current = supervisor.finalOutput;
    if (!arrived || !stealAllowed) return;
    if (activeRunId == null) return;
    setView({ runId: activeRunId, doc: "final" });
    setStealAllowed(false);
  }, [stealAllowed, seededForActiveRun, supervisor.finalOutput, activeRunId]);

  // Resolve a pending cross-session pick once the target session's runs are
  // restored (no-op until `restored-<rowId>` shows up in the journal).
  useEffect(() => {
    const rowId = pendingPickRow.current;
    if (rowId == null) return;
    const hit = workbench.runs.find((r) => r.id === `restored-${rowId}`);
    if (!hit) return;
    pendingPickRow.current = null;
    userPick(hit.id, "final");
  }, [workbench.runs, userPick]);

  /** Open a recent run from the landing strip: point the session at it and
   *  queue the report pick for when its records restore. */
  const openRecent = useCallback(
    (run: RecentRun) => {
      pendingPickRow.current = run.rowId;
      setHome(false);
      workbench.selectSession(run.sessionId);
    },
    [workbench.selectSession],
  );

  /** Rail "see report" — a user pick. The steps shown in the rail belong to
   *  the active run once seeded, otherwise (planning) to the previous run.
   *  The report renders on the canvas behind the drawer (below lg), so close
   *  it — desktop layout ignores `mobileRail`, so unconditionally is safe. */
  const openReport = (id: string) => {
    const owner = seededForActiveRun ? activeRunId : (workbench.runs.at(-2)?.id ?? activeRunId);
    if (owner != null) userPick(owner, id);
    setMobileRail(false);
  };
  // Chip click → draft dropped into the input for editing (not auto-submit).
  const [chipDraft, setChipDraft] = useState<{ text: string; nonce: number } | null>(null);
  // Phone: the composer bar hides while the reader scrolls DOWN through the
  // deliverable (Chrome URL-bar pattern) and returns on scroll-up/at the
  // edges — reading gets the full viewport, input stays zero taps away.
  const [composerHidden, setComposerHidden] = useState(false);
  const [discardArmed, setDiscardArmed] = useState(false);
  // Landing goal template (single-select, null = none). Research-flavored
  // picks disclose the Stock Research panel; the rest reframe the composer's
  const [template, setTemplate] = useState<GoalTemplateId | null>(null);
  // Mobile progress drawer (below lg the sidebar IS a drawer — opened from
  // the run view's top bar, auto-opened when the plan needs the user).
  const [mobileRail, setMobileRail] = useState(false);
  // Run journal drawer (omp AgentDrawer model): a past run's compact
  // transcript, opened from the run history rail's "journal" action.
  const [drawerRunId, setDrawerRunId] = useState<string | null>(null);
  const drawerRun = drawerRunId != null ? (workbench.runs.find((r) => r.id === drawerRunId) ?? null) : null;
  /** Live height of the phone composer overlay (below lg only). The canvas
   *  reserves exactly this much bottom padding (`--composer-h`), because the
   *  composer is an OVERLAY — it must never resize the scroller — and its
   *  height is not a constant: the session row + quick chips + input + safe
   *  area stack to ~2-3 rows, and the chrome collapses on focus. A fixed
   *  reserve (the old `pb-32`, 128px) left the tail of a long report hidden
   *  behind the panel at max scroll. Measured via ResizeObserver, so chip
   *  wrapping, the focus collapse and rotation all track. */
  const [composerH, setComposerH] = useState(0);
  // State-backed (not a plain ref): the overlay renders only on the run view
  // — the page mounts on the landing composer — so the measurement effect
  // must re-run when the overlay element appears, not once at page mount.
  const [composerOverlay, setComposerOverlay] = useState<HTMLDivElement | null>(null);
  useEffect(() => {
    if (composerOverlay == null) return;
    const update = () => setComposerH(composerOverlay.offsetHeight);
    update();
    const ro = typeof ResizeObserver !== "undefined" ? new ResizeObserver(update) : null;
    ro?.observe(composerOverlay);
    return () => ro?.disconnect();
  }, [composerOverlay]);

  /** Wrap the App-level import handler: when the import returns the office
   *  files, auto-attach them as workbench chips (optimistic status = indexing
   *  for non-tabular; `run()` commits them to the lazy session). */
  const handleAddFiles = useCallback(async () => {
    const imported = await onAddFiles?.();
    if (Array.isArray(imported) && imported.length > 0) workbench.attachFiles(imported);
  }, [onAddFiles, workbench.attachFiles]);
  const chipClicked = (text: string) => {
    workbench.setFollowUp(true);
    setChipDraft({ text, nonce: Date.now() });
  };
  // "Build on this": arm the run as the follow-up quote target. The badge
  // above the composer shows the pick; ✕ on the badge disarms it.
  const buildOn = (run: WorkbenchRun) => {
    workbench.setFollowUp(false);
    workbench.setQuoteTarget(run);
  };
  /** Double-submit guard: submit is synchronous up to its gates, so this
   *  flips false again only after the returned promise settles. */
  const startingRef = useRef(false);
  /** Two-step Esc stop: the first press arms (toast hint), a second press
   *  within 2s stops. A stray Esc ("close this" reflex after clicking a
   *  report button) must not kill a long run; the rail's Stop button stays
   *  the one-click path. Timestamp self-expires — no timer cleanup. */
  const escStopArmedAt = useRef(0);

  /** Landing → run view handoff. The planning baseline is captured at SUBMIT
   *  time (planStarted fires later, inside the run) and applied here — onStart
   *  only runs once every gate passed, so a blocked submit never leaves the
   *  landing or clears the composer's draft. Below lg the progress sidebar is
   *  a drawer: surface it immediately so planning/progress is reachable. */
  const enterRunView = useCallback((baseline: number | null) => {
    setHome(false);
    setChipDraft(null);
    // Canvas policy (same as Run 1): drop the pinned view so the canvas
    // defaults to the newest run with doc "final" — the new run's prompt
    // shows in the header immediately, and the once-per-run auto-switch
    // takes over when its first content lands.
    setView(null);
    setStealAllowed(true);
    planStartedBaseline.current = baseline;
    if (typeof window !== "undefined" && window.matchMedia("(max-width: 1023px)").matches) setMobileRail(true);
  }, []);

  /** Submit a goal. Navigation to the run view happens INSIDE run()'s onStart
   *  (every gate passed). A rejection keeps the composer's draft — PromptInput
   *  clears only when the returned promise resolves — and the failure surfaces
   *  on the landing (`sessionError`) instead of as a silent no-op. */
  const submit = (text: string, fileIds?: string[]) => {
    if (!text.trim()) return;
    // A plan awaiting review owns the rail — new goals wait until it is run
    // or discarded. REJECT (not return) so the composer keeps the draft —
    // and surface the reason first: PromptInput swallows the rejection, so
    // the `role="alert"` line under the composer is the only visible output.
    if (supervisor.status === "reviewing") {
      const msg = "A plan is awaiting your review — run or discard it first";
      workbench.setSessionError(msg);
      throw new Error(msg);
    }
    if (startingRef.current) {
      const msg = "Submit already in progress";
      workbench.setSessionError(msg);
      throw new Error(msg);
    }
    startingRef.current = true;
    const quote = workbench.followUp;
    const baseline = supervisor.planStartedAt;
    return new Promise<void>((resolve, reject) => {
      void workbench.run(text, fileIds, { quote, onStart: () => enterRunView(baseline) }).then(
        () => {
          startingRef.current = false;
          resolve();
        },
        (err) => {
          startingRef.current = false;
          reject(err);
        },
      );
    });
  };

  /** Shared gate + lifecycle for the fixed-pipeline submits (desk / YouTube):
   *  reject while a plan is under review, single-flight via `startingRef`,
   *  hand off to the run view on start, and always clear the flight flag
   *  afterwards (success or failure — gates already toasted + sessionError'd
   *  on the landing). */
  const beginPipelineRun = useCallback(
    (start: (onStart: () => void) => Promise<unknown>) => {
      if (supervisor.status === "reviewing") {
        workbench.setSessionError("A plan is awaiting your review — run or discard it first");
        return;
      }
      if (startingRef.current) return;
      startingRef.current = true;
      const baseline = supervisor.planStartedAt;
      void start(() => enterRunView(baseline)).then(
        () => {
          startingRef.current = false;
        },
        () => {
          startingRef.current = false;
        },
      );
    },
    [supervisor.status, supervisor.planStartedAt, workbench.setSessionError, enterRunView],
  );

  /** Stock Research submit: the FIXED stock-research
   *  pipeline for one ticker. Same canvas handoff as a goal submit — the
   *  desk streams the same SupervisorEvent lifecycle, so the rail, deliverable
   *  viewer, and AGENT REPORTS render it unchanged. */
  const submitDesk = useCallback(
    (
      ticker: string,
      tradeDate: string | undefined,
      analysts: string[] | undefined,
      domain: "stock" | "crypto" | "commodity" | "forex",
    ) => {
      beginPipelineRun((onStart) => workbench.runDesk(ticker, tradeDate, analysts, domain, { onStart }));
    },
    [beginPipelineRun, workbench.runDesk],
  );

  /** YouTube Video Analysis submit: one link in, the FIXED
   *  pipeline out. Same canvas handoff as a desk submit — the run streams the
   *  same SupervisorEvent lifecycle, so the rail, deliverable viewer, and
   *  AGENT REPORTS render it unchanged. */
  const submitYoutube = useCallback(
    (url: string) => {
      beginPipelineRun((onStart) => workbench.runYoutube(url, { onStart }));
    },
    [beginPipelineRun, workbench.runYoutube],
  );

  /** Futures Risk Audit submit: the FIXED audit pipeline over the user's open
   * futures positions on the chosen exchange — the same two-step shape on both
   * (sync mirror + warm candles, then grade the book). Same canvas handoff as a
   * desk submit — the run streams the same SupervisorEvent lifecycle, so the
   * rail, deliverable viewer, and AGENT REPORTS render it unchanged. */
  const submitAudit = useCallback(
    (interval: string, risk: string, limit: number, market: string, venue: AuditVenue) => {
      beginPipelineRun((onStart) =>
        venue === "mexc"
          ? // MEXC has one USDT-margined family and its op takes no `market`.
            workbench.runMexcAudit(interval, risk, limit, { onStart })
          : workbench.runBinanceAudit(interval, risk, limit, market, { onStart }),
      );
    },
    [beginPipelineRun, workbench.runBinanceAudit, workbench.runMexcAudit],
  );

  /** Crypto Screener submit: the FIXED multi-screen pipeline over Binance
   * public market data — one parallel scan per selected screen, then the
   * deliverable writer. Same canvas handoff as the audit submit. */
  const submitCryptoScreener = useCallback(
    (
      screens: string[],
      universe: string,
      interval: string,
      venue: string,
      topN: number,
      scanSize?: number,
      structure?: ScreenerStructureFilter,
    ) => {
      beginPipelineRun((onStart) =>
        workbench.runScreener(screens, universe, interval, venue, topN, scanSize, structure, { onStart }),
      );
    },
    [beginPipelineRun, workbench.runScreener],
  );

  /** Monthly book close submit: the goal routes through the deterministic
   *  router to the `accounting_monthly_close` template — collect, four
   *  statements, integrity gate, GSTR-1 — and the plan lands in the review
   *  gate exactly like a planner-authored one. Same general path as free
   *  text (`workbench.run`), only with the goal pre-structured by the form. */
  const submitBookClose = useCallback(
    (period: string) => {
      beginPipelineRun((onStart) => workbench.runMonthlyClose(period, { onStart }));
    },
    [beginPipelineRun, workbench.runMonthlyClose],
  );

  /** Trading performance review submit: the goal routes through the
   *  deterministic router to the `trading_performance` template — fetch
   *  fills, post to the books, per-pair PnL, fees, integrity gate — and the
   *  plan lands in the review gate like any planner-authored one. */
  const submitTradingPerformance = useCallback(
    (period: string, venue?: TradingVenue) => {
      beginPipelineRun((onStart) => workbench.runTradingPerformance(period, { venue, onStart }));
    },
    [beginPipelineRun, workbench.runTradingPerformance],
  );

  /** Security Audit submit: the FIXED pipeline over one target — passive
   *  recon, then one confirmation-gated active scan per selected category.
   *  Same canvas handoff as the other fixed pipelines. */
  const submitSecurityAudit = useCallback(
    (target: string, categories: string[] | undefined, intensity: string | undefined) => {
      beginPipelineRun((onStart) => workbench.runSecurityAudit(target, categories, intensity, { onStart }));
    },
    [beginPipelineRun, workbench.runSecurityAudit],
  );

  /** NeuroSploit Deep Audit submit: same canvas handoff, confirmation-gated
   *  on the backend before the first harness request fires. */
  const submitDeepAudit = useCallback(
    (target: string, budget: string | undefined, resume: boolean) => {
      beginPipelineRun((onStart) => workbench.runDeepAudit(target, budget, resume, { onStart }));
    },
    [beginPipelineRun, workbench.runDeepAudit],
  );

  const composerStatus = ["running", "stopping", "awaitingConfirmation"].includes(supervisor.status)
    ? ("submitted" as const)
    : ("ready" as const);

  /** The ONE "fresh start" action: the back arrow, the rail button and
   *  Cmd/Ctrl+N all land here, so those controls can never disagree about
   *  which session the next goal belongs to. It detaches (never deletes) the
   *  current session and offers Reopen. Blocked while a run/plan is in flight;
   *  a plan awaiting review is discarded first — it owns the rail and would
   *  silently block the next submit. */
  const newSession = useCallback(() => {
    if (supervisor.planning != null) {
      toast(t("workbench.composer.newSessionBlocked"), { id: "new-session-blocked" });
      return;
    }
    if (runInFlight) {
      const status = supervisor.status;
      const reason =
        status === "running"
          ? "A run is in progress"
          : status === "stopping"
            ? "A run is stopping"
            : "A run is awaiting confirmation";
      toast(`Can't start a new session: ${reason}`, { id: "new-session-blocked" });
      return;
    }
    if (supervisor.status === "reviewing") supervisor.cancelPlan();
    const previous = workbench.startNewSession();
    pendingPickRow.current = null;
    autoSwitchedRun.current = null;
    setChipDraft(null);
    setTemplate(null);
    setView(null);
    setMobileRail(false);
    setHome(true);
    // Nothing was deleted — say so, and make going back one click.
    if (previous != null) {
      toast(t("workbench.composer.freshSessionToast"), {
        id: "fresh-session",
        description: t("workbench.composer.freshSessionToastHint"),
        action: {
          label: t("workbench.composer.reopenAction"),
          onClick: () => {
            setHome(false);
            workbench.selectSession(previous);
          },
        },
      });
    }
  }, [
    supervisor.planning,
    supervisor.status,
    supervisor.cancelPlan,
    runInFlight,
    workbench.startNewSession,
    workbench.selectSession,
    t,
  ]);

  // Esc: close the mobile progress drawer, else two-step-stop a running plan
  // (see escStopArmedAt). Mirrors
  // the composer's editable-context rule — the composer opts back in via
  // data-chat-composer; dialogs own their own Esc.
  useEffect(() => {
    if (!active) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      const el = e.target instanceof HTMLElement ? e.target : null;
      // Any topmost overlay (avatar dropdown, popovers, dialogs…) owns the
      // Esc — dismissing it must never arm the run stop.
      if (overlayOwnsEscape()) return;
      const inEditable = el != null && el.closest("input, textarea, select, [contenteditable=true]") != null;
      if (inEditable && el?.closest("[data-chat-composer]") == null) return;
      if (mobileRail) {
        e.preventDefault();
        setMobileRail(false);
        return;
      }
      if (supervisor.status === "stopping") return;
      if (["running", "awaitingConfirmation"].includes(supervisor.status)) {
        e.preventDefault();
        const now = Date.now();
        if (now - escStopArmedAt.current < 2000) {
          escStopArmedAt.current = 0;
          supervisor.stop();
        } else {
          escStopArmedAt.current = now;
          toast(t("workbench.composer.escStopArmed"), { id: "esc-stop", duration: 2000 });
        }
      } else {
        escStopArmedAt.current = 0;
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [active, mobileRail, supervisor.status, supervisor.stop, t]);

  // Publish the page's back stack upward (App's Android hardware-back
  // arbitration), mirroring the on-screen back arrow: close the mobile rail,
  // then leave the run view for a FRESH session at the landing composer, and
  // only then report that nothing is left. The ORDER lives in `nextBackStep`
  // so it is testable; a run in flight answers `busy`, which keeps App from
  // backgrounding the app on a press the disabled arrow already refuses.
  useEffect(() => {
    if (backRef == null) return;
    backRef.current = () => {
      switch (nextBackStep({ mobileRail, home, runBusy })) {
        case "closeRail":
          setMobileRail(false);
          return "consumed";
        case "goHome":
          newSession();
          return "consumed";
        case "blocked":
          return "busy";
        default:
          return "none";
      }
    };
    return () => {
      backRef.current = null;
    };
  }, [backRef, mobileRail, home, runBusy, newSession]);

  // Below lg the sidebar is a drawer — force it open when the plan needs the
  // user (confirmation gates, review) so the run can't stall invisibly.
  useEffect(() => {
    if (!active) return;
    if (!["awaitingConfirmation", "reviewing"].includes(supervisor.status)) return;
    if (typeof window === "undefined" || !window.matchMedia("(max-width: 1023px)").matches) return;
    setMobileRail(true);
  }, [active, supervisor.status]);

  // Publish the App-level "New" while mounted (App owns the rail button +
  // Cmd/Ctrl+N) — the workbench keeps its own session/runs/view state, so
  // resetting the chat hook alone is invisible on this surface.
  useEffect(() => {
    if (newSessionRef == null) return;
    newSessionRef.current = newSession;
    return () => {
      newSessionRef.current = null;
    };
  }, [newSessionRef, newSession]);

  // Keep the history list's step tally fresh while a run progresses.
  useEffect(() => {
    workbench.syncLatestRun(supervisor.steps);
  }, [supervisor.steps, workbench.syncLatestRun]); // eslint-disable-line react-hooks/exhaustive-deps

  // Landing: hero composer, no rails — the goal is the whole screen.
  if (home) {
    return (
      <div className="bg-background flex h-full w-full flex-col">
        <div className="flex items-center justify-end gap-1 px-4 py-2">
          {onOpenSessions && <SessionsButton onOpen={onOpenSessions} />}
        </div>
        <div className="flex min-h-0 flex-1 flex-col items-center gap-5 overflow-y-auto overscroll-contain p-6 text-center">
          {/* w-full: this wrapper is the only child of the centered scroller
           * WITHOUT a width cap, so it is fit-content-sized. A `truncate`
           * row (whitespace-nowrap — recent-runs/goal lines) then drives its
           * min-content past the viewport: the wrapper overflows both sides
           * (items-center) and the whole hero crops edge-to-edge on phones.
           * w-full clamps it like the max-w-2xl/max-w-4xl siblings. */}
          <div className="my-auto w-full space-y-5">
            <div className="space-y-2">
              <p className="text-foreground inline-flex items-center gap-2 text-lg font-semibold">
                <Icon name="zap" className="text-primary size-6" />
                State a goal. Watch the work.
              </p>
            </div>
            <div className="mx-auto w-full max-w-2xl text-left">
              <ChatComposer
                agentName="Workbench"
                chipDraft={chipDraft}
                disabled={composerStatus === "submitted"}
                lastUserText={workbench.lastUserText}
                onAddFiles={handleAddFiles}
                onAddLink={onAddLink}
                onImageToKnowledge={onImageToKnowledge}
                onSubmit={(text, fileIds) => submit(text, fileIds)}
                onStop={workbench.supervisor.stop}
                status={composerStatus}
                placeholder={placeholderForTemplate(template) ?? t("workbench.composer.newSessionPlaceholder")}
                attachedFiles={workbench.attachedFiles}
                onRemoveAttachedFile={workbench.removeAttachedFile}
              />
              <p className="text-muted-foreground mt-3 font-mono text-xs">
                Attach knowledge files with @ — the run's agents can search them.
              </p>
              {/* Blocked submits reject the composer promise (draft kept) —
                this is where the WHY lands; before, it only toasted. */}
              {workbench.sessionError && (
                <p className="text-destructive mt-2 font-mono text-xs leading-snug break-words" role="alert">
                  {workbench.sessionError}
                </p>
              )}
              <GoalTemplates value={template} disabled={composerStatus === "submitted"} onChange={setTemplate} />
              {templateOpensDesk(template) && (
                <div className="mt-3">
                  <StockResearchForm
                    disabled={composerStatus === "submitted"}
                    domain={
                      template === "crypto"
                        ? "crypto"
                        : template === "commodity"
                          ? "commodity"
                          : template === "forex"
                            ? "forex"
                            : "stock"
                    }
                    onSubmit={submitDesk}
                  />
                </div>
              )}
              {templateOpensYoutube(template) && (
                <div className="mt-3">
                  <YoutubeAnalysisForm disabled={composerStatus === "submitted"} onSubmit={submitYoutube} />
                </div>
              )}
              {templateOpensAudit(template) && (
                <div className="mt-3">
                  <BinanceAuditForm disabled={composerStatus === "submitted"} onSubmit={submitAudit} />
                </div>
              )}
              {templateOpensScreener(template) && (
                <div className="mt-3">
                  <CryptoScreenerForm disabled={composerStatus === "submitted"} onSubmit={submitCryptoScreener} />
                </div>
              )}
              {templateOpensBookClose(template) && (
                <div className="mt-3">
                  <BookCloseForm disabled={composerStatus === "submitted"} onSubmit={submitBookClose} />
                </div>
              )}
              {templateOpensTradingPerformance(template) && (
                <div className="mt-3">
                  <TradingPerformanceForm
                    disabled={composerStatus === "submitted"}
                    onSubmit={submitTradingPerformance}
                  />
                </div>
              )}
              {templateOpensSecurityAudit(template) && (
                <div className="mt-3">
                  <SecurityAuditForm disabled={composerStatus === "submitted"} onSubmit={submitSecurityAudit} />
                  <div className="mt-3">
                    <DeepAuditForm disabled={composerStatus === "submitted"} onSubmit={submitDeepAudit} />
                  </div>
                </div>
              )}
              <ComputerReadiness />
              <ComputerQuickActions
                disabled={composerStatus === "submitted"}
                onPick={(text) => setChipDraft({ text, nonce: Date.now() })}
              />
            </div>
            {workbench.runs.length > 0 ? (
              <div className="mx-auto w-full max-w-2xl text-left">
                <RunHistory
                  onReopen={(runId) => {
                    setHome(false);
                    userPick(runId, "final");
                  }}
                  runs={workbench.runs}
                />
              </div>
            ) : (
              <RecentRuns open={!sessionsOpen} reloadKey={recentKey} onOpen={openRecent} />
            )}
          </div>
        </div>
      </div>
    );
  }

  // One composer, two placements: pinned to the bottom of the sidebar at lg+,
  // and directly under the deliverable on phones (where the sidebar is a
  // drawer — hiding the only input behind it made the app unusable on touch).
  const composerPanel = (
    <>
      <div className="group-has-[textarea:focus]/composer:hidden mb-2 flex items-center justify-between">
        {workbench.runs.length > 0 ? (
          <div className="text-muted-foreground font-mono text-[0.625rem] tracking-wider uppercase">
            Session · {workbench.runs.length} run{workbench.runs.length === 1 ? "" : "s"}
          </div>
        ) : (
          <span />
        )}
      </div>
      {supervisor.status === "reviewing" && (
        <p className="text-muted-foreground mb-2 font-mono text-xs">
          A plan is awaiting your review above — run or discard it first.
        </p>
      )}
      {/* kawai: the chrome above the input (session row, quick chips) is
          hidden while the composer has focus — with the IME open those ~60px
          are the difference between a visible deliverable and none. */}
      <div className="group-has-[textarea:focus]/composer:hidden">
        <FollowUpChips onChip={chipClicked} workbench={workbench} />
      </div>
      <ComposerQuoteBadge workbench={workbench} />
      <GoalComposer
        chipDraft={chipDraft}
        compact
        workbench={workbench}
        onAddFiles={handleAddFiles}
        onAddLink={onAddLink}
        onImageToKnowledge={onImageToKnowledge}
        onSubmit={submit}
        placeholder={workbench.canFollowUp ? t("workbench.composer.continuePlaceholder") : undefined}
      />
    </>
  );

  return (
    <div className="bg-background flex h-full w-full overflow-hidden">
      {/* Mobile: the progress sidebar is a drawer — a tap-outside backdrop
          closes it (Esc closes it too, see the keydown effect above). */}
      {mobileRail && (
        <button
          type="button"
          aria-label={t("workbench.progressRail.closeProgress")}
          className="fixed inset-0 z-40 bg-black/50 lg:hidden"
          onClick={() => setMobileRail(false)}
        />
      )}
      {/* Left: one sidebar — progress + timeline (scrolls), composer pinned at
           the bottom. Hidden below lg by default; open = overlay drawer. */}
      <aside
        className={`border-border/60 bg-background w-96 max-w-[88vw] shrink-0 flex-col border-r lg:flex ${
          mobileRail
            ? "safe-t safe-b fixed inset-y-0 left-0 z-50 flex shadow-xl lg:static lg:z-auto lg:shadow-none"
            : "hidden"
        }`}
      >
        {/* Drawer header (below lg): label + close affordance. */}
        <div className="border-border/60 flex items-center justify-between border-b px-3 py-2 lg:hidden">
          <span className="text-muted-foreground font-mono text-[0.625rem] tracking-wider uppercase">
            {t("workbench.progressRail.progressLabel")}
          </span>
          <div className="flex items-center gap-1">
            {/* Balance stays visible mid-run on mobile — the submit gate is
                unreachable from here without leaving the run view. */}
            <TokenBalanceChip onSelectAsset={() => emitOpenTopup()} />
            <button
              type="button"
              aria-label="Close progress panel"
              title={t("common.close")}
              onClick={() => setMobileRail(false)}
              className="text-muted-foreground hover:text-foreground hit-44 inline-flex items-center justify-center rounded-lg p-1.5 transition-colors"
            >
              <Icon name="x" className="size-4" />
            </button>
          </div>
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto p-4">
          <RunHistoryRail
            onBuildOn={buildOn}
            // Canvas picks from inside the drawer (below lg): reveal the
            // canvas by closing the drawer — same rule as "see report".
            onOpenDeliverable={(runId) => {
              setMobileRail(false);
              userPick(runId, "final");
            }}
            onOpenDrawer={(runId) => {
              setMobileRail(false);
              setDrawerRunId(runId);
            }}
            onOpenStep={(runId, stepId) => {
              setMobileRail(false);
              userPick(runId, stepId);
            }}
            runs={workbench.runs}
          />
          <ProgressRail
            unseeded={planningUnseeded}
            workbench={workbench}
            onNewGoal={newSession}
            onOpenReport={openReport}
            discardArmed={discardArmed}
            setDiscardArmed={setDiscardArmed}
          />
        </div>
        <div className="border-border/60 hidden border-t p-4 lg:block">{composerPanel}</div>
      </aside>

      {/* Right: the CANVAS — run switcher + exactly one full document. The
           canvas never moves on its own except the two approved steals.
           `--composer-h` is the phone composer's measured height: the canvas
           viewers reserve it as bottom padding (the panel overlays them). */}
      <main
        className="relative flex min-w-0 flex-1 flex-col overflow-hidden"
        style={{ "--composer-h": `${composerH}px` } as React.CSSProperties}
      >
        {/* Mobile run-view chrome (the sidebar is a drawer below lg):
            progress drawer + back-to-landing. */}
        <div className="border-border/60 flex items-center gap-1 border-b px-2 py-1.5 lg:hidden">
          {/* Icon-only below lg: this row's width belongs to the run switcher —
              one chrome row funds content, not labels. */}
          <button
            type="button"
            aria-label={t("workbench.progressRail.openProgress")}
            title={t("workbench.progressRail.openProgress")}
            onClick={() => setMobileRail(true)}
            className="text-muted-foreground hover:text-foreground hit-44 inline-flex items-center justify-center rounded-lg p-1.5 transition-colors"
          >
            <Icon name="panel-left" className="size-4" />
          </button>
          {/* Run switcher folded into the chrome row below lg — the canvas
              header was two stacked rows stating the same facts (nav + run). */}
          <div className="min-w-0 flex-1">
            {workbench.runs.length > 0 && (
              <RunSwitcher
                activeRunId={activeRunId}
                onPick={(runId) => userPick(runId, "final")}
                runs={workbench.runs}
                view={view}
              />
            )}
          </div>
          {onOpenSessions && <SessionsButton iconOnly onOpen={onOpenSessions} />}
          <button
            type="button"
            // A run in flight refuses the press, so the label states WHY —
            // "New session" on a disabled control reads as a broken button.
            aria-label={runBusy ? t("workbench.progressRail.backBlocked") : t("workbench.progressRail.backToComposer")}
            title={runBusy ? t("workbench.progressRail.backBlocked") : t("workbench.progressRail.newSessionButton")}
            disabled={runBusy}
            onClick={newSession}
            className="text-muted-foreground hover:text-foreground hit-44 inline-flex items-center gap-1 rounded-lg px-2 py-1.5 transition-colors disabled:opacity-40"
          >
            <Icon name="arrow-left" className="size-4" />
          </button>
        </div>
        {workbench.runs.length === 0 ? (
          <div className="text-muted-foreground flex flex-1 items-center justify-center p-8 text-center font-mono text-sm">
            {EMPTY_RUNS_HINT}
          </div>
        ) : (
          <div className="flex min-h-0 flex-1 flex-col">
            <div className="border-border/60 hidden items-center gap-2 border-b px-4 py-2 lg:flex">
              <div className="min-w-0 flex-1">
                <RunSwitcher
                  activeRunId={activeRunId}
                  onPick={(runId) => userPick(runId, "final")}
                  runs={workbench.runs}
                  view={view}
                />
              </div>
              {/* lg+ only: the mobile chrome row directly above already renders
                  the icon-only SessionsButton — a second one here crowded the
                  run chip into a pointless truncate. */}
              {onOpenSessions && (
                <div className="hidden lg:block">
                  <SessionsButton onOpen={onOpenSessions} />
                </div>
              )}
            </div>
            <div className="min-h-0 flex-1">
              {(() => {
                const shown = view != null ? workbench.runs.find((r) => r.id === view.runId) : undefined;
                const runIndex = shown != null ? workbench.runs.indexOf(shown) : -1;
                if (shown != null && runIndex < workbench.runs.length - 1) {
                  return (
                    <PastRunCanvas
                      doc={view?.doc ?? "final"}
                      loadFullOutput={workbench.loadFullOutput}
                      onBuildOn={buildOn}
                      onPickDoc={(doc) => userPick(shown.id, doc)}
                      onAsk={workbench.askAboutResult}
                      onScrollShift={(dir) => setComposerHidden(dir === "down")}
                      composerShown={!composerHidden}
                      run={shown}
                      sessionId={workbench.sessionId}
                      discardArmed={discardArmed}
                      setDiscardArmed={setDiscardArmed}
                    />
                  );
                }
                // Active (latest) run — live. doc stays pinned; before the
                // first content arrives it's "final" (shows the goal/planning
                // placeholder), which is the approved first-run behavior.
                return (
                  <DeliverableViewer
                    doc={view != null && view.runId === activeRunId ? view.doc : "final"}
                    runIndex={workbench.runs.length - 1}
                    unseeded={planningUnseeded}
                    workbench={workbench}
                    onPickDoc={(doc) => {
                      if (activeRunId != null) userPick(activeRunId, doc);
                    }}
                    onNewGoal={newSession}
                    onScrollShift={(dir) => setComposerHidden(dir === "down")}
                    composerShown={!composerHidden}
                    discardArmed={discardArmed}
                    setDiscardArmed={setDiscardArmed}
                  />
                );
              })()}
            </div>
          </div>
        )}
        {/* Phone composer: the sidebar's copy is lg-only, so without this the
            only way to type a follow-up is opening the progress drawer.
            Scroll-aware: hides while the reader scrolls DOWN through the
            deliverable (the canvas reclaims the row), returns on scroll-up or
            at either edge — the canvas viewers report the direction.
            OVERLAY, not a flex row: show/hide must never resize the canvas.
            A layout row resized the scroller mid-fling the instant its edge
            clause fired — on Android that read as a content jump + dropped
            frames exactly when the scroll reached the viewport edge. As an
            absolute overlay it slides on transform only (no layout), and the
            canvas content reserves its MEASURED strip via `--composer-h` so
            the last line stays clear. `group/composer` scopes the focus-collapse to THIS
            placement only — the lg sidebar copy has no such group and keeps
            its chrome. Visibility (not display) drops the panel from the
            tab order and the a11y tree while hidden; the discrete-visibility
            transition flips it in only after the slide-out finishes. */}
        <div
          className={`group/composer pointer-events-none absolute inset-x-0 bottom-0 z-30 transition-[translate,opacity,visibility] duration-200 ease-out lg:hidden ${
            composerHidden ? "invisible translate-y-full opacity-0" : "translate-y-0 opacity-100"
          }`}
          ref={setComposerOverlay}
        >
          <div className="border-border/60 safe-b bg-background pointer-events-auto border-t p-3">{composerPanel}</div>
        </div>
      </main>
      {drawerRun != null && (
        <RunDrawer
          key={drawerRun.id}
          loadFullOutput={workbench.loadFullOutput}
          onClose={() => setDrawerRunId(null)}
          onOpenDeliverable={(runId) => {
            setDrawerRunId(null);
            userPick(runId, "final");
          }}
          onOpenStep={(runId, stepId) => {
            setDrawerRunId(null);
            userPick(runId, stepId);
          }}
          run={drawerRun}
        />
      )}
    </div>
  );
}
