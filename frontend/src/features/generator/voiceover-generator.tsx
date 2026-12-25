//! The video lane's local voiceover section: the `media_voiceover` streaming
//! op as a recorder form. `cpal` captures the selected microphone on the
//! desktop host, encodes a mono 16-bit WAV and lands it in the office Library
//! (playable inline and reusable as a narration clip in the timeline or
//! storyboard). Stopping early keeps the samples captured so far; the section
//! hides itself on non-desktop hosts and builds without the `voiceover` feature.

import { useEffect, useRef, useState } from "react";

import { Icon } from "@/components/shared/icon";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger } from "@/components/ui/select";
import { Spinner } from "@/components/ui/spinner";
import { useI18n } from "@/hooks/use-i18n";
import { call, errText } from "@/lib/api";
import { useFilePreview } from "@/lib/preview-file";
import { emitOpenPreview } from "@/lib/preview-bridge";
import { streamOperation, type StreamControl } from "@/lib/stream";
import { platform } from "@/platform";
import { useKnowledgeFiles } from "@/features/knowledge/hooks/use-knowledge-files";

/** One `media_voiceover_status` answer (Rust `VoiceoverStatus`). */
interface VoiceoverStatus {
  supported: boolean;
  hasInputDevice: boolean;
  devices: string[];
}

/** One `media_voiceover` stream event (Rust `VoiceoverEvent`). */
type VoiceoverEvent =
  | { type: "started"; device: string; sampleRate: number; channels: number; seconds: number }
  | { type: "progress"; elapsed: number; seconds: number }
  | { type: "finished"; result: VoiceoverOutcome; fileId: string; fileName: string }
  | { type: "error"; message: string };

/** The finished recording's flat envelope (Rust `VoiceoverOutcome`). */
interface VoiceoverOutcome {
  fileId: string;
  fileName: string;
  durationSeconds: number;
  sampleRate: number;
  channels: number;
  sizeBytes: number;
  device: string;
  note: string;
}

function RecordedAudio({ outcome }: { outcome: VoiceoverOutcome }) {
  const { t } = useI18n();
  const { data, error } = useFilePreview({ id: outcome.fileId, name: outcome.fileName });
  return (
    <div className="flex flex-col gap-2 rounded-[8px] border p-2">
      <div className="flex items-center justify-between gap-2">
        <span className="truncate text-xs font-medium">{outcome.fileName}</span>
        <button
          className="text-muted-foreground hover:text-foreground text-[0.6875rem] underline"
          onClick={() => emitOpenPreview(outcome.fileId, outcome.fileName)}
          type="button"
        >
          {t("voiceoverGenerator.openFile")}
        </button>
      </div>
      {data?.dataUrl && (
        <audio aria-label={outcome.fileName} className="w-full" controls preload="metadata" src={data.dataUrl}>
          <track kind="captions" />
        </audio>
      )}
      {error && <p className="text-muted-foreground text-xs">{errText(error)}</p>}
      <p className="text-muted-foreground font-mono text-[0.625rem]">
        {outcome.durationSeconds.toFixed(1)}s · {(outcome.sampleRate / 1000).toFixed(1)} kHz ·{" "}
        {(outcome.sizeBytes / 1024).toFixed(0)} KB · {outcome.device}
      </p>
      {outcome.note && <p className="text-muted-foreground text-xs">{outcome.note}</p>}
    </div>
  );
}

/** The voiceover recorder. Hidden on non-desktop hosts. */
export function VoiceoverSection() {
  if (platform.target !== "desktop") return null;
  return <VoiceoverEditor />;
}

