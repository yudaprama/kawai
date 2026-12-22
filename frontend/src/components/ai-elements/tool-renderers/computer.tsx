//! Computer-use renderers: the `builtin.computer` agent's flat `computer_*`
//! envelopes. The loop is observe → act → observe, so the cards read the same
//! way: a snapshot shows the tree with its refs, an action shows what was
//! delivered and whether the engine verified it, and the status card is the
//! permission diagnosis. Foreign payloads are refused (null), never
//! half-rendered.

import { useEffect, useState, type ReactNode } from "react";

import { Button } from "@/components/ui/button";
import { Spinner } from "@/components/ui/spinner";
import { call, errText } from "@/lib/api";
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

// ── permission actions ──────────────────────────────────────────────────────

type PermissionAction = "request" | "guide";

function permsFromEnvelope(d: Record<string, unknown>): Perm[] | null {
  if (
    !("accessibility" in d) &&
    !("screen_recording" in d) &&
    !("screenRecording" in d) &&
    !("automation" in d)
  ) {
    return null;
  }
  return [perm(d.accessibility), perm(d.screen_recording ?? d.screenRecording), perm(d.automation)];
}

function guideNotice(guide: string): string {
  switch (guide) {
    case "started":
      return "Permission guide opened — follow it in System Settings.";
    case "already_running":
      return "The permission guide is already open.";
    case "not_needed":
      return "Your permissions are already granted.";
    default:
      return `Guide: ${guide}`;
  }
}

function isMacClient(): boolean {
  if (typeof navigator === "undefined") return false;
  return /Mac/i.test(navigator.platform || navigator.userAgent);
}

/** Request / guide controls for `computer_permissions`: `request` asks the OS
 *  for the missing grants (macOS re-execs the helper, Windows/Linux use their
 *  native prompt), `guide` opens the macOS guided System Settings pane. */
