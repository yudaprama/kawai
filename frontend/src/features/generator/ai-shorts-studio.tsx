import { useCallback, useEffect, useRef, useState } from "react";

import { Icon } from "@/components/shared/icon";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Textarea } from "@/components/ui/textarea";
import { useAuth } from "@/features/auth/use-auth";
import { call, errText, type OfficeFileSummary } from "@/lib/api";
import { emitOpenPreview } from "@/lib/preview-bridge";
import { useFilePreview } from "@/lib/preview-file";
import { streamOperation, type StreamControl } from "@/lib/stream";
import { cn } from "@/lib/utils";

/** Mirrors `MotionTransform` / `MotionRequest` in `logic/storyboard.rs` (camelCase). */
interface StudioTransform {
  zoomFrom: number;
  zoomTo: number;
  panXFrom: number;
  panXTo: number;
  panYFrom: number;
  panYTo: number;
  rotateFrom: number;
  rotateTo: number;
  opacity: number;
}
interface StudioMotion {
  kind: string;
  from?: number | null;
  to?: number | null;
  panX?: number | null;
  panY?: number | null;
  rotateDeg?: number | null;
  opacity?: number | null;
  transform?: StudioTransform | null;
  overlayFileId?: string | null;
}
/** Wire shape of `logic/ai_shorts.rs` `StudioShot` / `StudioProject` / `ProjectFile`. */
interface StudioShot {
  name: string;
  narration: string;
  durationSeconds: number;
  imageFileId: string;
  motion?: StudioMotion | null;
}
interface EditorShot extends StudioShot {
  editorId: string;
}
interface StudioProject {
  version: number;
  title: string;
  width: number;
  height: number;
  fps: number;
  voice: string;
  shots: StudioShot[];
}
interface EditorProject extends Omit<StudioProject, "shots"> {
  shots: EditorShot[];
}
interface ProjectFile {
  fileId: string;
  fileName: string;
  project: StudioProject;
}
/** Wire shape of `logic/ai_shorts.rs` `RenderEvent` (tag = `type`, camelCase). */
interface ShortsStoryboardInfo {
  fileId: string;
  fileName: string;
  manifestFileId: string;
  shots: number;
  totalSeconds: number;
  issues: string[];
}
interface ShortsRenderResult {
  fileId: string;
  fileName: string;
  storyboardFileId: string;
  storyboardFileName: string;
  manifestFileId: string;
  totalSeconds: number;
  fps: number;
  width: number;
  height: number;
  sizeBytes: number;
  shots: number;
  motionShots: number;
  elapsedMs: number;
  issues: string[];
  note: string | null;
}
type ShortsRenderEvent =
  | { type: "stage"; stage: string; message: string }
  | ({ type: "storyboard" } & ShortsStoryboardInfo)
  | { type: "progress"; percent: number; frame: number; totalFrames: number }
  | ({ type: "rendered" } & ShortsRenderResult)
  | { type: "error"; message: string };

/** Limits mirror the Rust consts in `logic/ai_shorts.rs` and `logic/storyboard.rs`. */
const MAX_SHOTS = 8;
const MAX_SHOT_CHARS = 600;
const MAX_TITLE_CHARS = 120;
const IMAGE_EXTENSIONS = ["png", "jpg", "jpeg", "webp"];
/** `ai_shorts::save` names every project `<title>.ai-shorts.json`. */
const PROJECT_SUFFIX = ".ai-shorts.json";
const VOICES = ["M1", "M2", "M3", "M4", "M5", "F1", "F2", "F3", "F4", "F5"];
const LAST_PROJECT_PREFIX = "kawai.aiShorts.lastProject";

/** Motion an image shot accepts (`logic/motion.rs`): the validated `from`/`to` range and the backend's own defaults. */
const MOTION_KINDS = [
  {
    kind: "kenburns",
    label: "Ken Burns (slow zoom)",
    min: 1,
    max: 4,
    step: 0.1,
    from: 1,
    to: 1.2,
    hint: "Zoom factor, 1 (full frame) to 4 (tightest)",
  },
  {
    kind: "zoom",
    label: "Zoom",
    min: 1,
    max: 4,
    step: 0.1,
    from: 1,
    to: 1.5,
    hint: "Zoom factor, 1 (full frame) to 4 (tightest)",
  },
  { kind: "pan", label: "Pan", min: -1, max: 1, step: 0.05, from: -0.3, to: 0.3, hint: "Horizontal offset, -1 to 1" },
  { kind: "rotate", label: "Rotate", min: -360, max: 360, step: 1, from: 0, to: 15, hint: "Degrees, -360 to 360" },
];

