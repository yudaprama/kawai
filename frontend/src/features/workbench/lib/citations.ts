/** Reading side of the deliverable writer's inline citations.
 *
 *  The writer never pastes URLs: `synthesis_materials` stamps every citable
 *  row — a public-web hit, a page that was read, an excerpt from the user's
 *  own documents — with a `cite` handle, the writer closes a claim with
 *  `⟦cite:s2:0⟧`, and `citations::resolve_citations` (Rust) turns each token
 *  into a numbered markdown link whose text is the bracketed number —
 *  `[[1]](https://…)` for a page, `[[2]](kawai-doc://<fileId>)` for a stored
 *  document. Numbering happens there (first appearance wins, one number per
 *  destination), so the markdown is SELF-DESCRIBING: a live run, a reopened
 *  run and a copied/exported document all read the same citations with no
 *  extra state and no new event.
 *
 *  These helpers are the pure part of that reading: which links are
 *  citations, and which card in the run's source list they point at. */

import { isDocumentDestination, sourceKey, type RunSource } from "./run-sources";

/** The link text a citation carries — `[1]`. A bare `1` or `[note]` is not
 *  a citation; only the bracketed number the backend writes is. */
const CITE_TEXT = /^\[(\d{1,3})\]$/;

/** The citation number in a link's text, or null for an ordinary link. */
export function citationNumber(text: string): number | null {
  const match = CITE_TEXT.exec(text.trim());
  if (match == null) return null;
  const number = Number(match[1]);
  return number > 0 ? number : null;
}

export function isHttpUrl(href?: string | null): href is string {
  return href != null && /^https?:\/\//i.test(href.trim());
}

/** A destination the writer emits for a citation: a page or a stored
 *  document. Anything else is an ordinary link the author wrote. */
export function isCitationDestination(href?: string | null): href is string {
  if (href == null) return false;
  const trimmed = href.trim();
  return isHttpUrl(trimmed) || isDocumentDestination(trimmed);
}

/** The run's source card for a cited destination — fragment and trailing
 *  slash carry no identity, exactly like the sources panel's dedupe. */
export function findCitedSource(sources: RunSource[], url: string): RunSource | undefined {
  const key = sourceKey(url.trim());
  return sources.find((source) => sourceKey(source.url) === key);
}

/** `[[1]](url "title")` — the shape the backend resolves a token into. The
 *  destination is bare or angle-wrapped (`<…>`); the title is optional. */
const CITE_LINK = /\[\[(\d{1,3})\]\]\((?:<([^<>\n]*)>|([^()\s]+))(?:\s+"[^"\n]*")?\)/g;

/** Which citation number each source carries in a deliverable — keyed by
 *  [`sourceKey`], so the sources panel can badge the pages and documents the
 *  text actually cites. A source cited twice keeps its first number, exactly
 *  like the backend's assignment. */
export function citationNumbersByUrl(markdown: string): Map<string, number> {
  const numbers = new Map<string, number>();
  if (!markdown.includes("[[")) return numbers;
  for (const match of markdown.matchAll(CITE_LINK)) {
    const number = Number(match[1]);
    const url = (match[2] ?? match[3] ?? "").trim();
    if (number < 1 || !isCitationDestination(url)) continue;
    const key = sourceKey(url);
    if (!numbers.has(key)) numbers.set(key, number);
  }
  return numbers;
}
