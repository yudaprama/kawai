import { describe, expect, it } from "vitest";

import { citationNumber, findCitedSource, isHttpUrl } from "@/features/workbench/lib/citations";
import type { RunSource } from "@/features/workbench/lib/run-sources";

function source(url: string, title: string): RunSource {
  return { url, title, site: "", snippet: "", publishedAt: undefined };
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
});
