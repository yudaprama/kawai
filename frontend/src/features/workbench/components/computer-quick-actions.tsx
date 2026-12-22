import { Icon } from "@/components/shared/icon";
import { useI18n } from "@/hooks/use-i18n";
import type { TranslationKey } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { platform } from "@/platform";

/** The Computer lane operates real desktop apps through the OS accessibility
 *  tree, so it exists only in the Tauri desktop build (Android/web compile
 *  none of the adapter crates). The landing must not offer a chip that can
 *  only dead-end — same rule as the Animation pill (`app/modes.ts`). */
export const computerQuickActionsAvailable = (): boolean => platform.target === "desktop";

export type ComputerQuickActionId =
  | "summarizeActiveApp"
  | "tidyClipboard"
  | "translateClipboard"
  | "openFile"
  | "fillForm"
  | "moveBetweenApps"
  | "tidyWindows"
  | "clearNotifications";

export interface QuickAction {
  id: ComputerQuickActionId;
  icon: string;
  labelKey: TranslationKey;
  promptKey: TranslationKey;
}
/** Ordered recipe chips. Each drops an editable draft into the composer (never
 *  auto-submits): the bracketed placeholders are for the user to fill in, and
 *  the agent asks for anything still missing. Exported for the locale/test
 *  coverage check (every label + prompt must resolve in both locales). */
export const COMPUTER_QUICK_ACTIONS: QuickAction[] = [
  {
    id: "summarizeActiveApp",
    icon: "monitor",
    labelKey: "workbench.computer.quick.summarizeActiveApp.label",
    promptKey: "workbench.computer.quick.summarizeActiveApp.prompt",
  },
  {
    id: "tidyClipboard",
    icon: "clipboard-check",
    labelKey: "workbench.computer.quick.tidyClipboard.label",
    promptKey: "workbench.computer.quick.tidyClipboard.prompt",
  },
  {
    id: "translateClipboard",
    icon: "languages",
    labelKey: "workbench.computer.quick.translateClipboard.label",
    promptKey: "workbench.computer.quick.translateClipboard.prompt",
  },
  {
    id: "openFile",
    icon: "folder-open",
    labelKey: "workbench.computer.quick.openFile.label",
    promptKey: "workbench.computer.quick.openFile.prompt",
  },
  {
    id: "fillForm",
    icon: "text-cursor-input",
    labelKey: "workbench.computer.quick.fillForm.label",
    promptKey: "workbench.computer.quick.fillForm.prompt",
  },
  {
    id: "moveBetweenApps",
    icon: "arrow-right-left",
    labelKey: "workbench.computer.quick.moveBetweenApps.label",
    promptKey: "workbench.computer.quick.moveBetweenApps.prompt",
  },
  {
    id: "tidyWindows",
    icon: "app-window",
    labelKey: "workbench.computer.quick.tidyWindows.label",
    promptKey: "workbench.computer.quick.tidyWindows.prompt",
  },
  {
    id: "clearNotifications",
    icon: "bell-off",
    labelKey: "workbench.computer.quick.clearNotifications.label",
    promptKey: "workbench.computer.quick.clearNotifications.prompt",
  },
];

/** Computer quick actions for the landing hero. Desktop-gated; picks are
 *  drafts (editable), never auto-submits. */
export function ComputerQuickActions({ disabled, onPick }: { disabled?: boolean; onPick: (prompt: string) => void }) {
  const { t } = useI18n();
  if (!computerQuickActionsAvailable()) return null;
  return (
    <div className="mt-3 flex flex-wrap items-center gap-x-3 gap-y-2">
      <span className="text-muted-foreground font-mono text-[0.625rem] tracking-widest uppercase">
        {t("workbench.computer.quickLabel")}
      </span>
      <div className="flex flex-wrap gap-2">
        {COMPUTER_QUICK_ACTIONS.map((a) => {
          const prompt = t(a.promptKey);
          return (
            <button
              key={a.id}
              type="button"
              disabled={disabled}
              title={prompt}
              onClick={() => onPick(prompt)}
              className={cn(
                "hit-44 inline-flex items-center gap-1.5 rounded-full border px-3 py-1.5 font-mono text-[0.6875rem] transition-colors",
                "border-border text-muted-foreground hover:border-[var(--tea-color-border-focus)] hover:text-foreground",
                "disabled:cursor-not-allowed disabled:opacity-50",
              )}
            >
              <Icon name={a.icon} className="size-3" />
              {t(a.labelKey)}
            </button>
          );
        })}
      </div>
    </div>
  );
}
