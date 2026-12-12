//! Vector-drafting renderer: the Generator agent's flat `media_vector`
//! envelope. One stored drawing, the artboard it was authored on, the raster a
//! `png` export actually produced, and the hard defects that keep a drawing
//! from exporting — a `forma` profile with no closed contour is the one that
//! lands a file and still fails. The script rides along so a repair edits it
//! instead of starting over. Foreign payloads are refused (null), never
//! half-rendered.

import { type ReactNode } from "react";

import {
  parse,
  isRecord,
  str,
  num,
  fmtNum,
  Footnote,
  MetricGrid,
  StoredFileRow,
  TextCard,
  type Metric,
} from "./shared";

type Artboard = {
  width: number | null;
  height: number | null;
  units: string | null;
};

function artboard(v: unknown): Artboard | null {
  if (!isRecord(v)) return null;
  return {
    width: num(v.width),
    height: num(v.height),
    units: str(v.units) ?? null,
  };
}

/** `240 × 160 mm` — the canvas the drawing was authored on. */
function artboardLabel(a: Artboard | null): string | null {
  if (!a || a.width == null || a.height == null) return null;
  return `${fmtNum(a.width)} × ${fmtNum(a.height)}${a.units ? ` ${a.units}` : ""}`;
}

/** `2048x1536` → `2048 × 1536 px`, the raster a `png` export produced. */
function rasterLabel(raw: string | undefined): string | null {
  if (!raw) return null;
  const [w, h] = raw.split("x");
  if (!w || !h) return null;
  return `${w} × ${h} px`;
}

/** `media_vector` → {kind:"media_vector", lane:"2d", engine:"Clipen", fileId,
 *  fileName, format, bytes, imported, ok, shapes, artboard, raster, text,
 *  issues, elapsedMs, script, note}. */
export function renderMediaVector(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "media_vector") return null;
  const fileId = str(d.fileId);
  if (!fileId) return null;
  const fileName = str(d.fileName) ?? fileId;
  const format = (str(d.format) ?? "").toUpperCase() || null;
  const imported = str(d.imported);
  const ok = typeof d.ok === "boolean" ? d.ok : null;
  const shapes = num(d.shapes);
  const elapsed = num(d.elapsedMs);
  const bytes = num(d.bytes);
  const raster = rasterLabel(str(d.raster));
  const text = str(d.text);
  const note = str(d.note);
  const script = str(d.script);
  const board = artboard(d.artboard);
  const issues = Array.isArray(d.issues)
    ? d.issues.filter((s): s is string => typeof s === "string" && s.length > 0)
    : [];

  const metrics: Metric[] = [
    { label: "Format", value: format ?? "—" },
    { label: "Shapes", value: shapes != null ? fmtNum(shapes) : "—" },
    { label: "Artboard", value: artboardLabel(board) ?? "—" },
    {
      label: "Verdict",
      value: ok === true ? "Exported" : ok === false ? "Needs attention" : "—",
      tone: ok === false ? "danger" : ok === true ? "ok" : "default",
    },
    { label: "Size", value: bytes != null ? `${fmtNum(Math.round(bytes / 1024))} KiB` : "—" },
    {
      label: "Build",
      value: elapsed != null ? `${fmtNum(elapsed)} ms` : "—",
      sub: imported ? `imported ${imported}` : undefined,
    },
  ];

  return (
    <TextCard>
      <MetricGrid items={metrics} />
      <StoredFileRow fileId={fileId} label={fileName} name={fileName} />
      {raster && (
        <div className="text-muted-foreground text-xs tabular-nums">Raster {raster}</div>
      )}
      {format === "FORMA" && (
        <div className="text-muted-foreground text-xs">
          Extrusion profile — feed it to <span className="font-mono">media_3d_model</span> to
          get a solid.
        </div>
      )}
      {issues.length > 0 && (
        <ul className="text-destructive space-y-1 text-xs">
          {issues.map((issue) => (
            <li className="break-words font-mono" key={issue}>
              {issue}
            </li>
          ))}
        </ul>
      )}
      {script && (
        <details className="group">
          <summary className="text-muted-foreground cursor-pointer text-xs select-none">
            Script (Clipen-Pipe)
          </summary>
          <pre className="text-muted-foreground mt-1.5 overflow-x-auto whitespace-pre-wrap break-words font-mono text-[0.6875rem]">
            {script}
          </pre>
        </details>
      )}
      {text && <Footnote>{text}</Footnote>}
      {note && <Footnote>{note}</Footnote>}
    </TextCard>
  );
}
