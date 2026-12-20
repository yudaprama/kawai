//! Editing renderer: the Generator agent's flat `media_edit` envelope — the
//! edited MP4 inline (controls + Library open), or the mixed WAV inline when
//! the run was an `audioOnly` audition; the timeline facts (clip count, audio
//! overlays, sound layers, duration, fps, resolution, size) and the note. A
//! foreign payload is refused (null), never half-rendered.

import { type ReactNode } from "react";

import { useFilePreview } from "@/lib/preview-file";
import { emitOpenPreview } from "@/lib/preview-bridge";

import { VideoPlayer } from "./media-video";
import { fmtNum, isRecord, num, parse, str, TextCard } from "./shared";

/** Stored WAV → inline `<audio>`; the bytes are fetched once per session.
 * Shared with the isolation renderer, whose stems play the same way. */
export function InlineAudio({ fileId, name }: { fileId: string; name: string }) {
  const { data, isLoading, error } = useFilePreview({ id: fileId, name });
  if (isLoading) {
    return <p className="text-muted-foreground font-mono text-[0.6875rem]">Loading audio…</p>;
  }
  if (error != null || !data?.dataUrl) return null;
  return (
    <audio aria-label={name} className="w-full rounded-lg" controls preload="metadata" src={data.dataUrl}>
      <track kind="captions" />
    </audio>
  );
}

/** `media_edit` → {kind:"media_edit", lane:"video", engine:"media-codec",
 *  fileId, fileName, sizeBytes, width, height, fps, durationSecs, clips,
 *  audioClips, audioBuses, audioOnly, resolution, elapsedMs, note}. */
export function renderMediaEdit(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "media_edit") return null;
  const fileId = str(d.fileId);
  if (!fileId) return null;
  const fileName = str(d.fileName) ?? fileId;
  const duration = num(d.durationSecs);
  const fps = num(d.fps);
  const resolution = str(d.resolution);
  const size = num(d.sizeBytes);
  const clips = num(d.clips);
  const audioClips = num(d.audioClips);
  const audioBuses = num(d.audioBuses);
  const audioOnly = d.audioOnly === true;
  const elapsed = num(d.elapsedMs);
  const note = str(d.note);

  const meta: string[] = [];
  if (duration != null) meta.push(`${fmtNum(duration)}s`);
  if (fps != null) meta.push(`${fmtNum(fps)} fps`);
  if (resolution != null) meta.push(resolution);
  if (size != null) meta.push(`${fmtNum(Math.round(size / 1024))} KB`);
  if (elapsed != null) meta.push(`${fmtNum(elapsed)} ms`);

  const counts: string[] = [];
  if (audioOnly) counts.push("Pratinjau audio");
  if (clips != null) counts.push(`${fmtNum(clips)} klip`);
  if (audioClips != null && audioClips > 0) counts.push(`${fmtNum(audioClips)} audio`);
  if (audioBuses != null && audioBuses > 0) counts.push(`${fmtNum(audioBuses)} sound layer`);

  return (
    <TextCard>
      <div className="text-foreground flex items-baseline justify-between gap-2 text-sm">
        <span className="font-medium">{fileName}</span>
        <span className="text-muted-foreground font-mono text-[0.6875rem]">
          {counts.length > 0 ? `${counts.join(" · ")} · ` : ""}
          {meta.join(" · ")}
        </span>
      </div>
      <div className="mt-2">
        {audioOnly ? (
          <InlineAudio fileId={fileId} name={fileName} />
        ) : (
          <VideoPlayer fileId={fileId} name={fileName} />
        )}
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