function VoiceoverEditor() {
  const { t } = useI18n();
  const { refresh } = useKnowledgeFiles(true);
  const [open, setOpen] = useState(false);
  const [status, setStatus] = useState<VoiceoverStatus | null>(null);
  const [absent, setAbsent] = useState(false);
  const [name, setName] = useState("");
  const [device, setDevice] = useState("");
  const [seconds, setSeconds] = useState(10);
  const [recording, setRecording] = useState(false);
  const [elapsed, setElapsed] = useState(0);
  const [result, setResult] = useState<VoiceoverOutcome | null>(null);
  const [error, setError] = useState<string | null>(null);
  const controlRef = useRef<StreamControl | null>(null);

  useEffect(() => {
    if (!open || status != null || absent) return;
    void call<VoiceoverStatus>("media_voiceover_status", {})
      .then(setStatus)
      .catch(() => setAbsent(true));
  }, [open, status, absent]);

  if (platform.target !== "desktop" || absent) return null;

  const start = () => {
    setRecording(true);
    setError(null);
    setResult(null);
    setElapsed(0);
    controlRef.current = streamOperation<VoiceoverEvent>(
      "media_voiceover",
      {
        request: {
          name: name.trim() || undefined,
          seconds,
          device: device || undefined,
        },
      },
      {
        onEvent: (event) => {
          if (event.type === "progress") setElapsed(event.elapsed);
          else if (event.type === "finished") {
            setResult(event.result);
            void refresh();
          } else if (event.type === "error") setError(event.message);
        },
        onDone: () => {
          setRecording(false);
          controlRef.current = null;
        },
        onError: (failure) => {
          setError(errText(failure));
          setRecording(false);
          controlRef.current = null;
        },
      },
    );
  };

  const stop = () => {
    controlRef.current?.cancel();
    controlRef.current = null;
    setRecording(false);
    setElapsed(0);
    setError(t("voiceoverGenerator.savedOnStop"));
    // The capture thread commits the WAV just after cancellation; refresh once
    // it has had time to import into the Library.
    setTimeout(() => void refresh(), 600);
  };

  return (
    <Collapsible onOpenChange={setOpen} open={open}>
      <CollapsibleTrigger asChild>
        <button
          className="flex w-full items-center justify-between rounded-[8px] border px-3 py-2 text-left text-[0.8125rem] font-medium"
          type="button"
        >
          <span className="flex items-center gap-2">
            <Icon name="mic" className="size-4" />
            {t("voiceoverGenerator.title")}
          </span>
          <Icon name={open ? "chevron-up" : "chevron-down"} className="size-4 opacity-60" />
        </button>
      </CollapsibleTrigger>
      <CollapsibleContent className="flex flex-col gap-3 pt-3">
        <p className="text-muted-foreground text-xs">{t("voiceoverGenerator.hint")}</p>
        {status && !status.supported && (
          <p className="text-muted-foreground text-xs">{t("voiceoverGenerator.unsupported")}</p>
        )}
        {status?.supported && !status.hasInputDevice && (
          <p className="text-muted-foreground text-xs">{t("voiceoverGenerator.noDevice")}</p>
        )}
        {status?.supported && (
          <>
            <div className="flex flex-col gap-1.5">
              <Label className="text-muted-foreground text-[0.8125rem] font-medium">
                {t("voiceoverGenerator.name")}
              </Label>
              <Input
                className="h-8 rounded-[8px] text-xs"
                disabled={recording}
                onChange={(e) => setName(e.target.value)}
                placeholder={t("voiceoverGenerator.namePlaceholder")}
                value={name}
              />
            </div>
            {status.devices.length > 0 && (
              <div className="flex flex-col gap-1.5">
                <Label className="text-muted-foreground text-[0.8125rem] font-medium">
                  {t("voiceoverGenerator.device")}
                </Label>
                <Select
                  disabled={recording}
                  onValueChange={(v) => setDevice(v === "__default" ? "" : v)}
                  value={device || "__default"}
                >
                  <SelectTrigger className="h-8 rounded-[8px] text-xs">
                    <span className="truncate">
                      {status.devices.find((d) => d === device) ?? t("voiceoverGenerator.defaultDevice")}
                    </span>
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value="__default">{t("voiceoverGenerator.defaultDevice")}</SelectItem>
                    {status.devices.map((item) => (
                      <SelectItem key={item} value={item}>
                        {item}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>
            )}
            <div className="flex flex-col gap-0.5">
              <div className="flex items-center justify-between gap-2">
                <Label className="text-muted-foreground text-[0.8125rem] font-medium">
                  {t("voiceoverGenerator.duration")}
                </Label>
                <span className="font-mono text-[0.6875rem]">
                  {recording ? `${elapsed.toFixed(1)}s / ` : ""}
                  {seconds}s
                </span>
              </div>
              <input
                aria-label={t("voiceoverGenerator.duration")}
                className="h-1.5 w-full accent-primary"
                disabled={recording}
                max={60}
                min={0.5}
                onChange={(e) => setSeconds(Number(e.target.value))}
                step={0.5}
                type="range"
                value={seconds}
              />
            </div>
            {recording ? (
              <Button onClick={stop} type="button" variant="destructive">
                <Spinner className="size-4" />
                {t("voiceoverGenerator.stop")}
              </Button>
            ) : (
              <Button disabled={!status.hasInputDevice} onClick={start} type="button">
                <Icon name="mic" className="size-4" />
                {t("voiceoverGenerator.start")}
              </Button>
            )}
          </>
        )}
        {result && <RecordedAudio outcome={result} />}
        {error && <p className="text-muted-foreground text-xs">{error}</p>}
      </CollapsibleContent>
    </Collapsible>
  );
}
