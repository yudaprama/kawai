/** The Coding mode's UI selection: the redesigned page (default) or the
 *  classic omp-skin page. A localStorage flag both ways — the redesign ships
 *  as the default and the classic page stays one click away as the rollback
 *  path. The store mirrors `lib/i18n.ts`'s pattern: module-level listeners +
 *  `useSyncExternalStore`, so both App-level remount and in-page toggles see
 *  the same value. Flipping mid-run is refused by the callers — both pages
 *  know `busy` and disable their toggle rows.
 */

import { useSyncExternalStore } from "react";

const STORAGE_KEY = "kawai:coding-ui";

export type CodingUi = "v2" | "classic";

const listeners = new Set<Listener>();
type Listener = () => void;

function isCodingUi(value: string | null | undefined): value is CodingUi {
  return value === "v2" || value === "classic";
}

function notify(): void {
  for (const listener of listeners) listener();
}

export function subscribe(listener: Listener): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

function getSnapshot(): CodingUi {
  return readCodingUi();
}

/** Server render has no storage — the default page. */
function getServerSnapshot(): CodingUi {
  return "v2";
}

/** Read the flag defensively (the storage is user-writable; an unknown
 *  value reads as the default). */
export function readCodingUi(storage?: Pick<Storage, "getItem">): CodingUi {
  const store = storage ?? (typeof localStorage === "undefined" ? null : localStorage);
  const stored = store?.getItem(STORAGE_KEY) ?? null;
  return isCodingUi(stored) ? stored : "v2";
}

/** Persist the selection and re-render every consumer. */
export function writeCodingUi(ui: CodingUi, storage?: Pick<Storage, "setItem">): void {
  const store = storage ?? (typeof localStorage === "undefined" ? null : localStorage);
  store?.setItem(STORAGE_KEY, ui);
  notify();
}

export function useCodingUi(): CodingUi {
  return useSyncExternalStore(subscribe, getSnapshot, getServerSnapshot);
}
