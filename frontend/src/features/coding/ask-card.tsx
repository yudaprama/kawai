/** The interactive `code_ask` card — omp's ask tool surface. The agent pauses
 *  mid-run and waits for the answer delivered through the `code_answer_ask`
 *  Tauri command, which resolves the backend's oneshot channel. One-tap
 *  option buttons plus a free-text fallback. The completed Q/A envelope
 *  renders through `CodeAskView` after the tool settles. */

import { useState, type KeyboardEvent } from "react";

import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Icon } from "@/components/shared/icon";
import { useI18n } from "@/hooks/use-i18n";
import { call, errText } from "@/lib/api";
import type { AskRequest } from "./code-run-state";

export function AskCard({ ask }: { ask: AskRequest }) {
  const { t } = useI18n();
  const [draft, setDraft] = useState("");
  const [sending, setSending] = useState(false);
  const [answered, setAnswered] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const send = async (raw: string) => {
    const answer = raw.trim();
    if (!answer || sending) return;
    setSending(true);
    setError(null);
    try {
      const ok = await call<boolean>("code_answer_ask", { askId: ask.askId, answer });
      if (!ok) {
        // The ask is gone — run cancelled, timed out, or already answered.
        setError(t("coding.askExpired"));
        return;
      }
      setAnswered(answer);
    } catch (err) {
      setError(errText(err));
    } finally {
      setSending(false);
    }
  };

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      void send(draft);
    }
  };

  if (answered != null) {
    return (
      <div className="border-primary/30 bg-primary/5 rounded-md border px-3 py-2">
        <div className="text-muted-foreground flex items-center gap-1.5 text-[11px]">
          <Icon className="text-success size-3.5" name="circle-check" />
          {t("coding.askAnswered")}
        </div>
        <p className="text-foreground mt-1 text-sm whitespace-pre-wrap">{answered}</p>
      </div>
    );
  }

  return (
    <div className="border-primary/30 bg-primary/[0.04] space-y-2.5 rounded-md border px-3 py-2.5">
      <div className="flex items-start gap-2">
        <Icon className="text-primary mt-0.5 size-4 shrink-0" name="message-square-question" />
        <p className="text-foreground text-sm leading-snug font-medium whitespace-pre-wrap">{ask.question}</p>
      </div>

      {ask.options.length > 0 && (
        <div className="flex flex-wrap gap-1.5 pl-6">
          {ask.options.map((option) => (
            <Button
              disabled={sending}
              key={option}
              onClick={() => void send(option)}
              size="sm"
              type="button"
              variant="outline"
            >
              {option}
            </Button>
          ))}
        </div>
      )}

      <div className="flex items-center gap-2 pl-6">
        <Input
          aria-label={t("coding.askPlaceholder")}
          className="h-8 flex-1 text-sm"
          disabled={sending}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={onKeyDown}
          placeholder={t("coding.askPlaceholder")}
          value={draft}
        />
        <Button disabled={sending || !draft.trim()} onClick={() => void send(draft)} size="sm" type="button">
          {sending ? (
            <Icon className="size-3.5 animate-spin" name="loader-circle" />
          ) : (
            <Icon className="size-3.5" name="send" />
          )}
          {t("coding.askSubmit")}
        </Button>
      </div>

      {error && (
        <p className="text-destructive pl-6 text-xs" role="alert">
          {error}
        </p>
      )}
    </div>
  );
}
