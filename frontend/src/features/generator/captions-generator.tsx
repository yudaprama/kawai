//! The video lane's local captions section: the `media_caption` streaming op
//! as a form. A Library audio/video file is transcribed on-device by the
//! LiteRT-LM Omni engine (qwen3-asr) — the UI shows the 915 MB model download
//! progress, the live partials per confirmed window, and the final transcript
//! card (SRT/VTT land in the Library). The section hides itself on every
//! non-desktop host (the backend refuses those too), and the run itself is
//! cancellable — the engine stops at the next window boundary.

import { useState } from "react";

import { renderMediaCaptions } from "@/components/ai-elements/tool-renderers/media-captions";
import { Icon } from "@/components/shared/icon";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { useI18n } from "@/hooks/use-i18n";
import { call, errText } from "@/lib/api";
import { platform } from "@/platform";
import { useKnowledgeFiles } from "@/features/knowledge/hooks/use-knowledge-files";
import { streamOperation, type StreamControl } from "@/lib/stream";

/** One `media_caption` stream event (the Rust `MediaCaptionEvent`). */
type MediaCaptionEvent =
  | { type: "started"; fileName: string }
  | { type: "model_download"; received: number; total: number }
  | { type: "progress"; confirmed: string; unconfirmed: string }
  | { type: "finished"; captions: CaptionsEnvelope }
  | { type: "error"; message: string };

/** The `media_caption` op's outcome (the Rust `CaptionsEnvelope`). */
interface CaptionsEnvelope {
  text: string;
  segments: Array<{ start: number; end: number; text: string }>;
  durationSecs: number;
  language: string | null;
  srtFileId: string | null;
  vttFileId: string | null;
  timingsEstimated: boolean;
  elapsedMs: number;
  note: string | null;
}

/** Model gates answered by one RPC (`ModelStatus`). */
interface CaptionModelStatus {
  supported: boolean;
  installed: boolean;
}

/**
 * The captions form. Rendered beside the edit section in the video lane's
 * form column.
 */
