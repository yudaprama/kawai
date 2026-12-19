//! Video renderer: the Generator agent's flat `media_video` envelope — the
//! encoded MP4 inline (controls + Library open), the timeline facts (shot
//! count, duration, fps, resolution, size) and the note. A foreign payload is
//! refused (null), never half-rendered.

import { type ReactNode } from "react";

import { useFilePreview } from "@/lib/preview-file";
import { emitOpenPreview } from "@/lib/preview-bridge";

import { fmtNum, isRecord, num, parse, str, TextCard } from "./shared";

/** The finished clip, playable inline like the speech lane's audio. */
export function VideoPlayer({ fileId, name }: { fileId: string; name: string }) {
  const { data, isLoading, error } = useFilePreview({ id: fileId, name });
  if (isLoading) {
    return <p className="text-muted-foreground font-mono text-[0.6875rem]">Loading clip…</p>;
  }
  if (error != null || !data?.dataUrl) return null;
  return (
    <video
      aria-label={name}
      className="border-border/60 w-full rounded-lg border"
      controls
      preload="metadata"
      src={data.dataUrl}
    >
      <track kind="captions" />
    </video>
  );
}

/** `media_video` → {kind:"media_video", lane:"video", fileId, fileName,
 *  totalSeconds, fps, width, height, sizeBytes, shots, motionShots, issues,
 *  elapsedMs, note}. */
export function renderMediaVideo(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "media_video") return null;
  const fileId = str(d.fileId);
  if (!fileId) return null;
  const fileName = str(d.fileName) ?? fileId;
  const total = num(d.totalSeconds);
  const fps = num(d.fps);
  const width = num(d.width);
  const height = num(d.height);
  const size = num(d.sizeBytes);
  const shots = num(d.shots);
  const motionShots = num(d.motionShots);
  const elapsed = num(d.elapsedMs);
  const note = str(d.note);
  const issues = Array.isArray(d.issues)
    ? d.issues.filter((issue): issue is string => typeof issue === "string" && issue.length > 0)
    : [];

  const meta: string[] = [];
  if (total != null) meta.push(`${fmtNum(total)}s`);
  if (fps != null) meta.push(`${fmtNum(fps)} fps`);
  if (width != null && height != null) meta.push(`${fmtNum(width)}×${fmtNum(height)}`);
  if (size != null) meta.push(`${fmtNum(Math.round(size / 1024))} KB`);
  if (motionShots != null && motionShots > 0) meta.push(`${fmtNum(motionShots)} gerak`);
  if (elapsed != null) meta.push(`${fmtNum(elapsed)} ms`);

  return (
    <TextCard>
      <div className="text-foreground flex items-baseline justify-between gap-2 text-sm">
        <span className="font-medium">{fileName}</span>
        <span className="text-muted-foreground font-mono text-[0.6875rem]">
          {shots != null ? `${fmtNum(shots)} shot · ` : ""}
          {meta.join(" · ")}
        </span>
      </div>
      <div className="mt-2">
        <VideoPlayer fileId={fileId} name={fileName} />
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
      {issues.length > 0 && (
        <ul className="text-muted-foreground mt-2 space-y-1 text-xs">
          {issues.map((issue) => (
            <li className="break-words font-mono" key={issue}>
              {issue}
            </li>
          ))}
        </ul>
      )}
      {note != null && <p className="text-muted-foreground text-xs leading-snug">{note}</p>}
    </TextCard>
  );
}
