import { useEffect, useRef, useState } from "react";
import { Icon } from "@/components/shared/icon";
import { Button } from "@/components/ui/button";
import { LinkDialog, PreviewDialog } from "@/features/knowledge/components/knowledge-dialogs";
import { useAppShortcuts } from "@/hooks/use-app-shortcuts";
import { useUpdater } from "@/features/updater/use-updater";
import { overlayOwnsEscape } from "@/lib/esc";
import { useKnowledgeActions } from "@/features/knowledge/hooks/use-knowledge-actions";
import { useSupervisorChat } from "@/features/chat/hooks/use-supervisor-chat";
import { WorkbenchPage } from "@/features/workbench/components/workbench-page";
import type { WorkbenchBackResult } from "@/features/workbench/components/workbench-page";
import { AssetChromeContext } from "@/features/assets/components/asset-chrome";
import { type AgentInfo, call, codegraphIsAvailable, tauriOpenFile, errText } from "@/lib/api";
import { logWarn } from "@/lib/logger";
import { OPEN_PREVIEW_EVENT, type OpenPreviewDetail } from "@/lib/preview-bridge";
import { platform, runningInTauri } from "@/platform";
import type { AssetViewId } from "@/features/assets/components/asset-nav";
import { tauriWalletAdapter } from "@/features/wallet/lib/wallet-adapter";
import { CodeAssetPage } from "@/features/codegraph/components/code-page";
import { MemoryAssetPage } from "@/features/memory/components/memory-page";
import { SkillsAssetPage } from "@/features/skills/components/skills-page";
import { ConnectionsPage } from "@/features/connector/components/connections-page";
import { WikiAssetPage } from "@/features/assets/pages/wiki-page";
import { WalletPage } from "@/features/wallet/components/wallet-page";
import { CredentialsPage } from "@/features/credentials/credentials-page";
import { OPEN_TOPUP_EVENT } from "@/features/topup/open-topup";
import { TopupPage } from "@/features/topup/topup-page";
import { GeneratorPage } from "@/features/generator/generator-page";
import { TimelineSection } from "@/features/generator/compose-generator";
import { CodingMode } from "@/features/coding/coding-entry";
import { ModeBar } from "@/app/mode-bar";
import { type AppMode, isMediaMode } from "@/app/modes";
import { SessionHistoryDialog } from "@/features/chat/components/session-history-dialog";
import { ShortcutsDialog } from "@/components/shared/shortcuts-dialog";
import { useI18n } from "@/hooks/use-i18n";
import { toast } from "sonner";

