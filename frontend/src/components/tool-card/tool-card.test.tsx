import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { ToolCard } from "./tool-card";
import { DiffBlock, Output } from "./primitives";
import { argsDigest, partialTail } from "./util";

/**
 * Render-level pins for the omp-borrowed card chrome. The properties worth
 * holding are the ones a user (or the registry views) would notice: the
 * header announces state via the status dot / spinner classes, the body only
 * exists when open, the summary slot derives the code-tier anchor from the
 * wire's raw args text, and a running card's partial tail is capped to its
 * last 2048 chars — a streaming firehose must never flood the transcript.
 */
const render = (ui: React.ReactNode) => renderToStaticMarkup(ui);

describe("ToolCard", () => {
  it("renders collapsed by default — header only, no body", () => {
    const html = render(<ToolCard name="code_grep">body</ToolCard>);
    expect(html).toContain('aria-expanded="false"');
    expect(html).toContain("code_grep");
    expect(html).not.toContain("tv-body");
    expect(html).not.toContain("body");
  });

  it("renders the result stub under a collapsed head, never under an open one", () => {
    const collapsed = render(
      <ToolCard hasResult name="code_grep" stub="12 matches · 3 files">
        body
      </ToolCard>,
    );
    expect(collapsed).toContain("tv-stub");
    expect(collapsed).toContain("12 matches · 3 files");
    expect(collapsed).not.toContain("tv-body");
    const open = render(
      <ToolCard defaultOpen hasResult name="code_grep" stub="12 matches · 3 files">
        body
      </ToolCard>,
    );
    expect(open).toContain("tv-body");
    expect(open).not.toContain("tv-stub");
  });

  it("titles the header with the intent and opens the body on demand", () => {
    const html = render(
      <ToolCard defaultOpen intent="read the config" name="code_read">
        <div>registry view</div>
      </ToolCard>,
    );
    expect(html).toContain("tv-body");
    expect(html).toContain("tv-intent-label");
    expect(html).toContain("read the config");
    expect(html).toContain("registry view");
  });

  it("intent leads the derived summary in the header", () => {
    const html = render(
      <ToolCard argsText='{"path":"src/app.ts","offset":10,"limit":20}' intent="read the config" name="code_read" />,
    );
    const header = html.slice(0, html.indexOf("</button>"));
    expect(header).toContain("read the config");
    expect(header).toContain("src/app.ts");
    expect(header).toContain(":10-29");
    expect(html).not.toContain('tv-intent"');
  });

  it("echoes raw args in the body by default but hides them when showArgs is false", () => {
    const args = '{"path":"src/app.ts","offset":10}';
    const withArgs = render(
      <ToolCard argsText={args} defaultOpen name="code_read">
        <div>structured view</div>
      </ToolCard>,
    );
    // The raw-args line is the body's faint truncated echo (quotes are
    // entity-escaped in SSR markup).
    expect(withArgs).toContain("tv-faint tv-trunc");
    expect(withArgs).toContain("&quot;path&quot;");
    const hidden = render(
      <ToolCard argsText={args} defaultOpen name="code_read" showArgs={false}>
        <div>structured view</div>
      </ToolCard>,
    );
    expect(hidden).not.toContain("tv-faint tv-trunc");
    expect(hidden).not.toContain("&quot;path&quot;");
    // The header summary still derives the path from the same args.
    expect(hidden).toContain("src/app.ts");
    expect(hidden).toContain("structured view");
  });

  it("derives status classes: running spins, settled ok, error tints", () => {
    expect(render(<ToolCard name="t" running />)).toContain("tv-spin");
    expect(render(<ToolCard hasResult name="t" />)).toContain("tv-status--ok");
    expect(render(<ToolCard error name="t" />)).toContain("tv-status--err");
    expect(render(<ToolCard error name="t" />)).toContain("tv-card--error");
    expect(render(<ToolCard name="t" />)).toContain("tv-status--pending");
  });

  it("derives the code_read summary with an inclusive line range", () => {
    const html = render(<ToolCard argsText='{"path":"src/app.ts","offset":10,"limit":20}' name="code_read" />);
    expect(html).toContain("src/app.ts");
    expect(html).toContain(":10-29");
  });

  it("derives the grep summary around the pattern", () => {
    const html = render(<ToolCard argsText='{"pattern":"deployBudget","path":"src"}' name="code_grep" />);
    expect(html).toContain("tv-pattern");
    expect(html).toContain("deployBudget");
  });

  it("falls back to the args digest for unknown tools", () => {
    const html = render(<ToolCard argsText="just some text" name="mystery_tool" />);
    expect(html).toContain("just some text");
  });

  it("shows the partial tail only while running, capped to 2048 chars", () => {
    expect(render(<ToolCard hasResult name="t" partial="done text" />)).not.toContain("done text");
    expect(render(<ToolCard name="t" partial="streaming" running />)).toContain("streaming");
    const long = "a".repeat(3000);
    const html = render(<ToolCard name="t" partial={long} running />);
    expect(html).toContain("…a");
    expect(html).not.toContain("a".repeat(2100));
  });
});

describe("partialTail", () => {
  it("passes through short text, strips ansi, widens tabs", () => {
    expect(partialTail("\x1b[31mred\x1b[0m\tend")).toBe("red   end");
  });

  it("caps to the LAST 2048 chars with a leading ellipsis", () => {
    const long = "b".repeat(3000);
    const tail = partialTail(long);
    expect(tail.length).toBe(2049);
    expect(tail.startsWith("…")).toBe(true);
    expect(tail.endsWith("b".repeat(10))).toBe(true);
  });
});

describe("argsDigest", () => {
  it("one-lines whitespace and truncates", () => {
    expect(argsDigest({ a: 1, b: "x y" }, 200)).toBe('{"a":1,"b":"x y"}');
    expect(argsDigest("z".repeat(200), 10)).toBe(`${"z".repeat(10)}…`);
  });
});

describe("DiffBlock", () => {
  it("classes diff rows: add, del, hunk, gap", () => {
    const html = render(<DiffBlock diff={"@@ -1 +1 @@\n+added\n-removed\n\nkept"} />);
    expect(html).toContain("tv-diff-row--hunk");
    expect(html).toContain("tv-diff-row--add");
    expect(html).toContain("tv-diff-row--del");
    expect(html).toContain("tv-diff-row--gap");
    expect(html).toContain("…");
    expect(html).toContain("kept");
  });
});

describe("Output", () => {
  it("collapses long text behind a more-lines affordance", () => {
    const long = Array.from({ length: 30 }, (_, i) => `line ${i}`).join("\n");
    const collapsed = render(<Output maxLines={10} text={long} />);
    expect(collapsed).toContain("⋯ 20 more lines");
    expect(collapsed).toContain("line 9");
    expect(collapsed).not.toContain("line 29");
  });

  it("renders short text whole with no affordance", () => {
    const html = render(<Output text={"a\nb"} />);
    expect(html).toContain("a");
    expect(html).toContain("b");
    expect(html).not.toContain("more lines");
  });
});
