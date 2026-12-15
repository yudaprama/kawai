/** Slide-in transcript drawer — the visual model of oh-my-pi's AgentDrawer
 *  (`components/agents/agents.css`), re-based onto Radix Dialog (Escape,
 *  backdrop, focus trap — one dialog convention with `ui/dialog`) and
 *  kawai's tokens. The body hosts a compact TranscriptList owned by the
 *  caller; the shell owns chrome only (header, status chip, stats strip,
 *  footer slot).
 */
import { Dialog as RadixDialog } from "radix-ui";
import type { ReactNode } from "react";
import { Icon } from "@/components/shared/icon";
import { Dialog, DialogOverlay, DialogPortal } from "@/components/ui/dialog";
import { cn } from "@/lib/utils";
import "./drawer.css";

export type DrawerStatusTone = "ok" | "err" | "warn" | "run";

export interface TranscriptDrawerProps {
  open: boolean;
  onClose: () => void;
  title: string;
  /** Hidden description (Radix a11y — DialogContent warns without one). */
  description?: string;
  status?: { tone: DrawerStatusTone; label: string };
  /** Stats strip chips (the `ag-stats` row under the header). */
  stats?: ReactNode;
  /** The compact transcript (`TranscriptList`) — direct child of the body. */
  children: ReactNode;
  footer?: ReactNode;
}

const STATUS_CLASS: Record<DrawerStatusTone, string> = {
  ok: "tr-chip--ok",
  err: "tr-chip--err",
  warn: "tr-chip--warn",
  run: "",
};

export function TranscriptDrawer({
  open,
  onClose,
  title,
  description,
  status,
  stats,
  children,
  footer,
}: TranscriptDrawerProps): ReactNode {
  return (
    <Dialog onOpenChange={(o) => (!o ? onClose() : undefined)} open={open}>
      <DialogPortal>
        <DialogOverlay className="ag-drawer-backdrop" />
        <RadixDialog.Content aria-describedby={undefined} className="ag-drawer">
          <div className="ag-drawer-head">
            <div className="min-w-0">
              <RadixDialog.Title className="ag-drawer-title">{title}</RadixDialog.Title>
              {status && (
                <div className="ag-drawer-status">
                  <span className={cn("tr-chip", status.tone !== "run" && STATUS_CLASS[status.tone])}>
                    {status.tone === "run" && <span aria-hidden="true" className="ag-pulse" />}
                    {status.label}
                  </span>
                </div>
              )}
              <RadixDialog.Description className="sr-only">{description ?? title}</RadixDialog.Description>
            </div>
            <button aria-label="Close" className="ag-iconbtn" onClick={onClose} type="button">
              <Icon className="size-3.5" name="x" />
            </button>
          </div>
          {stats != null && <div className="ag-stats">{stats}</div>}
          <div className="ag-drawer-body">{children}</div>
          {footer != null && <div className="ag-drawer-foot">{footer}</div>}
        </RadixDialog.Content>
      </DialogPortal>
    </Dialog>
  );
}

/** One `ag-stat` chip for the stats strip: `<b>value</b> label`. */
export function DrawerStat({ label, value }: { label: string; value: ReactNode }): ReactNode {
  return (
    <span className="ag-stat">
      <b>{value}</b> {label}
    </span>
  );
}
