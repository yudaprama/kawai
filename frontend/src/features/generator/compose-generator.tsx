//! The video lane's local timeline section: the `media_compose` ops as a
//! mini-NLE. A project is the concat-doc document text this component owns
//! (the seam is stateless — every op takes the text and answers new text plus
//! an inspection), so the whole editor state is one string plus its projection.
//!
//! Library files are added as timeline media (the fileId resolves to its
//! stored path server-side), placed as clips at the first free slot, scrubbed
//! through a canvas that shows `media_compose_preview_frame` RGBA frames, and
//! exported to an MP4 through the `media_compose_render` stream (progress
//! live, cancel stops the encode at the next frame). The finished MP4 lands
//! in the Library, so the result plays through the same inline player as
//! every other lane.
//!
//! Desktop only: the backend's `supported()` refuses web and mobile, and the
//! section hides itself where the lane cannot run.

import { useCallback, useEffect, useRef, useState } from "react";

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
import { streamOperation, type StreamControl } from "@/lib/stream";
import { platform } from "@/platform";
import { useKnowledgeFiles } from "@/features/knowledge/hooks/use-knowledge-files";

/** Extensions the backend accepts, mirrored here only to pick the form fields. */
const IMAGE_EXTS = ["png", "jpg", "jpeg", "gif", "webp"];
const VIDEO_EXTS = ["mp4", "webm", "mov", "m4v"];
const AUDIO_EXTS = ["wav", "m4a", "mp3", "aac", "ogg", "oga", "flac"];

/** The preview canvas (the caller sizes it — a full frame is megabytes of RGBA). */
const PREVIEW_WIDTH = 480;
const PREVIEW_HEIGHT = 270;
/** A paused scrub redraws after the playhead settles this long. */
const SCRUB_DEBOUNCE_MS = 120;

/** One `media_compose_status` answer. */
interface ComposeStatus {
  supported: boolean;
  codecs: string[];
  previewsOnCpu: boolean;
}

/** One `[[param]]` knob of an effect package (the Rust `EffectParamInfo`). */
interface EffectParamInfo {
  key: string;
  label: string;
  group: string;
  kind: "float" | "int" | "bool" | "enum" | "color" | "point" | "wheel" | "curve";
  min: number;
  max: number;
  default: number;
  step: number;
  unit: string;
  values?: number[];
  labels?: string[];
}

/** One visual effect package attachable to a clip (the Rust `EffectPackageInfo`). */
interface EffectPackageInfo {
  id: string;
  name: string;
  kind: string;
  category: string;
  description: string;
  intensity: string | null;
  shelves?: string[];
  params: EffectParamInfo[];
}

/** One effect attached to a clip (the Rust `ClipEffectInfo`). */
interface ClipEffect {
  id: string;
  package: string;
  enabled: boolean;
  params: Record<string, number>;
}

/** One `media_compose_*` project inspection (the Rust `ProjectInfo`). */
interface ProjectInfo {
  width: number;
  height: number;
  fps: number;
  endSeconds: number;
  clips: Array<{
    id: string;
    lane: string;
    start: number;
    seconds: number;
    kind: string;
    name: string;
    media: string | null;
    effects: ClipEffect[];
  }>;
  media: Array<{ id: string; name: string; kind: string; seconds: number | null; hasSound: boolean }>;
}

const EDITABLE_PARAM_KINDS = new Set(["float", "int", "bool", "enum"]);

function formatParam(value: number, param: EffectParamInfo): string {
  const rounded = param.step >= 1 || Number.isInteger(value) ? Math.round(value) : Number(value.toFixed(2));
  return `${rounded}${param.unit}`;
}

function paramOf(effect: ClipEffect, param: EffectParamInfo): number {
  return effect.params[param.key] ?? param.default;
}

/** One `media_compose_preview_frame` answer. */
interface PreviewFrame {
  width: number;
  height: number;
  rgba: string;
}

