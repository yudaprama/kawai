//! Cutout renderer: the Generator agent's flat `media_cutout` envelope — the
//! transparent PNG inline over a checkerboard matte (so the cut reads as a
//! cut), the geometry/subject facts (dimensions preserved from the source,
//! size, subject share at the half-alpha cut, elapsed) and the note. A foreign
//! payload is refused (null), never half-rendered.

import { type ReactNode } from "react";

import { useFilePreview } from "@/lib/preview-file";
import { emitOpenPreview } from "@/lib/preview-bridge";

import { fmtNum, isRecord, num, parse, str, TextCard } from "./shared";

/** Stored PNG → inline preview; the bytes are fetched once per session. The
 * checkerboard is the transparency the envelope is about. Shared with the
 * enhance renderer, whose output is read the same way. */
export function InlineImage({ fileId, name }: { fileId: string; name: string }) {
  const { data, isLoading, error } = useFilePreview({ id: fileId, name });
  if (isLoading) {
    return <p className="text-muted-foreground font-mono text-[0.6875rem]">Loading image…</p>;
  }
  if (error != null || !data?.dataUrl) return null;
  return (
    <div
      className="w-full overflow-hidden rounded-lg"
      style={{
        backgroundImage:
          "repeating-conic-gradient(hsl(0 0% 50% / 0.25) 0% 25%, transparent 0% 50%)",
        backgroundSize: "16px 16px",
      }}
    >
      <img alt={name} className="w-full" src={data.dataUrl} />
    </div>
  );
}

/** `media_cutout` → {kind:"media_cutout", lane:"vision", engine:"mnn",
 *  fileId, fileName, sizeBytes, width, height, foregroundFrac, elapsedMs,
 *  note}. */
export function renderMediaCutout(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "media_cutout") return null;
  const fileId = str(d.fileId);
  if (!fileId) return null;
  const fileName = str(d.fileName) ?? fileId;
  const width = num(d.width);
  const height = num(d.height);
  const size = num(d.sizeBytes);
  const foregroundFrac = num(d.foregroundFrac);
  const elapsed = num(d.elapsedMs);
  const note = str(d.note);

  const meta: string[] = [];
  if (width != null && height != null) meta.push(`${fmtNum(width)}×${fmtNum(height)}`);
  if (size != null) meta.push(`${fmtNum(Math.round(size / 1024))} KB`);
  if (foregroundFrac != null) meta.push(`${Math.round(foregroundFrac * 100)}% subjek`);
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