interface Library {
  images: OfficeFileSummary[];
  projects: OfficeFileSummary[];
}
const EMPTY_LIBRARY: Library = { images: [], projects: [] };

const selectClass = "h-8 w-full rounded-md border border-input bg-background px-2 text-xs";

let editorIdSeed = 0;
function newShot(index: number): EditorShot {
  editorIdSeed += 1;
  return {
    name: `Shot ${index}`,
    narration: "",
    durationSeconds: 5,
    imageFileId: "",
    editorId: `shot-${editorIdSeed}`,
  };
}
function blankProject(): EditorProject {
  return { version: 1, title: "Untitled Short", width: 720, height: 1280, fps: 30, voice: "F1", shots: [newShot(1)] };
}
function withEditorIds(project: StudioProject): EditorProject {
  return {
    ...project,
    shots: project.shots.map((shot) => {
      editorIdSeed += 1;
      return { ...shot, editorId: `shot-${editorIdSeed}` };
    }),
  };
}
function toPayload(project: EditorProject): StudioProject {
  return { ...project, shots: project.shots.map(({ editorId: _editorId, ...shot }) => shot) };
}
/** Per-owner key, the same scope rule as `use-token-balance.ts`'s persisted snapshot. */
function lastProjectKey(userId: string): string {
  return `${LAST_PROJECT_PREFIX}:${userId.trim().toLowerCase() || "shared"}`;
}
function readLastProject(userId: string): string | null {
  try {
    return window.localStorage.getItem(lastProjectKey(userId));
  } catch {
    return null;
  }
}
function writeLastProject(userId: string, fileId: string | null): void {
  try {
    if (fileId) window.localStorage.setItem(lastProjectKey(userId), fileId);
    else window.localStorage.removeItem(lastProjectKey(userId));
  } catch {
    // Storage unavailable: the next visit starts a new project.
  }
}
async function fetchLibrary(): Promise<Library> {
  const rows = await call<OfficeFileSummary[]>("office_list_files");
  return {
    images: rows.filter((file) => IMAGE_EXTENSIONS.includes(file.ext.toLowerCase())),
    projects: rows
      .filter((file) => file.ext.toLowerCase() === "json" && file.originalName.endsWith(PROJECT_SUFFIX))
      .sort((a, b) => b.createdAt - a.createdAt),
  };
}
function ShotPreview({ fileId, name }: { fileId: string; name: string }) {
  const { data, isLoading, error } = useFilePreview({ id: fileId, name, thumb: true });
  if (isLoading) return <span className="text-xs text-muted-foreground">Loading preview…</span>;
  if (error || !data)
    return <span className="px-3 text-center text-xs text-muted-foreground">Preview unavailable</span>;
  return <img alt="Selected shot" className="size-full object-contain" src={data.dataUrl} />;
}

