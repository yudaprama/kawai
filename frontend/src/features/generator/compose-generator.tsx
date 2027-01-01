//! The dedicated desktop editor surface: the `media_compose` ops as a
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
//! The strip under the preview is the editing surface: drag a clip body to
//! move it (across lanes too), drag either edge to trim it, click the ruler
//! or an empty track to seek, and the inspector splits the selected clip at
//! the playhead or sets its speed and picture placement. Every gesture
//! commits one `concat-doc` edit op on pointer-up, so the answered
//! inspection stays the single source of truth.
//!
//! Desktop only: the backend's `supported()` refuses web and mobile, and the
//! surface hides itself where the editor cannot run.

import { useCallback, useEffect, useRef, useState } from "react";

import { renderMediaEdit } from "@/components/ai-elements/tool-renderers/media-edit";
import { Icon } from "@/components/shared/icon";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger } from "@/components/ui/select";
import { Spinner } from "@/components/ui/spinner";
import { Switch } from "@/components/ui/switch";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { useI18n } from "@/hooks/use-i18n";
import type { TranslationKey } from "@/lib/i18n";
import { call, errText, type KnowledgeFileInfo } from "@/lib/api";
import { streamOperation, type StreamControl } from "@/lib/stream";
import { platform } from "@/platform";
import { useKnowledgeFiles } from "@/features/knowledge/hooks/use-knowledge-files";
import {
  EffectChainEditor,
  EffectPicker,
  TransitionEditor,
  type ClipEffect,
  type ClipTransition,
  type EffectPackageInfo,
  type PickerKind,
} from "./compose-effects";
import {
  clampHeadTrim,
  clampKeyMove,
  clampMove,
  clampTailTrim,
  clampTransform,
  KEY_HAIR,
  keyAt,
  MIN_CLIP_SECONDS,
  snapToFrame,
  tickStep,
  type ClipKey,
} from "./compose-timeline";

/** Extensions the backend accepts, mirrored here only to pick the form fields. */
const IMAGE_EXTS = ["png", "jpg", "jpeg", "gif", "webp"];
const VIDEO_EXTS = ["mp4", "webm", "mov", "m4v"];
const AUDIO_EXTS = ["wav", "m4a", "mp3", "aac", "ogg", "oga", "flac"];

/** The preview canvas (the caller sizes it — a full frame is megabytes of RGBA). */
const PREVIEW_WIDTH = 480;
const PREVIEW_HEIGHT = 270;
/** A paused scrub redraws after the playhead settles this long. */
const SCRUB_DEBOUNCE_MS = 120;

/** One keyframe being dragged along its dope-sheet lane. */
interface KeyDragState {
  clipId: string;
  property: string;
  from: number;
  to: number;
  value: number;
  ease: ClipKey["ease"];
  startX: number;
  width: number;
  seconds: number;
}
/** Lane rows are fixed-height so drag-over-row lane targeting is exact. */
const LANE_ROW_PX = 28;

/** A picture-placement field the inspector edits (each is keyable). */
type TransformField = "offsetX" | "offsetY" | "scale" | "rotation" | "opacity";

/** The selected-clip inspector tabs: placement/keyframes, visual chain, audio chain. */
type InspectorTab = "adjust" | "effects" | "audio";

/** The placement inputs: the doc-held ranges and a sensible step each. */
const TRANSFORM_FIELDS: Array<{
  field: TransformField;
  key: TranslationKey;
  min: number;
  max: number;
  step: number;
}> = [
  { field: "offsetX", key: "composeGenerator.offsetX", min: -3, max: 3, step: 0.05 },
  { field: "offsetY", key: "composeGenerator.offsetY", min: -3, max: 3, step: 0.05 },
  { field: "scale", key: "composeGenerator.scale", min: 0.05, max: 8, step: 0.1 },
  { field: "rotation", key: "composeGenerator.rotation", min: -180, max: 180, step: 1 },
  { field: "opacity", key: "composeGenerator.opacity", min: 0, max: 1, step: 0.05 },
];

/** The cubic-bezier presets the keyframe inspector offers (linear first). */
const EASE_PRESETS = [
  { id: "linear", label: "composeGenerator.easeLinear", ease: { x1: 0, y1: 0, x2: 1, y2: 1 } },
  { id: "soft", label: "composeGenerator.easeSoft", ease: { x1: 0.25, y1: 0.1, x2: 0.25, y2: 1 } },
  { id: "easeIn", label: "composeGenerator.easeIn", ease: { x1: 0.42, y1: 0, x2: 1, y2: 1 } },
  { id: "easeOut", label: "composeGenerator.easeOut", ease: { x1: 0, y1: 0, x2: 0.58, y2: 1 } },
] as const satisfies ReadonlyArray<{
  id: string;
  label: TranslationKey;
  ease: { x1: number; y1: number; x2: number; y2: number };
}>;

/** Which preset a key's stored curve matches (or null when custom). */
function easePresetOf(ease: { x1: number; y1: number; x2: number; y2: number } | null | undefined): string | null {
  if (!ease) return "linear";
  const hit = EASE_PRESETS.find(
    (preset) =>
      Math.abs(preset.ease.x1 - ease.x1) < 1e-6 &&
      Math.abs(preset.ease.y1 - ease.y1) < 1e-6 &&
      Math.abs(preset.ease.x2 - ease.x2) < 1e-6 &&
      Math.abs(preset.ease.y2 - ease.y2) < 1e-6,
  );
  return hit ? hit.id : "custom";
}

/** One `media_compose_status` answer. */
interface ComposeStatus {
  supported: boolean;
  codecs: string[];
  previewsOnCpu: boolean;
}

/** One inspected clip — the seam's `ClipInfo`. */
interface ClipRow {
  id: string;
  lane: string;
  start: number;
  seconds: number;
  kind: string;
  name: string;
  media: string | null;
  /** Constant pace (source per timeline); null for a keyed ramp. */
  speed: number | null;
  /** Source seconds the window starts at; null when unknown. */
  sourceIn: number | null;
  transform: {
    offsetX: number;
    offsetY: number;
    scale: number;
    rotation: number;
    opacity: number;
    keys: ClipKey[];
  };
  effects: ClipEffect[];
  transition: ClipTransition | null;
  audioFilters: ClipEffect[];
}

/** One `media_compose_*` project inspection (the Rust `ProjectInfo`). */
interface ProjectInfo {
  timelines: Array<{ id: string; name: string; showing: boolean }>;
  showing: string | null;
  width: number;
  height: number;
  fps: number;
  endSeconds: number;
  lanes: Array<{ id: string; order: string; visible: boolean; muted: boolean }>;
  clips: ClipRow[];
  media: Array<{ id: string; name: string; kind: string; seconds: number | null; hasSound: boolean }>;
}

/** One live editing gesture on the strip. */
type DragMode = "move" | "head" | "tail";

