//! Jolteon 3D still renderer: the Generator agent's flat `media_3d` envelope.
//! One stored PNG, the render oracle's verdict, and the scene that produced it
//! (returned so the next attempt edits the generated DSL instead of starting
//! over). Foreign payloads are refused (null), never half-rendered.

import { type ReactNode } from "react";


import { parse, isRecord, str, num, fmtNum, Footnote, MetricGrid, StoredFileRow, TextCard, type Metric } from "./shared";


/** `media_3d_render` → {kind:"media_3d", lane:"3d", engine:"Jolteon", fileId,
 *  fileName, source, width, height, resolution, elapsedMs, ok, report,
 *  issues, script, sheets:[{kind,fileId,fileName}], sheetError, note}. */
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
  const sheetError = str(d.sheetError);
  const issues = Array.isArray(d.issues)
    ? d.issues.filter((issue): issue is string => typeof issue === "string" && issue.length > 0)
    : [];
  const sheets = Array.isArray(d.sheets)
    ? d.sheets.flatMap((row): { kind: string; fileId: string; fileName: string }[] => {
        if (!isRecord(row)) return [];
        const id = str(row.fileId);
        if (!id) return [];
        return [{ kind: str(row.kind) ?? "sheet", fileId: id, fileName: str(row.fileName) ?? id }];
      })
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
      {sheets.map((sheet) => (
        <StoredFileRow
          fileId={sheet.fileId}
          key={sheet.fileId}
          label={sheetLabel(sheet.kind)}
          name={sheet.fileName}
        />
      ))}
      {sheetError && <Footnote>{sheetError}</Footnote>}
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

/** A contact sheet's reader-facing name. */
function sheetLabel(kind: string): string {
  if (kind === "4view") return "4-view sheet";
  if (kind === "turn6") return "6-view turntable sheet";
  return `${kind} sheet`;
}