/** One `media_compose_render` stream event (the Rust `ComposeEvent`). */
type ComposeEvent =
  | { type: "started"; output: string }
  | { type: "progress"; done: number; total: number; stage: string }
  | { type: "finished"; result: { output: string; seconds: number }; fileId: string | null; fileName: string | null }
  | { type: "error"; message: string };

/** One Library file added to the project's media pool (mediaId = the JOSS id). */
interface AddedMedia {
  fileId: string;
  mediaId: string;
  name: string;
}

function kindOf(ext: string | undefined): "image" | "video" | "audio" | null {
  const lowered = (ext ?? "").toLowerCase();
  if (IMAGE_EXTS.includes(lowered)) return "image";
  if (VIDEO_EXTS.includes(lowered)) return "video";
  if (AUDIO_EXTS.includes(lowered)) return "audio";
  return null;
}

function base64ToBytes(b64: string): Uint8ClampedArray<ArrayBuffer> {
  const bin = atob(b64);
  const bytes = new Uint8ClampedArray(new ArrayBuffer(bin.length));
  for (let i = 0; i < bin.length; i += 1) bytes[i] = bin.charCodeAt(i);
  return bytes;
}

/** The collapsed/expanded chrome every lane section shares (see CaptionsSection). */
function SectionShell({
  children,
  info,
  onOpenChange,
  open,
  t,
}: {
  children?: React.ReactNode;
  info: { width: number; height: number; fps: number } | null;
  onOpenChange: (next: boolean) => void;
  open: boolean;
  t: (key: "composeGenerator.title") => string;
}) {
  return (
    <Collapsible onOpenChange={onOpenChange} open={open}>
      <CollapsibleTrigger asChild>
        <button
          className="flex w-full items-center justify-between rounded-[8px] border px-3 py-2 text-left text-[0.8125rem] font-medium"
          type="button"
        >
          <span className="flex items-center gap-2">
            <Icon name="clapperboard" className="size-4" />
            {t("composeGenerator.title")}
            {info && (
              <span className="text-muted-foreground text-[0.625rem] font-normal">
                {info.width}×{info.height} · {Math.round(info.fps)}fps
              </span>
            )}
          </span>
          <Icon name={open ? "chevron-up" : "chevron-down"} className="size-4 opacity-60" />
        </button>
      </CollapsibleTrigger>
      {children}
    </Collapsible>
  );
}

/**
 * The timeline editor. Rendered inside the video lane's form column; hides
 * itself on every non-desktop host (the backend refuses those too).
 */
export function TimelineSection() {
  if (platform.target !== "desktop") return null;
  return <TimelineEditor />;
}

