//! Mesh-conditioning renderer: the Generator agent's flat `media_mesh`
//! envelope. The measured health of the mesh IS the grade — verts, tris,
//! watertightness, boundary/non-manifold edges and shell count — and the UV
//! layout, collision hulls and physics are each an OPTIONAL block (a script
//! that never asked for hulls reports none). The script that ran rides along so
//! a repair edits it instead of starting over. Foreign payloads are refused
//! (null), never half-rendered.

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

type Health = {
  verts: number | null;
  tris: number | null;
  watertight: boolean | null;
  components: number | null;
  boundaryEdges: number | null;
  nonManifoldEdges: number | null;
  zeroAreaTris: number | null;
  size: [number, number, number] | null;
};

type Uv = { charts: number | null; coverage: number | null; overlappingCharts: number | null; texelCv: number | null };
type Hulls = { hulls: number | null; maxVertsPerHull: number | null; concavityRatio: number | null; totalHullVolume: number | null };
type Physics = {
  mass: number | null;
  stable: boolean | null;
  supportMargin: number | null;
  tipAngleDeg: number | null;
  comVisualOffset: number | null;
};

function health(v: unknown): Health | null {
  if (!isRecord(v)) return null;
  const size =
    Array.isArray(v.size) && v.size.length === 3
      ? (v.size.map((n) => num(n) ?? 0) as [number, number, number])
      : null;
  return {
    verts: num(v.verts),
    tris: num(v.tris),
    watertight: typeof v.watertight === "boolean" ? v.watertight : null,
    components: num(v.components),
    boundaryEdges: num(v.boundaryEdges),
    nonManifoldEdges: num(v.nonManifoldEdges),
    zeroAreaTris: num(v.zeroAreaTris),
    size,
  };
}

function uv(v: unknown): Uv | null {
  if (!isRecord(v)) return null;
  return {
    charts: num(v.charts),
    coverage: num(v.coverage),
    overlappingCharts: num(v.overlappingCharts),
    texelCv: num(v.texelCv),
  };
}

function hulls(v: unknown): Hulls | null {
  if (!isRecord(v)) return null;
  return {
    hulls: num(v.hulls),
    maxVertsPerHull: num(v.maxVertsPerHull),
    concavityRatio: num(v.concavityRatio),
    totalHullVolume: num(v.totalHullVolume),
  };
}

function physics(v: unknown): Physics | null {
  if (!isRecord(v)) return null;
  return {
    mass: num(v.mass),
    stable: typeof v.stable === "boolean" ? v.stable : null,
    supportMargin: num(v.supportMargin),
    tipAngleDeg: num(v.tipAngleDeg),
    comVisualOffset: num(v.comVisualOffset),
  };
}

/** The mesh's measured health, one fact per line item — the defects a repair
 * loop acts on (`boundaryEdges`, `nonManifoldEdges`, shell count) print in the
 * destructive tone rather than reading like another count. */
function HealthBlock({ h }: { h: Health }) {
  const box = h.size ? h.size.map((n) => fmtNum(n)).join(" × ") : null;
  const facts: string[] = [];
  if (h.verts != null) facts.push(`${fmtNum(h.verts)} verts`);
  if (h.tris != null) facts.push(`${fmtNum(h.tris)} tris`);
  if (h.components != null) facts.push(`${fmtNum(h.components)} shell${h.components === 1 ? "" : "s"}`);
  if (box) facts.push(`${box} m`);
  const defects: string[] = [];
  if (h.boundaryEdges) defects.push(`${fmtNum(h.boundaryEdges)} boundary edges`);
  if (h.nonManifoldEdges) defects.push(`${fmtNum(h.nonManifoldEdges)} non-manifold edges`);
  if (h.zeroAreaTris) defects.push(`${fmtNum(h.zeroAreaTris)} zero-area tris`);
  return (
    <div className="rounded-lg border p-3">
      <div className="flex items-baseline justify-between gap-3">
        <span className="text-muted-foreground text-xs">Mesh health</span>
        <span className={h.watertight === false ? "text-warning shrink-0 text-xs" : "text-muted-foreground shrink-0 text-xs"}>
          {h.watertight === false ? "Open" : h.watertight === true ? "Watertight" : "—"}
        </span>
      </div>
      {facts.length > 0 && (
        <div className="text-muted-foreground mt-1 text-xs tabular-nums">{facts.join(" · ")}</div>
      )}
      {defects.length > 0 && (
        <div className="text-destructive mt-1 text-xs tabular-nums">{defects.join(" · ")}</div>
      )}
    </div>
  );
}

