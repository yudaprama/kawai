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
//! The strip under the preview is the editing surface: drag a clip body to
//! move it (across lanes too), drag either edge to trim it, click the ruler
//! or an empty track to seek, and the inspector splits the selected clip at
//! the playhead or sets its speed and picture placement. Every gesture
//! commits one `concat-doc` edit op on pointer-up, so the answered
//! inspection stays the single source of truth.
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
import { useI18n } from "@/hooks/use-i18n";
import type { TranslationKey } from "@/lib/i18n";
import { call, errText, type KnowledgeFileInfo } from "@/lib/api";
import { streamOperation, type StreamControl } from "@/lib/stream";
import { platform } from "@/platform";
import { useKnowledgeFiles } from "@/features/knowledge/hooks/use-knowledge-files";
import { EffectsPanel, type ClipEffect, type ClipTransition, type EffectPackageInfo } from "./compose-effects";
import {
  clampHeadTrim,
  clampMove,
  clampTailTrim,
  clampTransform,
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
/** Lane rows are fixed-height so drag-over-row lane targeting is exact. */
const LANE_ROW_PX = 28;

/** A picture-placement field the inspector edits (each is keyable). */
type TransformField = "offsetX" | "offsetY" | "scale" | "rotation" | "opacity";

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
  /** The live drag gesture; `dragRef` mirrors it for the pointer handlers. */
  const [drag, setDrag] = useState<DragState | null>(null);
  const dragRef = useRef<DragState | null>(null);
  const seekingRef = useRef(false);
  const lanesRef = useRef<HTMLDivElement | null>(null);
  const rulerRef = useRef<HTMLDivElement | null>(null);
  const [speedDraft, setSpeedDraft] = useState("");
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
      const start = snapToFrame(clampMove(clip.start, state.dt), fps);
      const lane = state.laneId !== clip.lane ? state.laneId : null;
      if (start !== clip.start || lane) {
        void applyEdits([{ op: "moveClips", moves: [{ item: clip.id, start, ...(lane ? { lane } : {}) }] }]);
      }
      return;
    }
    const media = clip.media != null ? info?.media.find((m) => m.id === clip.media) : null;
    const dt =
      state.mode === "head"
        ? snapToFrame(clampHeadTrim(state.dt, clip), fps)
        : snapToFrame(clampTailTrim(state.dt, clip, media?.seconds ?? null), fps);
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
    setTime(snapToFrame(at, info?.fps ?? 30));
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
    void applyEdits([{ op: "setClipTransform", item: selectedClip.id, [field]: clampTransform(field, raw) }]);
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
    void applyEdits([{ op: "setClipKey", item: selectedClip.id, property: field, at: keyTime, value }]);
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

  // The inspector drafts follow the selected clip and its refreshed values
  // (the projection is a fresh object on every apply).
  useEffect(() => {
    setSpeedDraft(selectedClip ? String(Math.round((selectedClip.speed ?? 1) * 1000) / 1000) : "");
  }, [selectedClip]);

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

            {/* ── timeline strip: drag to move, edges to trim, ruler to seek ── */}
            {info && info.clips.length > 0 && (
              <div className="relative select-none">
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
                <div ref={lanesRef}>
                  {info.lanes.map((lane) => (
                    <div className="flex" key={lane.id}>
                      <div className="text-muted-foreground flex w-9 shrink-0 items-center truncate pr-1 text-[0.5625rem]">
                        {lane.order}
                      </div>
                      <div
                        className="border-border/50 relative h-7 flex-1 touch-none border-b"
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
                                  left: `${(shown.start / endSeconds) * 100}%`,
                                  width: `${Math.max((shown.seconds / endSeconds) * 100, 0.4)}%`,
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
                      {isAudioClip(clip) && <Icon name="music" className="text-muted-foreground size-3.5 shrink-0" />}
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

            {/* ── selected clip: split, speed, placement ── */}
            {selectedClip && (
              <div className="flex flex-col gap-2 rounded-[8px] border p-2">
                <div className="flex items-center justify-between gap-2">
                  <span className="truncate text-xs font-medium">{selectedClip.name || selectedClip.id}</span>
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
                </div>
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
                    <span className="text-muted-foreground text-[0.625rem]">{t("composeGenerator.speedRamp")}</span>
                  )}
                </div>
                {showTransform && (
                  <div className="grid grid-cols-2 gap-2">
                    {TRANSFORM_FIELDS.map(({ field, key, min, max, step: fieldStep }) => {
                      const keyedHere = keyTime != null && keyAt(selectedClip.transform.keys, field, keyTime) != null;
                      return (
                        <div className="flex flex-col gap-0.5" key={field}>
                          <div className="flex items-center justify-between">
                            <Label className="text-muted-foreground text-[0.625rem]" htmlFor={`compose-tr-${field}`}>
                              {t(key)}
                            </Label>
                            <button
                              className={keyedHere ? "text-accent" : "text-muted-foreground hover:text-foreground"}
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
                            onChange={(e) => setTransformDrafts({ ...transformDrafts, [field]: e.target.value })}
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
                      <span className="text-muted-foreground text-[0.625rem]">{t("composeGenerator.keyframes")}</span>
                      <Button disabled={busy} onClick={clearClipKeys} size="sm" type="button" variant="ghost">
                        {t("composeGenerator.clearKeys")}
                      </Button>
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
                        <span className="text-muted-foreground shrink-0 font-mono text-[0.625rem]">
                          {Math.round(key.value * 1000) / 1000}
                        </span>
                        <Button disabled={busy} onClick={() => removeKey(key)} size="sm" type="button" variant="ghost">
                          <Icon className="size-3" name="x" />
                        </Button>
                      </div>
                    ))}
                  </div>
                )}
              </div>
            )}

            {/* ── effects on the selected clip ── */}
            {selectedClip && catalog != null && (
              <EffectsPanel
                busy={busy}
                catalog={catalog}
                clip={selectedClip}
                onAudio={commitAudio}
                onClose={() => setSelectedClipId(null)}
                onTransition={commitTransition}
                onVisual={commitVisual}
              />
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
      </CollapsibleContent>
    </SectionShell>
  );
}