function TimelineEditor() {
  const { t } = useI18n();
  const { files } = useKnowledgeFiles(true);
  const [open, setOpen] = useState(false);
  const [supported, setSupported] = useState<boolean | null>(null);
  const [documentText, setDocumentText] = useState<string | null>(null);
  const [info, setInfo] = useState<ProjectInfo | null>(null);
  const [added, setAdded] = useState<AddedMedia[]>([]);
  const [pickFileId, setPickFileId] = useState("");
  const [catalog, setCatalog] = useState<EffectPackageInfo[] | null>(null);
  const [selectedClipId, setSelectedClipId] = useState<string | null>(null);
  const [effectQuery, setEffectQuery] = useState("");
  const [effectCategory, setEffectCategory] = useState("");
  const [time, setTime] = useState(0);
  const [playing, setPlaying] = useState(false);
  const [busy, setBusy] = useState(false);
  const [exporting, setExporting] = useState(false);
  const [progress, setProgress] = useState<{ done: number; total: number; stage: string } | null>(null);
  const [result, setResult] = useState<{ fileId: string | null; fileName: string | null; seconds: number } | null>(
    null,
  );
  const [error, setError] = useState<string | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const audioUrlRef = useRef<string | null>(null);
  const frameBusyRef = useRef(false);
  const controlRef = useRef<StreamControl | null>(null);
  const docRef = useRef<string | null>(null);
  const applyChainRef = useRef<Promise<void>>(Promise.resolve());
  const [paramDrafts, setParamDrafts] = useState<Record<string, number>>({});
  const paramDraftsRef = useRef<Record<string, number>>({});
  const paramTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  const mediaFiles = files.filter((f) => kindOf(f.ext) != null);
  const byId = new Map<string, KnowledgeFileInfo>(files.map((f) => [f.id, f]));

  /** Draw one RGBA frame into the canvas. */
  const drawFrame = useCallback((frame: PreviewFrame) => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    canvas.width = frame.width;
    canvas.height = frame.height;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    ctx.putImageData(new ImageData(base64ToBytes(frame.rgba), frame.width, frame.height), 0, 0);
  }, []);

  /** Fetch + draw the frame at `at` (skipped while another fetch is live). */
  const requestFrame = useCallback(
    async (at: number, document: string) => {
      if (frameBusyRef.current) return;
      frameBusyRef.current = true;
      try {
        const frame = await call<PreviewFrame>("media_compose_preview_frame", {
          request: { document, time: at, width: PREVIEW_WIDTH, height: PREVIEW_HEIGHT },
        });
        drawFrame(frame);
      } catch {
        // A scrub past the end or a transient compositor error leaves the
        // last frame up; the next seek retries.
      } finally {
        frameBusyRef.current = false;
      }
    },
    [drawFrame],
  );

  /** Probe the lane's gates and load the effect catalogue when first opened. */
  const checkStatus = useCallback(async () => {
    if (supported != null) return;
    try {
      const status = await call<ComposeStatus>("media_compose_status", {});
      setSupported(status.supported);
    } catch {
      setSupported(false);
    }
    try {
      setCatalog(await call<EffectPackageInfo[]>("media_compose_effects", {}));
    } catch {
      setCatalog([]);
    }
  }, [supported]);

  useEffect(() => {
    if (open) void checkStatus();
  }, [open, checkStatus]);

  /** Apply a batch of edits and take the answered document + inspection.
   *  Serialised on a promise chain so rapid slider/add edits always build on
   *  the latest document text instead of racing a stale snapshot. */
  const applyEdits = (edits: Array<Record<string, unknown>>): Promise<void> => {
    if (!docRef.current) return Promise.resolve();
    const next = applyChainRef.current.then(async () => {
      const document = docRef.current;
      if (!document) return;
      setBusy(true);
      setError(null);
      try {
        const outcome = await call<{ document: string; info: ProjectInfo }>("media_compose_apply", {
          request: { document, edits },
        });
        docRef.current = outcome.document;
        setDocumentText(outcome.document);
        setInfo(outcome.info);
      } catch (failure) {
        setError(errText(failure));
      } finally {
        setBusy(false);
      }
    });
    applyChainRef.current = next.catch(() => {});
    return next;
  };

  const createProject = async () => {
    setBusy(true);
    setError(null);
    setResult(null);
    try {
      const outcome = await call<{ document: string; info: ProjectInfo }>("media_compose_create", {
        options: { name: "timeline", width: 1280, height: 720, fps: 30 },
      });
      docRef.current = outcome.document;
      setDocumentText(outcome.document);
      setInfo(outcome.info);
      setSelectedClipId(null);
      setAdded([]);
      setTime(0);
    } catch (failure) {
      setError(errText(failure));
    } finally {
      setBusy(false);
    }
  };

  /** Add a Library file as media and place its first clip in one pass. */
  const addAndPlace = async () => {
    if (!documentText || !pickFileId) return;
    setBusy(true);
    setError(null);
    try {
      const outcome = await call<{ document: string; info: ProjectInfo; results: Array<{ created: string | null }> }>(
        "media_compose_add_media",
        { request: { document: documentText, fileId: pickFileId } },
      );
      const mediaId = outcome.results[0]?.created;
      if (!mediaId) throw new Error(t("composeGenerator.addFailed"));
      docRef.current = outcome.document;
      setDocumentText(outcome.document);
      setInfo(outcome.info);
      setAdded((prev) => [
        ...prev,
        { fileId: pickFileId, mediaId, name: byId.get(pickFileId)?.originalName ?? pickFileId },
      ]);
      const placed = await call<{ document: string; info: ProjectInfo }>("media_compose_apply", {
        request: { document: outcome.document, edits: [{ op: "addClipAtFirstFree", media: mediaId, start: 0 }] },
      });
      docRef.current = placed.document;
      setDocumentText(placed.document);
      setInfo(placed.info);
      setPickFileId("");
    } catch (failure) {
      setError(errText(failure));
    } finally {
      setBusy(false);
    }
  };

  const removeClip = (clipId: string) => {
    void applyEdits([{ op: "removeClips", items: [clipId], ripple: true }]);
  };

  // ── clip effects ────────────────────────────────────────────────────────
  const selectedClip = info?.clips.find((clip) => clip.id === selectedClipId) ?? null;
  const packageById = new Map((catalog ?? []).map((pkg) => [pkg.id, pkg]));
  const categories = Array.from(new Set((catalog ?? []).map((pkg) => pkg.category))).sort((a, b) => a.localeCompare(b));
  const query = effectQuery.trim().toLowerCase();
  const filteredCatalog = (catalog ?? [])
    .filter(
      (pkg) =>
        (!effectCategory || pkg.category === effectCategory) &&
        (!query ||
          pkg.name.toLowerCase().includes(query) ||
          pkg.id.toLowerCase().includes(query) ||
          pkg.category.toLowerCase().includes(query)),
    )
    .slice(0, 60);

  const commitEffects = (clipId: string, effects: ClipEffect[]) =>
    applyEdits([
      {
        op: "setClipEffects",
        item: clipId,
        effects: effects.map((effect) => ({
          id: effect.id,
          package: effect.package,
          enabled: effect.enabled,
          params: effect.params,
        })),
      },
    ]);

  const updateEffects = (fn: (effects: ClipEffect[]) => ClipEffect[]) => {
    if (!selectedClip) return;
    const base = selectedClip.effects.map((e) => ({ ...e, params: { ...e.params } }));
    void commitEffects(selectedClip.id, fn(base));
  };

  const setParam = (index: number, key: string, value: number) => {
    const clip = selectedClip;
    if (!clip) return;
    const draftKey = `${clip.id}:${index}:${key}`;
    paramDraftsRef.current = { ...paramDraftsRef.current, [draftKey]: value };
    setParamDrafts(paramDraftsRef.current);
    if (paramTimerRef.current) clearTimeout(paramTimerRef.current);
    paramTimerRef.current = setTimeout(() => {
      paramTimerRef.current = null;
      const drafts = paramDraftsRef.current;
      paramDraftsRef.current = {};
      setParamDrafts({});
      const base = clip.effects.map((e) => ({ ...e, params: { ...e.params } }));
      for (const [key, raw] of Object.entries(drafts)) {
        const [id, idx, paramKey] = key.split(":");
        if (id !== clip.id) continue;
        const effect = base[Number(idx)];
        if (effect) effect.params[paramKey] = raw;
      }
      void commitEffects(clip.id, base);
    }, 180);
  };

  // Scrub: redraw (debounced) whenever the playhead moves while paused.
  useEffect(() => {
    if (playing || !documentText) return;
    const handle = setTimeout(() => void requestFrame(time, documentText), SCRUB_DEBOUNCE_MS);
    return () => clearTimeout(handle);
  }, [time, playing, documentText, requestFrame]);

  // Playback: real-time rAF loop advancing the playhead; frames lag at most
  // one fetch behind. Audio rides a plain <audio> element started at the
  // playhead (the first sounding media in the project).
  useEffect(() => {
    if (!playing || !documentText) return;
    let raf = 0;
    let last = performance.now();
    const end = info?.endSeconds ?? 0;
    const tick = (now: number) => {
      const dt = (now - last) / 1000;
      last = now;
      setTime((prev) => {
        const next = prev + dt;
        if (next >= end) {
          setPlaying(false);
          return end;
        }
        void requestFrame(next, documentText);
        return next;
      });
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [playing, documentText, info?.endSeconds, requestFrame]);

  const togglePlay = async () => {
    if (playing) {
      setPlaying(false);
      audioRef.current?.pause();
      return;
    }
    // Audio sync: the first sounding media's bytes, fetched once per pick.
    const soundClip = info?.clips.find((clip) => {
      const media = info.media.find((m) => m.id === clip.media);
      return media?.hasSound;
    });
    const soundMedia = soundClip ? info?.media.find((m) => m.id === soundClip.media) : null;
    const entry = added.find((a) => a.mediaId === soundMedia?.id);
    if (entry && audioUrlRef.current == null) {
      try {
        const bytes = await call<{ mime: string; dataBase64: string }>("office_read_file", { fileId: entry.fileId });
        audioUrlRef.current = `data:${bytes.mime};base64,${bytes.dataBase64}`;
        if (audioRef.current) audioRef.current.src = audioUrlRef.current;
      } catch {
        // No audio then; the video preview still plays.
      }
    }
    if (audioRef.current && audioUrlRef.current) {
      audioRef.current.currentTime = time;
      void audioRef.current.play().catch(() => {});
    }
    setPlaying(true);
  };

  const exportProject = () => {
    if (!documentText || exporting) return;
    setExporting(true);
    setProgress(null);
    setError(null);
    setResult(null);
    setPlaying(false);
    audioRef.current?.pause();
    controlRef.current = streamOperation<ComposeEvent>(
      "media_compose_render",
      {
        document: documentText,
        request: { output: "", width: info?.width, height: info?.height, fps: info?.fps, crf: 23 },
      },
      {
        onEvent: (event) => {
          if (event.type === "progress") {
            setProgress({ done: event.done, total: event.total, stage: event.stage });
          } else if (event.type === "finished") {
            setResult({ fileId: event.fileId, fileName: event.fileName, seconds: event.result.seconds });
            setProgress(null);
          } else if (event.type === "error") {
            setError(event.message);
            setProgress(null);
          }
        },
        onDone: () => setExporting(false),
        onError: (failure) => {
          setError(errText(failure));
          setExporting(false);
        },
      },
    );
  };

  const stopExport = () => {
    controlRef.current?.cancel();
    controlRef.current = null;
    setExporting(false);
    setProgress(null);
  };

  const stopPlayback = () => {
    setPlaying(false);
    audioRef.current?.pause();
  };

  return (
    <SectionShell
      info={info ? { width: info.width, height: info.height, fps: info.fps } : null}
      onOpenChange={setOpen}
      open={open}
      t={t}
    >
      <CollapsibleContent className="flex flex-col gap-3 pt-3">
        <p className="text-muted-foreground text-xs">{t("composeGenerator.hint")}</p>
        {supported === false && <p className="text-muted-foreground text-xs">{t("composeGenerator.unsupported")}</p>}

        {!documentText ? (
          <Button disabled={busy || supported === false} onClick={() => void createProject()} type="button">
            {busy ? <Spinner className="size-4" /> : <Icon name="plus" className="size-4" />}
            {t("composeGenerator.newProject")}
          </Button>
        ) : (
          <>
            {/* ── media intake ── */}
            <div className="flex flex-col gap-1.5">
              <Label className="text-muted-foreground text-[0.8125rem] font-medium">
                {t("composeGenerator.addMedia")}
              </Label>
              <div className="flex gap-2">
                <Select onValueChange={setPickFileId} value={pickFileId || undefined}>
                  <SelectTrigger className="h-8 flex-1 rounded-[8px] max-md:h-11">
                    <span className="truncate">
                      {byId.get(pickFileId)?.originalName ?? t("composeGenerator.pickFile")}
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
                <Button disabled={busy || !pickFileId} onClick={() => void addAndPlace()} size="sm" type="button">
                  {busy ? <Spinner className="size-4" /> : <Icon name="plus" className="size-4" />}
                  {t("composeGenerator.addClip")}
                </Button>
              </div>
              {mediaFiles.length === 0 && (
                <p className="text-muted-foreground text-xs">{t("composeGenerator.noLibrary")}</p>
              )}
            </div>

            {/* ── preview + playhead ── */}
            <div className="flex flex-col gap-2 rounded-[8px] border p-2">
              <canvas
                className="w-full rounded-[6px] bg-black"
                height={PREVIEW_HEIGHT}
                ref={canvasRef}
                width={PREVIEW_WIDTH}
              />
              <div className="flex items-center gap-2">
                <Button
                  aria-label={playing ? t("composeGenerator.pause") : t("composeGenerator.play")}
                  onClick={() => void togglePlay()}
                  size="icon"
                  type="button"
                  variant="ghost"
                >
                  <Icon name={playing ? "pause" : "play"} className="size-4" />
                </Button>
                <input
                  aria-label={t("composeGenerator.scrub")}
                  className="h-1.5 flex-1 accent-primary"
                  max={Math.max(info?.endSeconds ?? 0, 0.1)}
                  onChange={(e) => {
                    stopPlayback();
                    setTime(Number(e.target.value));
                  }}
                  step={1 / (info?.fps ?? 30)}
                  type="range"
                  value={time}
                />
                <span className="text-muted-foreground w-14 text-right font-mono text-[0.6875rem]">
                  {time.toFixed(2)}s
                </span>
              </div>
            </div>

            {/* ── clip list ── */}
            {info && info.clips.length > 0 && (
              <div className="flex flex-col gap-1.5">
                <Label className="text-muted-foreground text-[0.8125rem] font-medium">
                  {t("composeGenerator.clips")}
                </Label>
                {info.clips.map((clip) => (
                  <div
                    className={`flex items-center justify-between gap-2 rounded-[8px] border px-2 py-1.5 ${
                      selectedClipId === clip.id ? "border-primary" : ""
                    }`}
                    key={clip.id}
                  >
                    <button
                      className="flex min-w-0 flex-1 items-center gap-2 text-left"
                      onClick={() => setSelectedClipId(selectedClipId === clip.id ? null : clip.id)}
                      type="button"
                    >
                      <span className="truncate text-xs">
                        {clip.name || clip.id}{" "}
                        <span className="text-muted-foreground font-mono text-[0.625rem]">
                          {clip.start.toFixed(2)}s +{clip.seconds.toFixed(2)}s
                        </span>
                      </span>
                      {clip.effects.length > 0 && (
                        <span className="text-muted-foreground text-[0.625rem]">
                          {clip.effects.length} {t("composeGenerator.effectsBadge")}
                        </span>
                      )}
                    </button>
                    <Button
                      aria-label={t("composeGenerator.removeClip")}
                      onClick={() => {
                        if (selectedClipId === clip.id) setSelectedClipId(null);
                        removeClip(clip.id);
                      }}
                      size="icon"
                      type="button"
                      variant="ghost"
                    >
                      <Icon name="trash-2" className="size-3.5" />
                    </Button>
                  </div>
                ))}
              </div>
            )}

            {/* ── effects on the selected clip ── */}
            {selectedClip && (
              <div className="flex flex-col gap-2 rounded-[8px] border p-2">
                <div className="flex items-center justify-between gap-2">
                  <Label className="text-[0.8125rem] font-medium">
                    {t("composeGenerator.effects")}{" "}
                    <span className="text-muted-foreground font-normal">({selectedClip.name || selectedClip.id})</span>
                  </Label>
                  <Button
                    aria-label={t("composeGenerator.closeEffects")}
                    onClick={() => setSelectedClipId(null)}
                    size="icon"
                    type="button"
                    variant="ghost"
                  >
                    <Icon name="x" className="size-3.5" />
                  </Button>
                </div>
                <p className="text-muted-foreground text-xs">{t("composeGenerator.effectsHint")}</p>

                {selectedClip.effects.map((effect, index) => {
                  const pkg = packageById.get(effect.package);
                  const editable = (pkg?.params ?? []).filter((p) => EDITABLE_PARAM_KINDS.has(p.kind));
                  const occurrence = selectedClip.effects
                    .slice(0, index)
                    .filter((e) => e.package === effect.package).length;
                  return (
                    <div
                      className="flex flex-col gap-2 rounded-[6px] border px-2 py-2"
                      key={effect.id || `${effect.package}-${occurrence}`}
                    >
                      <div className="flex items-center justify-between gap-2">
                        <div className="min-w-0">
                          <span className="text-xs font-medium">{pkg?.name ?? effect.package}</span>
                          {pkg?.description && (
                            <p className="text-muted-foreground text-[0.6875rem] leading-snug">{pkg.description}</p>
                          )}
                        </div>
                        <div className="flex shrink-0 items-center gap-1">
                          <Switch
                            aria-label={t("composeGenerator.effectEnabled")}
                            checked={effect.enabled}
                            disabled={busy}
                            onCheckedChange={(checked) =>
                              updateEffects((effects) =>
                                effects.map((e, i) => (i === index ? { ...e, enabled: checked } : e)),
                              )
                            }
                          />
                          <Button
                            aria-label={t("composeGenerator.effectUp")}
                            disabled={busy || index === 0}
                            onClick={() =>
                              updateEffects((effects) => {
                                const next = [...effects];
                                [next[index - 1], next[index]] = [next[index], next[index - 1]];
                                return next;
                              })
                            }
                            size="icon"
                            type="button"
                            variant="ghost"
                          >
                            <Icon name="arrow-up" className="size-3.5" />
                          </Button>
                          <Button
                            aria-label={t("composeGenerator.effectDown")}
                            disabled={busy || index === selectedClip.effects.length - 1}
                            onClick={() =>
                              updateEffects((effects) => {
                                const next = [...effects];
                                [next[index], next[index + 1]] = [next[index + 1], next[index]];
                                return next;
                              })
                            }
                            size="icon"
                            type="button"
                            variant="ghost"
                          >
                            <Icon name="arrow-down" className="size-3.5" />
                          </Button>
                          <Button
                            aria-label={t("composeGenerator.removeEffect")}
                            disabled={busy}
                            onClick={() => updateEffects((effects) => effects.filter((_, i) => i !== index))}
                            size="icon"
                            type="button"
                            variant="ghost"
                          >
                            <Icon name="trash-2" className="size-3.5" />
                          </Button>
                        </div>
                      </div>
                      {editable.map((param) => {
                        const draftKey = `${selectedClip.id}:${index}:${param.key}`;
                        const value = paramDrafts[draftKey] ?? paramOf(effect, param);
                        if (param.kind === "bool") {
                          return (
                            <div className="flex items-center justify-between gap-2" key={param.key}>
                              <span className="text-muted-foreground text-[0.6875rem]">{param.label}</span>
                              <Switch
                                aria-label={param.label}
                                checked={value !== 0}
                                disabled={busy}
                                onCheckedChange={(checked) => setParam(index, param.key, checked ? 1 : 0)}
                              />
                            </div>
                          );
                        }
                        if (param.kind === "enum" && param.values?.length) {
                          return (
                            <div className="flex items-center justify-between gap-2" key={param.key}>
                              <span className="text-muted-foreground text-[0.6875rem]">{param.label}</span>
                              <Select
                                onValueChange={(raw) => setParam(index, param.key, Number(raw))}
                                value={String(value)}
                              >
                                <SelectTrigger className="h-7 w-32 rounded-[6px] text-xs">
                                  <span className="truncate">
                                    {param.labels?.[param.values.indexOf(value)] ?? formatParam(value, param)}
                                  </span>
                                </SelectTrigger>
                                <SelectContent>
                                  {param.values.map((option, optionIndex) => (
                                    <SelectItem key={option} value={String(option)}>
                                      {param.labels?.[optionIndex] ?? formatParam(option, param)}
                                    </SelectItem>
                                  ))}
                                </SelectContent>
                              </Select>
                            </div>
                          );
                        }
                        return (
                          <div className="flex flex-col gap-0.5" key={param.key}>
                            <div className="flex items-center justify-between gap-2">
                              <span className="text-muted-foreground text-[0.6875rem]">{param.label}</span>
                              <span className="font-mono text-[0.6875rem]">{formatParam(value, param)}</span>
                            </div>
                            <input
                              aria-label={param.label}
                              className="h-1.5 w-full accent-primary"
                              max={param.max}
                              min={param.min}
                              onChange={(e) => setParam(index, param.key, Number(e.target.value))}
                              step={param.step || (param.kind === "int" ? 1 : 0.01)}
                              type="range"
                              value={value}
                            />
                          </div>
                        );
                      })}
                      {pkg && editable.length < pkg.params.length && (
                        <p className="text-muted-foreground text-[0.625rem]">
                          {t("composeGenerator.compoundParamsNote")}
                        </p>
                      )}
                    </div>
                  );
                })}

                {/* ── add an effect from the built-in catalogue ── */}
                <div className="flex flex-col gap-1.5">
                  <Label className="text-muted-foreground text-[0.8125rem] font-medium">
                    {t("composeGenerator.addEffect")}
                  </Label>
                  <div className="flex gap-2">
                    <Input
                      className="h-8 flex-1 rounded-[8px] text-xs"
                      onChange={(e) => setEffectQuery(e.target.value)}
                      placeholder={t("composeGenerator.searchEffects")}
                      value={effectQuery}
                    />
                    <Select onValueChange={setEffectCategory} value={effectCategory || undefined}>
                      <SelectTrigger className="h-8 w-32 rounded-[8px] text-xs">
                        <span className="truncate">{effectCategory || t("composeGenerator.allCategories")}</span>
                      </SelectTrigger>
                      <SelectContent>
                        {categories.map((category) => (
                          <SelectItem key={category} value={category}>
                            {category}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                  </div>
                  {catalog != null && (
                    <div className="flex max-h-40 flex-col gap-1 overflow-y-auto rounded-[6px] border p-1">
                      {filteredCatalog.length === 0 ? (
                        <p className="text-muted-foreground px-1 py-2 text-xs">
                          {t("composeGenerator.noMatchingEffects")}
                        </p>
                      ) : (
                        filteredCatalog.map((pkg) => (
                          <button
                            className="flex flex-col items-start rounded-[4px] px-2 py-1 text-left hover:bg-accent"
                            key={pkg.id}
                            onClick={() =>
                              updateEffects((effects) => [
                                ...effects,
                                { id: "", package: pkg.id, enabled: true, params: {} },
                              ])
                            }
                            type="button"
                          >
                            <span className="text-xs font-medium">
                              {pkg.name}{" "}
                              <span className="text-muted-foreground text-[0.625rem] font-normal">{pkg.category}</span>
                            </span>
                            {pkg.description && (
                              <span className="text-muted-foreground line-clamp-2 text-[0.6875rem]">
                                {pkg.description}
                              </span>
                            )}
                          </button>
                        ))
                      )}
                    </div>
                  )}
                </div>
              </div>
            )}

            {/* ── export ── */}
            <div className="flex items-center gap-2">
              {exporting ? (
                <Button onClick={stopExport} type="button" variant="destructive">
                  <Spinner className="size-4" />
                  {t("composeGenerator.stop")}
                </Button>
              ) : (
                <Button disabled={busy || !info || info.clips.length === 0} onClick={exportProject} type="button">
                  <Icon name="download" className="size-4" />
                  {t("composeGenerator.export")}
                </Button>
              )}
              {progress && (
                <span className="text-muted-foreground text-xs">
                  {t("composeGenerator.exporting")} {progress.done}/{progress.total || "?"} · {progress.stage}
                </span>
              )}
            </div>
            {result?.fileId &&
              renderMediaEdit({
                kind: "media_edit",
                engine: "concat",
                fileId: result.fileId,
                fileName: result.fileName ?? undefined,
                durationSecs: result.seconds,
              })}
          </>
        )}

        {error && <p className="text-destructive text-xs">{error}</p>}
        <audio className="hidden" ref={audioRef}>
          <track kind="captions" />
        </audio>
      </CollapsibleContent>
    </SectionShell>
  );
}
