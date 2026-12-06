import { describe, expect, it } from "vitest";

import { clipForSpeech, markdownToSpeechText, MAX_SPEECH_CHARS } from "@/features/workbench/lib/speech-text";

describe("markdownToSpeechText", () => {
  it("keeps prose and strips block markers", () => {
    const out = markdownToSpeechText(
      ["# Ringkasan", "", "> Kutipan penting.", "", "- satu", "- dua", "", "1. langkah", ""].join("\n"),
    );
    expect(out).toBe(["Ringkasan", "", "Kutipan penting.", "", "satu", "dua", "", "langkah"].join("\n"));
  });

  it("drops code fences and table rows", () => {
    const out = markdownToSpeechText(
      [
        "Sebelum kode.",
        "",
        "```ts",
        "const x = 1;",
        "```",
        "",
        "| Kolom | Nilai |",
        "| --- | --- |",
        "| A | 1 |",
        "",
        "Sesudah tabel.",
      ].join("\n"),
    );
    expect(out).toBe(["Sebelum kode.", "", "Sesudah tabel."].join("\n"));
  });

  it("turns links into their text and drops images and URLs", () => {
    const out = markdownToSpeechText(
      "Lihat [laporan bulanan](https://example.com/a) dan <https://example.com/b> ![grafik](kawai-file://f1).",
    );
    expect(out).toBe("Lihat laporan bulanan dan .");
  });

  it("drops citation handles in both forms", () => {
    const out = markdownToSpeechText(
      'Pendapatan naik ⟦cite:s2:0⟧ dan biaya turun [[cite:s5:1]] lalu lampiran [[1]](https://a.test "Sumber") selesai.',
    );
    expect(out).toBe("Pendapatan naik dan biaya turun lalu lampiran selesai.");
  });

  it("strips emphasis but keeps snake_case intact", () => {
    const out = markdownToSpeechText("**Penting** dan _miring_ serta `kode` dan variabel snake_case_words.");
    expect(out).toBe("Penting dan _miring_ serta kode dan variabel snake_case_words.");
  });

  it("collapses blank-line runs and trailing space", () => {
    const out = markdownToSpeechText("A\n\n\n\nB   C\n");
    expect(out).toBe("A\n\nB C");
  });
});

describe("clipForSpeech", () => {
  it("leaves short text untouched", () => {
    expect(clipForSpeech("Pendek saja.")).toEqual({ text: "Pendek saja.", truncated: false });
  });

  it("cuts long text at the last sentence boundary", () => {
    const text = `${"a".repeat(MAX_SPEECH_CHARS - 40)}. Kalimat terakhir yang utuh. ${"b".repeat(200)}`;
    const { text: kept, truncated } = clipForSpeech(text);
    expect(truncated).toBe(true);
    expect(kept.endsWith(".")).toBe(true);
    expect(Array.from(kept).length).toBeLessThanOrEqual(MAX_SPEECH_CHARS);
  });
});
