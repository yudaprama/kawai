/** Web sources a run consulted — the reading pane's "Used N sources" panel.
 *
 *  The data already exists in the persisted step results: a `web_search`
 *  output carries its ranked hits and a `web_read` output carries the page
 *  URL + title, so a live run and a restored run list the same sources with
 *  no schema change and no new backend event. Inline citation chips resolve
 *  against this same list (see `citations.ts`): the deliverable writer's
 *  `[[1]](url)` links carry the URL, so the chip's card is this list's entry
 *  for that page whenever the run consulted it.
 *
 *  The JSON shapes are the tools' own envelopes, both tolerated in their
 *  camelCase and snake_case spellings so cached step results from earlier
 *  app versions keep rendering. */

import { fmtDateUS, isRecord, parseMaybeJson } from "@/features/workbench/components/tool-views/format";

export interface RunSource {
  url: string;
  title: string;
  /** Display site name — the engine's when given, else the hostname. */
  site: string;
  /** Engine snippet; empty for `web_read` (a whole page has no snippet). */
  snippet: string;
  /** Engine-reported publication date, unformatted. Absent when unknown. */
  publishedAt?: string;
}

/** Tools whose step output describes public-web sources. */
const SOURCE_TOOLS = new Set(["web_search", "web_read"]);

export const isSourceTool = (tool: string): boolean => SOURCE_TOOLS.has(tool);

/** Hostname without the `www.` prefix — the card's site line and the
 *  favicon host. Empty string for an unparseable URL. */
export function sourceHostname(url: string): string {
  try {
    return new URL(url).hostname.replace(/^www\./, "");
  } catch {
    return "";
  }
}

/** Dedupe key: a fragment and a trailing slash carry no identity. */
export function sourceKey(url: string): string {
  return url.split("#")[0]?.replace(/\/+$/, "") ?? url;
}

function asString(v: unknown): string | undefined {
  return typeof v === "string" && v.trim() !== "" ? v : undefined;
}

/** One card from an engine JSON hit. Returns null for a hit with no usable
 *  URL (a feed entry, a malformed row) — a source card without a link is
 *  not a source. */
function hitToSource(raw: unknown): RunSource | null {
  if (!isRecord(raw)) return null;
  const url = asString(raw.url) ?? asString(raw.link);
  if (url == null) return null;
  const host = sourceHostname(url);
  const fallback = host !== "" ? host : url;
  return {
    url,
    title: asString(raw.title) ?? fallback,
    site: asString(raw.siteName) ?? asString(raw.site_name) ?? asString(raw.site) ?? fallback,
    // `content` is the enriched FULL page text — never a snippet. Using it
    // would paste a whole article into a two-line card.
    snippet: asString(raw.snippet) ?? asString(raw.description) ?? "",
    publishedAt: asString(raw.publishedAt) ?? asString(raw.published_at) ?? asString(raw.publishedDate) ?? undefined,
  };
}

/** Sources described by one completed step's output. Empty when the output
 *  is not this tool's envelope (a failed step, a non-JSON error string). */
export function parseRunSources(tool: string, raw: string | null | undefined): RunSource[] {
  if (raw == null || raw.trim() === "") return [];
  const parsed = parseMaybeJson(raw);

  if (tool === "web_read") {
    // ReadOutcome: { url, engine, chars, truncated, title?, content? }
    if (!isRecord(parsed)) return [];
    const url = asString(parsed.url);
    if (url == null) return [];
    const host = sourceHostname(url);
    const fallback = host !== "" ? host : url;
    return [
      {
        url,
        title: asString(parsed.title) ?? fallback,
        site: fallback,
        snippet: "",
        publishedAt: asString(parsed.publishedAt) ?? asString(parsed.published_at) ?? undefined,
      },
    ];
  }

  if (tool === "web_search") {
    // SearchOutcome: { query, engine, count, hits:[…] }; the web SPA's
    // variant uses `results` — both are accepted.
    if (!isRecord(parsed)) return [];
    const rows = Array.isArray(parsed.hits) ? parsed.hits : Array.isArray(parsed.results) ? parsed.results : [];
    return rows.flatMap((row) => {
      const source = hitToSource(row);
      return source == null ? [] : [source];
    });
  }

  return [];
}

/** A title that says more than the site line does. */
function hasRealTitle(source: RunSource): boolean {
  return source.title !== source.site && source.title !== sourceHostname(source.url);
}

/** Merge per-step lists into one, first occurrence wins but a later copy
 *  fills fields the earlier one lacked (the same page can arrive from a
 *  search enrichment and from a direct read). */
export function mergeRunSources(...groups: RunSource[][]): RunSource[] {
  const byKey = new Map<string, RunSource>();
  for (const group of groups) {
    for (const source of group) {
      const key = sourceKey(source.url);
      const seen = byKey.get(key);
      if (seen == null) {
        byKey.set(key, source);
        continue;
      }
      byKey.set(key, {
        ...seen,
        title: hasRealTitle(seen) ? seen.title : source.title,
        site: seen.site !== "" ? seen.site : source.site,
        snippet: seen.snippet !== "" ? seen.snippet : source.snippet,
        publishedAt: seen.publishedAt ?? source.publishedAt,
      });
    }
  }
  return [...byKey.values()];
}

/** The card's date line — engine dates arrive as `YYYY-MM-DD` or a full ISO
 *  timestamp; anything unparseable renders no date rather than an em dash. */
export function formatSourceDate(value?: string): string | null {
  if (value == null || value.trim() === "") return null;
  const trimmed = value.trim();
  // A date-only value is a CALENDAR DAY, not an instant: `new Date("2026-07-24")`
  // is UTC midnight, which formats as the 23rd west of Greenwich. Parse the
  // parts as a local date so the card never shows yesterday's date.
  const day = /^(\d{4})-(\d{2})-(\d{2})/.exec(trimmed);
  const date = day != null ? new Date(Number(day[1]), Number(day[2]) - 1, Number(day[3])) : new Date(trimmed);
  if (Number.isNaN(date.getTime())) return null;
  const formatted = fmtDateUS(date);
  return formatted === "—" ? null : formatted;
}
