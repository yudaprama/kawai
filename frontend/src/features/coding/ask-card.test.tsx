import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { AskCard } from "./ask-card";

describe("AskCard", () => {
  it("renders the question, option buttons and the free-text answer input", () => {
    const html = renderToStaticMarkup(
      <AskCard ask={{ askId: "ask-1", question: "Which runner?", options: ["vitest", "jest"] }} />,
    );
    expect(html).toContain("Which runner?");
    expect(html).toContain("vitest");
    expect(html).toContain("jest");
    expect(html).toContain('placeholder="Type your answer…"');
    expect(html).toContain("Answer");
  });

  it("renders without options (free-text only)", () => {
    const html = renderToStaticMarkup(<AskCard ask={{ askId: "ask-2", question: "Name the module", options: [] }} />);
    expect(html).toContain("Name the module");
    expect(html).not.toContain("vitest");
  });
});
