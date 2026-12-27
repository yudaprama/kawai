import { useCallback, useEffect, useRef, useState } from "react";

import { Icon } from "@/components/shared/icon";
import { Button } from "@/components/ui/button";
import { Spinner } from "@/components/ui/spinner";
import { useI18n } from "@/hooks/use-i18n";
import { call, errText } from "@/lib/api";
import { platform } from "@/platform";

/** A permission grant the lane can report: `granted` / `denied` /
 *  `not_required` / `unknown`. */
interface Perm {
  state: string;
  suggestion: string | null;
}

interface Readiness {
  supported: boolean;
  platform: string | null;
  accessibility: Perm;
}

function asRecord(v: unknown): Record<string, unknown> | null {
  return typeof v === "object" && v !== null ? (v as Record<string, unknown>) : null;
}

function str(v: unknown): string | null {
  return typeof v === "string" && v.length > 0 ? v : null;
}

function perm(v: unknown): Perm {
  const r = asRecord(v);
  if (r && typeof r.state === "string") return { state: r.state, suggestion: str(r.suggestion) };
  return { state: "unknown", suggestion: null };
}

function readStatus(raw: unknown): Readiness | null {
  const r = asRecord(raw);
  if (!r) return null;
  return {
    supported: r.supported === true,
    platform: str(r.platform),
    accessibility: perm(r.accessibility),
  };
}

/** The Computer lane is ready only when its accessibility grant is live — a
 *  `not_required` platform counts as ready, anything else (denied/unknown) is
 *  the setup case. Exported so the predicate is pinned by a test. */
export function computerNeedsSetup(r: Readiness): boolean {
  if (!r.supported) return false;
  return r.accessibility.state !== "granted" && r.accessibility.state !== "not_required";
}

/** Desktop-only, non-blocking readiness notice for the landing hero. It never
 *  gates the composer: the user can keep typing, and the notice disappears
 *  once the grant lands (or when dismissed for the session). */
export function ComputerReadiness() {
  const { t } = useI18n();
  const desktop = platform.target === "desktop";
  const [data, setData] = useState<Readiness | null>(null);
  const [dismissed, setDismissed] = useState(false);
  const [busy, setBusy] = useState<"request" | "guide" | "recheck" | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const probingRef = useRef(false);

  const refresh = useCallback(async () => {
    if (probingRef.current) return;
    probingRef.current = true;
    try {
      const raw = await call<unknown>("computer_status");
      setData(readStatus(raw));
    } catch {
      // A lane that cannot answer is not a readiness problem to nag about —
      // the run itself will surface any real failure.
      setData(null);
    } finally {
      probingRef.current = false;
    }
  }, []);

  useEffect(() => {
    if (!desktop) return;
    void refresh();
  }, [desktop, refresh]);

  const needsSetup = data !== null && computerNeedsSetup(data);

  // The grant happens in System Settings, outside this window. Probe again
  // when the user comes back, so the notice clears itself the moment the
  // grant is live instead of waiting for a manual re-check.
  useEffect(() => {
    if (!desktop || !needsSetup) return;
    const reprobe = () => {
      if (document.visibilityState === "visible") void refresh();
    };
    window.addEventListener("focus", reprobe);
    document.addEventListener("visibilitychange", reprobe);
    return () => {
      window.removeEventListener("focus", reprobe);
      document.removeEventListener("visibilitychange", reprobe);
    };
  }, [desktop, needsSetup, refresh]);

  async function act(action: "request" | "guide") {
    if (busy) return;
    setBusy(action);
    setError(null);
    setNotice(null);
    try {
      const res = await call<unknown>("computer_permissions", { request: { [action]: true } });
      const r = asRecord(res);
      if (r?.ok === false) {
        setError(
          str(r.message) ?? str(r.suggestion) ?? str(r.code) ?? t("workbench.computer.readiness.defaultSuggestion"),
        );
        return;
      }
      if (action === "request") {
        setNotice(t("workbench.computer.readiness.requestNotice"));
      } else {
        const guide = str(r?.guide);
        setNotice(
          guide === "already_running"
            ? t("workbench.computer.readiness.guideAlready")
            : guide === "not_needed"
              ? t("workbench.computer.readiness.guideNotNeeded")
              : guide === "started"
                ? t("workbench.computer.readiness.guideStarted")
                : guide
                  ? t("workbench.computer.readiness.guideGeneric", { guide })
                  : t("workbench.computer.readiness.guideStarted"),
        );
      }
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(null);
    }
  }

  async function recheck() {
    if (busy) return;
    setBusy("recheck");
    setError(null);
    try {
      await refresh();
      setNotice(null);
    } finally {
      setBusy(null);
    }
  }

  if (!desktop || dismissed || !data || !computerNeedsSetup(data)) return null;
  const suggestion = data.accessibility.suggestion ?? t("workbench.computer.readiness.defaultSuggestion");

  return (
    <div className="border-warning/50 bg-warning/5 mt-3 rounded-xl border p-3 text-left" role="status">
      <div className="flex items-start gap-2">
        <Icon name="shield-alert" className="text-warning mt-0.5 size-4 shrink-0" />
        <div className="min-w-0 flex-1">
          <div className="text-foreground font-mono text-xs font-bold tracking-wider uppercase">
            {t("workbench.computer.readiness.title")}
          </div>
          <p className="text-muted-foreground mt-1 text-xs break-words">{suggestion}</p>
          {data.platform === "macos" && (
            <p className="text-muted-foreground mt-1 text-xs break-words">
              {t("workbench.computer.readiness.staleHint")}
            </p>
          )}
          <div className="mt-2 flex flex-wrap items-center gap-2">
            <Button size="sm" variant="outline" disabled={busy !== null} onClick={() => void act("request")}>
              {busy === "request" && <Spinner className="size-3.5" />}
              {t("workbench.computer.readiness.setup")}
            </Button>
            {data.platform === "macos" && (
              <Button size="sm" variant="outline" disabled={busy !== null} onClick={() => void act("guide")}>
                {busy === "guide" && <Spinner className="size-3.5" />}
                {t("workbench.computer.readiness.guide")}
              </Button>
            )}
            <Button size="sm" variant="ghost" disabled={busy !== null} onClick={() => void recheck()}>
              {busy === "recheck" && <Spinner className="size-3.5" />}
              {t("workbench.computer.readiness.recheck")}
            </Button>
          </div>
          {notice && <p className="text-muted-foreground mt-2 text-xs break-words">{notice}</p>}
          {error && <p className="text-destructive mt-2 text-xs break-words">{error}</p>}
        </div>
        <button
          type="button"
          aria-label={t("common.close")}
          className="text-muted-foreground hover:text-foreground hit-44 -mt-1 -mr-1 shrink-0 rounded p-1"
          onClick={() => setDismissed(true)}
        >
          <Icon name="x" className="size-3.5" />
        </button>
      </div>
    </div>
  );
}