interface DragState {
  clipId: string;
  mode: DragMode;
  startX: number;
  dt: number;
  laneId: string;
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
  standalone = false,
  t,
}: {
  children?: React.ReactNode;
  info: { width: number; height: number; fps: number } | null;
  onOpenChange: (next: boolean) => void;
  open: boolean;
  standalone?: boolean;
  t: (key: "composeGenerator.title") => string;
}) {
  const heading = (
    <div
      className={`flex w-full items-center justify-between rounded-[8px] border px-3 py-2 text-left text-[0.8125rem] font-medium ${standalone ? "text-base" : ""}`}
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
      {!standalone && <Icon name={open ? "chevron-up" : "chevron-down"} className="size-4 opacity-60" />}
    </div>
  );
  if (standalone)
    return (
      <section className="flex flex-col gap-3">
        {heading}
        {children}
      </section>
    );
  return (
    <Collapsible onOpenChange={onOpenChange} open={open}>
      <CollapsibleTrigger asChild>
        <button className="w-full text-left" type="button">
          {heading}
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
export function TimelineSection({ standalone = false }: { standalone?: boolean } = {}) {
  if (platform.target !== "desktop") return null;
  return <TimelineEditor standalone={standalone} />;
}

function TimelineEditor({ standalone }: { standalone: boolean }) {
  const { t } = useI18n();
  const { files, loaded: mediaLoaded, unavailable: mediaUnavailable } = useKnowledgeFiles(true);
  const [open, setOpen] = useState(standalone);
  const [supported, setSupported] = useState<boolean | null>(null);
  const [projectDialog, setProjectDialog] = useState(false);
  const [exportDialog, setExportDialog] = useState(false);
  const [projectDraft, setProjectDraft] = useState({ name: "timeline", width: "1280", height: "720", fps: "30" });
  const [exportDraft, setExportDraft] = useState({
    width: "",
    height: "",
    fps: "",
    crf: "23",
    preset: "medium",
    codec: "h264",
    tenBit: false,
    rateMode: "vbr",
    bitrate: "",
    colorRange: "limited",
    hdr: false,
  });
  const [snapEnabled, setSnapEnabled] = useState(true);
  const [zoom, setZoom] = useState(1);
  const [undoStack, setUndoStack] = useState<string[]>([]);
  const [redoStack, setRedoStack] = useState<string[]>([]);
  const [codecs, setCodecs] = useState<string[]>([]);
  const [renaming, setRenaming] = useState<{ id: string; name: string } | null>(null);
  const [documentText, setDocumentText] = useState<string | null>(null);
  const [info, setInfo] = useState<ProjectInfo | null>(null);
  const [added, setAdded] = useState<AddedMedia[]>([]);
  const [browserTab, setBrowserTab] = useState<"media" | "effects" | "transitions" | "audio">("media");
  const [catalog, setCatalog] = useState<EffectPackageInfo[] | null>(null);
  const [selectedClipId, setSelectedClipId] = useState<string | null>(null);
  /** The live drag gesture; `dragRef` mirrors it for the pointer handlers. */
  const [drag, setDrag] = useState<DragState | null>(null);
  const dragRef = useRef<DragState | null>(null);
  /** The live keyframe move gesture (dope sheet). */
  const [keyDrag, setKeyDrag] = useState<KeyDragState | null>(null);
  const keyDragRef = useRef<KeyDragState | null>(null);
  const seekingRef = useRef(false);
  const lanesRef = useRef<HTMLDivElement | null>(null);
  const rulerRef = useRef<HTMLDivElement | null>(null);
  const [speedDraft, setSpeedDraft] = useState("");
  const [inspectorTab, setInspectorTab] = useState<InspectorTab>("adjust");
  const [transformDrafts, setTransformDrafts] = useState({
    offsetX: "",
    offsetY: "",
    scale: "",
    rotation: "",
    opacity: "",
  });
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
  /** One element per sounding clip, synced to the playhead: a video's own
   *  sound and a voiceover layer play together, each from its clip-local
   *  offset, and pause when the playhead leaves their window. */
  const audioElsRef = useRef<Map<string, HTMLAudioElement>>(new Map());
  /** Library bytes per sounding file, fetched once per file. */
  const audioUrlsRef = useRef<Map<string, string>>(new Map());
  const frameBusyRef = useRef(false);
  const controlRef = useRef<StreamControl | null>(null);
  const docRef = useRef<string | null>(null);
  const applyChainRef = useRef<Promise<void>>(Promise.resolve());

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
      setCodecs(status.codecs);
      if (status.codecs.length > 0) {
        setExportDraft((draft) =>
          status.codecs.includes(draft.codec) ? draft : { ...draft, codec: status.codecs[0] },
        );
      }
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
        if (document !== outcome.document) {
          setUndoStack((stack) => [...stack.slice(-49), document]);
          setRedoStack([]);
        }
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
    const options = {
      name: projectDraft.name.trim() || "timeline",
      width: Number(projectDraft.width),
      height: Number(projectDraft.height),
      fps: Number(projectDraft.fps),
    };
    if (
      ![options.width, options.height, options.fps].every(Number.isFinite) ||
      options.width < 1 ||
      options.height < 1 ||
      options.fps <= 0
    )
      return;
    setBusy(true);
    setError(null);
    setResult(null);
    try {
      const outcome = await call<{ document: string; info: ProjectInfo }>("media_compose_create", {
        options,
      });
      docRef.current = outcome.document;
      setDocumentText(outcome.document);
      setInfo(outcome.info);
      setSelectedClipId(null);
      setAdded([]);
      setTime(0);
      setUndoStack([]);
      setRedoStack([]);
      setProjectDialog(false);
    } catch (failure) {
      setError(errText(failure));
    } finally {
      setBusy(false);
    }
  };

  /** Add a Library file to the project media pool and place its first clip. */
  const addMediaFile = async (fileId: string, at = 0) => {
    if (!documentText || busy) return;
    const existing = added.find((item) => item.fileId === fileId);
    if (existing) {
      await addExistingMedia(existing.mediaId, at);
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const outcome = await call<{ document: string; info: ProjectInfo; results: Array<{ created: string | null }> }>(
        "media_compose_add_media",
        { request: { document: documentText, fileId } },
      );
      const mediaId = outcome.results[0]?.created;
      if (!mediaId) throw new Error(t("composeGenerator.addFailed"));
      const before = docRef.current;
      if (before) setUndoStack((stack) => [...stack.slice(-49), before]);
      setRedoStack([]);
      setAdded((prev) => [...prev, { fileId, mediaId, name: byId.get(fileId)?.originalName ?? fileId }]);
      docRef.current = outcome.document;
      setDocumentText(outcome.document);
      setInfo(outcome.info);
      await applyEdits([{ op: "addClipAtFirstFree", media: mediaId, start: at }]);
    } catch (failure) {
      setError(errText(failure));
    } finally {
      setBusy(false);
    }
  };

  const addExistingMedia = async (mediaId: string, at = 0) => {
    if (!documentText || busy) return;
    await applyEdits([{ op: "addClipAtFirstFree", media: mediaId, start: at }]);
  };

  const startMediaDrag = (event: React.DragEvent, type: "file" | "media", id: string) => {
    event.dataTransfer.effectAllowed = "copy";
    event.dataTransfer.setData(`application/x-kawai-compose-${type}`, id);
  };

  const dropMedia = (event: React.DragEvent<HTMLDivElement>) => {
    event.preventDefault();
    const fileId = event.dataTransfer.getData("application/x-kawai-compose-file");
    const mediaId = event.dataTransfer.getData("application/x-kawai-compose-media");
    const rect = event.currentTarget.getBoundingClientRect();
    if (rect.width <= 0) return;
    const rawAt = Math.max(0, Math.min(endSeconds, ((event.clientX - rect.left) / rect.width) * endSeconds));
    const at = snapEnabled ? snapToFrame(rawAt, info?.fps ?? 30) : rawAt;
    if (fileId) void addMediaFile(fileId, at);
    else if (mediaId) void addExistingMedia(mediaId, at);
  };

  const removeClip = (clipId: string) => {
    void applyEdits([{ op: "removeClips", items: [clipId], ripple: true }]);
  };

  // ── strip gestures ──────────────────────────────────────────────────────

  /** Timeline seconds per screen pixel, measured on the ruler track. */
  const secondsPerPx = () => {
    const rect = rulerRef.current?.getBoundingClientRect();
    const end = Math.max(info?.endSeconds ?? 0, 0.1);
    return rect && rect.width > 0 ? end / rect.width : 0;
  };

  /** One edit op per gesture, committed on pointer-up. */
  const commitDrag = (state: DragState) => {
    const clip = info?.clips.find((c) => c.id === state.clipId);
    if (!clip) return;
    const fps = info?.fps ?? 30;
    if (state.mode === "move") {
      const rawStart = clampMove(clip.start, state.dt);
      const start = snapEnabled ? snapToFrame(rawStart, fps) : rawStart;
      const lane = state.laneId !== clip.lane ? state.laneId : null;
      if (start !== clip.start || lane) {
        void applyEdits([{ op: "moveClips", moves: [{ item: clip.id, start, ...(lane ? { lane } : {}) }] }]);
      }
      return;
    }
    const media = clip.media != null ? info?.media.find((m) => m.id === clip.media) : null;
    const dt =
      state.mode === "head"
        ? snapEnabled
          ? snapToFrame(clampHeadTrim(state.dt, clip), fps)
          : clampHeadTrim(state.dt, clip)
        : snapEnabled
          ? snapToFrame(clampTailTrim(state.dt, clip, media?.seconds ?? null), fps)
          : clampTailTrim(state.dt, clip, media?.seconds ?? null);
    if (dt !== 0) {
      void applyEdits([{ op: "trimClip", item: clip.id, edge: state.mode, delta: dt, ripple: false }]);
    }
  };

  const beginClipDrag = (e: React.PointerEvent, clip: ClipRow, mode: DragMode) => {
    stopPlayback();
    e.currentTarget.setPointerCapture(e.pointerId);
    setSelectedClipId(clip.id);
    setDragState({ clipId: clip.id, mode, startX: e.clientX, dt: 0, laneId: clip.lane });
  };

  const onDragMove = (e: React.PointerEvent) => {
    const state = dragRef.current;
    if (!state) return;
    const perPx = secondsPerPx();
    if (perPx <= 0) return;
    const dt = (e.clientX - state.startX) * perPx;
    let laneId = state.laneId;
    if (state.mode === "move" && lanesRef.current && info) {
      const rows = lanesRef.current.getBoundingClientRect();
      const index = Math.min(info.lanes.length - 1, Math.max(0, Math.floor((e.clientY - rows.top) / LANE_ROW_PX)));
      laneId = info.lanes[index]?.id ?? laneId;
    }
    setDragState({ ...state, dt, laneId });
  };

  const endDrag = () => {
    const state = dragRef.current;
    setDragState(null);
    if (state) commitDrag(state);
  };

  const setDragState = (next: DragState | null) => {
    dragRef.current = next;
    setDrag(next);
  };

  const seekTo = (clientX: number, el: HTMLElement) => {
    const rect = el.getBoundingClientRect();
    if (rect.width <= 0) return;
    const end = Math.max(info?.endSeconds ?? 0, 0.1);
    const at = Math.min(end, Math.max(0, ((clientX - rect.left) / rect.width) * end));
    setTime(snapEnabled ? snapToFrame(at, info?.fps ?? 30) : at);
  };

  const beginSeek = (e: React.PointerEvent<HTMLDivElement>) => {
    if ((e.target as HTMLElement).closest("[data-clip]")) return;
    stopPlayback();
    e.currentTarget.setPointerCapture(e.pointerId);
    seekingRef.current = true;
    seekTo(e.clientX, e.currentTarget);
  };

  const onSeekMove = (e: React.PointerEvent<HTMLDivElement>) => {
    if (seekingRef.current) seekTo(e.clientX, e.currentTarget);
  };

  const endSeek = () => {
    seekingRef.current = false;
  };

  // ── preview audio ───────────────────────────────────────────────────────
  const pauseAllAudio = useCallback(() => {
    for (const el of audioElsRef.current.values()) el.pause();
  }, []);

  /** The media's bytes as a data URL, fetched from the Library once per file. */
  const loadAudioUrl = useCallback(async (fileId: string): Promise<string | null> => {
    const cached = audioUrlsRef.current.get(fileId);
    if (cached) return cached;
    try {
      const bytes = await call<{ mime: string; dataBase64: string }>("office_read_file", { fileId });
      const url = `data:${bytes.mime};base64,${bytes.dataBase64}`;
      audioUrlsRef.current.set(fileId, url);
      return url;
    } catch {
      // No bytes then; that layer stays silent while the preview plays.
      return null;
    }
  }, []);

  /** Sync every sounding clip to the playhead `at`: play the ones it
   *  overlaps (from the clip-local moment, drift-corrected), pause the rest. */
  const syncAudio = useCallback(
    async (at: number) => {
      for (const clip of info?.clips ?? []) {
        const media = clip.media != null ? info?.media.find((m) => m.id === clip.media) : null;
        const entry = media ? added.find((a) => a.mediaId === media.id) : undefined;
        if (!media?.hasSound || !entry || clip.seconds <= 0) continue;
        const local = at - clip.start;
        const active = local >= 0 && local < clip.seconds;
        const el = audioElsRef.current.get(clip.id) ?? new Audio();
        audioElsRef.current.set(clip.id, el);
        if (!active) {
          el.pause();
          continue;
        }
        const url = audioUrlsRef.current.get(entry.fileId) ?? (await loadAudioUrl(entry.fileId));
        if (!url) continue;
        if (el.dataset.src !== url) {
          el.src = url;
          el.dataset.src = url;
        }
        if (el.paused || Math.abs(el.currentTime - local) > 0.25) {
          el.currentTime = Math.max(local, 0);
        }
        void el.play().catch(() => {});
      }
    },
    [info, added, loadAudioUrl],
  );

  // ── clip effects ────────────────────────────────────────────────────────
  const selectedClip = info?.clips.find((clip) => clip.id === selectedClipId) ?? null;

  const wireEffects = (effects: ClipEffect[]) =>
    effects.map((effect) => ({
      id: effect.id,
      package: effect.package,
      enabled: effect.enabled,
      params: effect.params,
    }));

  const commitVisual = (effects: ClipEffect[]) => {
    if (!selectedClip) return;
    void applyEdits([{ op: "setClipEffects", item: selectedClip.id, effects: wireEffects(effects) }]);
  };
  const commitAudio = (filters: ClipEffect[]) => {
    if (!selectedClip) return;
    void applyEdits([{ op: "setClipAudioFilters", item: selectedClip.id, filters: wireEffects(filters) }]);
  };
  const commitTransition = (transition: ClipTransition | null) => {
    if (!selectedClip) return;
    void applyEdits([
      {
        op: "setClipTransition",
        item: selectedClip.id,
        effect: transition ? wireEffects([transition])[0] : null,
        seconds: transition?.seconds ?? 0.5,
      },
    ]);
  };
  const pickEffect = (pkg: EffectPackageInfo, kind: PickerKind) => {
    if (!selectedClip) return;
    const fresh: ClipEffect = { id: "", package: pkg.id, enabled: true, params: {} };
    if (kind === "audio") commitAudio([...selectedClip.audioFilters, fresh]);
    else if (kind === "transition") commitTransition({ ...fresh, seconds: 0.5 });
    else commitVisual([...selectedClip.effects, fresh]);
  };

  // ── clip inspector: split, speed, placement ─────────────────────────────
  const canSplit =
    selectedClip != null &&
    time > selectedClip.start + MIN_CLIP_SECONDS &&
    time < selectedClip.start + selectedClip.seconds - MIN_CLIP_SECONDS;

  const splitAtPlayhead = () => {
    if (!selectedClip || !canSplit) return;
    void applyEdits([{ op: "splitClips", items: [selectedClip.id], at: snapToFrame(time, info?.fps ?? 30) }]);
  };

  const commitSpeed = () => {
    if (!selectedClip) return;
    const value = Number(speedDraft);
    if (!Number.isFinite(value) || value <= 0) return;
    if (Math.abs(value - (selectedClip.speed ?? 1)) < 1e-4) return;
    void applyEdits([
      { op: "setClipSpeed", item: selectedClip.id, speed: Math.min(16, Math.max(1 / 16, value)), ripple: false },
    ]);
  };

  const commitTransformField = (field: TransformField) => {
    if (!selectedClip) return;
    const raw = Number(transformDrafts[field]);
    if (!Number.isFinite(raw)) return;
    const value = clampTransform(field, raw);
    void applyEdits([
      field === "opacity"
        ? { op: "setClipOpacity", item: selectedClip.id, opacity: value }
        : { op: "setClipTransform", item: selectedClip.id, [field]: value },
    ]);
  };

  // ── keyframes: the playhead plants or lifts one key per field ───────────
  /** The playhead as seconds into the selected clip's window, or null when
   *  it stands outside the clip (no key ops then). */
  const keyTime =
    selectedClip != null && time >= selectedClip.start && time <= selectedClip.start + selectedClip.seconds
      ? time - selectedClip.start
      : null;

  const toggleKey = (field: TransformField) => {
    if (!selectedClip || keyTime == null) return;
    const existing = keyAt(selectedClip.transform.keys, field, keyTime);
    if (existing) {
      void applyEdits([{ op: "clearClipKey", item: selectedClip.id, property: field, at: existing.at }]);
      return;
    }
    const shown = selectedClip.transform[field];
    const raw = Number(transformDrafts[field]);
    const value = clampTransform(field, Number.isFinite(raw) ? raw : shown);
    void applyEdits([
      {
        op: "setClipKey",
        item: selectedClip.id,
        property: field,
        at: keyTime,
        value,
        ease: { x1: 0, y1: 0, x2: 1, y2: 1 },
      },
    ]);
  };

  const clearClipKeys = () => {
    if (!selectedClip) return;
    const keyed = [...new Set(selectedClip.transform.keys.map((key) => key.property))];
    if (keyed.length === 0) return;
    void applyEdits(keyed.map((property) => ({ op: "clearClipKeys", item: selectedClip.id, property })));
  };

  const removeKey = (key: ClipKey) => {
    if (!selectedClip) return;
    void applyEdits([{ op: "clearClipKey", item: selectedClip.id, property: key.property, at: key.at }]);
  };

  const beginKeyDrag = (event: React.PointerEvent<HTMLButtonElement>, key: ClipKey) => {
    if (!selectedClip || busy || event.button !== 0) return;
    event.stopPropagation();
    event.preventDefault();
    const track = event.currentTarget.parentElement;
    const width = track?.getBoundingClientRect().width ?? 0;
    if (width <= 0) return;
    event.currentTarget.setPointerCapture(event.pointerId);
    const next: KeyDragState = {
      clipId: selectedClip.id,
      property: key.property,
      from: key.at,
      to: key.at,
      value: key.value,
      ease: key.ease,
      startX: event.clientX,
      width,
      seconds: selectedClip.seconds,
    };
    keyDragRef.current = next;
    setKeyDrag(next);
  };

  const moveKeyDrag = (event: React.PointerEvent<HTMLButtonElement>) => {
    const current = keyDragRef.current;
    if (!current) return;
    let to = clampKeyMove(
      current.from,
      ((event.clientX - current.startX) / current.width) * current.seconds,
      current.seconds,
    );
    if (snapEnabled) to = Math.min(current.seconds, snapToFrame(to, info?.fps ?? 30));
    const next = { ...current, to };
    keyDragRef.current = next;
    setKeyDrag(next);
  };

  const endKeyDrag = (event: React.PointerEvent<HTMLButtonElement>) => {
    const current = keyDragRef.current;
    if (!current) return;
    keyDragRef.current = null;
    setKeyDrag(null);
    if (event.currentTarget.hasPointerCapture(event.pointerId))
      event.currentTarget.releasePointerCapture(event.pointerId);
    if (Math.abs(current.to - current.from) <= KEY_HAIR) {
      setTime(snapToFrame((selectedClip?.start ?? 0) + current.from, info?.fps ?? 30));
      return;
    }
    void applyEdits([
      {
        op: "batch",
        edits: [
          { op: "clearClipKey", item: current.clipId, property: current.property, at: current.from },
          {
            op: "setClipKey",
            item: current.clipId,
            property: current.property,
            at: current.to,
            value: current.value,
            ease: current.ease ?? undefined,
          },
        ],
      },
    ]);
  };

  const cancelKeyDrag = () => {
    keyDragRef.current = null;
    setKeyDrag(null);
  };

  // The inspector drafts follow the selected clip and its refreshed values
  // (the projection is a fresh object on every apply).
  useEffect(() => {
    setSpeedDraft(selectedClip ? String(Math.round((selectedClip.speed ?? 1) * 1000) / 1000) : "");
  }, [selectedClip]);

  // biome-ignore lint/correctness/useExhaustiveDependencies: selectedClipId is the TRIGGER — a new selection clears any in-flight key drag
  useEffect(() => {
    keyDragRef.current = null;
    setKeyDrag(null);
  }, [selectedClipId]);

  useEffect(() => {
    const placement = selectedClip?.transform;
    setTransformDrafts(
      placement
        ? {
            offsetX: String(Math.round(placement.offsetX * 1000) / 1000),
            offsetY: String(Math.round(placement.offsetY * 1000) / 1000),
            scale: String(Math.round(placement.scale * 1000) / 1000),
            rotation: String(Math.round(placement.rotation * 1000) / 1000),
            opacity: String(Math.round(placement.opacity * 1000) / 1000),
          }
        : { offsetX: "", offsetY: "", scale: "", rotation: "", opacity: "" },
    );
  }, [selectedClip]);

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
          pauseAllAudio();
          return end;
        }
        void requestFrame(next, documentText);
        void syncAudio(next);
        return next;
      });
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [playing, documentText, info?.endSeconds, requestFrame, syncAudio, pauseAllAudio]);

  const togglePlay = () => {
    if (playing) {
      setPlaying(false);
      pauseAllAudio();
      return;
    }
    setPlaying(true);
    void syncAudio(time);
  };

  const exportProject = () => {
    if (!documentText || exporting) return;
    const width = Number(exportDraft.width || info?.width || 1280);
    const height = Number(exportDraft.height || info?.height || 720);
    const fps = Number(exportDraft.fps || info?.fps || 30);
    const crf = Number(exportDraft.crf);
    const bitrate = exportDraft.bitrate ? Number(exportDraft.bitrate) : 0;
    if (
      ![width, height, fps, crf, bitrate].every(Number.isFinite) ||
      width < 1 ||
      height < 1 ||
      fps <= 0 ||
      crf < 0 ||
      crf > 51 ||
      bitrate < 0
    )
      return;
    setExportDialog(false);
    setExporting(true);
    setProgress(null);
    setError(null);
    setResult(null);
    setPlaying(false);
    pauseAllAudio();
    controlRef.current = streamOperation<ComposeEvent>(
      "media_compose_render",
      {
        document: documentText,
        request: {
          output: "",
          width,
          height,
          fps,
          crf,
          preset: exportDraft.preset,
          codec: exportDraft.codec,
          tenBit: exportDraft.tenBit,
          rateMode: exportDraft.rateMode,
          bitrateKbps: bitrate || undefined,
          colorRange: exportDraft.colorRange,
          hdr: exportDraft.hdr,
        },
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

  const restoreHistory = async (direction: "undo" | "redo") => {
    const isUndo = direction === "undo";
    const stack = isUndo ? undoStack : redoStack;
    const target = stack[stack.length - 1];
    const current = docRef.current;
    if (!target || !current) return;
    const remaining = stack.slice(0, -1);
    const opposite = isUndo ? redoStack : undoStack;
    const setRemaining = isUndo ? setUndoStack : setRedoStack;
    const setOpposite = isUndo ? setRedoStack : setUndoStack;
    setRemaining(remaining);
    setOpposite([...opposite, current]);
    setBusy(true);
    try {
      const inspected = await call<ProjectInfo>("media_compose_inspect", { document: target });
      docRef.current = target;
      setDocumentText(target);
      setInfo(inspected);
      setSelectedClipId(null);
    } catch (failure) {
      setRemaining(stack);
      setOpposite(opposite);
      setError(errText(failure));
    } finally {
      setBusy(false);
    }
  };

  const stopExport = () => {
    controlRef.current?.cancel();
    controlRef.current = null;
    setExporting(false);
    setProgress(null);
  };

  const stopPlayback = () => {
    setPlaying(false);
    pauseAllAudio();
  };

  // ── strip projection ────────────────────────────────────────────────────
  const endSeconds = Math.max(info?.endSeconds ?? 0, 0.1);
  const timePct = Math.min(time / endSeconds, 1);
  const tickStepSeconds = tickStep(endSeconds);
  const rulerTicks: number[] = [];
  for (let at = 0; at <= endSeconds + 1e-9; at += tickStepSeconds) rulerTicks.push(Math.round(at * 100) / 100);

  /** The clip as the live drag shows it; the info projection otherwise. */
  const shownClip = (clip: ClipRow): ClipRow => {
    if (!drag || drag.clipId !== clip.id || drag.dt === 0) return clip;
    const fps = info?.fps ?? 30;
    if (drag.mode === "move") {
      return { ...clip, start: snapToFrame(clampMove(clip.start, drag.dt), fps), lane: drag.laneId };
    }
    if (drag.mode === "head") {
      const dt = snapToFrame(clampHeadTrim(drag.dt, clip), fps);
      return {
        ...clip,
        start: snapToFrame(clip.start + dt, fps),
        seconds: Math.max(MIN_CLIP_SECONDS, clip.seconds - dt),
      };
    }
    const media = clip.media != null ? info?.media.find((m) => m.id === clip.media) : null;
    const dt = snapToFrame(clampTailTrim(drag.dt, clip, media?.seconds ?? null), fps);
    return { ...clip, seconds: Math.max(MIN_CLIP_SECONDS, clip.seconds + dt) };
  };

  const isAudioClip = (clip: ClipRow) =>
    clip.kind === "soundLayer" ||
    (clip.media != null && info?.media.find((m) => m.id === clip.media)?.kind === "audio");

  /** Clips whose picture placement (and its keys) the panel can edit. */
  const isPicturable = (clip: ClipRow) =>
    clip.kind === "title" ||
    clip.kind === "shape" ||
    (clip.kind === "media" && clip.media != null && info?.media.find((m) => m.id === clip.media)?.kind !== "audio");

  const showTransform = selectedClip != null && isPicturable(selectedClip);
  const Content: React.ElementType = standalone ? "div" : CollapsibleContent;

  /** The clip's keyframes as strip markers: one per moment, first field
   *  named. Empty when the placement is constant. */
  const keyMarkers = (clip: ClipRow): ClipKey[] => {
    if (!isPicturable(clip)) return [];
    const seen = new Map<string, ClipKey>();
    for (const key of clip.transform.keys) {
      const spot = key.at.toFixed(3);
      if (!seen.has(spot)) seen.set(spot, key);
    }
    return [...seen.values()];
  };

  return (
    <SectionShell
      info={info ? { width: info.width, height: info.height, fps: info.fps } : null}
      onOpenChange={setOpen}
      open={open}
      standalone={standalone}
      t={t}
    >
      <Content className="flex flex-col gap-3 pt-3">
        <p className="text-muted-foreground text-xs">{t("composeGenerator.hint")}</p>
        {supported === false && <p className="text-muted-foreground text-xs">{t("composeGenerator.unsupported")}</p>}

        {!documentText ? (
          <Button disabled={busy || supported === false} onClick={() => void createProject()} type="button">
            {busy ? <Spinner className="size-4" /> : <Icon name="plus" className="size-4" />}
            {t("composeGenerator.newProject")}
          </Button>
        ) : (
          <>
            <div className="flex flex-wrap items-center gap-1.5 rounded-[8px] border p-1.5">
              <div className="flex min-w-0 flex-1 gap-1 overflow-x-auto">
                {(info?.timelines ?? []).map((timeline, index) => (
                  <div className="flex shrink-0 items-center gap-1" key={timeline.id}>
                    <Button
                      aria-pressed={timeline.showing}
                      onClick={() => void applyEdits([{ op: "selectTimeline", sequence: timeline.id }])}
                      size="sm"
                      type="button"
                      variant={timeline.showing ? "secondary" : "ghost"}
                    >
                      {timeline.name}
                    </Button>
                    <Button
                      aria-label={t("composeGenerator.renameTimeline")}
                      disabled={busy}
                      onClick={() => setRenaming({ id: timeline.id, name: timeline.name })}
                      size="icon"
                      type="button"
                      variant="ghost"
                    >
                      <Icon className="size-3" name="pencil" />
                    </Button>
                    <Button
                      aria-label={t("composeGenerator.moveTimeline")}
                      disabled={busy || index === 0}
                      onClick={() => void applyEdits([{ op: "moveTimeline", sequence: timeline.id, index: index - 1 }])}
                      size="icon"
                      type="button"
                      variant="ghost"
                    >
                      <Icon className="size-3" name="arrow-left" />
                    </Button>
                    <Button
                      aria-label={t("composeGenerator.removeTimeline")}
                      disabled={busy || (info?.timelines.length ?? 0) < 2}
                      onClick={() => void applyEdits([{ op: "removeTimeline", sequence: timeline.id }])}
                      size="icon"
                      type="button"
                      variant="ghost"
                    >
                      <Icon className="size-3" name="x" />
                    </Button>
                  </div>
                ))}
              </div>
              <Button
                disabled={busy}
                onClick={() => void applyEdits([{ op: "addTimeline" }])}
                size="sm"
                type="button"
                variant="outline"
              >
                <Icon className="size-3" name="plus" />
                {t("composeGenerator.addTimeline")}
              </Button>
              <Button
                aria-label={t("composeGenerator.undo")}
                disabled={busy || undoStack.length === 0}
                onClick={() => void restoreHistory("undo")}
                size="icon"
                type="button"
                variant="ghost"
              >
                <Icon className="size-3.5" name="undo-2" />
              </Button>
              <Button
                aria-label={t("composeGenerator.redo")}
                disabled={busy || redoStack.length === 0}
                onClick={() => void restoreHistory("redo")}
                size="icon"
                type="button"
                variant="ghost"
              >
                <Icon className="size-3.5" name="redo-2" />
              </Button>
              <Button
                onClick={() => {
                  setProjectDraft({
                    name: info?.timelines.find((item) => item.showing)?.name ?? "timeline",
                    width: String(info?.width ?? 1280),
                    height: String(info?.height ?? 720),
                    fps: String(info?.fps ?? 30),
                  });
                  setProjectDialog(true);
                }}
                size="sm"
                type="button"
                variant="outline"
              >
                {t("composeGenerator.projectSettings")}
              </Button>
            </div>

            <div className="grid min-w-0 gap-2 lg:grid-cols-[minmax(0,13rem)_minmax(0,1fr)_minmax(0,16rem)]">
              <aside className="flex min-w-0 flex-col gap-2 rounded-[8px] border p-2">
                <Label className="text-muted-foreground text-xs font-medium">
                  {t("composeGenerator.mediaBrowser")}
                </Label>
                <Tabs onValueChange={(value) => setBrowserTab(value as typeof browserTab)} value={browserTab}>
                  <TabsList className="grid h-auto w-full grid-cols-2" variant="line">
                    <TabsTrigger className="px-1 text-xs" value="media">
                      {t("composeGenerator.browserMedia")}
                    </TabsTrigger>
                    <TabsTrigger className="px-1 text-xs" value="effects">
                      {t("composeGenerator.browserEffects")}
                    </TabsTrigger>
                    <TabsTrigger className="px-1 text-xs" value="transitions">
                      {t("composeGenerator.browserTransitions")}
                    </TabsTrigger>
                    <TabsTrigger className="px-1 text-xs" value="audio">
                      {t("composeGenerator.browserAudio")}
                    </TabsTrigger>
                  </TabsList>
                  <TabsContent className="flex flex-col gap-2" value="media">
                    <div className="flex flex-col gap-1">
                      <Label className="text-muted-foreground text-xs">{t("composeGenerator.projectMedia")}</Label>
                      {info?.media.length ? (
                        info.media.map((media) => (
                          // biome-ignore lint/a11y/noStaticElementInteractions: drag-to-timeline row; keyboard add is the nested Button
                          <div
                            className="flex min-w-0 items-center gap-1 rounded border px-1.5 py-1"
                            draggable
                            onDragStart={(event) => startMediaDrag(event, "media", media.id)}
                            key={media.id}
                          >
                            <span className="min-w-0 flex-1 truncate text-xs" title={media.name}>
                              {media.name}
                            </span>
                            <Button
                              aria-label={t("composeGenerator.addClip")}
                              disabled={busy}
                              onClick={() => void addExistingMedia(media.id)}
                              size="icon"
                              type="button"
                              variant="ghost"
                            >
                              <Icon className="size-3" name="plus" />
                            </Button>
                          </div>
                        ))
                      ) : (
                        <p className="text-muted-foreground text-xs">{t("composeGenerator.noProjectMedia")}</p>
                      )}
                    </div>
                    <div className="flex flex-col gap-1">
                      <Label className="text-muted-foreground text-xs">{t("composeGenerator.libraryMedia")}</Label>
                      {!mediaLoaded && (
                        <p className="text-muted-foreground text-xs">{t("composeGenerator.mediaLoading")}</p>
                      )}
                      {mediaUnavailable && (
                        <p className="text-muted-foreground text-xs">{t("composeGenerator.mediaUnavailable")}</p>
                      )}
                      {mediaLoaded && !mediaUnavailable && mediaFiles.length === 0 && (
                        <p className="text-muted-foreground text-xs">{t("composeGenerator.noLibrary")}</p>
                      )}
                      {mediaFiles.map((file) => (
                        // biome-ignore lint/a11y/noStaticElementInteractions: drag-to-timeline row; keyboard add is the nested Button
                        <div
                          className="flex min-w-0 items-center gap-1 rounded border px-1.5 py-1"
                          draggable
                          onDragStart={(event) => startMediaDrag(event, "file", file.id)}
                          key={file.id}
                        >
                          <span className="min-w-0 flex-1 truncate text-xs" title={file.originalName}>
                            {file.originalName}
                          </span>
                          <Button
                            aria-label={t("composeGenerator.addClip")}
                            disabled={busy}
                            onClick={() => void addMediaFile(file.id)}
                            size="icon"
                            type="button"
                            variant="ghost"
                          >
                            <Icon className="size-3" name="plus" />
                          </Button>
                        </div>
                      ))}
                    </div>
                  </TabsContent>
                  {(["effects", "transitions", "audio"] as const).map((kind) => (
                    <TabsContent className="flex flex-col gap-2" key={kind} value={kind}>
                      {!selectedClip && (
                        <p className="text-muted-foreground text-xs">{t("composeGenerator.selectClipHint")}</p>
                      )}
                      {catalog != null && (
                        <EffectPicker
                          busy={busy || !selectedClip}
                          catalog={catalog}
                          kinds={[kind === "effects" ? "visual" : kind === "transitions" ? "transition" : "audio"]}
                          onPick={pickEffect}
                        />
                      )}
                    </TabsContent>
                  ))}
                </Tabs>
              </aside>
              <div className="flex min-w-0 flex-col gap-3">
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

                {/* ── timeline strip: drag to move, edges to trim, ruler to seek ── */}
                {info && info.clips.length > 0 && (
                  <>
                    <div className="relative select-none">
                      <div className="mb-1 flex items-center justify-end gap-2 pl-9">
                        <span className="flex items-center gap-1 text-[0.625rem] text-muted-foreground">
                          <Switch
                            aria-label={t("composeGenerator.snap")}
                            checked={snapEnabled}
                            onCheckedChange={setSnapEnabled}
                          />
                          {t("composeGenerator.snap")}
                        </span>
                        <Button onClick={() => setZoom(1)} size="sm" type="button" variant="ghost">
                          {t("composeGenerator.zoomFit")}
                        </Button>
                        <input
                          aria-label={t("composeGenerator.zoom")}
                          className="w-20 accent-primary"
                          max={4}
                          min={0.5}
                          onChange={(e) => setZoom(Number(e.target.value))}
                          step={0.25}
                          type="range"
                          value={zoom}
                        />
                      </div>
                      <div className="flex">
                        <div className="w-9 shrink-0" />
                        <div
                          className="border-border/50 relative h-6 flex-1 cursor-pointer touch-none border-b"
                          onPointerCancel={endSeek}
                          onPointerDown={beginSeek}
                          onPointerMove={onSeekMove}
                          onPointerUp={endSeek}
                          ref={rulerRef}
                        >
                          {rulerTicks.map((tickAt) => (
                            <span
                              className="text-muted-foreground absolute top-0.5 text-[0.5625rem] leading-none"
                              key={tickAt}
                              style={{ left: `${(tickAt / endSeconds) * 100}%` }}
                            >
                              {Number(tickAt.toFixed(2))}s
                            </span>
                          ))}
                        </div>
                      </div>
                      <div ref={lanesRef} style={{ minWidth: `${100 * zoom}%` }}>
                        {info.lanes.map((lane) => (
                          <div className="flex" key={lane.id}>
                            <div className="text-muted-foreground flex w-9 shrink-0 flex-col items-center justify-center truncate pr-1 text-[0.5625rem]">
                              <span>{lane.order}</span>
                              <button
                                aria-label={t("composeGenerator.toggleVisible")}
                                onClick={() =>
                                  void applyEdits([
                                    { op: "setLaneFlag", lane: lane.id, flag: "visible", value: !lane.visible },
                                  ])
                                }
                                type="button"
                              >
                                {lane.visible ? "◉" : "○"}
                              </button>
                              <button
                                aria-label={t("composeGenerator.toggleMuted")}
                                onClick={() =>
                                  void applyEdits([
                                    { op: "setLaneFlag", lane: lane.id, flag: "muted", value: !lane.muted },
                                  ])
                                }
                                type="button"
                              >
                                {lane.muted ? "🔇" : "♪"}
                              </button>
                              <button
                                aria-label={t("composeGenerator.removeLane")}
                                disabled={info.lanes.length < 2}
                                onClick={() => void applyEdits([{ op: "removeLane", lane: lane.id }])}
                                type="button"
                              >
                                ×
                              </button>
                            </div>
                            {/* biome-ignore lint/a11y/noStaticElementInteractions: seek and clip-drop surface with keyboard-operable controls above */}
                            <div
                              className="border-border/50 relative h-7 flex-1 touch-none border-b"
                              onDragOver={(event) => {
                                if (
                                  Array.from(event.dataTransfer.types).some((type) =>
                                    type.startsWith("application/x-kawai-compose-"),
                                  )
                                ) {
                                  event.preventDefault();
                                  event.dataTransfer.dropEffect = "copy";
                                }
                              }}
                              onDrop={dropMedia}
                              onPointerCancel={endSeek}
                              onPointerDown={beginSeek}
                              onPointerMove={onSeekMove}
                              onPointerUp={endSeek}
                            >
                              {info.clips
                                .filter((clip) => shownClip(clip).lane === lane.id)
                                .map((clip) => {
                                  const shown = shownClip(clip);
                                  return (
                                    <div
                                      className={`border-primary/30 bg-primary/15 absolute inset-y-0.5 flex min-w-0 cursor-grab touch-none items-center gap-1 overflow-hidden rounded-[6px] border px-1.5 active:cursor-grabbing ${
                                        selectedClipId === clip.id ? "ring-primary z-10 ring-1" : ""
                                      }`}
                                      data-clip={clip.id}
                                      key={clip.id}
                                      onPointerCancel={endDrag}
                                      onPointerDown={(e) => beginClipDrag(e, clip, "move")}
                                      onPointerMove={onDragMove}
                                      onPointerUp={endDrag}
                                      style={{
                                        left: `${(shown.start / endSeconds) * 100 * zoom}%`,
                                        width: `${Math.max((shown.seconds / endSeconds) * 100 * zoom, 0.4)}%`,
                                      }}
                                    >
                                      {isAudioClip(clip) && (
                                        <Icon name="music" className="text-muted-foreground size-3 shrink-0" />
                                      )}
                                      {keyMarkers(clip).map((key) => (
                                        <button
                                          className="text-accent absolute bottom-0 size-2 -translate-x-1/2 touch-none"
                                          key={`${key.property}-${key.at.toFixed(3)}`}
                                          onClick={() => setTime(snapToFrame(shown.start + key.at, info?.fps ?? 30))}
                                          onPointerDown={(e) => e.stopPropagation()}
                                          style={{ left: `${(key.at / Math.max(shown.seconds, 0.1)) * 100}%` }}
                                          title={`${key.property} @ ${key.at.toFixed(2)}s = ${key.value}`}
                                          type="button"
                                        >
                                          <Icon className="size-2" name="diamond" />
                                        </button>
                                      ))}
                                      <span className="min-w-0 flex-1 truncate">{shown.name || shown.id}</span>
                                      <span className="text-muted-foreground shrink-0 font-mono text-[0.5625rem]">
                                        {shown.seconds.toFixed(1)}s
                                      </span>
                                      <span
                                        className="bg-primary/40 absolute inset-y-0 left-0 w-1.5 cursor-ew-resize touch-none"
                                        onPointerCancel={endDrag}
                                        onPointerDown={(e) => {
                                          e.stopPropagation();
                                          beginClipDrag(e, clip, "head");
                                        }}
                                        onPointerMove={onDragMove}
                                        onPointerUp={endDrag}
                                      />
                                      <span
                                        className="bg-primary/40 absolute inset-y-0 right-0 w-1.5 cursor-ew-resize touch-none"
                                        onPointerCancel={endDrag}
                                        onPointerDown={(e) => {
                                          e.stopPropagation();
                                          beginClipDrag(e, clip, "tail");
                                        }}
                                        onPointerMove={onDragMove}
                                        onPointerUp={endDrag}
                                      />
                                    </div>
                                  );
                                })}
                            </div>
                          </div>
                        ))}
                      </div>
                      <div
                        className="bg-destructive pointer-events-none absolute top-0 bottom-0 z-20 w-px"
                        style={{ left: `calc(2.25rem + (100% - 2.25rem) * ${timePct})` }}
                      />
                    </div>
                    <Button
                      disabled={busy}
                      onClick={() => void applyEdits([{ op: "addLane", bottom: true }])}
                      size="sm"
                      type="button"
                      variant="outline"
                    >
                      {t("composeGenerator.addLane")}
                    </Button>
                  </>
                )}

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
                          {isAudioClip(clip) && (
                            <Icon name="music" className="text-muted-foreground size-3.5 shrink-0" />
                          )}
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
              </div>
              <aside className="flex min-w-0 flex-col gap-2 rounded-[8px] border p-2">
                {/* ── selected clip inspector: adjust / effects / audio ── */}
                {selectedClip ? (
                  <div className="flex flex-col gap-2">
                    <div className="flex items-center justify-between gap-2">
                      <span className="truncate text-xs font-medium">{selectedClip.name || selectedClip.id}</span>
                      <Button
                        aria-label={t("composeGenerator.closeEffects")}
                        onClick={() => setSelectedClipId(null)}
                        size="icon"
                        type="button"
                        variant="ghost"
                      >
                        <Icon className="size-3.5" name="x" />
                      </Button>
                    </div>
                    <Tabs onValueChange={(value) => setInspectorTab(value as InspectorTab)} value={inspectorTab}>
                      <TabsList className="w-full" variant="line">
                        <TabsTrigger className="text-xs" value="adjust">
                          {t("composeGenerator.adjust")}
                        </TabsTrigger>
                        <TabsTrigger className="text-xs" value="effects">
                          {t("composeGenerator.effects")}
                        </TabsTrigger>
                        <TabsTrigger className="text-xs" value="audio">
                          {t("composeGenerator.audioFilters")}
                        </TabsTrigger>
                      </TabsList>
                      <TabsContent className="flex flex-col gap-2" value="adjust">
                        <Button
                          disabled={!canSplit || busy}
                          onClick={splitAtPlayhead}
                          size="sm"
                          type="button"
                          variant="outline"
                        >
                          <Icon name="scissors" className="size-3.5" />
                          {t("composeGenerator.splitHere")}
                        </Button>
                        <div className="flex items-center gap-2">
                          <Label className="text-muted-foreground shrink-0 text-xs" htmlFor="compose-clip-speed">
                            {t("composeGenerator.speed")}
                          </Label>
                          <Input
                            className="h-8 w-20 rounded-[8px] max-md:h-11"
                            id="compose-clip-speed"
                            max={16}
                            min={1 / 16}
                            onBlur={commitSpeed}
                            onChange={(e) => setSpeedDraft(e.target.value)}
                            onKeyDown={(e) => {
                              if (e.key === "Enter") commitSpeed();
                            }}
                            step={0.05}
                            type="number"
                            value={speedDraft}
                          />
                          {selectedClip.speed == null && (
                            <span className="text-muted-foreground text-[0.625rem]">
                              {t("composeGenerator.speedRamp")}
                            </span>
                          )}
                        </div>
                        {showTransform && (
                          <div className="grid grid-cols-2 gap-2">
                            {TRANSFORM_FIELDS.map(({ field, key, min, max, step: fieldStep }) => {
                              const keyedHere =
                                keyTime != null && keyAt(selectedClip.transform.keys, field, keyTime) != null;
                              return (
                                <div className="flex flex-col gap-0.5" key={field}>
                                  <div className="flex items-center justify-between">
                                    <Label
                                      className="text-muted-foreground text-[0.625rem]"
                                      htmlFor={`compose-tr-${field}`}
                                    >
                                      {t(key)}
                                    </Label>
                                    <button
                                      className={
                                        keyedHere ? "text-accent" : "text-muted-foreground hover:text-foreground"
                                      }
                                      disabled={keyTime == null || busy}
                                      onClick={() => toggleKey(field)}
                                      title={keyedHere ? t("composeGenerator.removeKey") : t("composeGenerator.addKey")}
                                      type="button"
                                    >
                                      <Icon className="size-3" name="diamond" />
                                    </button>
                                  </div>
                                  <Input
                                    className="h-8 rounded-[8px] max-md:h-11"
                                    id={`compose-tr-${field}`}
                                    max={max}
                                    min={min}
                                    onBlur={() => commitTransformField(field)}
                                    onChange={(e) =>
                                      setTransformDrafts({ ...transformDrafts, [field]: e.target.value })
                                    }
                                    onKeyDown={(e) => {
                                      if (e.key === "Enter") commitTransformField(field);
                                    }}
                                    step={fieldStep}
                                    type="number"
                                    value={transformDrafts[field]}
                                  />
                                </div>
                              );
                            })}
                          </div>
                        )}
                        {selectedClip.transform.keys.length > 0 && (
                          <div className="flex flex-col gap-1">
                            <div className="flex items-center justify-between">
                              <span className="text-muted-foreground text-[0.625rem]">
                                {t("composeGenerator.keyframes")}
                              </span>
                              <Button disabled={busy} onClick={clearClipKeys} size="sm" type="button" variant="ghost">
                                {t("composeGenerator.clearKeys")}
                              </Button>
                            </div>
                            <div className="flex flex-col gap-1 rounded-[6px] border p-1.5">
                              {TRANSFORM_FIELDS.map(({ field, key: labelKey }) => {
                                const fieldKeys = selectedClip.transform.keys.filter((key) => key.property === field);
                                if (fieldKeys.length === 0) return null;
                                return (
                                  <div className="flex items-center gap-1.5" key={`sheet-${field}`}>
                                    <span className="text-muted-foreground w-16 shrink-0 truncate text-[0.625rem]">
                                      {t(labelKey)}
                                    </span>
                                    <div
                                      className="relative h-5 min-w-0 flex-1 rounded-full bg-muted/60"
                                      data-key-track={field}
                                    >
                                      {fieldKeys.map((key) => {
                                        const active =
                                          keyDrag?.clipId === selectedClip.id &&
                                          keyDrag.property === field &&
                                          Math.abs(keyDrag.from - key.at) <= KEY_HAIR;
                                        const at = active && keyDrag ? keyDrag.to : key.at;
                                        const left = `${(at / Math.max(selectedClip.seconds, 0.1)) * 100}%`;
                                        return (
                                          <button
                                            aria-label={`${t(labelKey)} ${key.at.toFixed(2)}s`}
                                            className="absolute top-1/2 -translate-x-1/2 -translate-y-1/2 touch-none text-accent hover:text-foreground"
                                            key={`${field}-${key.at.toFixed(3)}`}
                                            onPointerCancel={cancelKeyDrag}
                                            onPointerDown={(event) => beginKeyDrag(event, key)}
                                            onPointerMove={moveKeyDrag}
                                            onPointerUp={endKeyDrag}
                                            style={{ left }}
                                            title={`${key.property} @ ${key.at.toFixed(2)}s = ${key.value}`}
                                            type="button"
                                          >
                                            <Icon className="size-3" name="diamond" />
                                          </button>
                                        );
                                      })}
                                    </div>
                                  </div>
                                );
                              })}
                            </div>
                            {selectedClip.transform.keys.map((key) => (
                              <div className="flex items-center gap-1.5" key={`${key.property}-${key.at.toFixed(3)}`}>
                                <Icon className="text-accent size-3 shrink-0" name="diamond" />
                                <button
                                  className="flex-1 text-left text-xs"
                                  onClick={() => setTime(snapToFrame(selectedClip.start + key.at, info?.fps ?? 30))}
                                  title={t("composeGenerator.seekToKey")}
                                  type="button"
                                >
                                  {key.property} · {key.at.toFixed(2)}s
                                </button>
                                <Input
                                  aria-label={t("composeGenerator.keyValue")}
                                  className="h-7 w-20 text-xs"
                                  defaultValue={String(key.value)}
                                  key={`${key.property}-${key.at.toFixed(3)}-value`}
                                  onBlur={(event) => {
                                    const value = Number(event.target.value);
                                    if (Number.isFinite(value)) {
                                      void applyEdits([
                                        {
                                          op: "setClipKey",
                                          item: selectedClip.id,
                                          property: key.property,
                                          at: key.at,
                                          value,
                                          ease: key.ease ?? undefined,
                                        },
                                      ]);
                                    }
                                  }}
                                  type="number"
                                />
                                <Select
                                  onValueChange={(preset) => {
                                    const hit = EASE_PRESETS.find((item) => item.id === preset);
                                    if (!hit) return;
                                    void applyEdits([
                                      {
                                        op: "setClipKey",
                                        item: selectedClip.id,
                                        property: key.property,
                                        at: key.at,
                                        value: key.value,
                                        ease: hit.ease,
                                      },
                                    ]);
                                  }}
                                  value={easePresetOf(key.ease) ?? "custom"}
                                >
                                  <SelectTrigger className="h-7 w-24 text-xs">
                                    <span className="truncate">
                                      {(() => {
                                        const preset = EASE_PRESETS.find((item) => item.id === easePresetOf(key.ease));
                                        return preset ? t(preset.label) : t("composeGenerator.easeCustom");
                                      })()}
                                    </span>
                                  </SelectTrigger>
                                  <SelectContent>
                                    {EASE_PRESETS.map((preset) => (
                                      <SelectItem key={preset.id} value={preset.id}>
                                        {t(preset.label)}
                                      </SelectItem>
                                    ))}
                                  </SelectContent>
                                </Select>
                                <Button
                                  disabled={busy}
                                  onClick={() => removeKey(key)}
                                  size="sm"
                                  type="button"
                                  variant="ghost"
                                >
                                  <Icon className="size-3" name="x" />
                                </Button>
                              </div>
                            ))}
                          </div>
                        )}
                      </TabsContent>
                      <TabsContent className="flex flex-col gap-2" value="effects">
                        <p className="text-muted-foreground text-xs">{t("composeGenerator.effectsHint")}</p>
                        <TransitionEditor
                          busy={busy}
                          catalog={catalog ?? []}
                          clip={selectedClip}
                          onChange={commitTransition}
                        />
                        <EffectChainEditor
                          busy={busy}
                          catalog={catalog ?? []}
                          effects={selectedClip.effects}
                          label={t("composeGenerator.visualEffects")}
                          onChange={commitVisual}
                        />
                      </TabsContent>
                      <TabsContent className="flex flex-col gap-2" value="audio">
                        <EffectChainEditor
                          busy={busy}
                          catalog={catalog ?? []}
                          effects={selectedClip.audioFilters}
                          label={t("composeGenerator.audioFilters")}
                          onChange={commitAudio}
                        />
                      </TabsContent>
                    </Tabs>
                  </div>
                ) : (
                  <p className="text-muted-foreground text-xs">{t("composeGenerator.inspectorEmpty")}</p>
                )}
              </aside>
            </div>

            {/* ── dialogs: project settings, timeline rename, export ── */}
            <Dialog onOpenChange={setProjectDialog} open={projectDialog}>
              <DialogContent>
                <DialogHeader>
                  <DialogTitle>{t("composeGenerator.projectSettings")}</DialogTitle>
                  <DialogDescription>{t("composeGenerator.projectDescription")}</DialogDescription>
                </DialogHeader>
                <div className="grid grid-cols-2 gap-2">
                  <Label className="col-span-2">
                    {t("composeGenerator.timelineName")}
                    <Input
                      onChange={(event) => setProjectDraft({ ...projectDraft, name: event.target.value })}
                      value={projectDraft.name}
                    />
                  </Label>
                  {(["width", "height", "fps"] as const).map((field) => (
                    <Label key={field}>
                      {t(`composeGenerator.${field}` as TranslationKey)}
                      <Input
                        min={field === "fps" ? 0.01 : 1}
                        onChange={(event) => setProjectDraft({ ...projectDraft, [field]: event.target.value })}
                        type="number"
                        value={projectDraft[field]}
                      />
                    </Label>
                  ))}
                </div>
                <DialogFooter>
                  <Button
                    disabled={busy}
                    onClick={() => {
                      const width = Number(projectDraft.width);
                      const height = Number(projectDraft.height);
                      const fps = Number(projectDraft.fps);
                      if (![width, height, fps].every(Number.isFinite) || width < 1 || height < 1 || fps <= 0) return;
                      const name = projectDraft.name.trim() || "timeline";
                      if (info?.showing) {
                        void applyEdits([
                          { op: "renameTimeline", sequence: info.showing, name },
                          { op: "setTimelineVideo", sequence: info.showing, width, height, fps },
                        ]);
                        setProjectDialog(false);
                      } else {
                        void createProject();
                      }
                    }}
                    type="button"
                  >
                    {t("composeGenerator.saveSettings")}
                  </Button>
                </DialogFooter>
              </DialogContent>
            </Dialog>
            <Dialog onOpenChange={(open) => !open && setRenaming(null)} open={renaming != null}>
              <DialogContent>
                <DialogHeader>
                  <DialogTitle>{t("composeGenerator.renameTimeline")}</DialogTitle>
                  <DialogDescription>{t("composeGenerator.timelineName")}</DialogDescription>
                </DialogHeader>
                <Label>
                  {t("composeGenerator.timelineName")}
                  <Input
                    onChange={(event) => renaming && setRenaming({ ...renaming, name: event.target.value })}
                    value={renaming?.name ?? ""}
                  />
                </Label>
                <DialogFooter>
                  <Button
                    disabled={busy || !renaming?.name.trim()}
                    onClick={() => {
                      if (!renaming) return;
                      void applyEdits([{ op: "renameTimeline", sequence: renaming.id, name: renaming.name.trim() }]);
                      setRenaming(null);
                    }}
                    type="button"
                  >
                    {t("composeGenerator.saveSettings")}
                  </Button>
                </DialogFooter>
              </DialogContent>
            </Dialog>
            <Dialog onOpenChange={setExportDialog} open={exportDialog}>
              <DialogContent>
                <DialogHeader>
                  <DialogTitle>{t("composeGenerator.exportSettings")}</DialogTitle>
                  <DialogDescription>{t("composeGenerator.exportDescription")}</DialogDescription>
                </DialogHeader>
                <div className="grid grid-cols-2 gap-2">
                  {(
                    [
                      { field: "width", placeholder: info?.width },
                      { field: "height", placeholder: info?.height },
                      { field: "fps", placeholder: info?.fps },
                      { field: "crf", placeholder: 23 },
                      { field: "bitrate", placeholder: 0 },
                    ] as const
                  ).map(({ field, placeholder }) => (
                    <Label key={field}>
                      {t(`composeGenerator.${field}` as TranslationKey)}
                      <Input
                        onChange={(event) => setExportDraft({ ...exportDraft, [field]: event.target.value })}
                        placeholder={placeholder == null ? "" : String(placeholder)}
                        type="number"
                        value={exportDraft[field]}
                      />
                    </Label>
                  ))}
                  <Label>
                    {t("composeGenerator.codec")}
                    <Select
                      onValueChange={(codec) => setExportDraft({ ...exportDraft, codec })}
                      value={exportDraft.codec}
                    >
                      <SelectTrigger>
                        <span>{exportDraft.codec}</span>
                      </SelectTrigger>
                      <SelectContent>
                        {(codecs.length > 0 ? codecs : [exportDraft.codec]).map((codec) => (
                          <SelectItem key={codec} value={codec}>
                            {codec}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                  </Label>
                  <Label>
                    {t("composeGenerator.preset")}
                    <Input
                      onChange={(event) => setExportDraft({ ...exportDraft, preset: event.target.value })}
                      value={exportDraft.preset}
                    />
                  </Label>
                  <Label>
                    {t("composeGenerator.rateMode")}
                    <Select
                      onValueChange={(rateMode) => setExportDraft({ ...exportDraft, rateMode })}
                      value={exportDraft.rateMode}
                    >
                      <SelectTrigger>
                        <span>{exportDraft.rateMode}</span>
                      </SelectTrigger>
                      <SelectContent>
                        {["vbr", "cbr", "average"].map((mode) => (
                          <SelectItem key={mode} value={mode}>
                            {mode}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                  </Label>
                  <Label>
                    {t("composeGenerator.colorRange")}
                    <Select
                      onValueChange={(colorRange) => setExportDraft({ ...exportDraft, colorRange })}
                      value={exportDraft.colorRange}
                    >
                      <SelectTrigger>
                        <span>{exportDraft.colorRange}</span>
                      </SelectTrigger>
                      <SelectContent>
                        {["limited", "full"].map((range) => (
                          <SelectItem key={range} value={range}>
                            {range}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                  </Label>
                  <span className="flex items-center gap-2 text-sm">
                    <Switch
                      aria-label={t("composeGenerator.tenBit")}
                      checked={exportDraft.tenBit}
                      onCheckedChange={(tenBit) => setExportDraft({ ...exportDraft, tenBit })}
                    />
                    {t("composeGenerator.tenBit")}
                  </span>
                  <span className="flex items-center gap-2 text-sm">
                    <Switch
                      aria-label={t("composeGenerator.hdr")}
                      checked={exportDraft.hdr}
                      onCheckedChange={(hdr) => setExportDraft({ ...exportDraft, hdr })}
                    />
                    {t("composeGenerator.hdr")}
                  </span>
                </div>
                <DialogFooter>
                  <Button onClick={exportProject} type="button">
                    {t("composeGenerator.export")}
                  </Button>
                </DialogFooter>
              </DialogContent>
            </Dialog>
            <div className="flex items-center gap-2">
              {exporting ? (
                <Button onClick={stopExport} type="button" variant="destructive">
                  <Spinner className="size-4" />
                  {t("composeGenerator.stop")}
                </Button>
              ) : (
                <Button
                  disabled={busy || !info || info.clips.length === 0}
                  onClick={() => {
                    setExportDraft({
                      ...exportDraft,
                      width: String(info?.width ?? 1280),
                      height: String(info?.height ?? 720),
                      fps: String(info?.fps ?? 30),
                    });
                    setExportDialog(true);
                  }}
                  type="button"
                >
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
      </Content>
    </SectionShell>
  );
}