/** Finished render: the MP4 inline, its facts, the Library link, and any lane issues. */
function RenderResultCard({ result }: { result: ShortsRenderResult }) {
  const video = useFilePreview({ id: result.fileId, name: result.fileName });
  const size =
    result.sizeBytes >= 1024 * 1024
      ? `${(result.sizeBytes / (1024 * 1024)).toFixed(1)} MB`
      : `${Math.max(1, Math.round(result.sizeBytes / 1024))} KB`;
  const meta = [
    `${result.totalSeconds.toFixed(1)}s`,
    `${result.fps} fps`,
    `${result.width}×${result.height}`,
    `${result.shots} shots`,
    size,
  ].join(" · ");
  return (
    <div className="mt-3 rounded-lg border border-border/60 p-3">
      <div className="flex items-baseline justify-between gap-2">
        <p className="truncate text-sm font-medium" title={result.fileName}>
          {result.fileName}
        </p>
        <span className="text-muted-foreground font-mono text-[0.6875rem]">{meta}</span>
      </div>
      <div className="mt-2 overflow-hidden rounded-md bg-black">
        {video.isLoading ? (
          <p className="p-4 text-center text-xs text-muted-foreground">Loading clip…</p>
        ) : video.data?.dataUrl ? (
          <video
            aria-label={result.fileName}
            className="max-h-[420px] w-full object-contain"
            controls
            playsInline
            preload="metadata"
            src={video.data.dataUrl}
          >
            <track kind="captions" />
          </video>
        ) : (
          <p className="p-4 text-center text-xs text-muted-foreground">Preview unavailable</p>
        )}
      </div>
      <div className="mt-2 flex flex-wrap items-center gap-2">
        <Button onClick={() => emitOpenPreview(result.fileId, result.fileName)} size="sm" variant="outline">
          <Icon className="size-3.5" name="maximize-2" /> Open in Library
        </Button>
        <Button
          onClick={() => emitOpenPreview(result.storyboardFileId, result.storyboardFileName)}
          size="sm"
          variant="outline"
        >
          Open storyboard
        </Button>
      </div>
      {result.issues.length > 0 && (
        <ul className="text-muted-foreground mt-2 space-y-1 text-xs">
          {result.issues.map((issue) => (
            <li className="break-words font-mono" key={issue}>
              {issue}
            </li>
          ))}
        </ul>
      )}
      {result.note != null && <p className="text-muted-foreground mt-2 text-xs leading-snug">{result.note}</p>}
    </div>
  );
}

