/** Coding-page preferences, persisted per device in localStorage.
 *
 *  The idle recap mirrors omp's idle maintenance: after a settled turn and a
 *  stretch of quiet, the page asks the backend for a terse recap of where the
 *  session stands. Both knobs (on/off, the quiet window) are user settings
 *  here; the backend journal is keyed by run + turn count, so changing them
 *  never invalidates a stored recap. */

export interface CodingSettings {
  /** Generate the idle recap after a settled turn. */
  recap: boolean;
  /** Quiet seconds before the recap is asked for. */
  recapIdleSeconds: number;
}

export const DEFAULT_CODING_SETTINGS: CodingSettings = {
  recap: true,
  recapIdleSeconds: 240,
};

export const RECAP_IDLE_MIN_SECONDS = 30;
export const RECAP_IDLE_MAX_SECONDS = 3600;

const STORAGE_KEY = "kawai:coding-settings";

/** Clamp an idle window into the accepted range; non-finite → the default. */
export function clampIdleSeconds(value: number): number {
  if (!Number.isFinite(value)) return DEFAULT_CODING_SETTINGS.recapIdleSeconds;
  return Math.min(RECAP_IDLE_MAX_SECONDS, Math.max(RECAP_IDLE_MIN_SECONDS, Math.round(value)));
}

/** Parse a stored settings blob defensively (the storage is user-writable). */
export function parseCodingSettings(raw: string | null): CodingSettings {
  if (raw == null) return DEFAULT_CODING_SETTINGS;
  try {
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== "object" || parsed === null) return DEFAULT_CODING_SETTINGS;
    const record = parsed as Record<string, unknown>;
    return {
      recap: typeof record.recap === "boolean" ? record.recap : DEFAULT_CODING_SETTINGS.recap,
      recapIdleSeconds:
        typeof record.recapIdleSeconds === "number"
          ? clampIdleSeconds(record.recapIdleSeconds)
          : DEFAULT_CODING_SETTINGS.recapIdleSeconds,
    };
  } catch {
    return DEFAULT_CODING_SETTINGS;
  }
}

export function readCodingSettings(storage?: Pick<Storage, "getItem">): CodingSettings {
  const store = storage ?? (typeof localStorage === "undefined" ? null : localStorage);
  return parseCodingSettings(store?.getItem(STORAGE_KEY) ?? null);
}

export function writeCodingSettings(settings: CodingSettings, storage?: Pick<Storage, "setItem">): void {
  const store = storage ?? (typeof localStorage === "undefined" ? null : localStorage);
  store?.setItem(STORAGE_KEY, JSON.stringify(settings));
}