export function CaptionsSection() {
  const { t } = useI18n();
  const { files } = useKnowledgeFiles(true);
  const [open, setOpen] = useState(false);
  const [fileId, setFileId] = useState("");
  const [language, setLanguage] = useState("");
  const [vtt, setVtt] = useState(false);
  const [busy, setBusy] = useState(false);
  const [phase, setPhase] = useState<"idle" | "model" | "transcribing">("idle");
  const [modelPct, setModelPct] = useState<number | null>(null);
  const [partial, setPartial] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<CaptionsEnvelope | null>(null);
  const [status, setStatus] = useState<CaptionModelStatus | null>(null);
  const [control, setControl] = useState<StreamControl | null>(null);
  /** The op is missing entirely — a build without the captions feature (dev
   * set does not carry it): hide the section instead of dead-ending. */
  const [absent, setAbsent] = useState(false);

  if (platform.target !== "desktop" || absent) return null;

  const mediaFiles = files.filter((f) => {
    const ext = f.ext.toLowerCase();
    return (
      ["wav", "m4a", "mp3", "aac", "ogg", "oga", "flac"].includes(ext) || ["mp4", "webm", "mov", "m4v"].includes(ext)
    );
  });

  const checkModel = async () => {
    if (status != null || absent) return;
    try {
      setStatus(await call<CaptionModelStatus>("media_caption_model_status", {}));
    } catch {
      // No such op = this build does not compile the captions feature (the
      // dev feature set omits it) — the section has nothing to do here.
      setAbsent(true);
    }
  };

  const stop = () => {
    control?.cancel();
    setBusy(false);
    setPhase("idle");
    setPartial(null);
    setModelPct(null);
  };

  const run = () => {
    if (!fileId) return;
    setBusy(true);
    setError(null);
    setResult(null);
    setPartial(null);
    setModelPct(null);
    const ops = streamOperation<MediaCaptionEvent>(
      "media_caption",
      {
        request: {
          fileId,
          language: language.trim() || undefined,
          name: undefined,
          srt: true,
          vtt: vtt || undefined,
        },
      },
      {
        onEvent: (event) => {
          if (event.type === "model_download") {
            setPhase("model");
            setModelPct(event.total > 0 ? (event.received / event.total) * 100 : null);
          } else if (event.type === "progress") {
            setPhase("transcribing");
            setPartial(event.confirmed || event.unconfirmed || null);
          } else if (event.type === "finished") {
            setResult(event.captions);
          } else if (event.type === "error") {
            setError(event.message);
          }
        },
        onDone: () => {
          setBusy(false);
          setPhase("idle");
          setPartial(null);
          setModelPct(null);
        },
        onError: (failure) => {
          setError(errText(failure));
          setBusy(false);
          setPhase("idle");
          setPartial(null);
          setModelPct(null);
        },
      },
    );
    setControl(ops);
  };

  return (
    <Collapsible
      onOpenChange={(next) => {
        setOpen(next);
        if (next) void checkModel();
      }}
      open={open}
    >
      <CollapsibleTrigger asChild>
        <button
          className="flex w-full items-center justify-between rounded-[8px] border px-3 py-2 text-left text-[0.8125rem] font-medium"
          type="button"
        >
          <span className="flex items-center gap-2">
            <Icon name="captions" className="size-4" />
            {t("captionsGenerator.title")}
            {status?.installed === false && (
              <span className="text-muted-foreground text-[0.625rem] font-normal">
                {t("captionsGenerator.modelBadge")}
              </span>
            )}
          </span>
          <Icon name={open ? "chevron-up" : "chevron-down"} className="size-4 opacity-60" />
        </button>
      </CollapsibleTrigger>
      <CollapsibleContent className="flex flex-col gap-3 pt-3">
        <p className="text-muted-foreground text-xs leading-snug">{t("captionsGenerator.hint")}</p>

        <div className="flex flex-col gap-1.5">
          <Label className="text-muted-foreground text-[0.8125rem] font-medium">
            {t("captionsGenerator.pickFile")}
          </Label>
          <select
            className="bg-background h-8 rounded-[8px] border px-2 text-[0.8125rem]"
            onChange={(event) => setFileId(event.target.value)}
            value={fileId}
          >
            <option value="">{t("captionsGenerator.none")}</option>
            {mediaFiles.map((file) => (
              <option key={file.id} value={file.id}>
                {file.originalName}
              </option>
            ))}
          </select>
        </div>

        <div className="flex items-center gap-2">
          <div className="flex flex-1 flex-col gap-1.5">
            <Label className="text-muted-foreground text-[0.8125rem] font-medium">
              {t("captionsGenerator.language")}
            </Label>
            <Input
              className="h-8 text-[0.8125rem]"
              onChange={(event) => setLanguage(event.target.value)}
              placeholder="id"
              value={language}
            />
          </div>
          <label className="mt-5 flex items-center gap-1.5 text-[0.8125rem]">
            <input checked={vtt} onChange={(event) => setVtt(event.target.checked)} type="checkbox" />
            WebVTT
          </label>
        </div>

        {status?.installed === false && (
          <p className="text-warning text-xs leading-snug">{t("captionsGenerator.modelMissing")}</p>
        )}

        <div className="flex items-center gap-2">
          <Button className="flex-1" disabled={busy || !fileId} onClick={run} size="sm" type="button">
            {t("captionsGenerator.run")}
          </Button>
          {busy && (
            <Button onClick={stop} size="sm" type="button" variant="outline">
              {t("captionsGenerator.stop")}
            </Button>
          )}
        </div>

        {busy && phase === "model" && (
          <div className="text-muted-foreground text-xs">
            {t("captionsGenerator.downloading")}
            {modelPct != null ? ` ${Math.floor(modelPct)}%` : ""}
          </div>
        )}
        {busy && partial != null && (
          <div className="bg-muted/40 max-h-32 overflow-y-auto rounded-lg p-2">
            <p className="text-foreground text-xs leading-snug">{partial}</p>
            <p className="text-muted-foreground mt-1 font-mono text-[0.625rem]">{t("captionsGenerator.partial")}</p>
          </div>
        )}
        {error != null && <p className="text-destructive text-xs leading-snug">{error}</p>}
        {result != null && renderMediaCaptions({ kind: "media_captions", engine: "litert-omni", ...result })}
      </CollapsibleContent>
    </Collapsible>
  );
}
