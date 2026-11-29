//! Scout renderers: the kawai-scout engine's flat, kind-tagged envelopes.
//!
//! `scout_leads` renders the scraped+enriched lead list (contact discovery +
//! deliverability + score); `scout_verify_email` renders a single-address
//! deliverability verdict. Foreign payloads are refused (null), never
//! half-rendered.

import { type ReactNode } from "react";

import { cn } from "@/lib/utils";
import { parse, isRecord, num, str, Footnote, MetricGrid, TextCard, type Metric } from "./shared";

const MAX_LEADS = 8;

/** One scout lead — snake_case keys, projected verbatim by the Rust engine. */
interface Lead {
  username?: string;
  full_name?: string;
  follower_count?: number;
  bio?: string;
  website?: string;
  profile_url?: string;
  email?: string;
  email_source?: string;
  email_score?: number;
  email_reachable?: string;
  email_disposable?: boolean;
  email_role?: boolean;
  lead_score?: number;
}

const REACHABLE_CLASS: Record<string, string> = {
  safe: "text-success",
  risky: "text-warning",
  invalid: "text-destructive",
  unknown: "text-muted-foreground",
};

const REACHABLE_ACCENT: Record<string, string> = {
  safe: "border-l-success",
  risky: "border-l-warning",
  invalid: "border-l-destructive",
  unknown: "border-l-border",
};

function reachableClass(raw: unknown): string {
  const s = str(raw) ?? "";
  return REACHABLE_CLASS[s] ?? "text-muted-foreground";
}

function reachableAccent(raw: unknown): string {
  const s = str(raw) ?? "";
  return REACHABLE_ACCENT[s] ?? "border-l-border";
}

function LeadRow({ lead }: { lead: Lead }) {
  const email = str(lead.email) ?? "";
  const reachable = str(lead.email_reachable);
  const score = num(lead.lead_score);
  const followers = num(lead.follower_count);
  const handle = str(lead.username) ?? "";
  const name = str(lead.full_name) || (handle ? `@${handle}` : "unknown");
  const website = str(lead.website);
  return (
    <div
      className={cn(
        "space-y-1 rounded-md border border-l-2 bg-muted/30 p-2",
        reachableAccent(reachable)
      )}
    >
      <div className="flex flex-wrap items-baseline justify-between gap-x-2">
        <span className="font-medium text-sm text-foreground">{name}</span>
        {score !== null && score > 0 && (
          <span className="font-mono text-[11px] font-semibold tabular-nums text-primary">
            score {score}
          </span>
        )}
      </div>
      {email ? (
        <div className="flex flex-wrap items-center gap-x-2 text-xs">
          <code className="rounded bg-muted px-1">{email}</code>
          {reachable && (
            <span className={cn("text-[11px] font-semibold uppercase", reachableClass(reachable))}>
              {reachable}
            </span>
          )}
          {lead.email_disposable && <span className="text-[11px] text-destructive">disposable</span>}
          {lead.email_role && <span className="text-[11px] text-warning">role account</span>}
          {str(lead.email_source) && (
            <span className="text-muted-foreground text-[11px]">via {str(lead.email_source)}</span>
          )}
        </div>
      ) : (
        <div className="text-muted-foreground text-xs">no email found</div>
      )}
      <div className="truncate text-muted-foreground text-xs">
        {handle && <>@{handle} · </>}
        {followers !== null && followers > 0 && <>{followers.toLocaleString()} followers · </>}
        {website && (
          <span className="truncate" title={website}>
            {website}
          </span>
        )}
      </div>
    </div>
  );
}

