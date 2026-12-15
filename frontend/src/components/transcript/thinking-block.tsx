/** Collapsed thinking row — oh-my-pi's `ThinkingBlock`, re-based onto
 *  kawai's `<Icon>` (omp uses lucide-react). Collapsed by default; a
 *  reasoning preview is context, not the answer.
 */
import { useState, type ReactNode } from "react";
import { Icon } from "@/components/shared/icon";
import { cn } from "@/lib/utils";

export interface ThinkingBlockProps {
  text: string;
  redacted?: boolean;
  className?: string;
}

export function ThinkingBlock({ text, redacted, className }: ThinkingBlockProps): ReactNode {
  const [open, setOpen] = useState(false);
  return (
    <div className={cn("tr-think", className)}>
      <button aria-expanded={open} className="tr-think-head" onClick={() => setOpen((v) => !v)} type="button">
        <Icon className={cn("size-3 tr-chev", open && "tr-chev--open")} name="chevron-right" />
        {redacted ? "thinking · redacted" : "thinking"}
      </button>
      {open && <div className="tr-think-body">{redacted ? "(redacted by provider)" : text}</div>}
    </div>
  );
}