function UvBlock({ u }: { u: Uv }) {
  const facts: string[] = [];
  if (u.charts != null) facts.push(`${fmtNum(u.charts)} charts`);
  if (u.overlappingCharts) facts.push(`${fmtNum(u.overlappingCharts)} overlapping`);
  if (u.texelCv != null) facts.push(`texel CV ${fmtNum(u.texelCv)}`);
  return (
    <div className="rounded-lg border p-3">
      <div className="flex items-baseline justify-between gap-3">
        <span className="text-muted-foreground text-xs">UV layout</span>
        <span className="text-foreground text-sm tabular-nums">
          {u.coverage != null ? `${fmtNum(Math.round(u.coverage * 1000) / 10)}% covered` : "—"}
        </span>
      </div>
      {facts.length > 0 && (
        <div className="text-muted-foreground mt-1 text-xs tabular-nums">{facts.join(" · ")}</div>
      )}
    </div>
  );
}

function HullsBlock({ h }: { h: Hulls }) {
  const facts: string[] = [];
  if (h.maxVertsPerHull != null) facts.push(`max ${fmtNum(h.maxVertsPerHull)} verts/hull`);
  if (h.concavityRatio != null) facts.push(`concavity ${fmtNum(h.concavityRatio)}`);
  if (h.totalHullVolume != null) facts.push(`${fmtNum(h.totalHullVolume)} m³`);
  return (
    <div className="rounded-lg border p-3">
      <div className="flex items-baseline justify-between gap-3">
        <span className="text-muted-foreground text-xs">Collision hulls</span>
        <span className="text-foreground text-sm tabular-nums">
          {h.hulls != null ? `${fmtNum(h.hulls)} hull${h.hulls === 1 ? "" : "s"}` : "—"}
        </span>
      </div>
      {facts.length > 0 && (
        <div className="text-muted-foreground mt-1 text-xs tabular-nums">{facts.join(" · ")}</div>
      )}
    </div>
  );
}

/** Mass and stability: an unstable asset tips over the moment it is dropped
 * into a scene, so the verdict prints beside the number. */
function PhysicsBlock({ p }: { p: Physics }) {
  const facts: string[] = [];
  if (p.supportMargin != null) facts.push(`support margin ${fmtNum(p.supportMargin)}`);
  if (p.tipAngleDeg != null) facts.push(`tip angle ${fmtNum(p.tipAngleDeg)}°`);
  if (p.comVisualOffset != null) facts.push(`CoM offset ${fmtNum(p.comVisualOffset)}`);
  return (
    <div className="rounded-lg border p-3">
      <div className="flex items-baseline justify-between gap-3">
        <span className="text-muted-foreground text-xs">Physics</span>
        <span className={p.stable === false ? "text-warning shrink-0 text-xs" : "text-muted-foreground shrink-0 text-xs"}>
          {p.mass != null ? `${fmtNum(p.mass)} kg` : "—"}
          {p.stable === false ? " · unstable" : p.stable === true ? " · stable" : ""}
        </span>
      </div>
      {facts.length > 0 && (
        <div className="text-muted-foreground mt-1 text-xs tabular-nums">{facts.join(" · ")}</div>
      )}
    </div>
  );
}

/** `media_mesh` → {kind:"media_mesh", lane:"mesh", engine:"Hullyeah",
 *  fileId, fileName, format, bytes, imported, ok, health, uv, hulls, physics,
 *  lods, stats, text, issues, elapsedMs, script, note}. */
