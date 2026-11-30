import { useState } from "react";
import { toast } from "sonner";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import { Spinner } from "@/components/ui/spinner";
import { Icon } from "@/components/shared/icon";
import { useI18n } from "@/hooks/use-i18n";
import { call, errText } from "@/lib/api";
import type { TranslationKey } from "@/lib/i18n";

/** Reason ids MUST match the backend's fixed set (`logic::ai_report`) —
 *  the server rejects unknown ones, so adding a reason means updating both
 *  sides and the locale keys in lockstep. */
const REASONS = ["offensive", "dangerous", "illegal", "inaccurate", "other"] as const;
type ReasonId = (typeof REASONS)[number];
const REASON_LABEL_KEYS: Record<ReasonId, TranslationKey> = {
  offensive: "reportAI.reasonOffensive",
  dangerous: "reportAI.reasonDangerous",
  illegal: "reportAI.reasonIllegal",
  inaccurate: "reportAI.reasonInaccurate",
  other: "reportAI.reasonOther",
};

/** Server-side excerpt bound (kept in sync with `logic::ai_report`) — the
 *  client pre-bounds so a huge deliverable never crosses the IPC boundary
 *  whole. */
const EXCERPT_MAX_CHARS = 400;

/**
 * The report affordance for AI-generated content (Play's Generative AI
 * policy). The report lands in the user's own local DB and goes out only as
 * a content-free telemetry event — the dialog says so, because asking users
 * to report AI content while secretly shipping the text would break the
 * app's own privacy promise. Mounted on the deliverable canvas: the answer
 * surface, not every transient step card.
 */
export function ReportAiDialog({
  open,
  onOpenChange,
  sessionId,
  excerpt,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Observability conversation key — may be null (past runs can lose it). */
  sessionId?: number | null;
  /** What the user sees on screen; the server re-bounds to 400 chars. */
  excerpt: string;
}) {
  const { t } = useI18n();
  const [reason, setReason] = useState<ReasonId | null>(null);
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const closed = (next: boolean) => {
    onOpenChange(next);
    if (!next) {
      setReason(null);
      setNote("");
      setError(null);
      setBusy(false);
    }
  };

  async function submit() {
    if (reason == null || busy) return;
    setBusy(true);
    setError(null);
    try {
      await call("report_ai_output", {
        sessionId: sessionId ?? null,
        reason,
        note,
        excerpt: excerpt.slice(0, EXCERPT_MAX_CHARS),
      });
      toast.success(t("reportAI.successToast"));
      closed(false);
    } catch (e) {
      setError(errText(e));
      setBusy(false);
    }
  }

  return (
    <Dialog open={open} onOpenChange={closed}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <Icon name="alert-circle" className="size-5 text-warning" />
            {t("reportAI.title")}
          </DialogTitle>
          <DialogDescription>{t("reportAI.description")}</DialogDescription>
        </DialogHeader>
        <div className="grid gap-1.5">
          {REASONS.map((id) => (
            <button
              key={id}
              className={`border-border hover:border-primary/60 flex cursor-pointer items-center gap-2 rounded-lg border px-3 py-2 text-left text-sm transition-colors${
                reason === id ? " border-primary bg-primary/5" : ""
              }`}
              onClick={() => setReason(id)}
              type="button"
            >
              <Icon
                className={reason === id ? "text-primary size-4" : "text-muted-foreground size-4"}
                name={reason === id ? "check" : "circle"}
              />
              {t(REASON_LABEL_KEYS[id])}
            </button>
          ))}
        </div>
        <div className="grid gap-1.5">
          <label className="text-muted-foreground text-xs" htmlFor="report-ai-note">
            {t("reportAI.noteLabel")}
          </label>
          <Textarea
            id="report-ai-note"
            maxLength={500}
            onChange={(e) => setNote(e.target.value)}
            placeholder={t("reportAI.notePlaceholder")}
            rows={3}
            value={note}
          />
        </div>
        {error && (
          <p className="text-destructive text-sm" role="alert">
            {error}
          </p>
        )}
        <DialogFooter>
          <Button disabled={busy} onClick={() => closed(false)} variant="ghost">
            {t("common.cancel")}
          </Button>
          <Button disabled={reason == null || busy} onClick={() => void submit()}>
            {busy && <Spinner className="size-4" />}
            {t("reportAI.submit")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
