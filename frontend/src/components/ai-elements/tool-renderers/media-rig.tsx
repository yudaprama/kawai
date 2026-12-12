//! Rig-and-animation renderer: the Generator agent's flat `media_rig`
//! envelope. A rig is links and joints first — the clip it carries, the
//! residual a closed loop failed to close, and the lint findings that say
//! whether the motion is usable — with every extra artifact the run captured
//! beside the primary file. A static rig has no clip at all, so the clip
//! fields are all optional. Foreign payloads are refused (null), never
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

type ExtraFile = { fileId: string; fileName: string };

type Lint = {
  code: string;
  severity: string | null;
  message: string | null;
  links: string[];
  timeRange: number[] | null;
};

function extraFile(v: unknown): ExtraFile | null {
  if (!isRecord(v)) return null;
  const fileId = str(v.fileId);
  if (!fileId) return null;
  return { fileId, fileName: str(v.fileName) ?? fileId };
}

function lint(v: unknown): Lint | null {
  if (!isRecord(v)) return null;
  const code = str(v.code);
  if (!code) return null;
  return {
    code,
    severity: str(v.severity) ?? null,
    message: str(v.message) ?? null,
    links: Array.isArray(v.links)
      ? v.links.filter((s): s is string => typeof s === "string" && s.length > 0)
      : [],
    timeRange: Array.isArray(v.time_range)
      ? v.time_range.filter((n): n is number => typeof n === "number")
      : null,
  };
}

/** One lint finding: a warning is craftsmanship, an error is why `ok` is
 * false, so the two never print in the same tone. The window names when it
 * happened — a foot that slides for the whole stance is not a one-frame blip. */
function LintRow({ l }: { l: Lint }) {
  const danger = l.severity === "error";
  const window =
    l.timeRange && l.timeRange.length === 2 ? `${fmtNum(l.timeRange[0])}–${fmtNum(l.timeRange[1])} s` : null;
  return (
    <div className="rounded-lg border p-3">
      <div className="flex items-baseline justify-between gap-3">
        <span className="text-foreground truncate font-mono text-xs">{l.code}</span>
        <span className={danger ? "text-destructive shrink-0 text-xs" : "text-warning shrink-0 text-xs"}>
          {l.severity ?? "—"}
        </span>
      </div>
      <div className="text-muted-foreground mt-1 text-xs">
        {[l.message, l.links.length > 0 ? l.links.join(", ") : null, window].filter(Boolean).join(" · ") ||
          "—"}
      </div>
    </div>
  );
}

/** `media_rig` → {kind:"media_rig", lane:"rig", engine:"BoneDry", fileId,
 *  fileName, format, bytes, imported, ok, domain, links, joints, loops,
 *  totalMassKg, clipName, clipFrames, maxLoopResidualM, skinRefine, lint,
 *  extraFiles, issues, elapsedMs, script, note}. */
export function renderMediaRig(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "media_rig") return null;
  const fileId = str(d.fileId);
  if (!fileId) return null;
  const fileName = str(d.fileName) ?? fileId;
  const format = (str(d.format) ?? "").toUpperCase() || null;
  const imported = str(d.imported);
  const ok = typeof d.ok === "boolean" ? d.ok : null;
  const domain = str(d.domain);
  const links = num(d.links);
  const joints = num(d.joints);
  const loops = num(d.loops);
  const mass = num(d.totalMassKg);
  const clipName = str(d.clipName);
  const clipFrames = num(d.clipFrames);
  const residual = num(d.maxLoopResidualM);
  const elapsed = num(d.elapsedMs);
  const bytes = num(d.bytes);
  const note = str(d.note);
  const script = str(d.script);
  const extras = Array.isArray(d.extraFiles)
    ? d.extraFiles.map(extraFile).filter((f): f is ExtraFile => f !== null)
    : [];
  const lints = Array.isArray(d.lint)
    ? d.lint.map(lint).filter((l): l is Lint => l !== null)
    : [];
  const issues = Array.isArray(d.issues)
    ? d.issues.filter((s): s is string => typeof s === "string" && s.length > 0)
    : [];
  const skinRefine = Array.isArray(d.skinRefine) && d.skinRefine.length > 0 ? d.skinRefine : null;

  const rigSub = joints != null ? `${fmtNum(joints)} joints` : undefined;
  const clipSub = clipFrames != null ? `${fmtNum(clipFrames)} frames` : undefined;

  const metrics: Metric[] = [
    { label: "Format", value: format ?? "—" },
    {
      label: "Verdict",
      value: ok === true ? "Exported" : ok === false ? "Needs attention" : "—",
      tone: ok === false ? "danger" : ok === true ? "ok" : "default",
    },
    { label: "Domain", value: domain ? domain.toUpperCase() : "—" },
    { label: "Rig", value: links != null ? `${fmtNum(links)} links` : "—", sub: rigSub },
    { label: "Clip", value: clipName ?? "Static", sub: clipSub },
    {
      label: "Build",
      value: elapsed != null ? `${fmtNum(elapsed)} ms` : "—",
      sub: imported ? `imported ${imported}` : bytes != null ? `${fmtNum(Math.round(bytes / 1024))} KiB` : undefined,
    },
  ];

  const facts: string[] = [];
  if (mass != null) facts.push(`Rig mass ${fmtNum(mass)} kg (engine estimate)`);
  if (loops != null && loops > 0) {
    facts.push(
      `${fmtNum(loops)} loop${loops === 1 ? "" : "s"}${residual != null ? ` · ${fmtNum(residual)} m residual` : ""}`,
    );
  }

  return (
    <TextCard>
      <MetricGrid items={metrics} />
      <StoredFileRow fileId={fileId} label={fileName} name={fileName} />
      {extras.length > 0 && (
        <div className="space-y-2">
          <div className="text-muted-foreground text-xs">Also stored</div>
          {extras.map((f) => (
            <StoredFileRow fileId={f.fileId} key={f.fileId} label={f.fileName} name={f.fileName} />
          ))}
        </div>
      )}
      {facts.length > 0 && (
        <div className="text-muted-foreground text-xs tabular-nums">{facts.join(" · ")}</div>
      )}
      {lints.length > 0 && (
        <div className="space-y-2">
          {lints.map((l) => (
            <LintRow key={`${l.code}:${l.links.join(",")}`} l={l} />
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
      {skinRefine && (
        <details className="group">
          <summary className="text-muted-foreground cursor-pointer text-xs select-none">
            Skin refinement
          </summary>
          <pre className="text-muted-foreground mt-1.5 overflow-x-auto whitespace-pre-wrap break-words font-mono text-[0.6875rem]">
            {JSON.stringify(skinRefine, null, 2)}
          </pre>
        </details>
      )}
      {script && (
        <details className="group">
          <summary className="text-muted-foreground cursor-pointer text-xs select-none">
            Script (BoneDry-Pipe)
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
