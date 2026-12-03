import { describe, expect, it } from "vitest";

import {
  documentFileId,
  formatSourceDate,
  isDocumentDestination,
  mergeRunSources,
  parseRunSources,
  sourceHostname,
  sourceKey,
  type RunSource,
} from "./run-sources";

/** Producer-shaped fixtures: a real `web_search` step body (SearchOutcome,
 *  camelCase since the metadata fields landed) and a real `web_read` body
 *  (ReadOutcome). Hand-written shapes drift silently — these mirror what
 *  `crates/toolsets/webread/src/scrape.rs` serializes. */
const SEARCH_BODY = JSON.stringify({
  query: "gemma 4 on-device benchmarks",
  engine: "tavily",
  count: 2,
  hits: [
    {
      url: "https://blog.example.com/gemma-4#results",
      title: "Gemma 4 on-device benchmarks",
      snippet: "Gemma 4 runs at 12 tok/s on an M2 CPU with a 4k window.",
      content: "# Gemma 4\n\nThe full page, kilobytes long…",
      publishedAt: "2026-07-24",
      siteName: "Example Blog",
    },
    {
      url: "https://docs.example.org/gemma/",
      title: "Gemma documentation",
      snippet: "The official model card and quantization notes.",
      content: "",
    },
  ],
});

const SEARCH_BODY_LEGACY = JSON.stringify({
  query: "old cached serp",
  engine: "duckduckgo",
  count: 1,
  hits: [{ url: "https://legacy.example.net/a", title: "Legacy hit", snippet: "pre-metadata cache" }],
});

const READ_BODY = JSON.stringify({
  url: "https://blog.example.com/gemma-4",
  engine: "http",
  chars: 8123,
  truncated: false,
  title: "Gemma 4 on-device benchmarks",
  content: "# Gemma 4 on-device benchmarks\n\nBody…",
});

const READ_BODY_NO_TITLE = JSON.stringify({
  url: "https://news.example.com/piece",
  engine: "cloudflare",
  chars: 4200,
  truncated: true,
  content: "Intro paragraph, no H1.",
});

/** A real `knowledge_search` body — the knowledge engine's `RagHit` envelope
 *  (`crates/engines/knowledge/src/tools.rs`, camelCase `fileId`). Two excerpts
 *  of one document and one of another: the same shape a run really produces. */
const KNOWLEDGE_BODY = JSON.stringify({
  hits: [
    {
      source: "Quarterly-Report.pdf",
      locator: "p. 4",
      content: "Revenue rose 12% on the trading book.",
      fileId: "f-1",
    },
    {
      source: "Quarterly-Report.pdf",
      locator: "p. 9",
      content: "Costs fell 3% after the fee rework.",
      fileId: "f-1",
    },
    {
      source: "kickoff-notes.md",
      locator: "intro",
      content: "Kickoff notes from January.",
      fileId: "f-2",
    },
  ],
});

describe("parseRunSources", () => {
  it("reads every hit of a web_search body, never the full page as a snippet", () => {
    const sources = parseRunSources("web_search", SEARCH_BODY);
    expect(sources).toHaveLength(2);
    expect(sources[0]).toEqual({
      kind: "web",
      url: "https://blog.example.com/gemma-4#results",
      title: "Gemma 4 on-device benchmarks",
      site: "Example Blog",
      snippet: "Gemma 4 runs at 12 tok/s on an M2 CPU with a 4k window.",
      publishedAt: "2026-07-24",
    });
    // Engine gave no site name here: the hostname stands in, empty content is
    // not promoted to a snippet.
    expect(sources[1].site).toBe("docs.example.org");
    expect(sources[1].snippet).toBe("The official model card and quantization notes.");
    expect(sources[1].publishedAt).toBeUndefined();
  });

  it("keeps cached SERP bodies written before the metadata fields existed", () => {
    const sources = parseRunSources("web_search", SEARCH_BODY_LEGACY);
    expect(sources).toHaveLength(1);
    expect(sources[0].site).toBe("legacy.example.net");
    expect(sources[0].publishedAt).toBeUndefined();
  });

  it("turns one web_read page into one source, title from the leading H1", () => {
    const [source] = parseRunSources("web_read", READ_BODY);
    expect(source).toEqual({
      kind: "web",
      url: "https://blog.example.com/gemma-4",
      title: "Gemma 4 on-device benchmarks",
      site: "blog.example.com",
      snippet: "",
      publishedAt: undefined,
    });
    // No H1 in the page → the hostname is the title, never a guessed heading.
    const [untitled] = parseRunSources("web_read", READ_BODY_NO_TITLE);
    expect(untitled.title).toBe("news.example.com");
  });

  it("turns a knowledge hit into a document source, not a page", () => {
    const [hit] = parseRunSources("knowledge_search", KNOWLEDGE_BODY);
    expect(hit).toEqual({
      kind: "document",
      url: "kawai-doc://f-1",
      fileId: "f-1",
      title: "Quarterly-Report.pdf",
      site: "p. 4",
      snippet: "Revenue rose 12% on the trading book.",
      publishedAt: undefined,
    });
    expect(isDocumentDestination(hit.url)).toBe(true);
    expect(documentFileId(hit.url)).toBe("f-1");
    // A document has no host — the favicon path and the site line both fall
    // back instead of parsing `kawai-doc:` as a URL.
    expect(sourceHostname(hit.url)).toBe("");
  });

  it("keeps a knowledge hit that names no file out of the sources list", () => {
    const body = JSON.stringify({ hits: [{ source: "x.pdf", locator: "p. 1", content: "…" }] });
    expect(parseRunSources("knowledge_search", body)).toEqual([]);
  });

  it("ignores other tools, empty bodies, and failure strings", () => {
    expect(parseRunSources("data_ta", SEARCH_BODY)).toEqual([]);
    expect(parseRunSources("web_search", "")).toEqual([]);
    expect(parseRunSources("web_search", null)).toEqual([]);
    expect(parseRunSources("web_search", "search failed: no engine configured")).toEqual([]);
    expect(parseRunSources("web_read", JSON.stringify({ engine: "none", error: "boom" }))).toEqual([]);
  });

  it("recovers a step body cut by the 2000-char transport preview", () => {
    const cut = SEARCH_BODY.slice(0, SEARCH_BODY.length - 40);
    const sources = parseRunSources("web_search", cut);
    // The interrupted JSON still yields what was complete enough to parse.
    expect(sources.length).toBeGreaterThan(0);
    expect(sources[0].url).toBe("https://blog.example.com/gemma-4#results");
  });
});