export function AiShortsStudio() {
  const { userId } = useAuth();
  const [project, setProject] = useState<EditorProject>(blankProject);
  const [fileId, setFileId] = useState("");
  /** Serialized project as last loaded, saved or reset — the unsaved-changes baseline. */
  const [baseline, setBaseline] = useState(() => JSON.stringify(toPayload(project)));
  const [library, setLibrary] = useState<Library>(EMPTY_LIBRARY);
  const [selectedId, setSelectedId] = useState(project.shots[0]?.editorId ?? "");
  const [message, setMessage] = useState("");
  const [libraryError, setLibraryError] = useState("");
  const [busy, setBusy] = useState(false);
  // Render state — one stream through the storyboard + video lanes.
  const [running, setRunning] = useState(false);
  const [runStage, setRunStage] = useState<string | null>(null);
  const [progress, setProgress] = useState<{ percent: number; frame: number; totalFrames: number } | null>(null);
  const [storyboardInfo, setStoryboardInfo] = useState<ShortsStoryboardInfo | null>(null);
  const [runError, setRunError] = useState("");
  const [result, setResult] = useState<ShortsRenderResult | null>(null);
  const runStream = useRef<StreamControl | null>(null);
  /** Bumps on every render/stop/unmount so a superseded stream's callbacks are ignored. */
  const runSeq = useRef(0);

  const showProject = useCallback((next: EditorProject, id: string) => {
    setProject(next);
    setFileId(id);
    setBaseline(JSON.stringify(toPayload(next)));
    setSelectedId(next.shots[0]?.editorId ?? "");
  }, []);
  const applyLoaded = useCallback(
    (result: ProjectFile) => showProject(withEditorIds(result.project), result.fileId),
    [showProject],
  );

  // A different account owns a different Library and a different last project.
  const [owner, setOwner] = useState(userId);
  if (owner !== userId) {
    const blank = blankProject();
    setOwner(userId);
    showProject(blank, "");
    setLibrary(EMPTY_LIBRARY);
    setMessage("");
    setLibraryError("");
  }

  useEffect(
    () => () => {
      runSeq.current += 1;
      runStream.current?.cancel();
    },
    [],
  );

  useEffect(() => {
    let active = true;
    void fetchLibrary()
      .then((next) => {
        if (active) setLibrary(next);
      })
      .catch((error: unknown) => {
        if (active) setLibraryError(errText(error));
      });
    if (!userId) return () => undefined;
    const last = readLastProject(userId);
    if (last) {
      void call<ProjectFile>("ai_shorts_project_load", { fileId: last })
        .then((result) => {
          if (!active) return;
          applyLoaded(result);
          setMessage(`Opened ${result.fileName}`);
        })
        .catch((error: unknown) => {
          if (!active) return;
          writeLastProject(userId, null);
          setMessage(errText(error));
        });
    }
    return () => {
      active = false;
    };
  }, [userId, applyLoaded]);

  const payload = toPayload(project);
  const dirty = JSON.stringify(payload) !== baseline;
  const planned = project.shots.reduce((total, shot) => total + shot.durationSeconds, 0);
  const selected = project.shots.find((shot) => shot.editorId === selectedId) ?? project.shots[0];
  const currentFile = library.projects.find((file) => file.id === fileId);
  const frameRatio = project.width > 0 && project.height > 0 ? project.width / project.height : 1;
  const locked = busy || dirty || running;

  function openProject(id: string) {
    setBusy(true);
    void call<ProjectFile>("ai_shorts_project_load", { fileId: id })
      .then((result) => {
        applyLoaded(result);
        setMessage(`Opened ${result.fileName}`);
      })
      .catch((error: unknown) => setMessage(errText(error)))
      .finally(() => setBusy(false));
  }
  async function saveProject() {
    setBusy(true);
    try {
      const result = await call<ProjectFile>("ai_shorts_project_save", { project: payload, fileId: fileId || null });
      setFileId(result.fileId);
      setBaseline(JSON.stringify(payload));
      setMessage(`Saved ${result.fileName}`);
      if (userId) writeLastProject(userId, result.fileId);
      void fetchLibrary()
        .then(setLibrary)
        .catch(() => setMessage("Saved, but the Library list could not be refreshed"));
    } catch (error) {
      setMessage(errText(error));
    } finally {
      setBusy(false);
    }
  }
  function startNew() {
    if (userId) writeLastProject(userId, null);
    showProject(blankProject(), "");
    setMessage("");
  }
  function renderProject() {
    if (running || busy) return;
    const snapshot = payload;
    const seq = ++runSeq.current;
    const current = () => runSeq.current === seq;
    setRunning(true);
    setRunError("");
    setRunStage("starting render…");
    setProgress(null);
    setStoryboardInfo(null);
    setResult(null);
    runStream.current = streamOperation<ShortsRenderEvent>(
      "ai_shorts_project_render",
      { project: snapshot },
      {
        isTerminal: (event) => event.type === "rendered",
        onEvent: (event) => {
          if (!current()) return;
          switch (event.type) {
            case "stage":
              setRunStage(event.message);
              break;
            case "storyboard":
              setStoryboardInfo({
                fileId: event.fileId,
                fileName: event.fileName,
                manifestFileId: event.manifestFileId,
                shots: event.shots,
                totalSeconds: event.totalSeconds,
                issues: event.issues,
              });
              setRunStage("encoding video…");
              break;
            case "progress":
              setProgress({ percent: event.percent, frame: event.frame, totalFrames: event.totalFrames });
              break;
            case "rendered": {
              setRunning(false);
              setRunStage(null);
              setProgress(null);
              setResult({
                fileId: event.fileId,
                fileName: event.fileName,
                storyboardFileId: event.storyboardFileId,
                storyboardFileName: event.storyboardFileName,
                manifestFileId: event.manifestFileId,
                totalSeconds: event.totalSeconds,
                fps: event.fps,
                width: event.width,
                height: event.height,
                sizeBytes: event.sizeBytes,
                shots: event.shots,
                motionShots: event.motionShots,
                elapsedMs: event.elapsedMs,
                issues: event.issues,
                note: event.note,
              });
              break;
            }
            case "error":
              setRunning(false);
              setRunStage(null);
              setProgress(null);
              setRunError(event.message);
              break;
          }
        },
        onError: (error) => {
          if (!current()) return;
          setRunning(false);
          setRunStage(null);
          setProgress(null);
          setRunError(errText(error));
        },
        onDone: () => {
          if (!current()) return;
          setRunning(false);
          setRunStage(null);
          setProgress(null);
          setRunError((prev) => prev || "Render ended without a finished video.");
        },
      },
    );
  }
  function stopRender() {
    runSeq.current += 1;
    runStream.current?.cancel();
    setRunning(false);
    setRunStage(null);
    setProgress(null);
    setRunError("Render cancelled.");
  }
  function updateShot(index: number, patch: Partial<StudioShot>) {
    setProject((current) => ({
      ...current,
      shots: current.shots.map((shot, i) => (i === index ? { ...shot, ...patch } : shot)),
    }));
  }
  function moveShot(index: number, offset: -1 | 1) {
    setProject((current) => {
      const target = index + offset;
      if (target < 0 || target >= current.shots.length) return current;
      const shots = [...current.shots];
      [shots[index], shots[target]] = [shots[target], shots[index]];
      return { ...current, shots };
    });
  }

  return (
    <section className="rounded-xl border border-border/70 p-3">
      <div className="mb-3 flex items-center justify-between gap-2">
        <div>
          <h3 className="text-sm font-semibold">AI Shorts Studio</h3>
          <p className="text-xs text-muted-foreground">Edit a shot plan and save it in your Library.</p>
        </div>
        <Icon className="size-4 text-muted-foreground" name="clapperboard" />
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <select
          aria-label="Open a saved project"
          className={`${selectClass} min-w-40 flex-1`}
          disabled={locked || library.projects.length === 0}
          onChange={(event) => {
            const id = event.target.value;
            if (id) openProject(id);
          }}
          title={dirty ? "Save or discard your changes first" : undefined}
          value=""
        >
          <option value="">{library.projects.length === 0 ? "No saved projects" : "Open saved project…"}</option>
          {library.projects.map((file) => (
            <option key={file.id} value={file.id}>
              {file.originalName.slice(0, -PROJECT_SUFFIX.length)}
            </option>
          ))}
        </select>
        <Button disabled={locked} onClick={startNew} size="sm" variant="secondary">
          New
        </Button>
        <Button disabled={busy || running} onClick={saveProject} size="sm">
          Save project
        </Button>
        {running ? (
          <Button onClick={stopRender} size="sm" variant="destructive">
            <Icon className="size-3.5" name="square" /> Stop render
          </Button>
        ) : (
          <Button disabled={busy || payload.shots.length === 0} onClick={renderProject} size="sm">
            <Icon className="size-3.5" name="clapperboard" /> Render video
          </Button>
        )}
        {dirty && (
          <Button
            disabled={busy || running}
            onClick={() => showProject(withEditorIds(JSON.parse(baseline) as StudioProject), fileId)}
            size="sm"
            variant="ghost"
          >
            Discard changes
          </Button>
        )}
      </div>
      <p className="mt-2 text-xs text-muted-foreground">
        {dirty
          ? "Unsaved changes"
          : currentFile
            ? `Editing ${currentFile.originalName.slice(0, -PROJECT_SUFFIX.length)}`
            : fileId
              ? "Saved project"
              : "New project — not saved yet"}
      </p>
      {message && (
        <p aria-live="polite" className="text-xs text-muted-foreground">
          {message}
        </p>
      )}
      {running && (
        <div className="mt-2 rounded-lg border border-border/60 p-3">
          <div className="flex items-center justify-between gap-2 text-xs">
            <span className="text-muted-foreground">{runStage ?? "rendering…"}</span>
            {progress && (
              <span className="text-muted-foreground font-mono text-[0.6875rem]">
                {progress.frame}/{progress.totalFrames} frames · {Math.round(progress.percent)}%
              </span>
            )}
          </div>
          <div className="mt-2 h-1.5 w-full overflow-hidden rounded-full bg-muted">
            <div
              className="h-full bg-primary transition-[width]"
              style={{ width: `${progress ? Math.min(100, Math.max(0, progress.percent)) : 0}%` }}
            />
          </div>
          {storyboardInfo && (
            <p className="mt-2 text-xs text-muted-foreground">
              Storyboard ready: {storyboardInfo.fileName} ({storyboardInfo.shots} shots,{" "}
              {storyboardInfo.totalSeconds.toFixed(1)} s planned)
            </p>
          )}
        </div>
      )}
      {runError && !running && (
        <p aria-live="polite" className="mt-2 text-xs text-destructive">
          {runError}
        </p>
      )}
      {libraryError && <p className="mt-1 text-xs text-destructive">Library unavailable: {libraryError}</p>}
      <div className="mt-3 grid grid-cols-2 gap-2">
        <div>
          <Label htmlFor="short-title">Title</Label>
          <Input
            id="short-title"
            className="mt-1 h-8"
            maxLength={MAX_TITLE_CHARS}
            value={project.title}
            onChange={(e) => setProject({ ...project, title: e.target.value })}
          />
        </div>
        <div>
          <Label htmlFor="short-voice">Voice</Label>
          <select
            id="short-voice"
            className={`${selectClass} mt-1 text-sm`}
            value={project.voice}
            onChange={(e) => setProject({ ...project, voice: e.target.value })}
          >
            {VOICES.map((voice) => (
              <option key={voice}>{voice}</option>
            ))}
          </select>
        </div>
        {(
          [
            ["Width", "width", 2],
            ["Height", "height", 2],
            ["FPS", "fps", 1],
          ] as const
        ).map(([label, key, step]) => (
          <div key={key}>
            <Label htmlFor={`short-${key}`}>{label}</Label>
            <Input
              id={`short-${key}`}
              className="mt-1 h-8"
              max={key === "fps" ? 60 : 8192}
              min={key === "fps" ? 8 : 2}
              onChange={(e) => setProject({ ...project, [key]: Number(e.target.value) })}
              step={step}
              type="number"
              value={project[key]}
            />
          </div>
        ))}
      </div>
      <div className="mt-4 flex items-center justify-between">
        <h4 className="text-sm font-medium">
          Storyboard · {project.shots.length}/{MAX_SHOTS} shots · {planned} s planned
        </h4>
        <Button
          disabled={running || project.shots.length >= MAX_SHOTS}
          onClick={() =>
            setProject((current) => ({ ...current, shots: [...current.shots, newShot(current.shots.length + 1)] }))
          }
          size="sm"
          variant="outline"
        >
          <Icon className="mr-1 size-3.5" name="plus" /> Add shot
        </Button>
      </div>
      {result && <RenderResultCard result={result} />}
      <div className="mt-2 grid gap-3 lg:grid-cols-[minmax(0,1fr)_260px]">
        <div className="flex flex-col gap-3">
          {project.shots.map((shot, index) => {
            const motion = shot.motion;
            const spec = MOTION_KINDS.find((entry) => entry.kind === motion?.kind);
            const imageMissing =
              shot.imageFileId !== "" && !library.images.some((file) => file.id === shot.imageFileId);
            return (
              <div
                className={cn(
                  "rounded-lg border p-3 transition-colors",
                  selected?.editorId === shot.editorId ? "border-primary/60" : "border-border/60",
                )}
                key={shot.editorId}
                onFocusCapture={() => setSelectedId(shot.editorId)}
              >
                <div className="mb-2 flex items-center gap-2">
                  <Button
                    aria-label={`Show shot ${index + 1} in the preview`}
                    aria-pressed={selected?.editorId === shot.editorId}
                    onClick={() => setSelectedId(shot.editorId)}
                    size="icon"
                    variant={selected?.editorId === shot.editorId ? "secondary" : "ghost"}
                  >
                    {index + 1}
                  </Button>
                  <Input
                    aria-label={`Shot ${index + 1} name`}
                    className="h-8 flex-1"
                    value={shot.name}
                    onChange={(e) => updateShot(index, { name: e.target.value })}
                  />
                  <Input
                    aria-label={`Shot ${index + 1} seconds`}
                    className="h-8 w-20"
                    max={60}
                    min={0.5}
                    onChange={(e) => updateShot(index, { durationSeconds: Number(e.target.value) })}
                    step={0.5}
                    type="number"
                    value={shot.durationSeconds}
                  />
                  <Button
                    aria-label={`Move shot ${index + 1} up`}
                    disabled={index === 0}
                    onClick={() => moveShot(index, -1)}
                    size="icon"
                    variant="ghost"
                  >
                    <Icon className="size-4" name="chevron-up" />
                  </Button>
                  <Button
                    aria-label={`Move shot ${index + 1} down`}
                    disabled={index === project.shots.length - 1}
                    onClick={() => moveShot(index, 1)}
                    size="icon"
                    variant="ghost"
                  >
                    <Icon className="size-4" name="chevron-down" />
                  </Button>
                  <Button
                    aria-label={`Remove shot ${index + 1}`}
                    disabled={project.shots.length <= 1}
                    onClick={() => setProject({ ...project, shots: project.shots.filter((_, i) => i !== index) })}
                    size="icon"
                    variant="ghost"
                  >
                    <Icon className="size-4" name="trash-2" />
                  </Button>
                </div>
                <Textarea
                  aria-label={`Shot ${index + 1} narration`}
                  className="min-h-16"
                  maxLength={MAX_SHOT_CHARS}
                  onChange={(e) => updateShot(index, { narration: e.target.value })}
                  placeholder="Narration"
                  value={shot.narration}
                />
                <p className="mt-1 text-right text-xs text-muted-foreground">
                  {shot.narration.length}/{MAX_SHOT_CHARS}
                </p>
                <select
                  aria-label={`Image for shot ${index + 1}`}
                  className={`${selectClass} mt-1`}
                  onChange={(e) => updateShot(index, { imageFileId: e.target.value })}
                  value={shot.imageFileId}
                >
                  <option value="">No image selected</option>
                  {imageMissing && <option value={shot.imageFileId}>{shot.imageFileId} — not in Library</option>}
                  {library.images.map((file) => (
                    <option key={file.id} value={file.id}>
                      {file.originalName}
                    </option>
                  ))}
                </select>
                <div className="mt-2 grid grid-cols-2 gap-2">
                  <div>
                    <Label htmlFor={`short-motion-${shot.editorId}`}>Motion</Label>
                    <select
                      id={`short-motion-${shot.editorId}`}
                      className={`${selectClass} mt-1`}
                      onChange={(e) => {
                        const next = MOTION_KINDS.find((entry) => entry.kind === e.target.value);
                        updateShot(index, {
                          motion: next ? { kind: next.kind, from: next.from, to: next.to } : undefined,
                        });
                      }}
                      value={motion?.kind ?? ""}
                    >
                      <option value="">Still</option>
                      {motion && !spec && <option value={motion.kind}>{motion.kind} (not editable here)</option>}
                      {MOTION_KINDS.map((entry) => (
                        <option key={entry.kind} value={entry.kind}>
                          {entry.label}
                        </option>
                      ))}
                    </select>
                  </div>
                  {motion && spec && (
                    <>
                      <div>
                        <Label htmlFor={`short-motion-from-${shot.editorId}`}>Start</Label>
                        <Input
                          id={`short-motion-from-${shot.editorId}`}
                          className="mt-1 h-8"
                          max={spec.max}
                          min={spec.min}
                          onChange={(e) => {
                            const value = e.target.valueAsNumber;
                            if (Number.isFinite(value)) updateShot(index, { motion: { ...motion, from: value } });
                          }}
                          step={spec.step}
                          type="number"
                          value={motion.from ?? spec.from}
                        />
                      </div>
                      <div>
                        <Label htmlFor={`short-motion-to-${shot.editorId}`}>End</Label>
                        <Input
                          id={`short-motion-to-${shot.editorId}`}
                          className="mt-1 h-8"
                          max={spec.max}
                          min={spec.min}
                          onChange={(e) => {
                            const value = e.target.valueAsNumber;
                            if (Number.isFinite(value)) updateShot(index, { motion: { ...motion, to: value } });
                          }}
                          step={spec.step}
                          type="number"
                          value={motion.to ?? spec.to}
                        />
                      </div>
                      <p className="col-span-2 text-xs text-muted-foreground">{spec.hint}</p>
                    </>
                  )}
                </div>
              </div>
            );
          })}
        </div>
        <aside className="self-start rounded-lg border border-border/60 p-3">
          <h4 className="text-sm font-medium">Preview</h4>
          <p className="truncate text-xs text-muted-foreground">
            {selected?.name || "No shot"} · planned {selected?.durationSeconds ?? 0} s
          </p>
          <div
            className={`mt-2 flex items-center justify-center overflow-hidden rounded-md bg-muted ${frameRatio < 1 ? "mx-auto w-[220px]" : "w-full"}`}
            style={{ aspectRatio: String(frameRatio) }}
          >
            {selected?.imageFileId ? (
              <ShotPreview
                fileId={selected.imageFileId}
                name={
                  library.images.find((file) => file.id === selected.imageFileId)?.originalName ?? selected.imageFileId
                }
              />
            ) : (
              <span className="px-3 text-center text-xs text-muted-foreground">Select an image for this shot</span>
            )}
          </div>
          <p className="mt-2 text-xs text-muted-foreground">
            {project.width}×{project.height} · {project.fps} fps
          </p>
          <p className="mt-2 text-xs text-muted-foreground">
            Render video synthesizes each shot&apos;s narration and encodes the storyboard into an MP4 in your Library.
          </p>
        </aside>
      </div>
    </section>
  );
}
