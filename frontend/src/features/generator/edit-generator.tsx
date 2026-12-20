//! The video lane's local edit section: the `media_edit` op as a form.
//!
//! Clips come from the Library (the same store the Knowledge panel lists),
//! are trimmed and joined on this device by `media-codec`, and the rendered
//! MP4 lands back in the Library. Desktop only for now: the backend's
//! `supported()` also refuses web and mobile builds, and the section is not
//! rendered where the lane cannot run.
//!
//! The form is deliberately small: an ordered clip list (still = duration,
//! video = trim range), zero or more audio overlays per clip (source range,
//! offset, speed/pitch, gain, fades), zero or more sound layers over the mix
//! (a filter chain + span + strength + fades), one output geometry, a Render
//! button and an audio-only Preview button. Anything the backend validates
//! better than the UI does (clamping trims into the real source duration,
//! checking that an audio file has sound, clamping an overlay or a bus to the
//! timeline) is left to the backend and shown verbatim on failure.

import { useState } from "react";

import { renderMediaEdit } from "@/components/ai-elements/tool-renderers/media-edit";
import { Icon } from "@/components/shared/icon";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger } from "@/components/ui/select";
import { Spinner } from "@/components/ui/spinner";
import { Switch } from "@/components/ui/switch";
import { useI18n } from "@/hooks/use-i18n";
import { call, errText, type KnowledgeFileInfo } from "@/lib/api";
import type { TranslationKey } from "@/lib/i18n";
import { platform } from "@/platform";
import { useKnowledgeFiles } from "@/features/knowledge/hooks/use-knowledge-files";

/** Extensions the backend accepts, mirrored here only to pick the form fields. */
const IMAGE_EXTS = ["png", "jpg", "jpeg", "gif", "webp", "svg"];
const VIDEO_EXTS = ["mp4", "webm", "mov", "m4v"];
const AUDIO_EXTS = ["wav", "m4a", "mp3", "aac", "ogg", "oga", "flac"];

type Kind = "image" | "video" | "audio";

/** Typed label keys (a template literal would widen to `string`). */
const KIND_LABEL: Record<Kind, TranslationKey> = {
  image: "editGenerator.image",
  video: "editGenerator.video",
  audio: "editGenerator.audio",
};

function kindOf(ext: string | undefined): Kind | null {
  const lowered = (ext ?? "").toLowerCase();
  if (IMAGE_EXTS.includes(lowered)) return "image";
  if (VIDEO_EXTS.includes(lowered)) return "video";
  if (AUDIO_EXTS.includes(lowered)) return "audio";
  return null;
}

/** One audio overlay's raw text inputs (numbers stay strings while typing). */
interface AudioDraft {
  key: string;
  fileId: string;
  trimStart: string;
  trimEnd: string;
  at: string;
  speed: string;
  preservePitch: boolean;
  volume: string;
  fadeIn: string;
  fadeOut: string;
}

function newAudio(): AudioDraft {
  return {
    key: crypto.randomUUID(),
    fileId: "",
    trimStart: "",
    trimEnd: "",
    at: "",
    speed: "",
    preservePitch: true,
    volume: "",
    fadeIn: "",
    fadeOut: "",
  };
}

/** One clip row's raw text inputs (numbers stay strings while typing). */
interface ClipDraft {
  key: string;
  fileId: string;
  seconds: string;
  trimStart: string;
  trimEnd: string;
  audios: AudioDraft[];
}

function newClip(): ClipDraft {
  return {
    key: crypto.randomUUID(),
    fileId: "",
    seconds: "",
    trimStart: "",
    trimEnd: "",
    audios: [],
  };
}

/** One sound layer's raw text inputs (numbers stay strings while typing). */
interface BusDraft {
  key: string;
  start: string;
  duration: string;
  chain: string;
  strength: string;
  fadeIn: string;
  fadeOut: string;
}

