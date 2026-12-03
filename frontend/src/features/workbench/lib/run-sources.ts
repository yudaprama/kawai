/** Sources a run consulted — the reading pane's "Used N sources" panel.
 *
 *  The data already exists in the persisted step results: a `web_search`
 *  output carries its ranked hits, a `web_read` output carries the page URL +
 *  title, and a `knowledge_search` output carries the stored documents its
 *  excerpts came from, so a live run and a restored run list the same sources
 *  with no schema change and no new backend event. Inline citation chips
 *  resolve against this same list (see `citations.ts`): the deliverable
 *  writer's `[[1]](destination)` links carry the destination, so the chip's
 *  card is this list's entry for that page or document whenever the run
 *  consulted it.
 *
 *  The JSON shapes are the tools' own envelopes, both tolerated in their
 *  camelCase and snake_case spellings so cached step results from earlier
 *  app versions keep rendering. */

import { fmtDateUS, isRecord, parseMaybeJson } from "@/features/workbench/components/tool-views/format";

/** Destination scheme for a citation of a stored document — the same string
 *  `citations::DOC_SCHEME` writes on the backend. `kawai-file://` is the
 *  deliverable's IMAGE token and must never be reused here. */
export const DOC_SCHEME = "kawai-doc://";

export type SourceKind = "web" | "document";

export interface RunSource {
  kind: SourceKind;
  /** The destination: an `http(s)` URL, or `kawai-doc://<fileId>`. */
  url: string;
  /** Office-store id of a cited document; absent for a web page. */
  fileId?: string;
  title: string;
  /** Display site name — the engine's when given, else the hostname. For a
   *  document this is the excerpt's locator (page, section). */
  site: string;
  /** Engine snippet; empty for `web_read` (a whole page has no snippet). A
   *  document's excerpt rides here. */
  snippet: string;
  /** Engine-reported publication date, unformatted. Absent when unknown. */
  publishedAt?: string;
}

/** Whether a destination names a stored document rather than a page. */
export const isDocumentDestination = (url: string): boolean => url.startsWith(DOC_SCHEME);

/** The office-store id inside a `kawai-doc://` destination. */
export function documentFileId(url: string): string | null {
  if (!isDocumentDestination(url)) return null;
  const id = url.slice(DOC_SCHEME.length).trim();
  return id === "" ? null : id;
}

/** Tools whose step output describes sources. */
const SOURCE_TOOLS = new Set(["web_search", "web_read", "knowledge_search"]);

export const isSourceTool = (tool: string): boolean => SOURCE_TOOLS.has(tool);

/** Hostname without the `www.` prefix — the card's site line and the
 *  favicon host. Empty string for a document URI or an unparseable URL. */
export function sourceHostname(url: string): string {
  if (isDocumentDestination(url)) return "";
  try {
    return new URL(url).hostname.replace(/^www\./, "");
  } catch {
    return "";
  }
}

/** Dedupe key: a fragment and a trailing slash carry no identity. A document
 *  URI is an id, so it is used verbatim. */
export function sourceKey(url: string): string {
  if (isDocumentDestination(url)) return url.trim();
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
    kind: "web",
    url,
    title: asString(raw.title) ?? fallback,
    site: asString(raw.siteName) ?? asString(raw.site_name) ?? asString(raw.site) ?? fallback,
    // `content` is the enriched FULL page text — never a snippet. Using it
    // would paste a whole article into a two-line card.
    snippet: asString(raw.snippet) ?? asString(raw.description) ?? "",
    publishedAt: asString(raw.publishedAt) ?? asString(raw.published_at) ?? asString(raw.publishedDate) ?? undefined,
  };
}

/** One card per stored document a knowledge hit came from. Hits of the same
 *  file merge into one entry (see `mergeRunSources`); the locator rides the
 *  site line and the excerpt the snippet. */
function knowledgeHitToSource(raw: unknown): RunSource | null {
  if (!isRecord(raw)) return null;
  const fileId = asString(raw.fileId) ?? asString(raw.file_id);
  if (fileId == null) return null;
  return {
    kind: "document",
    url: `${DOC_SCHEME}${fileId}`,
    fileId,
    // The file's original name — the knowledge store's `source` field.
    title: asString(raw.source) ?? asString(raw.title) ?? "",
    site: asString(raw.locator) ?? "",
    snippet: asString(raw.content) ?? "",
    publishedAt: undefined,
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
        kind: "web",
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

  if (tool === "knowledge_search") {
    // { hits: [{ source, locator, content, fileId }] } — the knowledge
    // engine's RagHit envelope (camelCase).
    if (!isRecord(parsed)) return [];
    const rows = Array.isArray(parsed.hits) ? parsed.hits : [];
    return rows.flatMap((row) => {
      const source = knowledgeHitToSource(row);
      return source == null ? [] : [source];
    });
  }

  return [];
}

/** A title that says more than the site line does. */
function hasRealTitle(source: RunSource): boolean {
  return source.title !== source.site && source.title !== sourceHostname(source.url);
}

/** Join two meta lines without repeating a value — a document searched three
 *  times shows its three locators, not one of them three times. */
function mergeMeta(a: string, b: string): string {
  if (a === "" || a === b) return b === "" ? a : b;
  if (b === "") return a;
  const known = a.split(" · ");
  return b.split(" · ").every((part) => known.includes(part)) ? a : `${a} · ${b}`;
}

/** Merge per-step lists into one, first occurrence wins but a later copy
 *  fills fields the earlier one lacked (the same page can arrive from a
 *  search enrichment and from a direct read; the same document from several
 *  excerpt hits). */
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
        site: seen.kind === "document" ? mergeMeta(seen.site, source.site) : seen.site !== "" ? seen.site : source.site,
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
