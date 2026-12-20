//! Isolation renderer: the Generator agent's flat `media_isolate` envelope —
//! both stems inline (vocals first, the accompaniment under it), the clip
//! facts (duration, rate, model blocks, elapsed) and the note. A foreign
//! payload is refused (null), never half-rendered.

import { type ReactNode } from "react";

import { emitOpenPreview } from "@/lib/preview-bridge";

import { InlineAudio } from "./media-edit";
import { fmtNum, isRecord, num, parse, str, TextCard } from "./shared";

/** One stem: inline player plus its Library row. */
function Stem({ fileId, name, label }: { fileId: string; name: string; label: string }) {
  return (
    <div className="mt-2 first:mt-0">
      <div className="text-muted-foreground mb-1 text-xs">{label}</div>
      <InlineAudio fileId={fileId} name={name} />
      <button
        className="bg-card hover:bg-accent/40 mt-1 flex w-full items-center gap-3 rounded-lg border px-3 py-2 text-left"
        onClick={() => emitOpenPreview(fileId, name)}
        title={`Open ${name}`}
        type="button"
      >
        <div className="min-w-0 flex-1">
          <div className="text-muted-foreground truncate font-mono text-[0.6875rem]" title={fileId}>
            {fileId}
          </div>
        </div>
      </button>
    </div>
  );
}

/** `media_isolate` → {kind:"media_isolate", lane:"vision", engine:"mnn",
 *  vocalsFileId, vocalsFileName, accompanimentFileId, accompanimentFileName,
 *  durationSecs, sampleRate, blocks, elapsedMs, note}. */
export function renderMediaIsolate(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "media_isolate") return null;
  const vocalsFileId = str(d.vocalsFileId);
  const accompanimentFileId = str(d.accompanimentFileId);
  if (!vocalsFileId || !accompanimentFileId) return null;
  const vocalsFileName = str(d.vocalsFileName) ?? vocalsFileId;
  const accompanimentFileName = str(d.accompanimentFileName) ?? accompanimentFileId;
  const duration = num(d.durationSecs);
  const rate = num(d.sampleRate);
  const blocks = num(d.blocks);
  const elapsed = num(d.elapsedMs);
  const note = str(d.note);

  const meta: string[] = [];
  if (duration != null) meta.push(`${fmtNum(duration)}s`);
  if (rate != null) meta.push(`${fmtNum(rate / 1000)} kHz`);
  if (blocks != null && blocks > 0) meta.push(`${fmtNum(blocks)} blok`);
  if (elapsed != null) meta.push(`${fmtNum(elapsed)} ms`);

  return (
    <TextCard>
      <div className="text-foreground flex items-baseline justify-between gap-2 text-sm">
        <span className="font-medium">{str(d.vocalsFileName)?.replace(/-vocals\.wav$/, "") ?? "Isolasi"}</span>
        <span className="text-muted-foreground font-mono text-[0.6875rem]">
          {meta.join(" · ")}
        </span>
      </div>
      <Stem fileId={vocalsFileId} label="Vokal" name={vocalsFileName} />
      <Stem fileId={accompanimentFileId} label="Akompanimen" name={accompanimentFileName} />
      {note != null && <p className="text-muted-foreground text-xs leading-snug">{note}</p>}
    </TextCard>
  );
}
