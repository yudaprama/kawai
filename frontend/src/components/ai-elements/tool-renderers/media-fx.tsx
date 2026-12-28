//! Chroma-key and denoise renderers: the Generator agent's flat
//! `media_chroma` / `media_denoise` envelopes. Both reuse the concat-effects
//! definitions that the Timeline effects panel offers; the transparent PNG
//! reads over a checkerboard, the cleaned WAV inline. A foreign payload is
//! refused (null), never half-rendered.

import { type ReactNode } from "react";

import { emitOpenPreview } from "@/lib/preview-bridge";

import { InlineImage } from "./media-cutout";
import { InlineAudio } from "./media-edit";
import { fmtNum, isRecord, num, parse, str, TextCard } from "./shared";

/** `media_chroma` → {kind:"media_chroma", lane:"chroma", engine:"concat-effects",
 *  fileId, fileName, sizeBytes, width, height, foregroundFrac, keyRgb,
 *  elapsedMs, note}. */
export function renderMediaChroma(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "media_chroma") return null;
  const fileId = str(d.fileId);
  if (!fileId) return null;
  const fileName = str(d.fileName) ?? fileId;
  const width = num(d.width);
  const height = num(d.height);
  const size = num(d.sizeBytes);
  const foreground = num(d.foregroundFrac);
  const elapsed = num(d.elapsedMs);
  const keyRgb = Array.isArray(d.keyRgb) ? d.keyRgb.map(num) : [];

  const meta: string[] = [];
  if (width != null && height != null) meta.push(`${fmtNum(width)}×${fmtNum(height)}`);
  if (size != null) meta.push(`${fmtNum(Math.round(size / 1024))} KB`);
  if (foreground != null) meta.push(`${Math.round(foreground * 100)}% subjek`);
  if (keyRgb.length === 3 && keyRgb.every((c) => c != null)) {
    meta.push(`key rgb(${keyRgb.join(",")})`);
  }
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
      {str(d.note) != null && (
        <p className="text-muted-foreground text-xs leading-snug">{str(d.note)}</p>
      )}
    </TextCard>
  );
}

/** `media_denoise` → {kind:"media_denoise", lane:"audio", engine:"concat-effects",
 *  fileId, fileName, sizeBytes, durationSecs, filter, elapsedMs, note}. */
export function renderMediaDenoise(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "media_denoise") return null;
  const fileId = str(d.fileId);
  if (!fileId) return null;
  const fileName = str(d.fileName) ?? fileId;
  const duration = num(d.durationSecs);
  const size = num(d.sizeBytes);
  const elapsed = num(d.elapsedMs);
  const filter = str(d.filter);

  const meta: string[] = [];
  if (duration != null) meta.push(`${fmtNum(duration)}s`);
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
        <InlineAudio fileId={fileId} name={fileName} />
      </div>
      {filter != null && (
        <p className="text-muted-foreground truncate font-mono text-[0.6875rem]" title={filter}>
          {filter}
        </p>
      )}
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
      {str(d.note) != null && (
        <p className="text-muted-foreground text-xs leading-snug">{str(d.note)}</p>
      )}
    </TextCard>
  );
}
