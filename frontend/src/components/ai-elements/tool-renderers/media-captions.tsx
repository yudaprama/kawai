//! Captions renderer: the Generator agent's flat `media_captions` envelope —
//! the transcript with its segments (proportional timings), the SRT/VTT
//! documents opening from the Library, and the run facts. A foreign payload is
//! refused (null), never half-rendered.

import { type ReactNode } from "react";

import { emitOpenPreview } from "@/lib/preview-bridge";

import { fmtNum, isRecord, num, parse, str, TextCard } from "./shared";

/** One transcript segment with its estimated span. */
function Segment({ start, end, text }: { start: number; end: number; text: string }) {
  return (
    <div className="border-border/60 flex gap-2 border-b py-1 last:border-b-0">
      <span className="text-muted-foreground shrink-0 font-mono text-[0.6875rem]">
        {fmtNum(start)}s–{fmtNum(end)}s
      </span>
      <span className="text-foreground text-xs leading-snug">{text}</span>
    </div>
  );
}

/** `media_captions` → {kind:"media_captions", engine:"litert-omni", text,
 *  segments:[{start,end,text}], durationSecs, language, srtFileId, vttFileId,
 *  timingsEstimated, elapsedMs, note}. */
export function renderMediaCaptions(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "media_captions") return null;
  const text = str(d.text);
  if (text == null) return null;
  const duration = num(d.durationSecs);
  const elapsed = num(d.elapsedMs);
  const language = str(d.language);
  const srtFileId = str(d.srtFileId);
  const vttFileId = str(d.vttFileId);
  const estimated = d.timingsEstimated === true;
  const note = str(d.note);
  const segments = Array.isArray(d.segments) ? d.segments : [];
  const spans = segments
    .map((segment) =>
      isRecord(segment)
        ? { start: num(segment.start), end: num(segment.end), text: str(segment.text) }
        : null,
    )
    .filter((segment): segment is { start: number; end: number; text: string } =>
      Boolean(segment && segment.start != null && segment.end != null && segment.text != null),
    );

  const meta: string[] = [];
  if (duration != null) meta.push(`${fmtNum(duration)}s`);
  if (spans.length > 0) meta.push(`${spans.length} segmen`);
  if (language != null) meta.push(language);
  if (estimated) meta.push("taksiran waktu");
  if (elapsed != null) meta.push(`${fmtNum(elapsed)} ms`);

  return (
    <TextCard>
      <div className="text-foreground flex items-baseline justify-between gap-2 text-sm">
        <span className="font-medium">Transkrip</span>
        <span className="text-muted-foreground font-mono text-[0.6875rem]">
          {meta.join(" · ")}
        </span>
      </div>
      <p className="text-foreground mt-2 text-xs leading-relaxed whitespace-pre-wrap">{text}</p>
      {spans.length > 0 && (
        <div className="mt-2 max-h-48 overflow-y-auto pr-1">
          {spans.map((segment, index) => (
            <Segment key={index} start={segment.start} end={segment.end} text={segment.text} />
          ))}
        </div>
      )}
      {(srtFileId != null || vttFileId != null) && (
        <div className="mt-2 flex flex-col gap-2">
          {srtFileId != null && (
            <button
              className="bg-card hover:bg-accent/40 flex w-full items-center gap-3 rounded-lg border px-3 py-2 text-left"
              onClick={() => emitOpenPreview(srtFileId, "subtitles.srt")}
              title="Open the SRT document"
              type="button"
            >
              <div className="min-w-0 flex-1">
                <div className="text-muted-foreground truncate text-xs">
                  Subtitel SRT di Library
                </div>
                <div
                  className="text-muted-foreground truncate font-mono text-[0.6875rem]"
                  title={srtFileId}
                >
                  {srtFileId}
                </div>
              </div>
            </button>
          )}
          {vttFileId != null && (
            <button
              className="bg-card hover:bg-accent/40 flex w-full items-center gap-3 rounded-lg border px-3 py-2 text-left"
              onClick={() => emitOpenPreview(vttFileId, "subtitles.vtt")}
              title="Open the WebVTT document"
              type="button"
            >
              <div className="min-w-0 flex-1">
                <div className="text-muted-foreground truncate text-xs">
                  Subtitel WebVTT di Library
                </div>
                <div
                  className="text-muted-foreground truncate font-mono text-[0.6875rem]"
                  title={vttFileId}
                >
                  {vttFileId}
                </div>
              </div>
            </button>
          )}
        </div>
      )}
      {note != null && <p className="text-muted-foreground text-xs leading-snug">{note}</p>}
    </TextCard>
  );
}
