//! ManimGX animation renderer: the Generator agent's flat `media_animation`
//! envelope. One stored MP4 plus an optional storyboard PNG, the layout
//! sample verdict, and the CLI's own report summary. Foreign payloads are
//! refused (null), never half-rendered.

import { type ReactNode } from "react";


import { parse, isRecord, str, num, fmtNum, Footnote, MetricGrid, StoredFileRow, TextCard, type Metric } from "./shared";


/** `media_animation_render` → {kind:"media_animation", lane:"animation",
 *  engine:"ManimGX", fileId, fileName, storyboardFileId, storyboardFileIds,
 *  durationSeconds, resolution, fps, layoutOk, layout, issues, note}. */
export function renderMediaAnimation(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "media_animation") return null;
  const fileId = str(d.fileId);
  if (!fileId) return null;
  const fileName = str(d.fileName) ?? fileId;
  const storyboardId = str(d.storyboardFileId);
  const storyboardIds = Array.isArray(d.storyboardFileIds)
    ? d.storyboardFileIds.filter((id): id is string => typeof id === "string" && id.length > 0)
    : storyboardId
      ? [storyboardId]
      : [];
  const duration = num(d.durationSeconds);
  const fps = num(d.fps);
  const layoutOk = typeof d.layoutOk === "boolean" ? d.layoutOk : null;
  const layout = str(d.layout);
  const note = str(d.note);
  const issues = Array.isArray(d.issues)
    ? d.issues.filter((issue): issue is string => typeof issue === "string" && issue.length > 0)
    : [];

  const metrics: Metric[] = [
    { label: "Duration", value: duration != null ? `${fmtNum(duration)}s` : "—" },
    { label: "Resolution", value: str(d.resolution) ?? "—" },
    { label: "FPS", value: fps != null ? fmtNum(fps) : "—" },
    {
      label: "Layout",
      value: layoutOk === true ? "OK" : layoutOk === false ? "Needs attention" : "—",
      sub: layout,
      tone: layoutOk === false ? "warn" : layoutOk === true ? "ok" : "default",
    },
  ];

  return (
    <TextCard>
      <MetricGrid items={metrics} />
      <div className="space-y-1.5">
        <StoredFileRow fileId={fileId} label={fileName} name={fileName} />
        {storyboardIds.map((id, index) => (
          <StoredFileRow
            fileId={id}
            key={id}
            label={index === 0 ? "Storyboard" : `Storyboard ${index + 1}`}
            name="storyboard.png"
          />
        ))}
      </div>
      {issues.length > 0 && (
        <ul className="text-muted-foreground space-y-1 text-xs">
          {issues.map((issue) => (
            <li className="break-words font-mono" key={issue}>
              {issue}
            </li>
          ))}
        </ul>
      )}
      {note && <Footnote>{note}</Footnote>}
    </TextCard>
  );
}
