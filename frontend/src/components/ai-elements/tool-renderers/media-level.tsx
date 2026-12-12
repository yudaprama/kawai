//! Level-architecture renderer: the Generator agent's flat `media_level`
//! envelope. The verdict IS the product — a leak invalidates every navmesh
//! number beside it — so the leak leads the card, the walkable numbers follow,
//! and each declared reach/sight assertion prints its own answer. The script
//! rides along so a repair edits it instead of starting over. Foreign payloads
//! are refused (null), never half-rendered.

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

type Leak = {
  leaked: boolean;
  leakedEntity: string | null;
  entityInSolid: string | null;
  escapePathPoints: number | null;
  voxelSize: number | null;
};

type Nav = {
  islands: number | null;
  walkableAreaM2: number | null;
  minHeadroom: number | null;
  nodes: number | null;
  voxelXy: number | null;
};

type Reach = {
  from: string;
  to: string;
  reachable: boolean | null;
  pathLenM: number | null;
  reason: string | null;
};

type Sight = {
  from: string;
  to: string;
  clear: boolean | null;
  distanceM: number | null;
  blocker: string | null;
};

function leak(v: unknown): Leak | null {
  if (!isRecord(v)) return null;
  return {
    leaked: v.leaked === true,
    leakedEntity: str(v.leakedEntity) ?? null,
    entityInSolid: str(v.entityInSolid) ?? null,
    escapePathPoints: num(v.escapePathPoints),
    voxelSize: num(v.voxelSize),
  };
}

function nav(v: unknown): Nav | null {
  if (!isRecord(v)) return null;
  return {
    islands: num(v.islands),
    walkableAreaM2: num(v.walkableAreaM2),
    minHeadroom: num(v.minHeadroom),
    nodes: num(v.nodes),
    voxelXy: num(v.voxelXy),
  };
}

function reach(v: unknown): Reach | null {
  if (!isRecord(v)) return null;
  const from = str(v.from);
  const to = str(v.to);
  if (!from || !to) return null;
  return {
    from,
    to,
    reachable: typeof v.reachable === "boolean" ? v.reachable : null,
    pathLenM: num(v.pathLenM),
    reason: str(v.reason) ?? null,
  };
}

function sight(v: unknown): Sight | null {
  if (!isRecord(v)) return null;
  const from = str(v.from);
  const to = str(v.to);
  if (!from || !to) return null;
  return {
    from,
    to,
    clear: typeof v.clear === "boolean" ? v.clear : null,
    distanceM: num(v.distanceM),
    blocker: str(v.blocker) ?? null,
  };
}

/** The escape path: the level's shell does not hold, so the leak's own numbers
 * (where it escapes, how many voxel steps out) are the repair brief. */
function LeakBlock({ leak }: { leak: Leak }) {
  if (!leak.leaked) {
    return (
      <div className="text-muted-foreground text-xs">
        Sealed — no escape path from the interior to the void
      </div>
    );
  }
  return (
    <div className="border-destructive/40 bg-destructive/5 space-y-1 rounded-lg border p-3">
      <div className="text-destructive text-sm font-medium">
        Leaks to the void{leak.leakedEntity ? ` at ${leak.leakedEntity}` : ""}
      </div>
      <div className="text-muted-foreground text-xs tabular-nums">
        {[
          leak.escapePathPoints != null ? `${fmtNum(leak.escapePathPoints)} escape path points` : null,
          leak.voxelSize != null ? `voxel ${fmtNum(leak.voxelSize)} m` : null,
          leak.entityInSolid ? `${leak.entityInSolid} inside solid` : null,
        ]
          .filter(Boolean)
          .join(" · ")}
      </div>
    </div>
  );
}

/** The navmesh the level actually produced. A leak makes these numbers
 * untrustworthy — the card says so by putting the leak above them. */
function NavBlock({ nav }: { nav: Nav }) {
  const facts: string[] = [];
  if (nav.islands != null) facts.push(`${fmtNum(nav.islands)} island${nav.islands === 1 ? "" : "s"}`);
  if (nav.nodes != null) facts.push(`${fmtNum(nav.nodes)} nodes`);
  if (nav.minHeadroom != null) facts.push(`${fmtNum(nav.minHeadroom)} m headroom`);
  if (nav.voxelXy != null) facts.push(`voxel ${fmtNum(nav.voxelXy)} m`);
  if (nav.walkableAreaM2 == null && !facts.length) return null;
  return (
    <div className="rounded-lg border p-3">
      <div className="flex items-baseline justify-between gap-3">
        <span className="text-muted-foreground text-xs">Navmesh</span>
        <span className="text-foreground text-sm tabular-nums">
          {nav.walkableAreaM2 != null ? `${fmtNum(nav.walkableAreaM2)} m² walkable` : "—"}
        </span>
      </div>
      {facts.length > 0 && (
        <div className="text-muted-foreground mt-1 text-xs tabular-nums">{facts.join(" · ")}</div>
      )}
    </div>
  );
}

/** One declared `assert reachable(a, b)`: the answer is the point, so a `false`
 * prints its reason instead of hiding behind the count. */
