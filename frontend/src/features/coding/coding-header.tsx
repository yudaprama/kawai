/** The redesigned Coding header — the workspace identity (a dropdown with
 *  recents, the native picker and the manual-path escape), the run status
 *  (phase badge, tier, round, context gauge), and the two chrome controls:
 *  the tool-card expansion cycle and the settings popover (recap knobs +
 *  the classic-UI rollback). The tab bar lives with the page; the header is
 *  only the persistent row above it.
 */

import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Badge } from "@/components/ui/badge";
import { Input } from "@/components/ui/input";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Separator } from "@/components/ui/separator";
import { Switch } from "@/components/ui/switch";
import { Icon } from "@/components/shared/icon";
import { useI18n } from "@/hooks/use-i18n";
import { formatClock } from "./code-run-state";
import type { CardExpansion } from "./card-controls";
import { RECAP_IDLE_MAX_SECONDS, RECAP_IDLE_MIN_SECONDS, type CodingSettings } from "./coding-settings";
import { cn } from "@/lib/utils";

/** A workspace path + display label (the folder's basename). */
export interface WorkspaceInfo {
  path: string;
  label: string;
}

/** One recently used workspace, newest first. */
export type WorkspaceRecent = WorkspaceInfo & { lastUsedAt: number };

/** Run phase badge tone — live (idle), running, stopping. */
export type HeaderPhase = "live" | "running" | "stopping";

/** omp `lib/format.ts` — home-relative, middle-elided path: "~/…/src/coding". */
export function shortenPath(p: string): string {
  if (p.length === 0) return "";
  let out = p.replace(/^\/(?:Users|home)\/[^/]+(?=\/|$)/, "~");
  const segs = out.split("/");
  if (segs.length > 4) out = `${segs[0]}/…/${segs.slice(-2).join("/")}`;
  return out;
}

export interface CodingHeaderProps {
  workspace: WorkspaceInfo | null;
  recent: WorkspaceRecent[];
  desktopPicker: boolean;
  // workspace menu actions
  manualPath: string;
  onManualPathChange: (value: string) => void;
  onApplyPath: () => void;
  onPickRecent: (path: string) => void;
  onPickFolder: () => void;
  workspaceBusy: boolean;
  workspaceError: string | null;
  // status
  phase: HeaderPhase;
  statusLabel: string;
  statusTitle?: string;
  elapsedMs: number;
  tierLabel: string | null;
  roundLabel: string | null;
  ctxPct: number | null;
  ctxTitle: string | null;
  // chrome
  cardsExpanded: CardExpansion;
  onCycleCards: () => void;
  settings: CodingSettings;
  onSettingsUpdate: (patch: Partial<CodingSettings>) => void;
  onUseClassic: () => void;
}