function ScoutLeadsView({
  platform,
  requested,
  scraped,
  notFound,
  leads,
  enriched,
  partial,
  note,
  durationMs,
}: {
  platform: string;
  requested: number;
  scraped: number;
  notFound: number;
  leads: Lead[];
  enriched: number;
  partial: boolean;
  note: string | null;
  durationMs: number;
}) {
  const withEmail = leads.filter((l) => str(l.email));
  const safe = withEmail.filter((l) => str(l.email_reachable) === "safe").length;
  const scores = leads.map((l) => num(l.lead_score)).filter((s): s is number => s !== null && s > 0);
  const avgScore = scores.length
    ? Math.round(scores.reduce((a, b) => a + b, 0) / scores.length)
    : 0;

  const summary: Metric[] = [
    {
      label: "Leads",
      value: `${scraped}/${requested}`,
      sub: notFound ? `${notFound} not found` : platform,
      tone: scraped ? "ok" : "warn",
    },
    {
      label: "Emails",
      value: withEmail.length ? `${withEmail.length}` : "—",
      sub: withEmail.length ? `${safe} safe of ${withEmail.length}` : "none discovered",
      tone: safe ? "ok" : withEmail.length ? "warn" : "default",
    },
    {
      label: "Avg score",
      value: avgScore ? String(avgScore) : "—",
      sub: enriched ? `${enriched} enriched` : "enrichment skipped",
      tone: avgScore >= 60 ? "ok" : avgScore ? "default" : "default",
    },
    { label: "Duration", value: `${(durationMs / 1000).toFixed(1)}s` },
  ];

  return (
    <TextCard>
      <MetricGrid items={summary} />
      {note && <Footnote>{note}</Footnote>}
      {leads.slice(0, MAX_LEADS).map((lead, i) => (
        <LeadRow key={`${lead.username ?? "lead"}-${i}`} lead={lead} />
      ))}
      {leads.length > MAX_LEADS && <Footnote>+{leads.length - MAX_LEADS} more leads in the full output</Footnote>}
      {!leads.length && <Footnote>No profiles found for this username list.</Footnote>}
      {partial && <Footnote>Partial run — budget or rate limit stopped it early.</Footnote>}
    </TextCard>
  );
}

export function renderScoutLeads(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "scout_leads") return null;
  if (typeof d.platform !== "string") return null;
  if (!Array.isArray(d.leads)) return null;
  const leads = d.leads.filter(isRecord) as unknown as Lead[];
  return (
    <ScoutLeadsView
      platform={d.platform}
      requested={num(d.requested) ?? leads.length}
      scraped={num(d.scraped) ?? 0}
      notFound={Array.isArray(d.notFound) ? d.notFound.length : 0}
      leads={leads}
      enriched={num(d.enriched) ?? 0}
      partial={d.partial === true}
      note={str(d.note) ?? null}
      durationMs={num(d.durationMs) ?? 0}
    />
  );
}

function ScoutEmailView({
  email,
  reachable,
  domain,
  suggestion,
  mxCount,
  disposable,
  role,
  smtpError,
  durationMs,
}: {
  email: string;
  reachable: string;
  domain: string;
  suggestion: string | null;
  mxCount: number;
  disposable: boolean;
  role: boolean;
  smtpError: string | null;
  durationMs: number;
}) {
  const summary: Metric[] = [
    {
      label: "Verdict",
      value: reachable.toUpperCase(),
      sub: domain,
      tone: reachable === "safe" ? "ok" : reachable === "invalid" ? "danger" : reachable === "risky" ? "warn" : "default",
    },
    { label: "MX records", value: mxCount ? String(mxCount) : "—" },
    {
      label: "Flags",
      value: [disposable && "disposable", role && "role"].filter(Boolean).join(" · ") || "clean",
      tone: disposable ? "danger" : role ? "warn" : "default",
    },
    { label: "Duration", value: `${(durationMs / 1000).toFixed(1)}s` },
  ];

  return (
    <TextCard>
      <div className="font-medium text-sm text-foreground">
        <code className="rounded bg-muted px-1">{email}</code>
      </div>
      <MetricGrid items={summary} />
      {suggestion && <Footnote>Did you mean {suggestion}?</Footnote>}
      {smtpError && <Footnote>SMTP probe failed: {smtpError}</Footnote>}
      {reachable === "unknown" && !smtpError && (
        <Footnote>
          Unknown — the provider accepts-then-bounces, or outbound port 25 is blocked on this
          network. Syntax/MX/disposable checks are still authoritative.
        </Footnote>
      )}
    </TextCard>
  );
}

export function renderScoutVerifyEmail(output: unknown): ReactNode {
  const d = parse(output);
  if (!isRecord(d) || d.kind !== "scout_email_check") return null;
  if (typeof d.email !== "string") return null;
  const reachable = str(d.isReachable) ?? "unknown";
  const mxHosts = Array.isArray(d.mxHosts) ? d.mxHosts.length : 0;
  return (
    <ScoutEmailView
      email={d.email}
      reachable={reachable}
      domain={str(d.domain) ?? ""}
      suggestion={str(d.suggestion) ?? null}
      mxCount={mxHosts}
      disposable={d.isDisposable === true}
      role={d.isRoleAccount === true}
      smtpError={str(d.smtpError) ?? null}
      durationMs={num(d.durationMs) ?? 0}
    />
  );
}
