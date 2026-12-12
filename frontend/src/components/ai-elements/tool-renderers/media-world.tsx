//! Procedural-world renderer: the Generator agent's flat `media_world`
//! envelope. One asset is exported per call, but the run is a scene of coupled
//! assets — the card shows the exported asset's own numbers beside every asset
//! the script touched, because the others are one call away. Terrain appears
//! only when the run produced one, the lint findings are the grade, and the
//! engine's own stats dump rides in a collapsible block. Foreign payloads are
//! refused (null), never half-rendered.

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

/** One asset of the scene. Species-specific numbers arrive under their own
 * snake_case keys (`terrain_relief_m`, `eco_instances`, …), so every field is
 * read on its own and a missing one simply does not print. */
type WorldAsset = {
  name: string;
  species: string | null;
  vertices: number | null;
  triangles: number | null;
  skinJoints: number | null;
  woodNm: number | null;
  terrainReliefM: number | null;
  terrainMeanSvf: number | null;
  terrainMaxSlopeDeg: number | null;
  waterCoveragePct: number | null;
  mossCoveragePct: number | null;
  rockBoundaryEdges: number | null;
  rockTTerminations: number | null;
  ecoInstances: number | null;
  hsuSettledErrorM: number | null;
  minBucklingSafety: number | null;
  windMaxSwayM: number | null;
};

type Terrain = {
  reliefM: number | null;
  meanSvf: number | null;
  maxSlopeDeg: number | null;
};

type Lint = {
  code: string;
  severity: string | null;
  message: string | null;
  asset: string | null;
};

function worldAsset(v: unknown): WorldAsset | null {
  if (!isRecord(v)) return null;
  const name = str(v.name);
  if (!name) return null;
  return {
    name,
    species: str(v.species) ?? null,
    vertices: num(v.vertices),
    triangles: num(v.triangles),
    skinJoints: num(v.skin_joints),
    woodNm: num(v.wood_nm),
    terrainReliefM: num(v.terrain_relief_m),
    terrainMeanSvf: num(v.terrain_mean_svf),
    terrainMaxSlopeDeg: num(v.terrain_max_slope_deg),
    waterCoveragePct: num(v.water_coverage_pct),
    mossCoveragePct: num(v.moss_coverage_pct),
    rockBoundaryEdges: num(v.rock_boundary_edges),
    rockTTerminations: num(v.rock_t_terminations),
    ecoInstances: num(v.eco_instances),
    hsuSettledErrorM: num(v.hsu_settled_error_m),
    minBucklingSafety: num(v.min_buckling_safety),
    windMaxSwayM: num(v.wind_max_sway_m),
  };
}

function terrain(v: unknown): Terrain | null {
  if (!isRecord(v)) return null;
  return {
    reliefM: num(v.reliefM),
    meanSvf: num(v.meanSvf),
    maxSlopeDeg: num(v.maxSlopeDeg),
  };
}

function lint(v: unknown): Lint | null {
  if (!isRecord(v)) return null;
  const code = str(v.code);
  if (!code) return null;
  return {
    code,
    severity: str(v.severity) ?? null,
    message: str(v.message) ?? null,
    asset: str(v.asset) ?? null,
  };
}

/** One asset of the scene: what it is, how heavy it is, and the species'
 * own numbers when it carries any. */
function AssetRow({ a }: { a: WorldAsset }) {
  const facts: string[] = [];
  if (a.vertices != null) facts.push(`${fmtNum(a.vertices)} v`);
  if (a.triangles != null) facts.push(`${fmtNum(a.triangles)} tri`);
  if (a.skinJoints != null && a.skinJoints > 0) facts.push(`${fmtNum(a.skinJoints)} joints`);
  if (a.woodNm != null && a.woodNm > 0) facts.push(`${fmtNum(a.woodNm)} wood links`);
  if (a.terrainReliefM != null) facts.push(`${fmtNum(a.terrainReliefM)} m relief`);
  if (a.terrainMeanSvf != null) facts.push(`svf ${fmtNum(a.terrainMeanSvf)}`);
  if (a.terrainMaxSlopeDeg != null) facts.push(`${fmtNum(a.terrainMaxSlopeDeg)}° max slope`);
  if (a.waterCoveragePct != null) facts.push(`${fmtNum(a.waterCoveragePct)}% water`);
  if (a.mossCoveragePct != null) facts.push(`${fmtNum(a.mossCoveragePct)}% moss`);
  if (a.rockBoundaryEdges != null) facts.push(`${fmtNum(a.rockBoundaryEdges)} rock boundary edges`);
  if (a.rockTTerminations != null) facts.push(`${fmtNum(a.rockTTerminations)} rock T-terminations`);
  if (a.ecoInstances != null) facts.push(`${fmtNum(a.ecoInstances)} instances`);
  if (a.hsuSettledErrorM != null) facts.push(`settled ${fmtNum(a.hsuSettledErrorM)} m`);
  if (a.minBucklingSafety != null) facts.push(`buckling ${fmtNum(a.minBucklingSafety)}×`);
  if (a.windMaxSwayM != null) facts.push(`${fmtNum(a.windMaxSwayM)} m sway`);
  return (
    <div className="rounded-lg border p-3">
      <div className="flex items-baseline justify-between gap-3">
        <span className="text-foreground truncate font-mono text-sm">{a.name}</span>
        <span className="text-muted-foreground shrink-0 text-xs">{a.species ?? "—"}</span>
      </div>
      <div className="text-muted-foreground mt-1 text-xs tabular-nums">
        {facts.join(" · ") || "—"}
      </div>
    </div>
  );
}