function ReachRow({ r }: { r: Reach }) {
  return (
    <div className="rounded-lg border p-3">
      <div className="flex items-baseline justify-between gap-3">
        <span className="text-foreground truncate font-mono text-sm">
          {r.from} → {r.to}
        </span>
        <span className={r.reachable === false ? "text-destructive shrink-0 text-xs" : "text-muted-foreground shrink-0 text-xs"}>
          {r.reachable === false ? "Unreachable" : r.reachable === true ? "Reachable" : "—"}
        </span>
      </div>
      <div className="text-muted-foreground mt-1 text-xs tabular-nums">
        {[r.pathLenM != null ? `${fmtNum(r.pathLenM)} m path` : null, r.reason].filter(Boolean).join(" · ") ||
          "—"}
      </div>
    </div>
  );
}

/** One declared `assert sightline(a, b)`: a blocked line names what blocks it. */
function SightRow({ s }: { s: Sight }) {
  return (
    <div className="rounded-lg border p-3">
      <div className="flex items-baseline justify-between gap-3">
        <span className="text-foreground truncate font-mono text-sm">
          {s.from} → {s.to}
        </span>
        <span className={s.clear === false ? "text-warning shrink-0 text-xs" : "text-muted-foreground shrink-0 text-xs"}>
          {s.clear === false ? "Blocked" : s.clear === true ? "Clear" : "—"}
        </span>
      </div>
      <div className="text-muted-foreground mt-1 text-xs tabular-nums">
        {[
          s.distanceM != null ? `${fmtNum(s.distanceM)} m` : null,
          s.blocker ? `blocked by ${s.blocker}` : null,
        ]
          .filter(Boolean)
          .join(" · ") || "—"}
      </div>
    </div>
  );
}

/** `media_level` → {kind:"media_level", lane:"level", engine:"Caulker",
 *  fileId, fileName, format, bytes, imported, ok, brushes, invalidBrushes,
 *  volumeM3, rooms, leak, nav, fgdErrors, reach, sight, text, issues,
 *  elapsedMs, script, note}. */
export function renderMediaLevel(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "media_level") return null;
  const fileId = str(d.fileId);
  if (!fileId) return null;
  const fileName = str(d.fileName) ?? fileId;
  const format = (str(d.format) ?? "").toUpperCase() || null;
  const imported = str(d.imported);
  const ok = typeof d.ok === "boolean" ? d.ok : null;
  const elapsed = num(d.elapsedMs);
  const bytes = num(d.bytes);
  const brushes = num(d.brushes);
  const volumeM3 = num(d.volumeM3);
  const text = str(d.text);
  const note = str(d.note);
  const script = str(d.script);
  const leakV = leak(d.leak);
  const navV = nav(d.nav);
  const rooms = Array.isArray(d.rooms)
    ? d.rooms.filter((s): s is string => typeof s === "string" && s.length > 0)
    : [];
  const invalidBrushes = Array.isArray(d.invalidBrushes)
    ? d.invalidBrushes.filter((s): s is string => typeof s === "string" && s.length > 0)
    : [];
  const fgdErrors = Array.isArray(d.fgdErrors)
    ? d.fgdErrors.filter((s): s is string => typeof s === "string" && s.length > 0)
    : [];
  const issues = Array.isArray(d.issues)
    ? d.issues.filter((s): s is string => typeof s === "string" && s.length > 0)
    : [];
  const reaches = Array.isArray(d.reach)
    ? d.reach.map(reach).filter((r): r is Reach => r !== null)
    : [];
  const sights = Array.isArray(d.sight)
    ? d.sight.map(sight).filter((s): s is Sight => s !== null)
    : [];

  const leaked = leakV?.leaked === true;
  const metrics: Metric[] = [
    { label: "Format", value: format ?? "—" },
    {
      label: "Verdict",
      value: leaked ? "Leaks" : ok === true ? "Sealed" : ok === false ? "Needs attention" : "—",
      tone: leaked || ok === false ? "danger" : ok === true ? "ok" : "default",
    },
    {
      label: "Rooms",
      value: String(rooms.length),
      sub: rooms.length > 0 ? rooms.slice(0, 3).join(", ") : undefined,
    },
    {
      label: "Brushes",
      value: brushes != null ? fmtNum(brushes) : "—",
      sub: invalidBrushes.length > 0 ? `${invalidBrushes.length} invalid` : undefined,
    },
    {
      label: "Volume",
      value: volumeM3 != null ? `${fmtNum(volumeM3)} m³` : "—",
    },
    {
      label: "Build",
      value: elapsed != null ? `${fmtNum(elapsed)} ms` : "—",
      sub: imported ? `imported ${imported}` : bytes != null ? `${fmtNum(Math.round(bytes / 1024))} KiB` : undefined,
    },
  ];

  return (
    <TextCard>
      <MetricGrid items={metrics} />
      <StoredFileRow fileId={fileId} label={fileName} name={fileName} />
      {leakV && <LeakBlock leak={leakV} />}
      {navV && <NavBlock nav={navV} />}
      {reaches.length > 0 && (
        <div className="space-y-2">
          {reaches.map((r) => (
            <ReachRow key={`${r.from}→${r.to}`} r={r} />
          ))}
        </div>
      )}
      {sights.length > 0 && (
        <div className="space-y-2">
          {sights.map((s) => (
            <SightRow key={`${s.from}→${s.to}`} s={s} />
          ))}
        </div>
      )}
      {fgdErrors.length > 0 && (
        <ul className="text-destructive space-y-1 text-xs">
          {fgdErrors.map((e) => (
            <li className="break-words font-mono" key={e}>
              {e}
            </li>
          ))}
        </ul>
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
            Script (Caulker-Pipe)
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
