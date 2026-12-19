//! Computer-use renderers: the `builtin.computer` agent's flat `computer_*`
//! envelopes. The loop is observe → act → observe, so the cards read the same
//! way: a snapshot shows the tree with its refs, an action shows what was
//! delivered and whether the engine verified it, and the status card is the
//! permission diagnosis. Foreign payloads are refused (null), never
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
  TextCard,
  type Metric,
} from "./shared";

// ── shared shapes ───────────────────────────────────────────────────────────

type Perm = { state: string; suggestion: string | null };

function perm(v: unknown): Perm {
  if (isRecord(v) && typeof v.state === "string") {
    return { state: v.state, suggestion: str(v.suggestion) ?? null };
  }
  return { state: "unknown", suggestion: null };
}

function perms(d: Record<string, unknown>): Perm[] {
  // permissions.rs serializes screen_recording snake_case; the status op
  // (logic/computer.rs) rides the same key.
  return [perm(d.accessibility), perm(d.screen_recording ?? d.screenRecording), perm(d.automation)];
}

const PERM_LABEL: Record<string, string> = {
  granted: "Granted",
  denied: "Denied",
  not_required: "Not required",
  unknown: "Unknown",
};

function PermissionRows({ perms }: { perms: Perm[] }) {
  const labels = ["Accessibility", "Screen recording", "Automation"];
  return (
    <div className="space-y-2">
      {perms.map((p, i) => (
        <div className="rounded-lg border p-3" key={labels[i] ?? i}>
          <div className="flex items-baseline justify-between gap-3">
            <span className="text-foreground text-xs">{labels[i] ?? "—"}</span>
            <span
              className={
                p.state === "granted" || p.state === "not_required"
                  ? "text-success shrink-0 text-xs"
                  : p.state === "denied"
                    ? "text-destructive shrink-0 text-xs"
                    : "text-muted-foreground shrink-0 text-xs"
              }
            >
              {PERM_LABEL[p.state] ?? p.state}
            </span>
          </div>
          {p.suggestion && (
            <div className="text-muted-foreground mt-1 text-xs">{p.suggestion}</div>
          )}
        </div>
      ))}
    </div>
  );
}

// ── computer_snapshot ───────────────────────────────────────────────────────

type TreeNode = {
  role: string;
  name: string | null;
  refId: string | null;
  value: string | null;
  children: TreeNode[];
};

function node(v: unknown): TreeNode | null {
  if (!isRecord(v) || typeof v.role !== "string") return null;
  return {
    role: v.role,
    name: str(v.name) ?? null,
    refId: str(v.ref_id) ?? str(v.refId) ?? null,
    value: str(v.value) ?? null,
    children: Array.isArray(v.children)
      ? v.children.map(node).filter((n): n is TreeNode => n !== null)
      : [],
  };
}

/** Hard node budget: a full window tree can be thousands of rows; the card is
 *  a map, not the whole tree — the agent works through the JSON, this is for
 *  the human reviewing the step. */
const MAX_NODES = 150;

function TreeRows({ nodes, depth, budget }: { nodes: TreeNode[]; depth: number; budget: { left: number } }) {
  if (budget.left <= 0 || depth > 6) return null;
  return (
    <>
      {nodes.map((n, i) => {
        if (budget.left <= 0) return null;
        budget.left -= 1;
        return (
          <div key={`${depth}-${i}`}>
            <div
              className="flex items-baseline gap-2 text-xs"
              style={{ paddingLeft: `${depth * 0.875}rem` }}
            >
              <span className="text-muted-foreground shrink-0">{n.role}</span>
              {n.name && <span className="text-foreground truncate">{n.name}</span>}
              {n.value && (
                <span className="text-muted-foreground truncate font-mono">= {n.value}</span>
              )}
              {n.refId && <span className="text-accent shrink-0 font-mono">{n.refId}</span>}
            </div>
            {n.children.length > 0 && <TreeRows nodes={n.children} depth={depth + 1} budget={budget} />}
          </div>
        );
      })}
    </>
  );
}

/** `computer_snapshot` → {kind:"computer_snapshot", ok, command, app,
 *  ref_count, snapshot_id, complete, tree, window?, truncated?,
 *  nodes_observed?}. */