export default function App() {
  useUpdater();
  const { t } = useI18n();
  const [agents, setAgents] = useState<AgentInfo[]>([]);
  const [sessionsOpen, setSessionsOpen] = useState(false);
  // Two orthogonal axes. `mode` is the top-level surface the mode bar owns —
  // `text` IS the Workbench, the other four are the generation lanes. `view`
  // is an ASSET page, a deeper layer opened from the account cluster; it wins
  // the center pane while set, and the bar then shows no active mode (an asset
  // is not a mode — lighting up "Text" there would claim the Workbench shows).
  const [mode, setMode] = useState<AppMode>("text");
  const [view, setView] = useState<AssetViewId | null>(null);
  // The hot wallet is device-scoped and only exists behind Tauri IPC. Never
  // expose its navigation in the multi-user web transport.
  const [walletAvailable, setWalletAvailable] = useState(false);
  useEffect(() => {
    if (!runningInTauri) return;
    void tauriWalletAdapter.isAvailable().then(setWalletAvailable);
  }, []);
  const [codegraphAvailable, setCodegraphAvailable] = useState(false);
  useEffect(() => {
    void codegraphIsAvailable()
      .then(setCodegraphAvailable)
      .catch(() => {});
  }, []);
  // Vibe coding ships behind the `code` cargo feature: without it the catalog
  // carries `builtin.coder` as an unavailable placeholder (`tools: false`),
  // and the Coding pill/pane stay hidden instead of opening a dead surface.
  const codingAvailable = agents.some((a) => a.id === "builtin.coder" && a.tools);
  const editorAvailable = platform.target === "desktop";
  // Workbench publishes its selectSession here (App owns the dialog; the
  // workbench keeps its own session state separate from the chat hook).
  const workbenchSelectRef = useRef<((id: number) => void) | null>(null);
  // Workbench publishes its own reset here (App owns the "New" button +
  // Cmd/Ctrl+N; the workbench keeps its runs/session/view state, so the chat
  // hook's newChat() alone is invisible on that surface).
  const workbenchNewRef = useRef<(() => void) | null>(null);
  // Workbench publishes its back stack here (App arbitrates the Android
  // hardware back: the rail drawer, then the run view → fresh session at the
  // landing, then exit).
  const workbenchBackRef = useRef<(() => WorkbenchBackResult) | null>(null);
  // Workbench publishes its attachFiles here (App owns the LinkDialog; a
  // successful YouTube import auto-attaches the transcript as a composer chip
  // — same UX as the file-import auto-attach).
  const workbenchAttachRef = useRef<((files: { id: string; originalName: string; ext: string }[]) => void) | null>(
    null,
  );

  // Backend-readiness gate: the shell renders once the agent catalog answers.
  // A failure surfaces as an error card with Retry — a bare catch left an
  // empty window until restart. `auto` mode has no agent picker; the catalog
  // only proves the backend is up.
  const [agentsError, setAgentsError] = useState<string | null>(null);
  const [agentsAttempt, setAgentsAttempt] = useState(0);
  useEffect(() => {
    void agentsAttempt; // retry trigger — a bump refetches the catalog
    let disposed = false;
    setAgentsError(null);
    call<AgentInfo[]>("list_agents")
      .then((catalog) => {
        if (disposed) return;
        if (!catalog.length) {
          setAgentsError("The backend returned an empty agent catalog.");
          return;
        }
        setAgents(catalog);
      })
      .catch((err) => {
        logWarn("list_agents", err);
        if (!disposed) setAgentsError(errText(err));
      });
    return () => {
      disposed = true;
    };
  }, [agentsAttempt]);

  const chat = useSupervisorChat();
  // A run in flight belongs to the WORKBENCH, not the chat hook — the hook's
  // own status never leaves "ready", so deriving `busy` from it left every
  // app-level guard permanently open (Cmd/Ctrl+N and the session dialog's
  // destructive actions ran straight through a live plan). The Workbench
  // publishes the real value (planning → running → stopping → review).
  const [workbenchBusy, setWorkbenchBusy] = useState(false);
  const busy = workbenchBusy;

  const ka = useKnowledgeActions(chat);

  // Preview bridge: tool cards inside the vendored renderer tree emit an
  // event instead of threading app callbacks; resolve to a knowledge row
  // when the file is already listed, else synthesize one (tabular previews
  // only need id + name — data_preview does the rest).
  useEffect(() => {
    const onOpen = (e: Event) => {
      const { fileId, name } = (e as CustomEvent<OpenPreviewDetail>).detail;
      // On desktop: PDFs open directly in the OS viewer — no in-app modal
      // needed. Mobile keeps the modal: its PDF card auto-attempts the OS
      // open and surfaces a retry/download fallback when the opener fails.
      if (runningInTauri && platform.target === "desktop" && name.split(".").pop()?.toLowerCase() === "pdf") {
        tauriOpenFile(fileId).catch((err) => logWarn("preview-bridge", errText(err)));
        return;
      }
      const known = ka.knowledge.files.find((f) => f.id === fileId);
      ka.setPreviewFile(
        known ?? {
          id: fileId,
          originalName: name,
          ext: (name.split(".").pop() ?? "").toLowerCase(),
          bytes: 0,
          createdAt: 0,
          status: "not_indexed",
          chunks: 0,
          error: null,
          inSession: true,
          raw: null,
        },
      );
    };
    window.addEventListener(OPEN_PREVIEW_EVENT, onOpen);
    return () => window.removeEventListener(OPEN_PREVIEW_EVENT, onOpen);
  }, [ka.setPreviewFile, ka.knowledge.files]);

  // Top Up navigation — the Fase 0a token gate at goal submit opens the Top
  // Up asset page (App owns `view`; same window-event bridge as previews).
  useEffect(() => {
    const onOpen = () => {
      setView("topup");
    };
    window.addEventListener(OPEN_TOPUP_EVENT, onOpen);
    return () => window.removeEventListener(OPEN_TOPUP_EVENT, onOpen);
  }, []);

  /** Mode-bar pick: leave any asset page and land on the chosen mode. Media
   *  lanes are not assets — they are modes — so this also clears `view`.
   *  Coding without the backend feature is unreachable by construction: the
   *  pill is hidden, and this guard keeps any stale/programmatic pick from
   *  landing on a dead surface. */
  const selectMode = (next: AppMode) => {
    if (next === "coding" && !codingAvailable) return;
    if (next === "editor" && !editorAvailable) return;
    setMode(next);
    setView(null);
  };

  // App-level "New" (rail button + Cmd/Ctrl+N): return to the Text mode, close
  // any asset view, then reset both shells — the chat hook (knowledge/
  // session-dialog binding) and the WORKBENCH's own reset (fresh session back
  // at the landing hero). No-op mid-run: the workbench handler guards an
  // in-flight plan.
  const handleNew = () => {
    setMode("text");
    setView(null);
    void chat.newChat();
    workbenchNewRef.current?.();
  };

  useAppShortcuts({
    busy,
    onNewChat: handleNew,
    onOpenSessions: () => setSessionsOpen(true),
  });

  // "?" opens the shortcut cheat sheet — ignored while typing (editable
  // fields, including the composer where "?" is literal text) and inside
  // other dialogs.
  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "?" || shortcutsOpen) return;
      const el = e.target instanceof HTMLElement ? e.target : null;
      if (el?.closest("input, textarea, select, [contenteditable=true], [role=dialog]") != null) return;
      e.preventDefault();
      setShortcutsOpen(true);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [shortcutsOpen]);

  // Esc leaves any non-Text surface — an asset page or a generation lane —
  // back to the Workbench (view-only switch, safe while streaming: the run
  // keeps folding into workbench state in the background). On the Workbench
  // App stands down; that page owns Esc there (two-step run stop).
  useEffect(() => {
    if (view == null && mode === "text") return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        // A dialog/menu/popup in front owns Esc; the pane must stand down.
        if (overlayOwnsEscape()) return;
        setMode("text");
        setView(null);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [mode, view]);

  // ── Android hardware back (MainActivity forwards each press here) ──
  // Mirrors the app's Esc semantics WITHOUT arming the two-step run stop:
  // overlay → close it (synthetic Esc — Radix owns dismissal; every window-level
  // Esc handler stands down while overlayOwnsEscape() is true), then asset
  // page / media lane → Workbench, then the workbench's own back stack (mobile
  // progress rail → run view → fresh session at the landing) via its published ref, and only "exit"
  // when nothing is left — the Kotlin side answers that by moveTaskToBack
  // (recents keep the state; never finish()). A press the workbench refuses
  // because a run owns the screen is CONSUMED, never an exit: backgrounding
  // the app on a back the UI itself disabled is the one answer a user cannot
  // read as anything but a bug.
  useEffect(() => {
    (window as unknown as Record<string, unknown>).__kawaiHandleBackPress = (): string => {
      if (overlayOwnsEscape()) {
        document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
        return "consumed";
      }
      if (view != null || mode !== "text") {
        setMode("text");
        setView(null);
        return "consumed";
      }
      const back: WorkbenchBackResult = workbenchBackRef.current?.() ?? "none";
      if (back === "busy") {
        toast(t("workbench.progressRail.backBlocked"), { id: "back-blocked" });
        return "consumed";
      }
      return back === "consumed" ? "consumed" : "exit";
    };
    return () => {
      delete (window as unknown as Record<string, unknown>).__kawaiHandleBackPress;
    };
  }, [mode, view, t]);

  if (agentsError != null) {
    return (
      <div className="bg-background text-foreground flex h-dvh w-full items-center justify-center p-6">
        <div className="bg-card border-border w-full max-w-sm space-y-3 rounded-lg border p-6 text-center">
          <p className="text-destructive font-mono text-xs font-bold tracking-wider uppercase">
            {t("errors.startWorkbench")}
          </p>
          <p className="text-muted-foreground font-mono text-xs leading-snug break-words" role="alert">
            {agentsError}
          </p>
          <Button size="sm" variant="outline" onClick={() => setAgentsAttempt((a) => a + 1)}>
            {t("common.retry")}
          </Button>
        </div>
      </div>
    );
  }
  if (agents.length === 0) {
    return (
      <div className="bg-background text-foreground flex h-dvh w-full items-center justify-center gap-2">
        <Icon name="loader-circle" className="text-primary size-4 animate-spin" />
        <span className="text-muted-foreground font-mono text-xs">{t("common.loading")}</span>
      </div>
    );
  }

  // Asset workspace — replaces the center pane while an asset is open (Wiki =
  // knowledge base, Memory = raw conversations, Credentials = API keys and
  // connected databases).
  // Data comes from the same app state the workbench uses, so switching never
  // re-fetches or resets a run. Media GENERATION is not an asset — it is a
  // mode, so it renders from `mode` below, not from this switch.
  const assetWorkspace =
    view === "wiki" ? (
      <WikiAssetPage
        confirmDeleteId={ka.confirmDeleteId}
        error={ka.knowledge.error}
        files={ka.knowledge.files}
        importing={ka.importing}
        loading={ka.knowledge.loading}
        loaded={ka.knowledge.loaded}
        onRefresh={() => void ka.knowledge.refresh()}
        sessionId={chat.sessionId}
        unavailable={ka.knowledge.unavailable}
        onAdd={ka.addToSession}
        onDelete={ka.deleteFile}
        onImport={() => void ka.addKnowledgeFiles()}
        onRemove={ka.removeFromSession}
        onRetry={ka.retryIndex}
      />
    ) : view === "memory" ? (
      <MemoryAssetPage
        onRetrySessions={() => void chat.refreshSessions()}
        sessions={[...chat.sessions, ...chat.archivedSessions]}
        sessionsError={chat.sessionsError}
        sessionsLoading={chat.sessionsLoading}
      />
    ) : view === "skills" ? (
      <SkillsAssetPage />
    ) : view === "connections" ? (
      <ConnectionsPage />
    ) : view === "credentials" ? (
      <CredentialsPage />
    ) : view === "code" ? (
      <CodeAssetPage />
    ) : view === "wallet" ? (
      <WalletPage />
    ) : view === "topup" ? (
      <TopupPage />
    ) : null;

  const assetChrome = {
    assetView: view,
    walletAvailable,
    codegraphAvailable,
    onSelectAsset: (id: AssetViewId) => {
      setView(id);
    },
  };

  // Which pane owns the center. The workbench keeps its mount in every case
  // (see the center-pane block below) — this only decides what is VISIBLE.
  const centerPane: "asset" | "coding" | "media" | "editor" | "workbench" =
    assetWorkspace != null
      ? "asset"
      : mode === "editor" && editorAvailable
        ? "editor"
        : isMediaMode(mode)
          ? "media"
          : mode === "coding" && codingAvailable
            ? "coding"
            : "workbench";

  return (
    <div className="bg-background text-foreground safe-t safe-b safe-x flex h-dvh w-full flex-col overflow-clip">
      <ModeBar
        active={view == null ? mode : null}
        assetView={view}
        codegraphAvailable={codegraphAvailable}
        codingAvailable={codingAvailable}
        editorAvailable={editorAvailable}
        onLogout={() => void chat.logout()}
        onSelect={selectMode}
        onSelectAsset={(id) => {
          setView(id);
        }}
        userId={chat.userId}
        walletAvailable={walletAvailable}
      />
      <div className="flex min-h-0 min-w-0 flex-1">
        {/* The workbench stays MOUNTED while another pane owns the center: a
            live supervisor run folds its events into state only the workbench
            holds (and persists the plan record from there), so unmounting on
            navigation would orphan the run — the stream is cancelled on
            teardown, leaving history with an "interrupted" record nobody can
            resume. Hiding it keeps the run folding in the background, which is
            the documented contract for asset/media navigation. The mount is
            hidden, not inert — `active` gates its window-level listeners. */}
        <div className={centerPane === "workbench" ? "flex min-h-0 min-w-0 flex-1" : "hidden"}>
          <WorkbenchPage
            active={centerPane === "workbench"}
            onAddFiles={ka.addKnowledgeFiles}
            onAddLink={ka.addKnowledgeLink}
            onImageToKnowledge={ka.imageToKnowledge}
            onOpenSessions={() => setSessionsOpen(true)}
            sessionsOpen={sessionsOpen}
            sessionSelectorRef={workbenchSelectRef}
            newSessionRef={workbenchNewRef}
            backRef={workbenchBackRef}
            attachFilesRef={workbenchAttachRef}
            onBusyChange={setWorkbenchBusy}
          />
        </div>
        {/* Coding mode: mounted-hidden like the workbench — a live agent run
            folds its stream events into CodingPage state, and unmounting would
            orphan the run (cancelled stream, transcript gone). The page
            re-syncs workspace state on every re-entry via `active`. */}
        <div className={centerPane === "coding" ? "flex min-h-0 min-w-0 flex-1" : "hidden"}>
          <CodingMode active={centerPane === "coding"} />
        </div>
        {centerPane === "editor" ? (
          <div className="min-h-0 min-w-0 flex-1 overflow-y-auto p-3 lg:p-4">
            <TimelineSection standalone />
          </div>
        ) : centerPane === "asset" ? (
          <AssetChromeContext.Provider value={assetChrome}>{assetWorkspace}</AssetChromeContext.Provider>
        ) : centerPane === "media" && isMediaMode(mode) ? (
          // Lanes come and go with the bar, so the shell re-mounts per lane —
          // every lane restores its results + in-flight job from localStorage.
          <GeneratorPage key={mode} lane={mode} />
        ) : null}
      </div>
      <SessionHistoryDialog
        open={sessionsOpen}
        onOpenChange={setSessionsOpen}
        groupedSessions={chat.groupedSessions}
        archivedSessions={chat.archivedSessions}
        activeSessionId={chat.sessionId}
        busy={busy}
        sessionsLoading={chat.sessionsLoading}
        sessionsError={chat.sessionsError}
        onRetrySessions={chat.refreshSessions}
        onSelectSession={(id) => {
          // Prefer the workbench session (its restore effect rehydrates runs
          // + deliverable); fall back to the chat hook when the workbench
          // isn't mounted (an asset page owns the screen).
          if (workbenchSelectRef.current) workbenchSelectRef.current(id);
          else void chat.selectSession(id);
        }}
        onSearchSessions={chat.searchSessions}
        onDeleteSessions={(ids) => void chat.deleteSessions(ids)}
        onRenameSession={(id, title) => void chat.renameSession(id, title)}
        onArchiveSessions={(ids, archived) => chat.setSessionsArchived(ids, archived)}
        onExportSession={async (session) => {
          const file = await chat.exportSession(session);
          if (file) {
            ka.setPreviewFile({
              id: file.id,
              originalName: file.originalName,
              ext: "md",
              bytes: file.bytes,
              createdAt: Math.floor(Date.now() / 1000),
              status: "not_indexed",
              chunks: 0,
              error: null,
              inSession: true,
              raw: null,
            });
          }
          return file;
        }}
      />
      <PreviewDialog file={ka.previewFile} onClose={() => ka.setPreviewFile(null)} />
      <ShortcutsDialog onOpenChange={setShortcutsOpen} open={shortcutsOpen} />
      <LinkDialog
        open={ka.linkPromptOpen}
        onOpenChange={ka.setLinkPromptOpen}
        linking={ka.linking}
        linkUrl={ka.linkUrl}
        setLinkUrl={ka.setLinkUrl}
        error={ka.linkError}
        onSubmit={async () => {
          const file = await ka.submitKnowledgeLink();
          if (file) workbenchAttachRef.current?.([file]);
        }}
      />
    </div>
  );
}