export function renderMediaMesh(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "media_mesh") return null;
  const fileId = str(d.fileId);
  if (!fileId) return null;
  const fileName = str(d.fileName) ?? fileId;
  const format = (str(d.format) ?? "").toUpperCase() || null;
  const imported = str(d.imported);
  const ok = typeof d.ok === "boolean" ? d.ok : null;
  const elapsed = num(d.elapsedMs);
  const bytes = num(d.bytes);
  const lods = num(d.lods);
  const text = str(d.text);
  const note = str(d.note);
  const script = str(d.script);
  const healthV = health(d.health);
  const uvV = uv(d.uv);
  const hullsV = hulls(d.hulls);
  const physicsV = physics(d.physics);
  const issues = Array.isArray(d.issues)
    ? d.issues.filter((s): s is string => typeof s === "string" && s.length > 0)
    : [];
  const stats = isRecord(d.stats) && Object.keys(d.stats).length > 0 ? d.stats : null;

  const metrics: Metric[] = [
    { label: "Format", value: format ?? "—" },
    {
      label: "Geometry",
      value: ok === false ? "Needs attention" : healthV?.watertight === true ? "Watertight" : "Open",
      tone: ok === false ? "danger" : healthV?.watertight === true ? "ok" : "warn",
    },
    {
      label: "Tris",
      value: healthV?.tris != null ? fmtNum(healthV.tris) : "—",
      sub: healthV?.verts != null ? `${fmtNum(healthV.verts)} verts` : undefined,
    },
    {
      label: "UV",
      value: uvV?.coverage != null ? `${fmtNum(Math.round(uvV.coverage * 1000) / 10)}%` : "—",
      sub: uvV?.charts != null ? `${fmtNum(uvV.charts)} charts` : undefined,
    },
    {
      label: "Mass",
      value: physicsV?.mass != null ? `${fmtNum(physicsV.mass)} kg` : "—",
      sub: physicsV?.stable === false ? "unstable" : physicsV?.stable === true ? "stable" : undefined,
    },
    {
      label: "Build",
      value: elapsed != null ? `${fmtNum(elapsed)} ms` : "—",
      sub: imported
        ? `imported ${imported}`
        : lods
          ? `${fmtNum(lods)} LODs`
          : bytes != null
            ? `${fmtNum(Math.round(bytes / 1024))} KiB`
            : undefined,
    },
  ];

  return (
    <TextCard>
      <MetricGrid items={metrics} />
      <StoredFileRow fileId={fileId} label={fileName} name={fileName} />
      {healthV && <HealthBlock h={healthV} />}
      {uvV && <UvBlock u={uvV} />}
      {hullsV && <HullsBlock h={hullsV} />}
      {physicsV && <PhysicsBlock p={physicsV} />}
      {issues.length > 0 && (
        <ul className="text-destructive space-y-1 text-xs">
          {issues.map((issue) => (
            <li className="break-words font-mono" key={issue}>
              {issue}
            </li>
          ))}
        </ul>
      )}
      {stats && (
        <details className="group">
          <summary className="text-muted-foreground cursor-pointer text-xs select-none">
            Engine stats
          </summary>
          <pre className="text-muted-foreground mt-1.5 overflow-x-auto whitespace-pre-wrap break-words font-mono text-[0.6875rem]">
            {JSON.stringify(stats, null, 2)}
          </pre>
        </details>
      )}
      {text && (
        <details className="group">
          <summary className="text-muted-foreground cursor-pointer text-xs select-none">
            Engine report
          </summary>
          <pre className="text-muted-foreground mt-1.5 overflow-x-auto whitespace-pre-wrap break-words font-mono text-[0.6875rem]">
            {text}
          </pre>
        </details>
      )}
      {script && (
        <details className="group">
          <summary className="text-muted-foreground cursor-pointer text-xs select-none">
            Script (Hullyeah-Pipe)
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