export function renderComputerSnapshot(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "computer_snapshot") return null;
  const app = str(d.app);
  const snapshotId = str(d.snapshot_id) ?? str(d.snapshotId);
  const refCount = num(d.ref_count);
  const complete = typeof d.complete === "boolean" ? d.complete : null;
  const truncated = typeof d.truncated === "boolean" ? d.truncated : null;
  const observed = num(d.nodes_observed);
  const root = d.tree ? node(d.tree) : null;

  const metrics: Metric[] = [
    { label: "App", value: app ?? "Frontmost" },
    { label: "Snapshot", value: snapshotId ?? "—", sub: snapshotId ? "refs qualify with it" : undefined },
    { label: "Refs", value: refCount != null ? fmtNum(refCount) : "—" },
    {
      label: "Tree",
      value: complete === false ? "Partial" : "Complete",
      tone: complete === false ? "warn" : "ok",
      sub: truncated ? "truncated" : undefined,
    },
  ];

  return (
    <TextCard>
      <MetricGrid items={metrics} />
      {root ? (
        <div className="max-h-72 space-y-0.5 overflow-y-auto rounded-lg border p-2">
          <TreeRows nodes={[root]} depth={0} budget={{ left: MAX_NODES }} />
        </div>
      ) : (
        <div className="text-muted-foreground text-xs">No tree in this snapshot (delta or empty).</div>
      )}
      {observed != null && (
        <div className="text-muted-foreground text-xs tabular-nums">
          {fmtNum(observed)} nodes observed
        </div>
      )}
      {snapshotId && (
        <Footnote>
          Act on refs from THIS snapshot (`{snapshotId}:…`). A STALE_REF answer means the UI moved —
          take a new snapshot.
        </Footnote>
      )}
    </TextCard>
  );
}

// ── computer_action (click / type / set_value / key / scroll / focus) ───────

type ActionStep = { label: string; outcome: string; verified: boolean | null };

/** `computer_action` → {kind:"computer_action", ok, command, action,
 *  post_state?, steps?, effect?, disposition:{delivery,retry}, target?}. The
 *  same card renders every ref action — the `command` field names the verb. */
export function renderComputerAction(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "computer_action") return null;
  const ok = typeof d.ok === "boolean" ? d.ok : null;
  const code = str(d.code);
  const message = str(d.message);
  const action = str(d.action);
  const delivery = isRecord(d.disposition) ? str(d.disposition.delivery) : null;
  const retry = isRecord(d.disposition) ? str(d.disposition.retry) : null;
  const command = str(d.command);
  const postState = isRecord(d.post_state) ? d.post_state : null;
  const steps = Array.isArray(d.steps)
    ? d.steps
        .map((s) => {
          if (!isRecord(s) || typeof s.label !== "string") return null;
          return {
            label: s.label,
            outcome: str(s.outcome) ?? "—",
            verified: typeof s.verified === "boolean" ? s.verified : null,
          };
        })
        .filter((s): s is ActionStep => s !== null)
    : [];

  const metrics: Metric[] = [
    { label: "Action", value: action ?? command ?? "—" },
    {
      label: "Verdict",
      value: ok === false ? (code ?? "Failed") : ok === true ? "Done" : "—",
      tone: ok === false ? "danger" : ok === true ? "ok" : "default",
    },
    {
      label: "Delivery",
      value: delivery ?? "—",
      sub: retry && retry !== "unknown" ? `retry: ${retry}` : undefined,
    },
  ];

  return (
    <TextCard>
      <MetricGrid items={metrics} />
      {ok === false && message && (
        <div className="text-destructive break-words text-xs">{message}</div>
      )}
      {postState && (
        <div className="text-muted-foreground text-xs">
          {[str(postState.role), str(postState.value) ? `= ${str(postState.value)}` : null]
            .filter(Boolean)
            .join(" · ")}
        </div>
      )}
      {steps.length > 0 && (
        <div className="space-y-1">
          {steps.map((s) => (
            <div className="flex items-baseline justify-between gap-3 text-xs" key={s.label}>
              <span className="text-foreground truncate">{s.label}</span>
              <span
                className={
                  s.verified === false ? "text-warning shrink-0" : "text-muted-foreground shrink-0"
                }
              >
                {s.outcome}
                {s.verified != null ? (s.verified ? " · verified" : " · unverified") : ""}
              </span>
            </div>
          ))}
        </div>
      )}
      {ok !== false && (
        <Footnote>Verify the effect with a fresh computer_snapshot before the next action.</Footnote>
      )}
    </TextCard>
  );
}

// ── computer_apps ───────────────────────────────────────────────────────────