function newBus(): BusDraft {
  return {
    key: crypto.randomUUID(),
    start: "",
    duration: "",
    chain: "",
    strength: "",
    fadeIn: "",
    fadeOut: "",
  };
}

/** The `media_edit` op's outcome (the Rust `EditOutcome`). */
interface EditOutcome {
  fileId: string;
  fileName: string;
  sizeBytes: number;
  width: number;
  height: number;
  fps: number;
  durationSecs: number;
  clips: number;
  audioClips: number;
  audioBuses: number;
  audioOnly: boolean;
  resolution: string;
  elapsedMs: number;
  note: string | null;
}

/** A number from a text input, or undefined when empty/invalid. */
function numOrUndefined(text: string): number | undefined {
  const trimmed = text.trim();
  if (!trimmed) return undefined;
  const value = Number(trimmed);
  return Number.isFinite(value) ? value : undefined;
}

/**
 * The edit form. Rendered inside the video lane's form column; hides itself
 * on every non-desktop host (the backend refuses those too).
 */
export function EditSection() {
  const { t } = useI18n();
  const { files } = useKnowledgeFiles(true);
  const [open, setOpen] = useState(false);
  const [clips, setClips] = useState<ClipDraft[]>([newClip()]);
  const [buses, setBuses] = useState<BusDraft[]>([]);
  const [name, setName] = useState("");
  const [resolution, setResolution] = useState("1280x720");
  const [fps, setFps] = useState("24");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<EditOutcome | null>(null);

  if (platform.target !== "desktop") return null;

  const mediaFiles = files.filter((f) => {
    const kind = kindOf(f.ext);
    return kind === "image" || kind === "video";
  });
  const audioFiles = files.filter((f) => kindOf(f.ext) === "audio");
  const byId = new Map<string, KnowledgeFileInfo>(files.map((f) => [f.id, f]));

  const update = (key: string, patch: Partial<ClipDraft>) =>
    setClips((prev) => prev.map((clip) => (clip.key === key ? { ...clip, ...patch } : clip)));

  /** One text field by name (the input loops below pass a union key). */
  const setField = (key: string, field: keyof ClipDraft, value: string) =>
    update(key, { [field]: value } as Partial<ClipDraft>);

  const updateAudio = (clipKey: string, audioKey: string, patch: Partial<AudioDraft>) =>
    setClips((prev) =>
      prev.map((clip) =>
        clip.key === clipKey
          ? {
              ...clip,
              audios: clip.audios.map((audio) => (audio.key === audioKey ? { ...audio, ...patch } : audio)),
            }
          : clip,
      ),
    );

  const setAudioField = (clipKey: string, audioKey: string, field: keyof AudioDraft, value: string) =>
    updateAudio(clipKey, audioKey, { [field]: value } as Partial<AudioDraft>);

  const updateBus = (key: string, patch: Partial<BusDraft>) =>
    setBuses((prev) => prev.map((bus) => (bus.key === key ? { ...bus, ...patch } : bus)));

  const setBusField = (key: string, field: keyof BusDraft, value: string) =>
    updateBus(key, { [field]: value } as Partial<BusDraft>);

  const move = (index: number, delta: number) =>
    setClips((prev) => {
      const next = [...prev];
      const target = index + delta;
      if (target < 0 || target >= next.length) return prev;
      [next[index], next[target]] = [next[target], next[index]];
      return next;
    });

  const kindOfClip = (clip: ClipDraft) => kindOf(byId.get(clip.fileId)?.ext);
  const ready =
    !busy &&
    clips.length > 0 &&
    clips.every((clip) => {
      const kind = kindOfClip(clip);
      if (kind == null) return false;
      return kind !== "image" || (numOrUndefined(clip.seconds) ?? 0) > 0;
    });
  // The audition needs something to hear; the video render does not.
  const hasAudio = clips.some((clip) => clip.audios.some((audio) => audio.fileId));

  const render = async (audioOnly: boolean) => {
    setBusy(true);
    setError(null);
    try {
      const outcome = await call<EditOutcome>("media_edit", {
        request: {
          clips: clips.map((clip) => ({
            fileId: clip.fileId,
            seconds: numOrUndefined(clip.seconds),
            trimStart: numOrUndefined(clip.trimStart),
            trimEnd: numOrUndefined(clip.trimEnd),
            audios: clip.audios
              .filter((audio) => audio.fileId)
              .map((audio) => ({
                fileId: audio.fileId,
                trimStart: numOrUndefined(audio.trimStart),
                trimEnd: numOrUndefined(audio.trimEnd),
                at: numOrUndefined(audio.at),
                speed: numOrUndefined(audio.speed),
                preservePitch: audio.preservePitch,
                volume: numOrUndefined(audio.volume),
                fadeIn: numOrUndefined(audio.fadeIn),
                fadeOut: numOrUndefined(audio.fadeOut),
              })),
          })),
          buses: buses
            .filter((bus) => bus.chain.trim())
            .map((bus) => ({
              start: numOrUndefined(bus.start),
              duration: numOrUndefined(bus.duration),
              chain: bus.chain.trim(),
              strength: numOrUndefined(bus.strength),
              fadeIn: numOrUndefined(bus.fadeIn),
              fadeOut: numOrUndefined(bus.fadeOut),
            })),
          name: name.trim() || undefined,
          resolution: resolution.trim() || undefined,
          fps: numOrUndefined(fps),
          audioOnly: audioOnly || undefined,
        },
      });
      setResult(outcome);
    } catch (failure) {
      setError(errText(failure));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Collapsible onOpenChange={setOpen} open={open}>
      <CollapsibleTrigger asChild>
        <button
          className="flex w-full items-center justify-between rounded-[8px] border px-3 py-2 text-left text-[0.8125rem] font-medium"
          type="button"
        >
          <span className="flex items-center gap-2">
            <Icon name="film" className="size-4" />
            {t("editGenerator.title")}
          </span>
          <Icon name={open ? "chevron-up" : "chevron-down"} className="size-4 opacity-60" />
        </button>
      </CollapsibleTrigger>
      <CollapsibleContent className="flex flex-col gap-3 pt-3">
        <p className="text-muted-foreground text-xs">{t("editGenerator.hint")}</p>

        {/* ── ordered clip list ── */}
        <div className="flex flex-col gap-2">
          {clips.map((clip, index) => {
            const kind = kindOfClip(clip);
            return (
              <div className="flex flex-col gap-2 rounded-[8px] border p-2" key={clip.key}>
                <div className="flex items-center justify-between gap-2">
                  <span className="text-muted-foreground text-[0.6875rem] font-medium uppercase">
                    {t("editGenerator.clip", { n: index + 1 })}
                    {kind != null && ` · ${t(KIND_LABEL[kind])}`}
                  </span>
                  <div className="flex items-center gap-1">
                    <Button
                      aria-label={t("editGenerator.moveUp")}
                      disabled={index === 0}
                      onClick={() => move(index, -1)}
                      size="icon"
                      title={t("editGenerator.moveUp")}
                      type="button"
                      variant="ghost"
                    >
                      <Icon name="arrow-up" className="size-3.5" />
                    </Button>
                    <Button
                      aria-label={t("editGenerator.moveDown")}
                      disabled={index === clips.length - 1}
                      onClick={() => move(index, 1)}
                      size="icon"
                      title={t("editGenerator.moveDown")}
                      type="button"
                      variant="ghost"
                    >
                      <Icon name="arrow-down" className="size-3.5" />
                    </Button>
                    <Button
                      aria-label={t("editGenerator.remove")}
                      disabled={clips.length === 1}
                      onClick={() => setClips((prev) => prev.filter((entry) => entry.key !== clip.key))}
                      size="icon"
                      title={t("editGenerator.remove")}
                      type="button"
                      variant="ghost"
                    >
                      <Icon name="trash-2" className="size-3.5" />
                    </Button>
                  </div>
                </div>

                <Select onValueChange={(value) => update(clip.key, { fileId: value })} value={clip.fileId || undefined}>
                  <SelectTrigger className="h-8 rounded-[8px] max-md:h-11">
                    <span className="truncate">
                      {byId.get(clip.fileId)?.originalName ?? t("editGenerator.pickFile")}
                    </span>
                  </SelectTrigger>
                  <SelectContent>
                    {mediaFiles.map((file) => (
                      <SelectItem key={file.id} value={file.id}>
                        {file.originalName}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
                {mediaFiles.length === 0 && (
                  <p className="text-muted-foreground text-xs">{t("editGenerator.noMedia")}</p>
                )}

                {kind === "image" && (
                  <div className="flex items-center gap-2">
                    <Label className="text-muted-foreground shrink-0 text-xs" htmlFor={`edit-sec-${clip.key}`}>
                      {t("editGenerator.seconds")}
                    </Label>
                    <Input
                      className="h-8 rounded-[8px] max-md:h-11"
                      id={`edit-sec-${clip.key}`}
                      min={0.1}
                      onChange={(event) => update(clip.key, { seconds: event.target.value })}
                      placeholder="2"
                      step={0.1}
                      type="number"
                      value={clip.seconds}
                    />
                  </div>
                )}

                {kind === "video" && (
                  <div className="grid grid-cols-3 gap-2">
                    {(
                      [
                        ["trimStart", t("editGenerator.trimStart")],
                        ["trimEnd", t("editGenerator.trimEnd")],
                        ["seconds", t("editGenerator.seconds")],
                      ] as const
                    ).map(([field, label]) => (
                      <div className="flex flex-col gap-1" key={field}>
                        <Label className="text-muted-foreground text-xs" htmlFor={`edit-${field}-${clip.key}`}>
                          {label}
                        </Label>
                        <Input
                          className="h-8 rounded-[8px] max-md:h-11"
                          id={`edit-${field}-${clip.key}`}
                          min={0}
                          onChange={(event) => setField(clip.key, field, event.target.value)}
                          step={0.1}
                          type="number"
                          value={clip[field]}
                        />
                      </div>
                    ))}
                  </div>
                )}

                {audioFiles.length > 0 ? (
                  <div className="flex flex-col gap-2 border-t pt-2">
                    {clip.audios.map((audio, audioIndex) => (
                      <div className="flex flex-col gap-2 rounded-[8px] border p-2" key={audio.key}>
                        <div className="flex items-center justify-between gap-2">
                          <span className="text-muted-foreground text-[0.6875rem] font-medium uppercase">
                            {t("editGenerator.audioOverlay", { n: audioIndex + 1 })}
                          </span>
                          <Button
                            aria-label={t("editGenerator.removeAudio")}
                            onClick={() =>
                              update(clip.key, {
                                audios: clip.audios.filter((entry) => entry.key !== audio.key),
                              })
                            }
                            size="icon"
                            title={t("editGenerator.removeAudio")}
                            type="button"
                            variant="ghost"
                          >
                            <Icon name="trash-2" className="size-3.5" />
                          </Button>
                        </div>

                        <Select
                          onValueChange={(value) => updateAudio(clip.key, audio.key, { fileId: value })}
                          value={audio.fileId || undefined}
                        >
                          <SelectTrigger className="h-8 rounded-[8px] max-md:h-11">
                            <span className="truncate">
                              {audio.fileId
                                ? (byId.get(audio.fileId)?.originalName ?? t("editGenerator.pickAudio"))
                                : t("editGenerator.pickAudio")}
                            </span>
                          </SelectTrigger>
                          <SelectContent>
                            {audioFiles.map((file) => (
                              <SelectItem key={file.id} value={file.id}>
                                {file.originalName}
                              </SelectItem>
                            ))}
                          </SelectContent>
                        </Select>

                        <div className="grid grid-cols-3 gap-2">
                          {(
                            [
                              ["trimStart", t("editGenerator.trimStart")],
                              ["trimEnd", t("editGenerator.trimEnd")],
                              ["at", t("editGenerator.audioAt")],
                              ["speed", t("editGenerator.speed")],
                              ["volume", t("editGenerator.volume")],
                              ["fadeIn", t("editGenerator.fadeIn")],
                              ["fadeOut", t("editGenerator.fadeOut")],
                            ] as const
                          ).map(([field, label]) => (
                            <div className="flex flex-col gap-1" key={field}>
                              <Label
                                className="text-muted-foreground text-[0.6875rem]"
                                htmlFor={`edit-${field}-${clip.key}-${audio.key}`}
                              >
                                {label}
                              </Label>
                              <Input
                                className="h-8 rounded-[8px] max-md:h-11"
                                id={`edit-${field}-${clip.key}-${audio.key}`}
                                min={0}
                                onChange={(event) => setAudioField(clip.key, audio.key, field, event.target.value)}
                                step={0.1}
                                type="number"
                                value={audio[field]}
                              />
                            </div>
                          ))}
                        </div>

                        <div className="flex items-center justify-between gap-2 text-[0.8125rem]">
                          <Label
                            className="text-muted-foreground font-medium"
                            htmlFor={`edit-pitch-${clip.key}-${audio.key}`}
                          >
                            {t("editGenerator.preservePitch")}
                          </Label>
                          <Switch
                            aria-label={t("editGenerator.preservePitch")}
                            checked={audio.preservePitch}
                            id={`edit-pitch-${clip.key}-${audio.key}`}
                            onCheckedChange={(checked) => updateAudio(clip.key, audio.key, { preservePitch: checked })}
                          />
                        </div>
                      </div>
                    ))}
                    <Button
                      onClick={() => update(clip.key, { audios: [...clip.audios, newAudio()] })}
                      type="button"
                      variant="outline"
                    >
                      <Icon name="plus" className="size-4" />
                      {t("editGenerator.addAudio")}
                    </Button>
                  </div>
                ) : (
                  <p className="text-muted-foreground text-xs">{t("editGenerator.noAudio")}</p>
                )}
              </div>
            );
          })}
          <Button onClick={() => setClips((prev) => [...prev, newClip()])} type="button" variant="outline">
            <Icon name="plus" className="size-4" />
            {t("editGenerator.addClip")}
          </Button>
        </div>

        {/* ── sound layers over the mix ── */}
        <div className="flex flex-col gap-2 border-t pt-2">
          <p className="text-muted-foreground text-xs">{t("editGenerator.busesHint")}</p>
          {buses.map((bus, index) => (
            <div className="flex flex-col gap-2 rounded-[8px] border p-2" key={bus.key}>
              <div className="flex items-center justify-between gap-2">
                <span className="text-muted-foreground text-[0.6875rem] font-medium uppercase">
                  {t("editGenerator.bus", { n: index + 1 })}
                </span>
                <Button
                  aria-label={t("editGenerator.removeBus")}
                  onClick={() => setBuses((prev) => prev.filter((entry) => entry.key !== bus.key))}
                  size="icon"
                  title={t("editGenerator.removeBus")}
                  type="button"
                  variant="ghost"
                >
                  <Icon name="trash-2" className="size-3.5" />
                </Button>
              </div>
              <div className="flex flex-col gap-1">
                <Label className="text-muted-foreground text-[0.6875rem]" htmlFor={`edit-chain-${bus.key}`}>
                  {t("editGenerator.chain")}
                </Label>
                <Input
                  className="h-8 rounded-[8px] max-md:h-11"
                  id={`edit-chain-${bus.key}`}
                  onChange={(event) => updateBus(bus.key, { chain: event.target.value })}
                  placeholder="acompressor"
                  value={bus.chain}
                />
              </div>
              <div className="grid grid-cols-3 gap-2">
                {(
                  [
                    ["start", t("editGenerator.trimStart")],
                    ["duration", t("editGenerator.busDuration")],
                    ["strength", t("editGenerator.strength")],
                    ["fadeIn", t("editGenerator.fadeIn")],
                    ["fadeOut", t("editGenerator.fadeOut")],
                  ] as const
                ).map(([field, label]) => (
                  <div className="flex flex-col gap-1" key={field}>
                    <Label className="text-muted-foreground text-[0.6875rem]" htmlFor={`edit-${field}-${bus.key}`}>
                      {label}
                    </Label>
                    <Input
                      className="h-8 rounded-[8px] max-md:h-11"
                      id={`edit-${field}-${bus.key}`}
                      min={0}
                      onChange={(event) => setBusField(bus.key, field, event.target.value)}
                      step={0.1}
                      type="number"
                      value={bus[field]}
                    />
                  </div>
                ))}
              </div>
            </div>
          ))}
          <Button onClick={() => setBuses((prev) => [...prev, newBus()])} type="button" variant="outline">
            <Icon name="plus" className="size-4" />
            {t("editGenerator.addBus")}
          </Button>
        </div>

        {/* ── output ── */}
        <div className="grid grid-cols-2 gap-2">
          <div className="flex flex-col gap-1">
            <Label className="text-muted-foreground text-xs" htmlFor="edit-name">
              {t("editGenerator.name")}
            </Label>
            <Input
              className="h-8 rounded-[8px] max-md:h-11"
              id="edit-name"
              onChange={(event) => setName(event.target.value)}
              placeholder="my-cut"
              value={name}
            />
          </div>
          <div className="flex flex-col gap-1">
            <Label className="text-muted-foreground text-xs" htmlFor="edit-resolution">
              {t("editGenerator.resolution")}
            </Label>
            <Input
              className="h-8 rounded-[8px] max-md:h-11"
              id="edit-resolution"
              onChange={(event) => setResolution(event.target.value)}
              placeholder="1280x720"
              value={resolution}
            />
          </div>
          <div className="flex flex-col gap-1">
            <Label className="text-muted-foreground text-xs" htmlFor="edit-fps">
              {t("editGenerator.fps")}
            </Label>
            <Input
              className="h-8 rounded-[8px] max-md:h-11"
              id="edit-fps"
              max={240}
              min={1}
              onChange={(event) => setFps(event.target.value)}
              type="number"
              value={fps}
            />
          </div>
        </div>

        <div className="flex gap-2">
          <Button className="flex-1" disabled={!ready} onClick={() => void render(false)} type="button">
            {busy ? <Spinner /> : <Icon name="clapperboard" className="size-4" />}
            {busy ? t("editGenerator.rendering") : t("editGenerator.render")}
          </Button>
          <Button
            disabled={!ready || !hasAudio}
            onClick={() => void render(true)}
            title={t("editGenerator.previewHint")}
            type="button"
            variant="outline"
          >
            {busy ? <Spinner /> : <Icon name="play" className="size-4" />}
            {t("editGenerator.preview")}
          </Button>
        </div>
        {!ready && !busy && (
          <p className="text-muted-foreground text-xs">
            {clips.some((clip) => !clip.fileId) ? t("editGenerator.needFile") : t("editGenerator.needSeconds")}
          </p>
        )}
        {ready && !hasAudio && <p className="text-muted-foreground text-xs">{t("editGenerator.previewNeedsAudio")}</p>}

        {error != null && (
          <div className="rounded-[8px] border border-red-500/40 p-2 text-xs">
            <p className="font-medium">{t("editGenerator.failed")}</p>
            <p className="text-muted-foreground whitespace-pre-wrap font-mono">{error}</p>
          </div>
        )}
        {result != null && renderMediaEdit({ kind: "media_edit", lane: "video", engine: "media-codec", ...result })}
      </CollapsibleContent>
    </Collapsible>
  );
}
