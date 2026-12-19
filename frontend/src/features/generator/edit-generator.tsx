//! The video lane's local edit section: the `media_edit` op as a form.
//!
//! Clips come from the Library (the same store the Knowledge panel lists),
//! are trimmed and joined on this device by `media-codec`, and the rendered
//! MP4 lands back in the Library. Desktop only for now: the backend's
//! `supported()` also refuses web and mobile builds, and the section is not
//! rendered where the lane cannot run.
//!
//! The form is deliberately small: an ordered clip list (still = duration,
//! video = trim range), an optional audio overlay per clip, one output
//! geometry, and one Render button. Anything the backend validates better than
//! the UI does (clamping trims into the real source duration, checking that an
//! audio file has sound) is left to it and shown verbatim on failure.

import { useState } from "react";

import { renderMediaEdit } from "@/components/ai-elements/tool-renderers/media-edit";
import { Icon } from "@/components/shared/icon";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger } from "@/components/ui/select";
import { Spinner } from "@/components/ui/spinner";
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

/** One clip row's raw text inputs (numbers stay strings while typing). */
interface ClipDraft {
  key: string;
  fileId: string;
  seconds: string;
  trimStart: string;
  trimEnd: string;
  audioFileId: string;
  audioTrimStart: string;
  audioTrimEnd: string;
}

function newClip(): ClipDraft {
  return {
    key: crypto.randomUUID(),
    fileId: "",
    seconds: "",
    trimStart: "",
    trimEnd: "",
    audioFileId: "",
    audioTrimStart: "",
    audioTrimEnd: "",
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

  const render = async () => {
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
            audioFileId: clip.audioFileId || undefined,
            audioTrimStart: numOrUndefined(clip.audioTrimStart),
            audioTrimEnd: numOrUndefined(clip.audioTrimEnd),
          })),
          name: name.trim() || undefined,
          resolution: resolution.trim() || undefined,
          fps: numOrUndefined(fps),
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

                {audioFiles.length > 0 && (
                  <>
                    <Select
                      onValueChange={(value) => update(clip.key, { audioFileId: value === "__none__" ? "" : value })}
                      value={clip.audioFileId || "__none__"}
                    >
                      <SelectTrigger className="h-8 rounded-[8px] max-md:h-11">
                        <span className="truncate">
                          {clip.audioFileId
                            ? (byId.get(clip.audioFileId)?.originalName ?? t("editGenerator.pickAudio"))
                            : t("editGenerator.pickAudio")}
                        </span>
                      </SelectTrigger>
                      <SelectContent>
                        <SelectItem value="__none__">{t("editGenerator.none")}</SelectItem>
                        {audioFiles.map((file) => (
                          <SelectItem key={file.id} value={file.id}>
                            {file.originalName}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                    {clip.audioFileId && (
                      <div className="grid grid-cols-2 gap-2">
                        {(
                          [
                            ["audioTrimStart", t("editGenerator.audioStart")],
                            ["audioTrimEnd", t("editGenerator.audioEnd")],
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
                  </>
                )}
              </div>
            );
          })}
          <Button onClick={() => setClips((prev) => [...prev, newClip()])} type="button" variant="outline">
            <Icon name="plus" className="size-4" />
            {t("editGenerator.addClip")}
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

        <Button disabled={!ready} onClick={() => void render()} type="button">
          {busy ? <Spinner /> : <Icon name="clapperboard" className="size-4" />}
          {busy ? t("editGenerator.rendering") : t("editGenerator.render")}
        </Button>
        {!ready && !busy && (
          <p className="text-muted-foreground text-xs">
            {clips.some((clip) => !clip.fileId) ? t("editGenerator.needFile") : t("editGenerator.needSeconds")}
          </p>
        )}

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
