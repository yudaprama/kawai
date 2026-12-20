//! Enhance renderer: the Generator agent's flat `media_enhance` envelope —
//! the restored PNG inline (over the same checkerboard matte the cutout
//! renderer uses), the geometry facts (source and output, the scale and
//! strength actually applied, the tile count) and the note. A foreign payload
//! is refused (null), never half-rendered.

import { type ReactNode } from "react";

import { emitOpenPreview } from "@/lib/preview-bridge";

import { InlineImage } from "./media-cutout";
import { fmtNum, isRecord, num, parse, str, TextCard } from "./shared";

/** `media_enhance` → {kind:"media_enhance", lane:"vision", engine:"mnn",
 *  fileId, fileName, sizeBytes, width, height, sourceWidth, sourceHeight,
 *  scale, strength, tiles, elapsedMs, note}. */
export function renderMediaEnhance(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "media_enhance") return null;
  const fileId = str(d.fileId);
  if (!fileId) return null;
  const fileName = str(d.fileName) ?? fileId;
  const width = num(d.width);
  const height = num(d.height);
  const sourceWidth = num(d.sourceWidth);
  const sourceHeight = num(d.sourceHeight);
  const scale = num(d.scale);
  const strength = num(d.strength);
  const size = num(d.sizeBytes);
  const tiles = num(d.tiles);
  const elapsed = num(d.elapsedMs);
  const note = str(d.note);

  const meta: string[] = [];
  if (sourceWidth != null && sourceHeight != null && width != null && height != null) {
    meta.push(
      `${fmtNum(sourceWidth)}×${fmtNum(sourceHeight)} → ${fmtNum(width)}×${fmtNum(height)}`,
    );
  }
  if (scale != null) meta.push(`${fmtNum(scale)}×`);
  if (strength != null) meta.push(`${Math.round(strength * 100)}%`);
  if (size != null) meta.push(`${fmtNum(Math.round(size / 1024))} KB`);
  if (tiles != null && tiles > 0) meta.push(`${fmtNum(tiles)} ubin`);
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