describe("mergeRunSources", () => {
  const search = parseRunSources("web_search", SEARCH_BODY);
  const read = parseRunSources("web_read", READ_BODY);

  it("collapses a search hit and a direct read of the same page", () => {
    const merged = mergeRunSources(search, read);
    expect(merged).toHaveLength(2);
    // The first copy keeps its snippet; the later one fills nothing new.
    expect(merged[0].url).toBe("https://blog.example.com/gemma-4#results");
    expect(merged[0].snippet).toBe("Gemma 4 runs at 12 tok/s on an M2 CPU with a 4k window.");
  });

  it("lets a later copy supply the title when the earlier one had only the host", () => {
    const bare: RunSource[] = [
      {
        kind: "web",
        url: "https://page.example.com/x",
        title: "page.example.com",
        site: "page.example.com",
        snippet: "",
      },
    ];
    const named: RunSource[] = [
      {
        kind: "web",
        url: "https://page.example.com/x/",
        title: "The real title",
        site: "page.example.com",
        snippet: "read it",
      },
    ];
    const [merged] = mergeRunSources(bare, named);
    expect(merged.title).toBe("The real title");
    expect(merged.snippet).toBe("read it");
  });

  it("collapses every excerpt of one document and keeps each locator", () => {
    const merged = mergeRunSources(parseRunSources("knowledge_search", KNOWLEDGE_BODY));
    expect(merged).toHaveLength(2);
    expect(merged[0].kind).toBe("document");
    expect(merged[0].title).toBe("Quarterly-Report.pdf");
    // Two chunks of the same file → one card, both locators on the site line.
    expect(merged[0].site).toBe("p. 4 · p. 9");
    expect(merged[1].title).toBe("kickoff-notes.md");
  });

  it("keeps a page and a document with the same title apart", () => {
    const page: RunSource[] = [
      { kind: "web", url: "https://a.example/report", title: "Report", site: "a.example", snippet: "" },
    ];
    const doc: RunSource[] = [
      { kind: "document", url: "kawai-doc://f-9", fileId: "f-9", title: "Report", site: "p. 2", snippet: "" },
    ];
    expect(mergeRunSources(page, doc)).toHaveLength(2);
  });

  it("ignores fragments and trailing slashes when deduping", () => {
    expect(sourceKey("https://a.example/x/#frag")).toBe(sourceKey("https://a.example/x"));
    const merged = mergeRunSources(
      [{ kind: "web", url: "https://a.example/x/", title: "A", site: "a.example", snippet: "" }],
      [{ kind: "web", url: "https://a.example/x#top", title: "A again", site: "a.example", snippet: "" }],
    );
    expect(merged).toHaveLength(1);
  });
});

describe("sourceHostname", () => {
  it("drops www and refuses unparseable URLs", () => {
    expect(sourceHostname("https://www.kompas.com/read/1")).toBe("kompas.com");
    expect(sourceHostname("not a url")).toBe("");
  });
});

describe("formatSourceDate", () => {
  it("renders a date-only value as that calendar day", () => {
    // Local-date parsing: no UTC-midnight off-by-one west of Greenwich.
    expect(formatSourceDate("2026-07-24")).toBe("Jul 24, 2026");
  });

  it("renders a full ISO timestamp and drops junk", () => {
    expect(formatSourceDate("2026-07-24T09:30:00Z")).toBe("Jul 24, 2026");
    expect(formatSourceDate("")).toBeNull();
    expect(formatSourceDate(undefined)).toBeNull();
    expect(formatSourceDate("some time last week")).toBeNull();
  });
});
