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
import { errText } from "@/lib/api";
import type { TranslationKey } from "@/lib/i18n";
import { platform } from "@/platform";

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

/** Where reports go — the user's email app is opened with the report prefilled. */
const REPORT_EMAIL = "hello@kawai.pro";

/**
 * The report affordance for AI-generated content (Play's Generative AI
 * policy). Submitting opens the user's email app addressed to
 * hello@kawai.pro with the reason, details and content excerpt prefilled —
 * the user reviews and sends it themselves, so nothing leaves the device
 * without their action. Mounted wherever AI-generated content is shown:
 * the deliverable canvas, generator result cards, and the file preview.
 */
export function ReportAiDialog({
  open,
  onOpenChange,
  excerpt,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** What the user saw on screen (bounded to 400 chars in the email body). */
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
      const body = [
        `Reason: ${t(REASON_LABEL_KEYS[reason])}`,
        note.trim() ? `Details: ${note.trim()}` : "",
        excerpt ? `Content: ${excerpt.slice(0, EXCERPT_MAX_CHARS)}` : "",
      ]
        .filter(Boolean)
        .join("\n\n");
      const url = `mailto:${REPORT_EMAIL}?subject=${encodeURIComponent("Report AI output — kawai")}&body=${encodeURIComponent(body)}`;
      await platform.openEmail(url);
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

/**
 * Compact trigger + dialog pair for surfaces that don't already own a report
 * state (step reports, explanations, previews). Same dialog and email shape
 * everywhere, so every generated-content surface reports identically.
 */
export function ReportAiButton({
  excerpt,
  className,
}: {
  /** What the user saw on screen (bounded to 400 chars in the email body). */
  excerpt: string;
  className?: string;
}) {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  const label = t("reportAI.menuItem");
  return (
    <>
      <Button
        aria-label={label}
        className={className ?? "text-muted-foreground hover:text-foreground"}
        onClick={() => setOpen(true)}
        size="xs"
        title={t("reportAI.buttonTitle")}
        type="button"
        variant="ghost"
      >
        <Icon name="alert-circle" />
        {label}
      </Button>
      <ReportAiDialog excerpt={excerpt} onOpenChange={setOpen} open={open} />
    </>
  );
}