export function CodingHeader({
  workspace,
  recent,
  desktopPicker,
  manualPath,
  onManualPathChange,
  onApplyPath,
  onPickRecent,
  onPickFolder,
  workspaceBusy,
  workspaceError,
  phase,
  statusLabel,
  statusTitle,
  elapsedMs,
  tierLabel,
  roundLabel,
  ctxPct,
  ctxTitle,
  cardsExpanded,
  onCycleCards,
  settings,
  onSettingsUpdate,
  onUseClassic,
}: CodingHeaderProps) {
  const { t } = useI18n();

  return (
    <header className="bg-background flex h-14 shrink-0 items-center justify-between gap-3 border-b px-4">
      {/* workspace identity + switcher */}
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <button
            aria-label={t("coding.workspace")}
            className="hover:bg-accent flex min-w-0 items-center gap-2 rounded-md px-2 py-1.5 text-left transition-colors"
            type="button"
          >
            <Icon className="text-muted-foreground size-4 shrink-0" name="folder" />
            <span className="flex min-w-0 flex-col items-start">
              <span className="text-foreground max-w-[26ch] truncate text-sm leading-tight font-medium">
                {workspace?.label ?? t("coding.workspaceEmpty")}
              </span>
              {workspace && (
                <span className="text-muted-foreground max-w-[40ch] truncate font-mono text-[11px] leading-tight">
                  {shortenPath(workspace.path)}
                </span>
              )}
            </span>
            <Icon className="text-muted-foreground size-3.5 shrink-0" name="chevron-down" />
          </button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="start" className="w-80">
          {recent.length > 0 && <DropdownMenuLabel>{t("coding.recent")}</DropdownMenuLabel>}
          {recent.slice(0, 6).map((r) => (
            <DropdownMenuItem key={r.path} onClick={() => onPickRecent(r.path)} title={r.path}>
              <span className="min-w-0 flex-1 truncate">{r.label}</span>
              <span className="text-muted-foreground font-mono text-xs">{shortenPath(r.path)}</span>
            </DropdownMenuItem>
          ))}
          {recent.length > 0 && <DropdownMenuSeparator />}
          {desktopPicker && (
            <DropdownMenuItem onSelect={() => onPickFolder()} disabled={workspaceBusy}>
              <Icon className="size-3.5" name="folder-open" />
              {t("coding.pickFolder")}
            </DropdownMenuItem>
          )}
          {!desktopPicker && (
            <div className="flex items-center gap-2 p-1.5">
              <Input
                aria-label={t("coding.needsDesktop")}
                className="h-7 flex-1 font-mono text-xs"
                onChange={(e) => onManualPathChange(e.target.value)}
                onKeyDown={(e) => {
                  // Radix closes the menu on Enter/Space — the manual path
                  // is a text field, the keys belong to it while typing.
                  e.stopPropagation();
                  if (e.key === "Enter") onApplyPath();
                }}
                placeholder={t("coding.pathPlaceholder")}
                value={manualPath}
              />
              <Button className="h-7" disabled={workspaceBusy || !manualPath.trim()} onClick={onApplyPath} size="sm">
                {t("coding.applyPath")}
              </Button>
            </div>
          )}
          {workspaceError && (
            <p className="text-destructive px-2 py-1.5 text-xs" role="alert">
              {t("coding.loadFailed")}: {workspaceError}
            </p>
          )}
        </DropdownMenuContent>
      </DropdownMenu>

      {/* run status + chrome */}
      <div className="flex shrink-0 items-center gap-1.5">
        <Badge className="gap-1.5 font-normal" title={statusTitle} variant="outline">
          <span
            aria-hidden="true"
            className={cn(
              "size-1.5 rounded-full",
              phase === "live" && "bg-success",
              phase === "running" && "bg-primary animate-pulse",
              phase === "stopping" && "bg-warning",
            )}
          />
          {statusLabel}
          {phase === "running" && <span className="font-mono text-[10px] tabular-nums">{formatClock(elapsedMs)}</span>}
        </Badge>
        {tierLabel && (
          <Badge className="text-muted-foreground" variant="secondary">
            {tierLabel}
          </Badge>
        )}
        {roundLabel && (
          <Badge className="text-muted-foreground font-mono" variant="secondary">
            {roundLabel}
          </Badge>
        )}
        {ctxPct != null && (
          <div className="flex items-center gap-1.5" title={ctxTitle ?? undefined}>
            <div className="bg-muted h-1.5 w-16 overflow-hidden rounded-full">
              <div
                className={cn("h-full", ctxPct > 80 ? "bg-destructive" : "bg-primary")}
                style={{ width: `${Math.min(100, Math.max(0, ctxPct))}%` }}
              />
            </div>
            <span className="text-muted-foreground text-xs tabular-nums">{Math.round(ctxPct)}%</span>
          </div>
        )}
        <Button
          aria-label={t("coding.expandTools")}
          aria-pressed={cardsExpanded === true}
          onClick={onCycleCards}
          size="icon"
          title={`${t("coding.expandTools")} (Ctrl+O)`}
          variant={cardsExpanded != null ? "secondary" : "ghost"}
        >
          <Icon className="size-4" name="chevrons-up-down" />
        </Button>
        <Popover>
          <PopoverTrigger asChild>
            <Button aria-label={t("coding.settings")} size="icon" title={t("coding.settings")} variant="ghost">
              <Icon className="size-4" name="settings" />
            </Button>
          </PopoverTrigger>
          <PopoverContent align="end" className="w-72 space-y-3">
            <div className="flex items-center justify-between gap-3">
              <label className="text-sm font-medium" htmlFor="coding-recap-toggle">
                {t("coding.recapEnabled")}
              </label>
              <Switch
                aria-label={t("coding.recapEnabled")}
                checked={settings.recap}
                id="coding-recap-toggle"
                onCheckedChange={(checked) => onSettingsUpdate({ recap: checked })}
              />
            </div>
            <div className={cn("flex items-center justify-between gap-3", !settings.recap && "opacity-50")}>
              <label className="text-muted-foreground text-sm" htmlFor="coding-recap-seconds">
                {t("coding.recapIdleSeconds")}
              </label>
              <Input
                aria-label={t("coding.recapIdleSeconds")}
                className="h-7 w-20 text-xs"
                defaultValue={settings.recapIdleSeconds}
                disabled={!settings.recap}
                id="coding-recap-seconds"
                key={settings.recapIdleSeconds}
                max={RECAP_IDLE_MAX_SECONDS}
                min={RECAP_IDLE_MIN_SECONDS}
                onBlur={(e) => onSettingsUpdate({ recapIdleSeconds: Number(e.target.value) })}
                onKeyDown={(e) => {
                  if (e.key === "Enter") e.currentTarget.blur();
                }}
                type="number"
              />
            </div>
            <Separator />
            <Button className="w-full" disabled={phase !== "live"} onClick={onUseClassic} size="sm" variant="outline">
              <Icon className="size-3.5" name="undo-2" />
              {t("coding.useClassicUi")}
            </Button>
          </PopoverContent>
        </Popover>
      </div>
    </header>
  );
}
