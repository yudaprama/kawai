//! Pure math for the timeline strip's editing gestures: drag bounds, trim
//! bounds, ruler ticks, rotation wrap. Free of React so the numbers are
//! testable without a DOM; the strip in `compose-generator.tsx` only turns
//! pointer deltas into seconds and calls these before committing an edit.

/** The shortest clip a trim or split can leave, in seconds. */
export const MIN_CLIP_SECONDS = 0.1;

/** How near a key must sit to the playhead to be "at" it (the document's
 *  hair: replacing and removing work within this window). */
export const KEY_HAIR = 0.001;

/** One keyframe the seam reports: the value `property` holds at `at`
 *  seconds into the clip's shown window. */
export interface ClipKey {
  property: string;
  at: number;
  value: number;
  ease?: { x1: number; y1: number; x2: number; y2: number } | null;
}

/** The key of one number sitting within the hair of `at`, if any. */
export function keyAt(keys: ClipKey[], property: string, at: number): ClipKey | undefined {
  return keys.find((key) => key.property === property && Math.abs(key.at - at) <= KEY_HAIR);
}

/** What the drag math needs about the clip being pulled. */
export interface TrimBounds {
  start: number;
  seconds: number;
  /** Source seconds the clip's window starts at; `null` when unknown
   *  (a keyed speed ramp or a non-media clip). */
  sourceIn: number | null;
  /** The clip's constant pace (source per timeline); `null` when keyed. */
  speed: number | null;
}

/**
 * Clamp a head-trim delta. Positive `dt` cuts into the head: the clip starts
 * later and shortens. Bounded by the timeline start, by the source's own
 * start (the window may not begin before zero), and by the minimum length.
 */
export function clampHeadTrim(dt: number, clip: TrimBounds): number {
  let next = dt;
  if (clip.sourceIn != null) next = Math.max(next, -clip.sourceIn / (clip.speed ?? 1));
  next = Math.max(next, -clip.start);
  next = Math.min(next, clip.seconds - MIN_CLIP_SECONDS);
  return next === 0 ? 0 : next;
}

/**
 * Clamp a tail-trim delta. Positive `dt` extends the clip. Bounded by the
 * minimum length and — when the source window and pace are both known and
 * the file has a finite length (a still does not) — by the source's end.
 */
export function clampTailTrim(dt: number, clip: TrimBounds, sourceSeconds: number | null): number {
  let next = dt;
  next = Math.max(next, MIN_CLIP_SECONDS - clip.seconds);
  if (clip.sourceIn != null && clip.speed != null && sourceSeconds != null) {
    next = Math.min(next, (sourceSeconds - clip.sourceIn) / clip.speed - clip.seconds);
  }
  return next;
}

/** A moved clip may not start before zero; overlaps are the engine's call. */
export function clampMove(start: number, dt: number): number {
  return Math.max(0, start + dt);
}

/** A dragged keyframe stays inside its clip's shown window (0..seconds). */
export function clampKeyMove(at: number, dt: number, seconds: number): number {
  return Math.min(Math.max(seconds, 0), Math.max(0, at + dt));
}

/** The largest round step keeping roughly a dozen ticks on the ruler. */
export function tickStep(endSeconds: number): number {
  const steps = [0.25, 0.5, 1, 2, 5, 10, 15, 30, 60, 120, 300];
  for (const step of steps) {
    if (endSeconds / step <= 12) return step;
  }
  return 600;
}

/** Snap a timeline time to the project's frame grid. */
export function snapToFrame(time: number, fps: number): number {
  if (fps <= 0) return time;
  return Math.round(time * fps) / fps;
}

/** Wrap degrees into (-180, 180], the document's held range. */
export function wrapRotation(deg: number): number {
  const wrapped = ((((deg + 180) % 360) + 360) % 360) - 180;
  return wrapped === -180 ? 180 : wrapped;
}

/** Clamp a transform field the way the doc holds it (key values included;
 *  the document clamps again on its side). */
export function clampTransform(field: "offsetX" | "offsetY" | "scale" | "rotation" | "opacity", value: number): number {
  if (field === "offsetX" || field === "offsetY") return Math.min(3, Math.max(-3, value));
  if (field === "scale") return Math.min(8, Math.max(0.05, value));
  if (field === "opacity") return Math.min(1, Math.max(0, value));
  return wrapRotation(value);
}
