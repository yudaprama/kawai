//! Jolteon 3D still renderer: the Generator agent's flat `media_3d` envelope.
//! One stored PNG, the render oracle's verdict, and the scene that produced it
//! (returned so the next attempt edits the generated DSL instead of starting
//! over). Foreign payloads are refused (null), never half-rendered.

import { type ReactNode } from "react";

import { FileIcon } from "@/components/shared/file-icon";
import { emitOpenPreview } from "@/lib/preview-bridge";

import { parse, isRecord, str, num, fmtNum, Footnote, MetricGrid, TextCard, type Metric } from "./shared";

/** A stored artifact the app preview overlay can open by id. */
function StoredFileRow({ fileId, label, name }: { fileId: string; label: string; name: string }) {
  return (
    <button
      className="bg-card hover:bg-accent/40 flex w-full items-center gap-3 rounded-lg border px-3 py-2 text-left"
      onClick={() => emitOpenPreview(fileId, name)}
      title={`Open ${label}`}
      type="button"
    >
      <FileIcon className="size-5 shrink-0" name={name} />
      <div className="min-w-0 flex-1">
        <div className="text-foreground truncate text-sm">{label}</div>
        <div className="text-muted-foreground truncate font-mono text-[0.6875rem]" title={fileId}>
          {fileId}
        </div>
      </div>
    </button>
  );
}

/** `media_3d_render` → {kind:"media_3d", lane:"3d", engine:"Jolteon", fileId,
 *  fileName, source, width, height, resolution, elapsedMs, ok, report,
 *  issues, script, note}. */
export function renderMedia3d(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "media_3d") return null;
  const fileId = str(d.fileId);
  if (!fileId) return null;
  const fileName = str(d.fileName) ?? fileId;
  const width = num(d.width);
  const height = num(d.height);
  const resolution =
    str(d.resolution) ?? (width != null && height != null ? `${width}x${height}` : null);
  const ok = typeof d.ok === "boolean" ? d.ok : null;
  const elapsed = num(d.elapsedMs);
  const source = str(d.source);
  const report = str(d.report);
  const note = str(d.note);
  const script = str(d.script);
  const issues = Array.isArray(d.issues)
    ? d.issues.filter((issue): issue is string => typeof issue === "string" && issue.length > 0)
    : [];

  const metrics: Metric[] = [
    { label: "Resolution", value: resolution ?? "—" },
    { label: "Render", value: elapsed != null ? `${fmtNum(elapsed)} ms` : "—" },
    {
      label: "Oracle",
      value: ok === true ? "OK" : ok === false ? "Needs attention" : "—",
      tone: ok === false ? "warn" : ok === true ? "ok" : "default",
    },
    {
      label: "Source",
      value: source?.startsWith("file:") ? "3D model" : source ?? "—",
      sub: source?.startsWith("file:") ? source.slice(5) : undefined,
    },
  ];

  return (
    <TextCard>
      <MetricGrid items={metrics} />
      <StoredFileRow fileId={fileId} label={fileName} name={fileName} />
      {issues.length > 0 && (
        <ul className="text-muted-foreground space-y-1 text-xs">
          {issues.map((issue) => (
            <li className="break-words font-mono" key={issue}>
              {issue}
            </li>
          ))}
        </ul>
      )}
      {report && (
        <details className="group">
          <summary className="text-muted-foreground cursor-pointer text-xs select-none">
            Render report
          </summary>
          <pre className="text-muted-foreground mt-1.5 overflow-x-auto whitespace-pre-wrap break-words font-mono text-[0.6875rem]">
            {report}
          </pre>
        </details>
      )}
      {script && (
        <details className="group">
          <summary className="text-muted-foreground cursor-pointer text-xs select-none">
            Scene (Jolteon-Pipe)
          </summary>
          <pre className="text-muted-foreground mt-1.5 overflow-x-auto whitespace-pre-wrap break-words font-mono text-[0.6875rem]">
            {script}
          </pre>
        </details>
      )}
      {note && <Footnote>{note}</Footnote>}
    </TextCard>
  );
}