function usePermissionActions(initial: Perm[], platform: string | null) {
  const [current, setCurrent] = useState(initial);
  const [busy, setBusy] = useState<PermissionAction | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const signature = initial.map((p) => `${p.state}\u0000${p.suggestion ?? ""}`).join("\u0001");

  useEffect(() => {
    setCurrent(initial);
    // `signature` is the content key for `initial`; the array identity changes
    // on every render of the host tool card.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [signature]);

  async function run(action: PermissionAction) {
    if (busy) return;
    setBusy(action);
    setError(null);
    setNotice(null);
    try {
      const res = await call<unknown>("computer_permissions", { request: { [action]: true } });
      if (!isRecord(res)) {
        setError("Unexpected response from computer_permissions.");
        return;
      }
      if (res.ok === false) {
        setError(
          str(res.message) ?? str(res.suggestion) ?? str(res.code) ?? "Permission request failed.",
        );
        return;
      }
      const next = permsFromEnvelope(res);
      if (next) setCurrent(next);
      const guide = str(res.guide);
      if (guide) setNotice(guideNotice(guide));
      else if (action === "request") {
        setNotice("The system may show a prompt; approve it, then check the status again.");
      }
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(null);
    }
  }

  return { current, busy, notice, error, run, platform };
}

function PermissionDeniedActions() {
  const actions = usePermissionActions([], null);
  const mac = isMacClient();
  return (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center gap-2">
        <Button
          size="sm"
          variant="outline"
          disabled={actions.busy !== null}
          onClick={() => actions.run("request")}
        >
          {actions.busy === "request" && <Spinner className="size-3.5" />}
          Request access
        </Button>
        {mac && (
          <Button
            size="sm"
            variant="outline"
            disabled={actions.busy !== null}
            onClick={() => actions.run("guide")}
          >
            {actions.busy === "guide" && <Spinner className="size-3.5" />}
            Open guide
          </Button>
        )}
      </div>
      {actions.notice && <Footnote>{actions.notice}</Footnote>}
      {actions.error && (
        <div className="text-destructive text-xs break-words">{actions.error}</div>
      )}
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
  const forcedA11y = d.auto_forced_a11y === true;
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
      {forcedA11y && (
        <Footnote>
          The first pass found nothing — renderer accessibility was forced for this snapshot.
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
  const autoRetried = d.auto_retried === true;
  const retriedFrom = str(d.retried_from_ref);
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
      {ok === false && code === "PERM_DENIED" && <PermissionDeniedActions />}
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
      {ok !== false && autoRetried && (
        <Footnote>
          Recovered automatically: {retriedFrom ? `ref ${retriedFrom}` : "the original ref"} had gone
          stale — the element was re-identified in a fresh snapshot and the action retried once.
        </Footnote>
      )}
      {ok !== false && (
        <Footnote>Verify the effect with a fresh computer_snapshot before the next action.</Footnote>
      )}
    </TextCard>
  );
}

// ── computer_find ──────────────────────────────────────────────────────────

type FindMatch = {
  refId: string | null;
  role: string;
  name: string | null;
  value: string | null;
  states: string[];
  interactive: boolean;
};

function findMatch(v: unknown): FindMatch | null {
  if (!isRecord(v) || typeof v.role !== "string") return null;
  return {
    refId: str(v.ref_id) ?? str(v.refId) ?? null,
    role: v.role,
    name: str(v.name) ?? null,
    value: str(v.value) ?? null,
    states: Array.isArray(v.states)
      ? v.states.filter((s): s is string => typeof s === "string")
      : [],
    interactive: v.interactive === true,
  };
}

/** `computer_find` → {kind:"computer_find", ok, command, match? | matches?,
 *  count?, total_matches?, truncated?, roles_present?, snapshot_id?}. */
export function renderComputerFind(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "computer_find") return null;
  const ok = typeof d.ok === "boolean" ? d.ok : null;
  const code = str(d.code);
  const message = str(d.message);
  const countOnly = num(d.count);
  const total = num(d.total_matches);
  const truncated = d.truncated === true;
  const snapshotId = str(d.snapshot_id) ?? str(d.snapshotId);
  const rolesPresent = Array.isArray(d.roles_present)
    ? d.roles_present.filter((s): s is string => typeof s === "string")
    : [];
  const rawMatches = Array.isArray(d.matches)
    ? d.matches
    : d.match !== undefined && d.match !== null
      ? [d.match]
      : [];
  const matches = rawMatches.map(findMatch).filter((m): m is FindMatch => m !== null);

  const metrics: Metric[] = [
    {
      label: "Verdict",
      value: ok === false ? (code ?? "Failed") : "Done",
      tone: ok === false ? "danger" : "ok",
    },
    {
      label: "Matches",
      value: countOnly != null ? fmtNum(countOnly) : total != null ? fmtNum(total) : fmtNum(matches.length),
      sub: truncated ? "truncated" : undefined,
    },
    { label: "Snapshot", value: snapshotId ?? "—" },
  ];

  return (
    <TextCard>
      <MetricGrid items={metrics} />
      {ok === false && message && (
        <div className="text-destructive break-words text-xs">{message}</div>
      )}
      {ok !== false && countOnly == null && (
        <div className="max-h-64 space-y-1 overflow-y-auto rounded-lg border p-2">
          {matches.length === 0 ? (
            <div className="text-muted-foreground text-xs">No matching elements.</div>
          ) : (
            matches.map((m, i) => (
              <div
                className="flex items-baseline justify-between gap-3 text-xs"
                key={`${m.refId ?? m.role}-${i}`}
              >
                <span className="min-w-0 truncate">
                  <span className="text-muted-foreground">{m.role}</span>
                  {m.name && <span className="text-foreground"> · {m.name}</span>}
                  {m.value && (
                    <span className="text-muted-foreground font-mono"> = {m.value}</span>
                  )}
                </span>
                <span className="shrink-0 font-mono text-accent">
                  {m.refId ?? (m.interactive ? "interactive" : "—")}
                </span>
              </div>
            ))
          )}
        </div>
      )}
      {rolesPresent.length > 0 && (
        <div className="text-muted-foreground text-xs">
          Roles present: {rolesPresent.join(", ")}
        </div>
      )}
      {snapshotId && (
        <Footnote>
          Act on refs from THIS snapshot (`{snapshotId}:…`). A STALE_REF answer means the UI moved —
          run find or snapshot again.
        </Footnote>
      )}
    </TextCard>
  );
}

// ── computer_wait ──────────────────────────────────────────────────────────

/** `computer_wait` → {kind:"computer_wait", ok, command, found?, waited_ms?,
 *  elapsed_ms?, text?, ref?, snapshot_id?, predicate?, window?, surface?,
 *  event?, notification?, count?}. Mode-specific fields share one card. */
export function renderComputerWait(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "computer_wait") return null;
  const ok = typeof d.ok === "boolean" ? d.ok : null;
  const code = str(d.code);
  const message = str(d.message);
  const waited = num(d.waited_ms);
  const elapsed = num(d.elapsed_ms);
  const found = typeof d.found === "boolean" ? d.found : null;
  const text = str(d.text);
  const ref = str(d.ref);
  const snapshotId = str(d.snapshot_id) ?? str(d.snapshotId);
  const predicate = str(d.predicate);
  const count = num(d.count);
  const window = isRecord(d.window) ? d.window : null;
  const surface = isRecord(d.surface) ? d.surface : null;
  const event = isRecord(d.event) ? d.event : null;
  const notification = isRecord(d.notification) ? d.notification : null;

  const metrics: Metric[] = [
    {
      label: "Wait",
      value:
        ok === false
          ? (code ?? "Failed")
          : waited != null
            ? "Slept"
            : found === true
              ? "Found"
              : "Done",
      tone: ok === false ? "danger" : "ok",
    },
    {
      label: "Time",
      value: waited != null ? `${fmtNum(waited)} ms` : elapsed != null ? `${fmtNum(elapsed)} ms` : "—",
    },
  ];

  const detailRows: { label: string; value: string }[] = [];
  if (text) detailRows.push({ label: "Text", value: text });
  if (predicate) detailRows.push({ label: "Predicate", value: predicate });
  if (ref) detailRows.push({ label: "Ref", value: ref });
  if (snapshotId) detailRows.push({ label: "Snapshot", value: snapshotId });
  if (count != null) detailRows.push({ label: "Count", value: fmtNum(count) });
  if (window) {
    detailRows.push({
      label: "Window",
      value: [str(window.app), str(window.title), str(window.id)].filter(Boolean).join(" · ") || "—",
    });
  }
  if (surface) {
    detailRows.push({
      label: "Surface",
      value: [str(surface.kind), str(surface.name), str(surface.title)].filter(Boolean).join(" · ") || "open",
    });
  }
  if (event) {
    detailRows.push({
      label: "Event",
      value: [str(event.kind), str(event.app), str(event.title)].filter(Boolean).join(" · ") || "—",
    });
  }
  if (notification) {
    detailRows.push({
      label: "Notification",
      value:
        [str(notification.app_name), str(notification.title), str(notification.body)]
          .filter(Boolean)
          .join(" · ") || "—",
    });
  }

  return (
    <TextCard>
      <MetricGrid items={metrics} />
      {ok === false && message && (
        <div className="text-destructive break-words text-xs">{message}</div>
      )}
      {detailRows.length > 0 && (
        <div className="space-y-1">
          {detailRows.map((row) => (
            <div className="flex items-baseline justify-between gap-3 text-xs" key={row.label}>
              <span className="text-muted-foreground shrink-0">{row.label}</span>
              <span className="text-foreground min-w-0 truncate font-mono">{row.value}</span>
            </div>
          ))}
        </div>
      )}
    </TextCard>
  );
}

// ── computer_launch ────────────────────────────────────────────────────────

/** `computer_launch` → {kind:"computer_launch", ok, command, app, pid,
 *  process_instance?, window?, disposition?, suggestion?, renderer?, cdp?,
 *  focus_returned?, front_watch?}. */
export function renderComputerLaunch(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "computer_launch") return null;
  const ok = typeof d.ok === "boolean" ? d.ok : null;
  const code = str(d.code);
  const message = str(d.message);
  const app = str(d.app);
  const pid = num(d.pid);
  const window = isRecord(d.window) ? d.window : null;
  const delivery = isRecord(d.disposition) ? str(d.disposition.delivery) : null;
  const suggestion = str(d.suggestion);
  const renderer = str(d.renderer);
  const cdp = isRecord(d.cdp) ? d.cdp : null;

  const metrics: Metric[] = [
    { label: "App", value: app ?? "—" },
    { label: "PID", value: pid != null ? fmtNum(pid) : "—" },
    {
      label: "Window",
      value: window ? (str(window.title) ?? "(untitled)") : "none yet",
      sub: window ? str(window.id) ?? undefined : undefined,
    },
    {
      label: "Verdict",
      value: ok === false ? (code ?? "Failed") : delivery ?? "Done",
      tone: ok === false ? "danger" : "ok",
    },
  ];

  return (
    <TextCard>
      <MetricGrid items={metrics} />
      {ok === false && message && (
        <div className="text-destructive break-words text-xs">{message}</div>
      )}
      {renderer && (
        <div className="text-muted-foreground text-xs">Renderer: {renderer}</div>
      )}
      {cdp && (
        <div className="text-muted-foreground font-mono text-xs">
          DevTools: {[str(cdp.endpoint), str(cdp.url), str(cdp.browser)].filter(Boolean).join(" · ")}
        </div>
      )}
      {suggestion && <div className="text-muted-foreground text-xs">{suggestion}</div>}
      {ok !== false && (
        <Footnote>
          Wait for a window (`computer_wait` window/event) or run a fresh computer_snapshot before acting.
        </Footnote>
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

// ── computer_displays ───────────────────────────────────────────────────────

type DisplayRow = { id: string; primary: boolean; scale: number | null; bounds: string };

/** `computer_displays` → {kind:"computer_displays", ok, command,
 *  displays:[{id, bounds:{x,y,width,height}, is_primary, scale}]}. */
export function renderComputerDisplays(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "computer_displays") return null;
  const displays = Array.isArray(d.displays) ? d.displays : [];
  const rows: DisplayRow[] = displays.filter(isRecord).map((raw) => {
    const bounds = isRecord(raw.bounds) ? raw.bounds : {};
    const x = num(bounds.x);
    const y = num(bounds.y);
    const w = num(bounds.width);
    const h = num(bounds.height);
    return {
      id: str(raw.id) ?? "display",
      primary: raw.is_primary === true,
      scale: num(raw.scale),
      bounds:
        x != null && y != null && w != null && h != null
          ? `${fmtNum(x)},${fmtNum(y)} · ${fmtNum(w)}×${fmtNum(h)}`
          : "—",
    };
  });
  return (
    <TextCard>
      <MetricGrid items={[{ label: "Displays", value: fmtNum(rows.length) }]} />
      <div className="space-y-1 rounded-lg border p-2">
        {rows.length === 0 ? (
          <div className="text-muted-foreground text-xs">No displays reported.</div>
        ) : (
          rows.map((row) => (
            <div className="flex items-baseline justify-between gap-3 text-xs" key={row.id}>
              <span className="text-foreground truncate">
                {row.id}
                {row.primary ? " · primary" : ""}
              </span>
              <span className="text-muted-foreground shrink-0 font-mono">
                {row.bounds}
                {row.scale != null ? ` @${row.scale}x` : ""}
              </span>
            </div>
          ))
        )}
      </div>
      <Footnote>computer_window move/resize and hover x/y use this coordinate space.</Footnote>
    </TextCard>
  );
}

// ── computer_notifications ──────────────────────────────────────────────────

type NotificationRow = { index: number | null; app: string | null; title: string | null; body: string | null };

/** `computer_notifications` → list: {count, notifications:[{index, app_name,
 *  title, body?, actions?}]}; dismiss: {disposition, dismissed}; dismiss_all:
 *  {disposition, dismissed_count, failures?, failed_count?}. */
export function renderComputerNotifications(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "computer_notifications") return null;
  const ok = typeof d.ok === "boolean" ? d.ok : null;
  const code = str(d.code);
  const message = str(d.message);
  const command = str(d.command) ?? "notifications";
  const rows: NotificationRow[] = Array.isArray(d.notifications)
    ? d.notifications.filter(isRecord).map((raw) => ({
        index: num(raw.index),
        app: str(raw.app_name) ?? null,
        title: str(raw.title) ?? null,
        body: str(raw.body) ?? null,
      }))
    : [];
  const dismissed = isRecord(d.dismissed) ? d.dismissed : null;
  const dismissedCount = num(d.dismissed_count);
  const failures = Array.isArray(d.failures)
    ? d.failures.filter((f): f is string => typeof f === "string")
    : [];
  const delivery = isRecord(d.disposition) ? str(d.disposition.delivery) : null;

  const metrics: Metric[] = [
    { label: "Action", value: command },
    {
      label: "Verdict",
      value:
        ok === false
          ? (code ?? "Failed")
          : command === "list_notifications"
            ? `${fmtNum(rows.length)} shown`
            : "Done",
      tone: ok === false ? "danger" : "ok",
    },
  ];
  if (dismissedCount != null) {
    metrics.push({ label: "Dismissed", value: fmtNum(dismissedCount) });
  }
  if (delivery && command !== "list_notifications") {
    metrics.push({ label: "Delivery", value: delivery });
  }

  return (
    <TextCard>
      <MetricGrid items={metrics} />
      {ok === false && message && (
        <div className="text-destructive text-xs break-words">{message}</div>
      )}
      {rows.length > 0 && (
        <div className="max-h-64 space-y-1 overflow-y-auto rounded-lg border p-2">
          {rows.map((row, i) => (
            <div className="text-xs" key={`${row.index ?? i}-${row.title ?? ""}`}>
              <div className="flex items-baseline justify-between gap-3">
                <span className="text-foreground truncate">
                  {row.title ?? "(untitled)"}
                </span>
                <span className="text-muted-foreground shrink-0 font-mono">
                  {[row.index != null ? `#${fmtNum(row.index)}` : null, row.app].filter(Boolean).join(" · ")}
                </span>
              </div>
              {row.body && (
                <div className="text-muted-foreground truncate">{row.body}</div>
              )}
            </div>
          ))}
        </div>
      )}
      {dismissed && (
        <div className="text-muted-foreground text-xs">
          Dismissed:{" "}
          {[str(dismissed.title), str(dismissed.app_name)].filter(Boolean).join(" · ") || "one notification"}
        </div>
      )}
      {failures.length > 0 && (
        <div className="space-y-1">
          {failures.map((failure, i) => (
            <div className="text-warning text-xs break-words" key={`${failure}-${i}`}>
              {failure}
            </div>
          ))}
        </div>
      )}
      {ok !== false && command === "list_notifications" && (
        <Footnote>
          Dismiss one with computer_dismiss_notification (index), or all with
          computer_dismiss_all_notifications.
        </Footnote>
      )}
    </TextCard>
  );
}

// ── computer_status / computer_permissions ──────────────────────────────────

function StatusCard({
  supported,
  platform,
  session,
  perms: initialPerms,
}: {
  supported: string | null;
  platform: string | null;
  session: string | null;
  perms: Perm[];
}) {
  const actions = usePermissionActions(initialPerms, platform);
  const perms = actions.current;
  const denied = perms.some((p) => p.state === "denied");
  const needsGrant = perms.some((p) => p.state !== "granted" && p.state !== "not_required");
  const canAct = supported !== "false" && needsGrant;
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
      {canAct && (
        <div className="flex flex-wrap items-center gap-2">
          <Button
            size="sm"
            variant="outline"
            disabled={actions.busy !== null}
            onClick={() => actions.run("request")}
          >
            {actions.busy === "request" && <Spinner className="size-3.5" />}
            Request access
          </Button>
          {platform === "macos" && (
            <Button
              size="sm"
              variant="outline"
              disabled={actions.busy !== null}
              onClick={() => actions.run("guide")}
            >
              {actions.busy === "guide" && <Spinner className="size-3.5" />}
              Open guide
            </Button>
          )}
        </div>
      )}
      {actions.notice && <Footnote>{actions.notice}</Footnote>}
      {actions.error && (
        <div className="text-destructive text-xs break-words">{actions.error}</div>
      )}
      {denied && (
        <Footnote>
          A denied grant needs the user: Request access asks the system to prompt, and Open guide
          walks through System Settings (macOS) with the right app highlighted.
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

// ── computer_clipboard ──────────────────────────────────────────────────────

/** `computer_clipboard` → {kind:"computer_clipboard", ok, command, type?,
 *  text? | file_urls? | path?, width?, height? | found?, action?, steps?,
 *  disposition?, code?, message?, suggestion?}. `clipboard_get` shows what was
 *  read (or that the clipboard holds nothing for the format); `clipboard_set`
 *  / `clipboard_clear` read like an action receipt. */
export function renderComputerClipboard(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "computer_clipboard") return null;
  const ok = typeof d.ok === "boolean" ? d.ok : null;
  const code = str(d.code);
  const message = str(d.message);
  const suggestion = str(d.suggestion);
  const command = str(d.command) ?? "clipboard";
  const type = str(d.type);
  const found = typeof d.found === "boolean" ? d.found : null;
  const text = str(d.text);
  const fileUrls = Array.isArray(d.file_urls)
    ? d.file_urls.filter((u): u is string => typeof u === "string")
    : [];
  const path = str(d.path);
  const width = num(d.width);
  const height = num(d.height);
  const delivery = isRecord(d.disposition) ? str(d.disposition.delivery) : null;
  const steps = Array.isArray(d.steps)
    ? d.steps
        .map((s) => {
          if (!isRecord(s) || typeof s.label !== "string") return null;
          return { label: s.label, outcome: str(s.outcome) ?? "—" };
        })
        .filter((s): s is { label: string; outcome: string } => s !== null)
    : [];

  const verdict =
    ok === false
      ? (code ?? "Failed")
      : command === "clipboard_get"
        ? found === false
          ? "Empty"
          : "Read"
        : "Done";
  const metrics: Metric[] = [
    { label: "Action", value: command },
    { label: "Format", value: type ?? "—" },
    {
      label: "Verdict",
      value: verdict,
      tone: ok === false ? "danger" : ok === true && found !== false ? "ok" : "default",
    },
  ];

  return (
    <TextCard>
      <MetricGrid items={metrics} />
      {ok === false && message && (
        <div className="text-destructive text-xs break-words">{message}</div>
      )}
      {ok === false && suggestion && (
        <div className="text-muted-foreground text-xs break-words">{suggestion}</div>
      )}
      {ok !== false && command === "clipboard_get" && found === false && (
        <div className="text-muted-foreground text-xs">
          Nothing on the clipboard for this format.
        </div>
      )}
      {ok !== false && command === "clipboard_get" && text != null && (
        <div className="max-h-64 overflow-y-auto rounded-lg border p-2 font-mono text-xs break-words whitespace-pre-wrap">
          {text}
        </div>
      )}
      {ok !== false && command === "clipboard_get" && fileUrls.length > 0 && (
        <div className="max-h-64 space-y-1 overflow-y-auto rounded-lg border p-2">
          {fileUrls.map((url, i) => (
            <div className="truncate font-mono text-xs" key={`${url}-${i}`}>
              {url}
            </div>
          ))}
        </div>
      )}
      {ok !== false && command === "clipboard_get" && path && (
        <div className="text-muted-foreground text-xs break-all font-mono">
          {path}
          {width != null && height != null ? ` · ${fmtNum(width)}×${fmtNum(height)}` : ""}
        </div>
      )}
      {ok !== false && command !== "clipboard_get" && delivery && (
        <div className="text-muted-foreground text-xs">Delivery: {delivery}</div>
      )}
      {ok !== false && steps.length > 0 && (
        <div className="space-y-1">
          {steps.map((s) => (
            <div className="flex items-baseline justify-between gap-3 text-xs" key={s.label}>
              <span className="text-foreground truncate">{s.label}</span>
              <span className="text-muted-foreground shrink-0">{s.outcome}</span>
            </div>
          ))}
        </div>
      )}
    </TextCard>
  );
}

/** `computer_permissions` → {kind:"computer_permissions", ok, command,
 *  accessibility, screen_recording, automation, platform?, guide?}. */
export function renderComputerPermissions(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "computer_permissions") return null;
  return (
    <StatusCard
      perms={perms(d)}
      platform={str(d.platform) ?? null}
      session={null}
      supported={null}
    />
  );
}
