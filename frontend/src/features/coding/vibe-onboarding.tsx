import { useState, useEffect } from "react";
import { Button } from "@/components/ui/button";
import { Icon } from "@/components/shared/icon";
import { useI18n } from "@/hooks/use-i18n";

const STORAGE_KEY = "kawai:vibe-onboarding-dismissed";

/**
 * First-time Vibe mode onboarding banner — explains `/vibe <directive>` and
 * dismisses to localStorage. Shows once per workspace session, not globally.
 */
export function VibeOnboarding({ workspacePath }: { workspacePath: string | null }) {
  const { t } = useI18n();
  const [dismissed, setDismissed] = useState(true);

  useEffect(() => {
    if (!workspacePath) {
      setDismissed(true);
      return;
    }
    // Dismissed per workspace — keyed by path
    const key = `${STORAGE_KEY}:${workspacePath}`;
    const stored = localStorage.getItem(key);
    setDismissed(stored === "true");
  }, [workspacePath]);

  const dismiss = () => {
    if (!workspacePath) return;
    const key = `${STORAGE_KEY}:${workspacePath}`;
    localStorage.setItem(key, "true");
    setDismissed(true);
  };

  if (dismissed) return null;

  return (
    <div className="border border-border rounded-lg bg-card p-4 mb-4 flex items-start gap-3">
      <div className="flex-1 space-y-1">
        <h4 className="text-sm font-semibold text-foreground">{t("coding.vibeOnboardingTitle")}</h4>
        <p className="text-sm text-muted-foreground">{t("coding.vibeOnboardingDesc")}</p>
        <div className="text-xs text-muted-foreground font-mono bg-muted px-2 py-1 rounded inline-block mt-2">
          /vibe {t("coding.vibeOnboardingExample")}
        </div>
      </div>
      <Button variant="ghost" size="icon" className="shrink-0" onClick={dismiss} title={t("common.close")}>
        <Icon name="x" className="size-4" />
      </Button>
    </div>
  );
}
