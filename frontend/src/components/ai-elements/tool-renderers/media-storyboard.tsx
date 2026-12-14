//! Storyboard renderer: the Generator agent's flat `media_storyboard`
//! envelope — one card per landed shot (posed still, narration text, inline
//! narration audio, screen time, a moving shot's resolved range), the Library
//! index document, and the `issues` list naming skipped shots. A foreign
//! payload is refused (null), never half-rendered.

import { type ReactNode } from "react";

import { useFilePreview } from "@/lib/preview-file";
import { emitOpenPreview } from "@/lib/preview-bridge";

import { Footnote, fmtNum, isRecord, num, parse, str, TextCard } from "./shared";

interface Shot {
  name: string;
  narration: string;
  truncated: boolean;
  seconds: number;
  posedAt: number | null;
  imageFileId: string;
  imageFileName: string;
  audioFileId: string;
  audioFileName: string;
  /** The resolved movement, already worded (see `motionLabel`). */
  motion: string | null;
}

/** The backend's `storyboard::motion_label`, in the card's own units: the
 *  manifest carries seconds for a pose, degrees for an orbit, and zoom
 *  factors for kenburns. */
function motionLabel(row: unknown): string | null {
  if (!isRecord(row)) return null;
  const kind = str(row.kind);
  const from = num(row.from);
  const to = num(row.to);
  if (!kind || from == null || to == null) return null;
  if (kind === "orbit") return `orbit ${Math.round(from)}°→${Math.round(to)}°`;
  if (kind === "kenburns") return `kenburns ${from.toFixed(2)}×→${to.toFixed(2)}×`;
  return `pose ${from.toFixed(2)}–${to.toFixed(2)}s`;
}

function toShot(row: unknown): Shot | null {
  if (!isRecord(row)) return null;
  const imageFileId = str(row.imageFileId);
  const audioFileId = str(row.audioFileId);
  if (!imageFileId || !audioFileId) return null;
  return {
    name: str(row.name) ?? "shot",
    narration: str(row.narration) ?? "",
    truncated: row.truncated === true,
    seconds: num(row.seconds) ?? 0,
    posedAt: num(row.posedAt),
    imageFileId,
    imageFileName: str(row.imageFileName) ?? imageFileId,
    audioFileId,
    audioFileName: str(row.audioFileName) ?? audioFileId,
    motion: motionLabel(row.motion),
  };
}

/** The shot's still, fetched once per session like the audio bytes. */
function ShotImage({ fileId, name, alt }: { fileId: string; name: string; alt: string }) {
  const { data, isLoading, error } = useFilePreview({ id: fileId, name });
  if (isLoading) {
    return <p className="text-muted-foreground font-mono text-[0.6875rem]">Loading frame…</p>;
  }
  if (error != null || !data?.dataUrl) return null;
  return (
    // eslint-disable-next-line @next/next/no-img-element -- local data URL from the office store
    <img
      alt={alt}
      className="w-full rounded-lg border"
      onClick={() => emitOpenPreview(fileId, name)}
      role="button"
      src={data.dataUrl}
      title={name}
    />
  );
}

/** The narration clip, inline like the speech lane's card. */
function ShotAudio({ fileId, name }: { fileId: string; name: string }) {
  const { data, isLoading, error } = useFilePreview({ id: fileId, name });
  if (isLoading || error != null || !data?.dataUrl) return null;
  return (
    <audio aria-label={name} className="w-full" controls preload="metadata" src={data.dataUrl}>
      <track kind="captions" />
    </audio>
  );
}

/** `media_storyboard` → {kind:"media_storyboard", lane:"story", fileId,
 *  fileName, shots:[{name, narration, truncated, seconds, posedAt,
 *  imageFileId, imageFileName, audioFileId, audioFileName, motion?}],
 *  totalSeconds, issues, ok, elapsedMs, note}. */
export function renderMediaStoryboard(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "media_storyboard") return null;
  const fileId = str(d.fileId);
  if (!fileId) return null;
  const fileName = str(d.fileName) ?? fileId;
  const total = num(d.totalSeconds);
  const elapsed = num(d.elapsedMs);
  const note = str(d.note);
  const shots = Array.isArray(d.shots)
    ? d.shots.flatMap((row): Shot[] => {
        const shot = toShot(row);
        return shot ? [shot] : [];
      })
    : [];
  const issues = Array.isArray(d.issues)
    ? d.issues.filter((issue): issue is string => typeof issue === "string" && issue.length > 0)
    : [];

  return (
    <TextCard>
      <div className="text-foreground flex items-baseline justify-between gap-2 text-sm">
        <span className="font-medium">{fileName}</span>
        <span className="text-muted-foreground font-mono text-[0.6875rem]">
          {shots.length} shot · {total != null ? `${fmtNum(total)}s` : "—"}
          {elapsed != null ? ` · ${fmtNum(elapsed)} ms` : ""}
        </span>
      </div>
      {shots.map((shot, index) => (
        <div className="border-border/60 mt-2 space-y-1.5 rounded-lg border p-2" key={`${shot.name}-${index}`}>
          <div className="text-muted-foreground flex items-center justify-between font-mono text-[0.6875rem]">
            <span>
              {index + 1}. {shot.name}
              {shot.motion
                ? ` · ${shot.motion}`
                : shot.posedAt != null
                  ? ` · pose ${fmtNum(shot.posedAt)}s`
                  : ""}
            </span>
            <span>{fmtNum(shot.seconds)}s</span>
          </div>
          <ShotImage alt={shot.narration || shot.name} fileId={shot.imageFileId} name={shot.imageFileName} />
          <p className="text-foreground text-xs leading-snug">
            “{shot.narration}”
            {shot.truncated && (
              <span className="text-muted-foreground font-mono"> (dipotong)</span>
            )}
          </p>
          <ShotAudio fileId={shot.audioFileId} name={shot.audioFileName} />
        </div>
      ))}
      <button
        className="bg-card hover:bg-accent/40 mt-2 flex w-full items-center gap-3 rounded-lg border px-3 py-2 text-left"
        onClick={() => emitOpenPreview(fileId, fileName)}
        title={`Open ${fileName}`}
        type="button"
      >
        <div className="min-w-0 flex-1">
          <div className="text-muted-foreground truncate text-xs">Rangkuman storyboard</div>
          <div className="text-muted-foreground truncate font-mono text-[0.6875rem]" title={fileId}>
            {fileId}
          </div>
        </div>
      </button>
      {issues.length > 0 && (
        <ul className="text-muted-foreground space-y-1 text-xs">
          {issues.map((issue) => (
            <li className="break-words font-mono" key={issue}>
              {issue}
            </li>
          ))}
        </ul>
      )}
      {note && <Footnote>{note}</Footnote>}
    </TextCard>
  );
}
