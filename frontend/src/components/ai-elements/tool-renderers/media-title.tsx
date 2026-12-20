//! Title renderer: the Generator agent's flat `media_title` envelope — the
//! painted words inline over a checkerboard matte (so the transparency the
//! lane is about reads as transparency), the geometry facts (canvas, the text
//! block's own box, overscan) and the note. A foreign payload is refused
//! (null), never half-rendered.

import { type ReactNode } from "react";

import { emitOpenPreview } from "@/lib/preview-bridge";

import { InlineImage } from "./media-cutout";
import { fmtNum, isRecord, num, parse, str, TextCard } from "./shared";

/** `media_title` → {kind:"media_title", lane:"text", engine:"concat-text",
 *  fileId, fileName, sizeBytes, width, height, overscan, blockWidth,
 *  blockHeight, elapsedMs, note}. */
export function renderMediaTitle(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "media_title") return null;
  const fileId = str(d.fileId);
  if (!fileId) return null;
  const fileName = str(d.fileName) ?? fileId;
  const width = num(d.width);
  const height = num(d.height);
  const overscan = num(d.overscan);
  const blockWidth = num(d.blockWidth);
  const blockHeight = num(d.blockHeight);
  const size = num(d.sizeBytes);
  const elapsed = num(d.elapsedMs);
  const note = str(d.note);

  const meta: string[] = [];
  if (width != null && height != null) meta.push(`${fmtNum(width)}×${fmtNum(height)}`);
  if (blockWidth != null && blockHeight != null && blockWidth > 0) {
    meta.push(`blok ${fmtNum(blockWidth)}×${fmtNum(blockHeight)}`);
  }
  if (overscan != null && overscan > 1.0) meta.push(`${fmtNum(overscan)}× overscan`);
  if (size != null) meta.push(`${fmtNum(Math.round(size / 1024))} KB`);
  if (elapsed != null) meta.push(`${fmtNum(elapsed)} ms`);

  return (
    <TextCard>
      <div className="text-foreground flex items-baseline justify-between gap-2 text-sm">
        <span className="font-medium">{fileName}</span>
        <span className="text-muted-foreground font-mono text-[0.6875rem]">
          {meta.join(" · ")}
        </span>
      </div>
      <div className="mt-2">
        <InlineImage fileId={fileId} name={fileName} />
      </div>
      <button
        className="bg-card hover:bg-accent/40 mt-2 flex w-full items-center gap-3 rounded-lg border px-3 py-2 text-left"
        onClick={() => emitOpenPreview(fileId, fileName)}
        title={`Open ${fileName}`}
        type="button"
      >
        <div className="min-w-0 flex-1">
          <div className="text-muted-foreground truncate text-xs">Buka di Library</div>
          <div className="text-muted-foreground truncate font-mono text-[0.6875rem]" title={fileId}>
            {fileId}
          </div>
        </div>
      </button>
      {note != null && <p className="text-muted-foreground text-xs leading-snug">{note}</p>}
    </TextCard>
  );
}