/** `computer_apps` → {kind:"computer_apps", ok, command, apps:[{name, pid,
 *  bundle_id?, process_instance?}], complete?, skipped?}. */
export function renderComputerApps(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "computer_apps") return null;
  const apps = Array.isArray(d.apps) ? d.apps : [];
  const complete = typeof d.complete === "boolean" ? d.complete : null;

  return (
    <TextCard>
      <MetricGrid
        items={[
          { label: "Apps", value: fmtNum(apps.length) },
          { label: "Inventory", value: complete === false ? "Partial" : "Complete" },
        ]}
      />
      <div className="max-h-64 space-y-0.5 overflow-y-auto rounded-lg border p-2">
        {apps.map((a) => {
          if (!isRecord(a) || typeof a.name !== "string") return null;
          const pid = num(a.pid);
          const bundle = str(a.bundle_id);
          return (
            <div className="flex items-baseline justify-between gap-3 text-xs" key={`${a.name}-${pid ?? ""}`}>
              <span className="text-foreground truncate">{a.name}</span>
              <span className="text-muted-foreground shrink-0 font-mono">
                {[pid != null ? `pid ${fmtNum(pid)}` : null, bundle].filter(Boolean).join(" · ")}
              </span>
            </div>
          );
        })}
      </div>
      <Footnote>Snapshot one of these apps by name to see its UI.</Footnote>
    </TextCard>
  );
}

// ── computer_windows ────────────────────────────────────────────────────────

/** `computer_windows` → {kind:"computer_windows", ok, command,
 *  windows:[{id, title, app, pid, bounds?, state?}]}. */
export function renderComputerWindows(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "computer_windows") return null;
  const windows = Array.isArray(d.windows) ? d.windows : [];

  return (
    <TextCard>
      <MetricGrid items={[{ label: "Windows", value: fmtNum(windows.length) }]} />
      <div className="max-h-64 space-y-1 overflow-y-auto rounded-lg border p-2">
        {windows.map((w) => {
          if (!isRecord(w)) return null;
          const id = str(w.id);
          const title = str(w.title) ?? "(untitled)";
          const app = str(w.app);
          const pid = num(w.pid);
          return (
            <div className="flex items-baseline justify-between gap-3 text-xs" key={id ?? title}>
              <span className="text-foreground truncate">
                {app ? `${app} — ` : ""}
                {title}
              </span>
              <span className="text-muted-foreground shrink-0 font-mono">
                {[id, pid != null ? `pid ${fmtNum(pid)}` : null].filter(Boolean).join(" · ")}
              </span>
            </div>
          );
        })}
      </div>
      <Footnote>Use a window id for snapshot `windowId` or computer_focus_window.</Footnote>
    </TextCard>
  );
}

// ── computer_status / computer_permissions ──────────────────────────────────

function StatusCard({
  supported,
  platform,
  session,
  perms,
}: {
  supported: string | null;
  platform: string | null;
  session: string | null;
  perms: Perm[];
}) {
  const denied = perms.some((p) => p.state === "denied");
  return (
    <TextCard>
      <MetricGrid
        items={[
          {
            label: "Lane",
            value: supported ?? "—",
            tone: supported === "false" ? "danger" : supported === "true" ? "ok" : "default",
          },
          { label: "Platform", value: platform ?? "—" },
          { label: "Session", value: session ?? "—" },
        ]}
      />
      <PermissionRows perms={perms} />
      {denied && (
        <Footnote>
          A denied grant is a System Settings action only the user can take — ask them to add kawai
          under Privacy &amp; Security → Accessibility.
        </Footnote>
      )}
    </TextCard>
  );
}

/** `computer_status` → {kind:"computer_status", ok, command, supported,
 *  platform, session, accessibility, screenRecording, automation}. */
export function renderComputerStatus(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "computer_status") return null;
  return (
    <StatusCard
      perms={perms(d)}
      platform={str(d.platform) ?? null}
      session={str(d.session) ?? null}
      supported={
        typeof d.supported === "boolean" ? (d.supported ? "true" : "false") : str(d.supported) ?? null
      }
    />
  );
}

/** `computer_permissions` → {kind:"computer_permissions", ok, command,
 *  accessibility, screen_recording, automation, guide?}. */
export function renderComputerPermissions(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "computer_permissions") return null;
  return (
    <StatusCard perms={perms(d)} platform={null} session={null} supported={null} />
  );
}
