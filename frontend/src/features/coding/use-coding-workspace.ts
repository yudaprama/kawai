/** The Coding pages' shared workspace state: the active folder, its recents,
 *  the manual-path entry and the native folder picker. Both Coding skins
 *  (classic omp shell and the redesigned page) mount this hook — the WHERE
 *  edits land is device state the user can also change elsewhere, so it
 *  re-syncs on every re-entry (`active`).
 */

import { useCallback, useEffect, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
// Static like platform/index.ts: the module resolves everywhere, only the
// native dialog CALL is gated behind runningInTauri.
import { call, errText } from "@/lib/api";
import { platform, runningInTauri } from "@/platform";
import { useI18n } from "@/hooks/use-i18n";
import type { WorkspaceInfo } from "./coding-header";

export interface WorkspaceList {
  active: WorkspaceInfo | null;
  recent: Array<WorkspaceInfo & { lastUsedAt: number }>;
}

export function useCodingWorkspace(active: boolean) {
  const { t } = useI18n();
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
  const workspacePath = workspace?.active?.path ?? null;

  return {
    workspace,
    workspaceError,
    workspaceBusy,
    manualPath,
    setManualPath,
    refreshWorkspace,
    applyWorkspace,
    pickFolder,
    desktopPicker,
    hasWorkspace,
    workspacePath,
  };
}
