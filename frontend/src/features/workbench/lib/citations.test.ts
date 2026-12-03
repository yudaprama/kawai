import { describe, expect, it } from "vitest";

import {
  citationNumber,
  citationNumbersByUrl,
  findCitedSource,
  isCitationDestination,
  isHttpUrl,
} from "@/features/workbench/lib/citations";
import type { RunSource } from "@/features/workbench/lib/run-sources";

function source(url: string, title: string): RunSource {
  return { kind: "web", url, title, site: "", snippet: "", publishedAt: undefined };
}

function document(fileId: string, title: string, locator = ""): RunSource {
  return { kind: "document", url: `kawai-doc://${fileId}`, fileId, title, site: locator, snippet: "" };
}

describe("citationNumber", () => {
  it("reads the bracketed number the backend writes", () => {
    expect(citationNumber("[1]")).toBe(1);
    expect(citationNumber(" [12] ")).toBe(12);
  });

  it("ignores ordinary link text", () => {
    expect(citationNumber("1")).toBeNull();
    expect(citationNumber("[note]")).toBeNull();
    expect(citationNumber("see [1]")).toBeNull();
    expect(citationNumber("")).toBeNull();
  });

  it("rejects zero and absurd widths", () => {
    expect(citationNumber("[0]")).toBeNull();
    expect(citationNumber("[1234]")).toBeNull();
  });
});

describe("isHttpUrl", () => {
  it("accepts http(s) destinations", () => {
    expect(isHttpUrl("https://example.com/a")).toBe(true);
    expect(isHttpUrl("HTTP://example.com")).toBe(true);
  });

  it("rejects everything else", () => {
    expect(isHttpUrl(undefined)).toBe(false);
    expect(isHttpUrl(null)).toBe(false);
    expect(isHttpUrl("mailto:a@b.c")).toBe(false);
    expect(isHttpUrl("#anchor")).toBe(false);
  });
});

describe("findCitedSource", () => {
  const sources = [source("https://example.com/gold", "Gold"), source("https://news.test/a/", "News")];

  it("matches the exact URL", () => {
    expect(findCitedSource(sources, "https://example.com/gold")?.title).toBe("Gold");
  });

  it("ignores a fragment and a trailing slash", () => {
    expect(findCitedSource(sources, "https://example.com/gold#section")?.title).toBe("Gold");
    expect(findCitedSource(sources, "https://news.test/a")?.title).toBe("News");
  });

  it("returns undefined for a page the run did not list", () => {
    expect(findCitedSource(sources, "https://other.test/x")).toBeUndefined();
  });

  it("matches a cited document by its file id", () => {
    const docs = [document("f-1", "Quarterly-Report.pdf", "p. 4")];
    const found = findCitedSource(docs, "kawai-doc://f-1");
    expect(found?.title).toBe("Quarterly-Report.pdf");
    expect(found?.kind).toBe("document");
    expect(findCitedSource(docs, "kawai-doc://f-2")).toBeUndefined();
  });
});

describe("isCitationDestination", () => {
  it("accepts a page and a stored document, nothing else", () => {
    expect(isCitationDestination("https://example.com/a")).toBe(true);
    expect(isCitationDestination("kawai-doc://f-1")).toBe(true);
    expect(isCitationDestination("mailto:a@b.c")).toBe(false);
    expect(isCitationDestination("kawai-file://f-1")).toBe(false);
    expect(isCitationDestination(null)).toBe(false);
  });
});

describe("citationNumbersByUrl", () => {
  it("maps each cited page to its number", () => {
    const text = 'A [[1]](https://example.com/gold "Gold") and B [[2]](https://news.test/a).';
    const numbers = citationNumbersByUrl(text);
    expect(numbers.get("https://example.com/gold")).toBe(1);
    expect(numbers.get("https://news.test/a")).toBe(2);
  });

  it("keeps the first number of a page cited twice, ignoring fragment and slash", () => {
    const text = "A [[3]](https://example.com/gold#top) then [[3]](https://example.com/gold/)";
    const numbers = citationNumbersByUrl(text);
    expect(numbers.size).toBe(1);
    expect(numbers.get("https://example.com/gold")).toBe(3);
  });

  it("reads angle-wrapped destinations and skips non-citations", () => {
    const text = "A [[4]](<https://example.com/a_(b)>) and [a note](https://example.com/c) and [[5]](mailto:a@b.c)";
    const numbers = citationNumbersByUrl(text);
    expect(numbers.get("https://example.com/a_(b)")).toBe(4);
    expect(numbers.has("https://example.com/c")).toBe(false);
    expect(numbers.size).toBe(1);
  });

  it("returns nothing for a deliverable without citations", () => {
    expect(citationNumbersByUrl("# Title\n\nPlain [link](https://example.com).").size).toBe(0);
  });

  it("numbers a cited document like any other source", () => {
    const text = 'Page [[1]](https://example.com/a) doc [[2]](kawai-doc://f-1 "Quarterly-Report.pdf")';
    const numbers = citationNumbersByUrl(text);
    expect(numbers.get("https://example.com/a")).toBe(1);
    expect(numbers.get("kawai-doc://f-1")).toBe(2);
  });
});
