/** Markdown → plain prose for the on-device speech engine.
 *
 *  The "Listen" control reads the SAME body the canvas shows, but a
 *  synthesized voice must not narrate markup: asterisks, table pipes, URLs and
 *  citation handles are all noise, and code blocks are minutes of gibberish.
 *  This is the pure text half; playback lives in `hooks/use-speech.ts`.
 *
 *  Citations are the one shape worth spelling out. Before resolution the
 *  writer emits `⟦cite:s2:0⟧` (ASCII `[[cite:s2:0]]` accepted); after
 *  `resolve_citations` each one is a numbered link `[[1]](url "title")`. Both
 *  read as a bare number in a voice, so both are dropped — the bibliography
 *  below the answer is chrome, not prose. */

/** Longest text one synthesis call reads — mirrors
 *  `logic::tts::MAX_TEXT_CHARS`, so the UI can say "first part" up front
 *  instead of discovering the cut after the audio arrives. */
export const MAX_SPEECH_CHARS = 12_000;

const CITE_TOKEN = /⟦\s*cite:[^⟧]*⟧|\[\[\s*cite:[^\]]*\]\]/gi;
const CITE_LINK = /\[\[(\d{1,3})\]\]\((?:<[^<>\n]*>|[^()\s]*)(?:\s+"[^"\n]*")?\)/g;
const IMAGE = /!\[[^\]]*\]\([^)]*\)/g;
const LINK = /\[([^\]]*)\]\((?:<[^<>\n]*>|[^()\s]*)(?:\s+"[^"\n]*")?\)/g;
const REF_LINK = /\[([^\]]+)\]\[[^\]]*\]/g;
const AUTOLINK = /<((?:https?|mailto):[^>\s]+)>/gi;
const HTML_TAG = /<\/?[a-z][^>]*>/gi;
const TABLE_ROW = /^\s*\|.*\|\s*$/;
const TABLE_DIVIDER = /^\s*\|?(?:\s*:?-{3,}:?\s*\|)+\s*:?-*:?\s*$/;
const RULE = /^\s{0,3}([-*_])(?:\s*\1){2,}\s*$/;
const SETEXT = /^\s{0,3}(?:=+|-+)\s*$/;
const HEADING = /^\s{0,3}#{1,6}\s+/;
const BLOCKQUOTE = /^\s{0,3}>\s?/;
const LIST_MARKER = /^\s*(?:[-*+]|\d{1,3}[.)])\s+/;
const TASK_BOX = /^\[[ xX]\]\s+/;
// Single `_` is deliberately absent: it would eat snake_case identifiers.
const EMPHASIS: [RegExp, string][] = [
  [/\*\*([^*\n]+)\*\*/g, "$1"],
  [/__([^_\n]+)__/g, "$1"],
  [/~~([^~\n]+)~~/g, "$1"],
  [/\*([^*\n]+)\*/g, "$1"],
  [/`([^`\n]+)`/g, "$1"],
];

/**
 * Strip markdown down to speakable prose. Tables are dropped rather than
 * read cell by cell (a voice cannot hold a grid), and code fences go with
 * them — both are the shapes a reader skips visually too.
 */
export function markdownToSpeechText(markdown: string): string {
  let text = markdown.replace(/\r\n?/g, "\n");

  // Fenced code blocks (``` or ~~~), including an unclosed final fence.
  text = text.replace(/^[ \t]*(`{3,}|~{3,})[^\n]*\n[\s\S]*?^[ \t]*\1[^\n]*$/gm, "\n");

  text = text.replace(/<!--[\s\S]*?-->/g, " ");
  text = text.replace(CITE_TOKEN, "");
  text = text.replace(CITE_LINK, "");
  text = text.replace(IMAGE, " ");
  text = text.replace(AUTOLINK, " ");
  text = text.replace(LINK, "$1");
  text = text.replace(REF_LINK, "$1");
  text = text.replace(HTML_TAG, " ");

  const out: string[] = [];
  for (const raw of text.split("\n")) {
    if (TABLE_ROW.test(raw) || TABLE_DIVIDER.test(raw) || RULE.test(raw) || SETEXT.test(raw)) continue;
    let line = raw.replace(HEADING, "").replace(BLOCKQUOTE, "");
    line = line.replace(LIST_MARKER, "").replace(TASK_BOX, "");
    if (line.trim() === "") {
      out.push("");
      continue;
    }
    for (const [pattern, replacement] of EMPHASIS) line = line.replace(pattern, replacement);
    out.push(line.trim());
  }

  return out
    .join("\n")
    .replace(/\n{3,}/g, "\n\n")
    .replace(/[ \t]{2,}/g, " ")
    .trim();
}

/**
 * Cut `text` to `limit` code points, preferring the last sentence (or
 * paragraph) boundary in the back half so the audio ends on a whole thought.
 */
export function clipForSpeech(text: string, limit: number = MAX_SPEECH_CHARS): { text: string; truncated: boolean } {
  const chars = Array.from(text);
  if (chars.length <= limit) return { text, truncated: false };
  const head = chars.slice(0, limit).join("");
  const floor = limit * 0.5;
  let cut = limit;
  for (const boundary of [". ", "! ", "? ", "\n\n", "\n"]) {
    const at = head.lastIndexOf(boundary);
    if (at >= floor) {
      cut = at + boundary.length;
      break;
    }
  }
  return { text: head.slice(0, cut).trim(), truncated: true };
}
