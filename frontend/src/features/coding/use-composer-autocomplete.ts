/** The Coding composer's autocomplete state (omp's completion popup, kawai
 *  wiring): token detection over value + caret, the instant local command
 *  filter, and the debounced `code_files` query behind `@` fragments.
 *  Deliberately dumb — the page renders the popup and routes the keys.
 */

import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent, type RefObject } from "react";

import { call } from "@/lib/api";
import {
  applyFileToken,
  filterCommands,
  parseComposerToken,
  type CodeCommand,
  type ComposerSuggestion,
  type ComposerToken,
} from "./composer-commands";

const FILE_DEBOUNCE_MS = 160;
const MAX_FILE_ITEMS = 8;

const NONE: ComposerToken = { mode: "none" };

/** The autocomplete surface the Coding pages render and route keys into —
 *  popup state (`open`/`items`/`selected`), the textarea event handlers that
 *  keep it in sync, and the key router + picker. */
export interface ComposerAutocompleteControls {
  open: boolean;
  items: ComposerSuggestion[];
  selected: number;
  onChange: (next: string, caret: number) => void;
  onCaret: (caret: number) => void;
  handleKeyDown: (e: KeyboardEvent<HTMLTextAreaElement>) => boolean;
  pick: (index: number) => void;
  close: () => void;
}

export function useComposerAutocomplete({
  commands,
  enabled,
  setValue,
  textareaRef,
  value,
}: {
  commands: CodeCommand[];
  enabled: boolean;
  setValue: (next: string) => void;
  textareaRef: RefObject<HTMLTextAreaElement | null>;
  value: string;
}): ComposerAutocompleteControls {
  const [token, setToken] = useState<ComposerToken>(NONE);
  const [fileItems, setFileItems] = useState<string[]>([]);
  const [selected, setSelected] = useState(0);
  const caretRef = useRef(0);
  const lastKeyRef = useRef("none");
  const seqRef = useRef(0);

  const update = useCallback(
    (next: string, caret: number) => {
      caretRef.current = caret;
      const parsed = enabled ? parseComposerToken(next, caret) : NONE;
      const key = parsed.mode === "none" ? "none" : `${parsed.mode}:${parsed.fragment}`;
      if (key !== lastKeyRef.current) {
        lastKeyRef.current = key;
        setSelected(0);
      }
      setToken(parsed);
    },
    [enabled],
  );

  // The page may change the value outside the textarea too (submit clears
  // it, a picked command clears it) — re-parse so the popup follows.
  useEffect(() => {
    update(value, Math.min(caretRef.current, value.length));
  }, [update, value]);

  // `@` fragments hit the backend debounced; only the newest query answers.
  useEffect(() => {
    if (token.mode !== "file" || !enabled) {
      seqRef.current += 1;
      return;
    }
    const seq = ++seqRef.current;
    const timer = setTimeout(() => {
      void call<{ files: Array<{ path: string }>; truncated: boolean }>("code_files", { query: token.fragment })
        .then((res) => {
          if (seq === seqRef.current) setFileItems(res.files.map((f) => f.path));
        })
        .catch(() => {
          if (seq === seqRef.current) setFileItems([]);
        });
    }, FILE_DEBOUNCE_MS);
    return () => clearTimeout(timer);
  }, [enabled, token]);

  const close = useCallback(() => {
    lastKeyRef.current = "none";
    setToken(NONE);
  }, []);

  const items = useMemo<ComposerSuggestion[]>(() => {
    if (token.mode === "command") {
      return filterCommands(commands, token.fragment).map((command) => ({ kind: "command" as const, command }));
    }
    if (token.mode === "file")
      return fileItems.slice(0, MAX_FILE_ITEMS).map((path) => ({ kind: "file" as const, path }));
    return [];
  }, [commands, fileItems, token]);

  const pick = useCallback(
    (index: number) => {
      const item = items[index];
      if (item == null) return;
      if (item.kind === "command") {
        const rest = token.mode === "command" ? value.slice(token.end).trim() : "";
        const consumed = item.command.run(rest) === true;
        close();
        // A command that consumed the trailing text (omp's `/vibe <directive>`)
        // already owns the composer content; the rest clears it.
        if (!consumed) setValue("");
        return;
      }
      if (token.mode !== "file") return;
      const applied = applyFileToken(value, token.start, token.end, item.path);
      caretRef.current = applied.caret;
      lastKeyRef.current = "none";
      setValue(applied.text);
      setToken(NONE);
      requestAnimationFrame(() => {
        const el = textareaRef.current;
        if (el) {
          el.focus();
          el.setSelectionRange(applied.caret, applied.caret);
        }
      });
    },
    [close, items, setValue, textareaRef, token, value],
  );

  const handleKeyDown = useCallback(
    (e: KeyboardEvent<HTMLTextAreaElement>): boolean => {
      if (token.mode === "none" || items.length === 0) return false;
      if (e.key === "ArrowDown") {
        e.preventDefault();
        setSelected((s) => (s + 1) % items.length);
        return true;
      }
      if (e.key === "ArrowUp") {
        e.preventDefault();
        setSelected((s) => (s - 1 + items.length) % items.length);
        return true;
      }
      if (e.key === "Enter" || e.key === "Tab") {
        e.preventDefault();
        pick(selected);
        return true;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        close();
        return true;
      }
      return false;
    },
    [close, items.length, pick, selected, token.mode],
  );

  return {
    close,
    handleKeyDown,
    items,
    onChange: update,
    onCaret: (caret: number) => update(value, caret),
    open: token.mode !== "none",
    pick,
    selected,
  };
}
