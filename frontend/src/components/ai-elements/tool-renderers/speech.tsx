//! Speech renderer: the `speech_synthesize` agent tool's flat `speech_audio`
//! envelope — a WAV in the office Library plus the voice/length metadata the
//! engine used. The clip plays inline (the stored bytes come back through
//! `office_read_file`, module-cached like the file preview modal) and opening
//! the file hands the same audio to the system player. A foreign payload is
//! refused (null), never half-rendered.

import { type ReactNode } from "react";

import { FileIcon } from "@/components/shared/file-icon";
import { useFilePreview } from "@/lib/preview-file";
import { emitOpenPreview } from "@/lib/preview-bridge";

import { Footnote, fmtNum, isRecord, MetricGrid, num, parse, str, TextCard, type Metric } from "./shared";

/** Stored WAV → inline `<audio>`; the bytes are fetched once per session. */
function InlineSpeechAudio({ fileId, name }: { fileId: string; name: string }) {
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

/** `speech_synthesize` → {kind:"speech_audio", fileId, fileName, voice,
 *  language, sampleRate, durationSeconds, characters, truncated?, note?}. */
export function renderSpeechAudio(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "speech_audio") return null;
  const fileId = str(d.fileId);
  if (!fileId) return null;
  const fileName = str(d.fileName) ?? fileId;
  const duration = num(d.durationSeconds);
  const sampleRate = num(d.sampleRate);
  const characters = num(d.characters);
  const note = str(d.note);

  const metrics: Metric[] = [
    { label: "Voice", value: str(d.voice) ?? "M1" },
    { label: "Language", value: str(d.language) ?? "—" },
    { label: "Length", value: duration != null ? `${fmtNum(duration)}s` : "—" },
    { label: "Sample rate", value: sampleRate != null ? `${fmtNum(sampleRate)} Hz` : "—" },
    { label: "Characters", value: characters != null ? fmtNum(characters) : "—" },
  ];

  return (
    <TextCard>
      <MetricGrid items={metrics} />
      <InlineSpeechAudio fileId={fileId} name={fileName} />
      <button
        className="bg-card hover:bg-accent/40 flex w-full items-center gap-3 rounded-lg border px-3 py-2 text-left"
        onClick={() => emitOpenPreview(fileId, fileName)}
        title={`Open ${fileName}`}
        type="button"
      >
        <FileIcon className="size-5 shrink-0" name={fileName} />
        <div className="min-w-0 flex-1">
          <div className="text-foreground truncate text-sm" title={fileName}>
            {fileName}
          </div>
          <div className="text-muted-foreground truncate font-mono text-[0.6875rem]" title={fileId}>
            {fileId}
          </div>
        </div>
      </button>
      {note && <Footnote>{note}</Footnote>}
    </TextCard>
  );
}
