//! Solid-modeling renderer: the Generator agent's flat `media_3d_model`
//! envelope. One stored CAD/mesh file, the per-part geometry facts the kernel
//! measured, the hard defects that keep a part from being a solid, and the
//! advisory lint findings. The script that ran rides along so a repair edits it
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

type Part = {
  name: string;
  faces: number | null;
  tris: number | null;
  verts: number | null;
  volume: number | null;
  surfaceArea: number | null;
  watertight: boolean | null;
  components: number | null;
  nonManifoldEdges: number | null;
  boundaryEdges: number | null;
  degenerateFaces: number | null;
  size: [number, number, number] | null;
};

function part(v: unknown): Part | null {
  if (!isRecord(v)) return null;
  const name = str(v.name);
  if (!name) return null;
  const size = Array.isArray(v.size) && v.size.length === 3
    ? (v.size.map((n) => num(n) ?? 0) as [number, number, number])
    : null;
  return {
    name,
    faces: num(v.faces),
    tris: num(v.tris),
    verts: num(v.verts),
    volume: num(v.volume),
    surfaceArea: num(v.surfaceArea),
    watertight: typeof v.watertight === "boolean" ? v.watertight : null,
    components: num(v.components),
    nonManifoldEdges: num(v.nonManifoldEdges),
    boundaryEdges: num(v.boundaryEdges),
    degenerateFaces: num(v.degenerateFaces),
    size,
  };
}

/** A part's bbox as `40 × 20 × 4 mm` — the number a user checks against the
 * drawing, in the model's own unit. */
function bbox(p: Part, unit: string): string | null {
  if (!p.size) return null;
  return `${p.size.map((n) => fmtNum(n)).join(" × ")} ${unit}`;
}

/** One part's geometry facts. A part that is not a closed manifold is the
 * reason the call is not `ok`, so its defects are printed on the row instead
 * of hidden behind the summary badge. */
function PartRow({ p, unit }: { p: Part; unit: string }) {
  const facts: string[] = [];
  if (p.faces != null) facts.push(`${fmtNum(p.faces)} faces`);
  if (p.tris != null) facts.push(`${fmtNum(p.tris)} tris`);
  if (p.verts != null) facts.push(`${fmtNum(p.verts)} verts`);
  if (p.components != null && p.components > 1) facts.push(`${p.components} shells`);
  const box = bbox(p, unit);

  const defects: string[] = [];
  if (p.boundaryEdges) defects.push(`${p.boundaryEdges} boundary edges`);
  if (p.nonManifoldEdges) defects.push(`${p.nonManifoldEdges} non-manifold edges`);
  if (p.degenerateFaces) defects.push(`${p.degenerateFaces} degenerate faces`);

  return (
    <div className="rounded-lg border p-3">
      <div className="flex items-baseline justify-between gap-3">
        <span className="text-foreground truncate font-mono text-sm">{p.name}</span>
        <span
          className={
            p.watertight === false
              ? "text-warning shrink-0 text-xs"
              : "text-muted-foreground shrink-0 text-xs"
          }
        >
          {p.watertight === false ? "Open" : p.watertight === true ? "Watertight" : "—"}
        </span>
      </div>
      <div className="text-muted-foreground mt-1 text-xs tabular-nums">
        {[box, ...facts].filter(Boolean).join(" · ")}
      </div>
      {p.volume != null && (
        <div className="text-muted-foreground mt-0.5 text-xs tabular-nums">
          {fmtNum(p.volume)} {unit}³{p.surfaceArea != null && ` · ${fmtNum(p.surfaceArea)} ${unit}²`}
        </div>
      )}
      {defects.length > 0 && (
        <div className="text-destructive mt-1 text-xs">{defects.join(" · ")}</div>
      )}
    </div>
  );
}

/** `media_3d_model` → {kind:"media_3d_model", lane:"3d", engine:"Sculta",
 *  fileId, fileName, format, unit, bytes, imported, ok, parts, issues, lints,
 *  text, elapsedMs, script, note}. */
export function renderMedia3dModel(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "media_3d_model") return null;
  const fileId = str(d.fileId);
  if (!fileId) return null;
  const fileName = str(d.fileName) ?? fileId;
  const format = (str(d.format) ?? "").toUpperCase() || null;
  const unit = str(d.unit) ?? "m";
  const imported = str(d.imported);
  const ok = typeof d.ok === "boolean" ? d.ok : null;
  const elapsed = num(d.elapsedMs);
  const bytes = num(d.bytes);
  const text = str(d.text);
  const note = str(d.note);
  const script = str(d.script);
  const parts = Array.isArray(d.parts)
    ? d.parts.map(part).filter((p): p is Part => p !== null)
    : [];
  const issues = Array.isArray(d.issues)
    ? d.issues.filter((s): s is string => typeof s === "string" && s.length > 0)
    : [];
  const lints = Array.isArray(d.lints)
    ? d.lints.filter((s): s is string => typeof s === "string" && s.length > 0)
    : [];

  const metrics: Metric[] = [
    { label: "Format", value: format ?? "—" },
    {
      label: "Parts",
      value: String(parts.length),
      sub: parts.length === 1 ? parts[0].name : undefined,
    },
    {
      label: "Geometry",
      value: ok === true ? "Solid" : ok === false ? "Needs attention" : "—",
      tone: ok === false ? "danger" : ok === true ? "ok" : "default",
    },
    { label: "Unit", value: unit },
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
      {parts.length > 0 && (
        <div className="space-y-2">
          {parts.map((p) => (
            <PartRow key={p.name} p={p} unit={unit} />
          ))}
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
      {lints.length > 0 && (
        <details className="group">
          <summary className="text-muted-foreground cursor-pointer text-xs select-none">
            Craftsmanship ({lints.length})
          </summary>
          <ul className="text-muted-foreground mt-1.5 space-y-1 text-xs">
            {lints.map((lint) => (
              <li className="break-words font-mono" key={lint}>
                {lint}
              </li>
            ))}
          </ul>
        </details>
      )}
      {script && (
        <details className="group">
          <summary className="text-muted-foreground cursor-pointer text-xs select-none">
            Script (Sculta-Pipe)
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