/** The terrain the run produced, when it produced one — relief leads because
 * it is the shape; sky-view factor and slope say how usable it is. */
function TerrainBlock({ t }: { t: Terrain }) {
  const facts: string[] = [];
  if (t.meanSvf != null) facts.push(`mean sky-view ${fmtNum(t.meanSvf)}`);
  if (t.maxSlopeDeg != null) facts.push(`${fmtNum(t.maxSlopeDeg)}° max slope`);
  if (t.reliefM == null && !facts.length) return null;
  return (
    <div className="rounded-lg border p-3">
      <div className="flex items-baseline justify-between gap-3">
        <span className="text-muted-foreground text-xs">Terrain</span>
        <span className="text-foreground text-sm tabular-nums">
          {t.reliefM != null ? `${fmtNum(t.reliefM)} m relief` : "—"}
        </span>
      </div>
      {facts.length > 0 && (
        <div className="text-muted-foreground mt-1 text-xs tabular-nums">{facts.join(" · ")}</div>
      )}
    </div>
  );
}

/** One lint finding: a warning is craftsmanship, an error is why `ok` is
 * false, so the two never print in the same tone. */
function LintRow({ l }: { l: Lint }) {
  const danger = l.severity === "error";
  return (
    <div className="rounded-lg border p-3">
      <div className="flex items-baseline justify-between gap-3">
        <span className="text-foreground truncate font-mono text-xs">{l.code}</span>
        <span className={danger ? "text-destructive shrink-0 text-xs" : "text-warning shrink-0 text-xs"}>
          {l.severity ?? "—"}
        </span>
      </div>
      <div className="text-muted-foreground mt-1 text-xs">
        {[l.asset, l.message].filter(Boolean).join(" · ") || "—"}
      </div>
    </div>
  );
}

/** `media_world` → {kind:"media_world", lane:"world", engine:"Rootcause",
 *  fileId, fileName, format, bytes, ok, asset, species, seed, target,
 *  totalAssets, assets, vertices, triangles, skinJoints, terrain, lint, stats,
 *  issues, elapsedMs, script, note}. */
export function renderMediaWorld(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "media_world") return null;
  const fileId = str(d.fileId);
  if (!fileId) return null;
  const fileName = str(d.fileName) ?? fileId;
  const format = (str(d.format) ?? "").toUpperCase() || null;
  const imported = str(d.imported);
  const ok = typeof d.ok === "boolean" ? d.ok : null;
  const asset = str(d.asset);
  const species = str(d.species);
  const seed = num(d.seed);
  const target = str(d.target);
  const totalAssets = num(d.totalAssets);
  const vertices = num(d.vertices);
  const triangles = num(d.triangles);
  const skinJoints = num(d.skinJoints);
  const elapsed = num(d.elapsedMs);
  const bytes = num(d.bytes);
  const text = str(d.text);
  const note = str(d.note);
  const script = str(d.script);
  const terrainV = terrain(d.terrain);
  const assets = Array.isArray(d.assets)
    ? d.assets.map(worldAsset).filter((a): a is WorldAsset => a !== null)
    : [];
  const lints = Array.isArray(d.lint)
    ? d.lint.map(lint).filter((l): l is Lint => l !== null)
    : [];
  const issues = Array.isArray(d.issues)
    ? d.issues.filter((s): s is string => typeof s === "string" && s.length > 0)
    : [];
  const stats = isRecord(d.stats) && Object.keys(d.stats).length > 0 ? d.stats : null;

  const meshSub = [
    triangles != null ? `${fmtNum(triangles)} triangles` : null,
    skinJoints != null && skinJoints > 0 ? `${fmtNum(skinJoints)} skin joints` : null,
  ]
    .filter(Boolean)
    .join(" · ");
  const buildSub = [
    seed != null ? `seed ${fmtNum(seed)}` : null,
    target,
    imported ? `imported ${imported}` : bytes != null ? `${fmtNum(Math.round(bytes / 1024))} KiB` : null,
  ]
    .filter(Boolean)
    .join(" · ");

  const metrics: Metric[] = [
    { label: "Format", value: format ?? "—" },
    {
      label: "Verdict",
      value: ok === true ? "Exported" : ok === false ? "Needs attention" : "—",
      tone: ok === false ? "danger" : ok === true ? "ok" : "default",
    },
    { label: "Asset", value: asset ?? "—", sub: species ?? undefined },
    {
      label: "Assets",
      value: totalAssets != null ? fmtNum(totalAssets) : String(assets.length),
      sub: assets.length > 0 ? `${assets.length} in the scene` : undefined,
    },
    {
      label: "Mesh",
      value: vertices != null ? `${fmtNum(vertices)} v` : "—",
      sub: meshSub || undefined,
    },
    { label: "Build", value: elapsed != null ? `${fmtNum(elapsed)} ms` : "—", sub: buildSub || undefined },
  ];

  return (
    <TextCard>
      <MetricGrid items={metrics} />
      <StoredFileRow fileId={fileId} label={fileName} name={fileName} />
      {terrainV && <TerrainBlock t={terrainV} />}
      {assets.length > 0 && (
        <div className="space-y-2">
          {assets.map((a) => (
            <AssetRow a={a} key={`${a.name}:${a.species ?? ""}`} />
          ))}
        </div>
      )}
      {lints.length > 0 && (
        <div className="space-y-2">
          {lints.map((l) => (
            <LintRow key={`${l.code}:${l.asset ?? ""}`} l={l} />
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
            Script (Rootcause-Pipe)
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
