import { useState } from "react";

import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Textarea } from "@/components/ui/textarea";
import { Icon } from "@/components/shared/icon";
import { call, errText, type OfficeFileSummary } from "@/lib/api";

interface StudioShot {
  name: string;
  narration: string;
  durationSeconds: number;
  imageFileId: string;
  motion?: unknown;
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
  shots: EditorShot[];
}
interface ProjectFile {
  fileId: string;
  fileName: string;
  project: StudioProject;
}

const blankProject: StudioProject = {
  version: 1,
  title: "Untitled Short",
  width: 720,
  height: 1280,
  fps: 30,
  voice: "F1",
  shots: [{ name: "Shot 1", narration: "", durationSeconds: 5, imageFileId: "", editorId: crypto.randomUUID() }],
};

export function AiShortsStudio() {
  const [project, setProject] = useState<StudioProject>(blankProject);
  const [fileId, setFileId] = useState("");
  const [files, setFiles] = useState<OfficeFileSummary[]>([]);
  const [message, setMessage] = useState("");
  const [busy, setBusy] = useState(false);

  async function loadLibrary() {
    try {
      const rows = await call<OfficeFileSummary[]>("office_list_files");
      setFiles(rows.filter((file) => ["png", "jpg", "jpeg", "webp", "gif"].includes(file.ext.toLowerCase())));
    } catch (error) {
      setMessage(errText(error));
    }
  }
  async function loadProject() {
    if (!fileId.trim()) return;
    setBusy(true);
    try {
      const result = await call<ProjectFile>("ai_shorts_project_load", { fileId: fileId.trim() });
      setProject({
        ...result.project,
        shots: result.project.shots.map((shot) => ({ ...shot, editorId: crypto.randomUUID() })),
      });
      setFileId(result.fileId);
      setMessage(`Loaded ${result.fileName}`);
    } catch (error) {
      setMessage(errText(error));
    } finally {
      setBusy(false);
    }
  }
  async function saveProject() {
    setBusy(true);
    try {
      const result = await call<ProjectFile>("ai_shorts_project_save", {
        project: { ...project, shots: project.shots.map(({ editorId: _editorId, ...shot }) => shot) },
        fileId: fileId.trim() || null,
      });
      setFileId(result.fileId);
      setMessage(`Saved ${result.fileName}`);
    } catch (error) {
      setMessage(errText(error));
    } finally {
      setBusy(false);
    }
  }
  function updateShot(index: number, patch: Partial<StudioShot>) {
    setProject((current) => ({
      ...current,
      shots: current.shots.map((shot, i) => (i === index ? { ...shot, ...patch } : shot)),
    }));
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
      <div className="flex flex-wrap gap-2">
        <Input
          aria-label="Project file ID"
          className="h-8 min-w-40 flex-1 text-xs"
          onChange={(event) => setFileId(event.target.value)}
          placeholder="Saved project file ID"
          value={fileId}
        />
        <Button disabled={busy || !fileId.trim()} onClick={loadProject} size="sm" variant="secondary">
          Load
        </Button>
        <Button disabled={busy} onClick={saveProject} size="sm">
          Save project
        </Button>
      </div>
      <div className="mt-3 grid grid-cols-2 gap-2">
        <div>
          <Label htmlFor="short-title">Title</Label>
          <Input
            id="short-title"
            className="mt-1 h-8"
            value={project.title}
            onChange={(e) => setProject({ ...project, title: e.target.value })}
          />
        </div>
        <div>
          <Label htmlFor="short-voice">Voice (M1–M5, F1–F5)</Label>
          <select
            id="short-voice"
            className="mt-1 h-8 w-full rounded-md border border-input bg-background px-2 text-sm"
            value={project.voice}
            onChange={(e) => setProject({ ...project, voice: e.target.value })}
          >
            {["M1", "M2", "M3", "M4", "M5", "F1", "F2", "F3", "F4", "F5"].map((voice) => (
              <option key={voice}>{voice}</option>
            ))}
          </select>
        </div>
        {(
          [
            ["Width", "width"],
            ["Height", "height"],
            ["FPS", "fps"],
          ] as const
        ).map(([label, key]) => (
          <div key={key}>
            <Label htmlFor={`short-${key}`}>{label}</Label>
            <Input
              id={`short-${key}`}
              className="mt-1 h-8"
              min={key === "fps" ? 8 : 2}
              max={key === "fps" ? 60 : 8192}
              type="number"
              value={project[key]}
              onChange={(e) => setProject({ ...project, [key]: Number(e.target.value) })}
            />
          </div>
        ))}
      </div>
      <div className="mt-4 flex items-center justify-between">
        <h4 className="text-sm font-medium">Storyboard · {project.shots.length} shot(s)</h4>
        <Button
          disabled={project.shots.length >= 8}
          onClick={() =>
            setProject((current) => ({
              ...current,
              shots: [
                ...current.shots,
                {
                  name: `Shot ${current.shots.length + 1}`,
                  narration: "",
                  durationSeconds: 5,
                  imageFileId: "",
                  editorId: crypto.randomUUID(),
                },
              ],
            }))
          }
          size="sm"
          variant="outline"
        >
          <Icon className="mr-1 size-3.5" name="plus" /> Add shot
        </Button>
      </div>
      <div className="mt-2 flex flex-col gap-3">
        {project.shots.map((shot, index) => (
          <div className="rounded-lg border border-border/60 p-2" key={shot.editorId}>
            <div className="mb-2 flex items-center gap-2">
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
                step={0.5}
                type="number"
                value={shot.durationSeconds}
                onChange={(e) => updateShot(index, { durationSeconds: Number(e.target.value) })}
              />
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
              placeholder="Narration"
              value={shot.narration}
              onChange={(e) => updateShot(index, { narration: e.target.value })}
            />
            <div className="mt-2 flex gap-2">
              <Input
                aria-label={`Shot ${index + 1} image file ID`}
                className="h-8 flex-1 text-xs"
                placeholder="Library image file ID"
                value={shot.imageFileId}
                onChange={(e) => updateShot(index, { imageFileId: e.target.value })}
              />
              <Button onClick={loadLibrary} size="sm" variant="outline">
                Library
              </Button>
            </div>
            {files.length > 0 && (
              <select
                aria-label={`Choose image for shot ${index + 1}`}
                className="mt-2 h-8 w-full rounded-md border border-input bg-background px-2 text-xs"
                value={shot.imageFileId}
                onChange={(e) => updateShot(index, { imageFileId: e.target.value })}
              >
                <option value="">Choose a Library image</option>
                {files.map((file) => (
                  <option key={file.id} value={file.id}>
                    {file.originalName}
                  </option>
                ))}
              </select>
            )}
          </div>
        ))}
      </div>
      {message && (
        <p aria-live="polite" className="mt-3 text-xs text-muted-foreground">
          {message}
        </p>
      )}
    </section>
  );
}
