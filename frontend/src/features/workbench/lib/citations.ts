/** Reading side of the deliverable writer's inline citations.
 *
 *  The writer never pastes URLs: `synthesis_materials` stamps every citable
 *  public-web row with a `cite` handle, the writer closes a claim with
 *  `⟦cite:s2:0⟧`, and `citations::resolve_citations` (Rust) turns each token
 *  into a numbered markdown link whose text is the bracketed number —
 *  `[[1]](https://…)`. Numbering happens there (first appearance wins, one
 *  number per page), so the markdown is SELF-DESCRIBING: a live run, a
 *  reopened run and a copied/exported document all read the same citations
 *  with no extra state and no new event.
 *
 *  These helpers are the pure part of that reading: which links are
 *  citations, and which card in the run's source list they point at. */

import { sourceKey, type RunSource } from "./run-sources";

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

/** The run's source card for a cited URL — fragment and trailing slash carry
 *  no identity, exactly like the sources panel's dedupe. */
export function findCitedSource(sources: RunSource[], url: string): RunSource | undefined {
  const key = sourceKey(url.trim());
  return sources.find((source) => sourceKey(source.url) === key);
}
