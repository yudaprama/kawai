/** The streaming call preview (omp's pending-edit card, kawai chrome): a
 *  ToolCard in the `running` state whose body is the diff derived from the
 *  call's args. Two mount points share it — the `toolPreview` event while
 *  the fence streams in, and the running write card before its result.
 *  Diff lines color the unified-diff markers; the path rides the summary.
 */
import type { ReactNode } from "react";

import { ToolCard } from "@/components/tool-card/tool-card";

import { deriveEditPreview } from "./code-edit-preview";

function PreviewLine({ text }: { text: string }) {
  const cls = text.startsWith("+")
    ? "text-success bg-success/5"
    : text.startsWith("-")
      ? "text-destructive bg-destructive/5"
      : "text-muted-foreground";
  return (
    <div className={`${cls} overflow-hidden text-ellipsis whitespace-pre`} title={text.length > 160 ? text : undefined}>
      {text.length > 0 ? text : " "}
    </div>
  );
}

/** The pending call as its diff — the streaming `toolPreview` mount point
 *  (fence still typing) and the running write card share this shape. */
export function ToolCallPreview({
  args,
  previewLabel,
  tool,
}: {
  args: string;
  previewLabel: string;
  tool: string;
}): ReactNode {
  const preview = deriveEditPreview(tool, args);
  if (preview == null) return null;
  return (
    <ToolCard argsText={args} name={tool} running showArgs={false} summary={previewLabel}>
      <div className="overflow-hidden rounded border border-border/60">
        {preview.lines.map((line) => (
          <PreviewLine key={line.id} text={line.text} />
        ))}
      </div>
      {preview.truncated && <div className="text-muted-foreground text-[10px]">…and more</div>}
    </ToolCard>
  );
}
