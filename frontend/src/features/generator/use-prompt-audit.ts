import { useEffect, useState } from "react";
import { call } from "@/lib/api";
import type { TranslationKey } from "@/lib/i18n";
import type { CivitaiPromptAudit } from "@/generated/api-types";

const DEBOUNCE_MS = 350;

/**
 * Live prompt-audit verdict for the Generator lanes — debounced
 * `civitai_prompt_audit` over the lane's prompt surfaces. The op is the SAME
 * detection the submit gate runs server-side (port of civitai's own
 * `@civitai/mod-utils` prompt-audit), so a refusal seen here is exactly the
 * refusal the submit would answer.
 *
 * `null` while the text is empty, in flight, or the call failed — the footer
 * treats null as "no verdict", never as a pass/fail.
 */
export function usePromptAudit(text: string, negativePrompt?: string): CivitaiPromptAudit | null {
  const [audit, setAudit] = useState<CivitaiPromptAudit | null>(null);
  useEffect(() => {
    const trimmed = text.trim();
    const negative = negativePrompt?.trim() ?? "";
    if (!trimmed && !negative) {
      setAudit(null);
      return;
    }
    let cancelled = false;
    const timer = setTimeout(() => {
      call<CivitaiPromptAudit>("civitai_prompt_audit", {
        prompt: trimmed,
        negativePrompt: negative || null,
      })
        .then((a) => {
          if (!cancelled) setAudit(a);
        })
        .catch(() => {
          if (!cancelled) setAudit(null);
        });
    }, DEBOUNCE_MS);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [text, negativePrompt]);
  return audit;
}

/** Refusal → the i18n key for the footer's disabledReason. Null when allowed. */
export function auditRefuseKey(audit: CivitaiPromptAudit | null): TranslationKey | null {
  if (!audit?.refuse) return null;
  if (audit.refuse === "minor") return "generator.auditRefusedMinor";
  if (audit.refuse === "poi") return "generator.auditRefusedPoi";
  return "generator.auditRefusedBlocked";
}

/**
 * Maturity pricing-preview → the i18n key for a footer warning. The strong
 * signal (hard vocabulary) reads differently from the soft one, but neither
 * blocks: the submit gate is the server-side refusal, and a maturity verdict
 * itself stays civitai's output classifier.
 *
 * `yellowRouting` picks the wording: OFF = the withheld-until-yellow message
 * (blue path, blur refused); ON = the paid-Buzz message (the prompt routes
 * via the kawai server and is charged yellow). The soft signal keeps the
 * withheld wording in BOTH states — soft matches never route, so even with
 * routing on they still ride blue and can be withheld.
 */
export function auditWarningKey(audit: CivitaiPromptAudit | null): TranslationKey | null {
  if (!audit) return null;
  if (audit.likelyMature) {
    return audit.yellowRouting ? "generator.auditLikelyMatureYellow" : "generator.auditLikelyMature";
  }
  if (audit.possiblyMature) return "generator.auditPossiblyMature";
  return null;
}
