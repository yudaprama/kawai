//! Per-clip effects editor for the timeline section: the three chains the
//! vendored `concat-effects` catalogue feeds — visual `effects`, a `transition`
//! cut-in, and audio `filters` — plus controls for every parameter kind
//! (scalar, bool, enum, colour, wheel and curve presets).
//!
//! The project document text lives in `compose-generator.tsx`; this component
//! is stateless aside from its picker selection and short-lived slider drafts,
//! and reports the replacement chain back through callbacks.

import { useEffect, useRef, useState } from "react";

import { Button } from "@/components/ui/button";
import { Icon } from "@/components/shared/icon";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { useI18n } from "@/hooks/use-i18n";

/** One `[[param]]` knob of an effect package (the Rust `EffectParamInfo`). */
export interface EffectParamInfo {
  key: string;
  label: string;
  group: string;
  kind: "float" | "int" | "bool" | "enum" | "color" | "point" | "wheel" | "curve";
  min: number;
  max: number;
  default: number;
  step: number;
  unit: string;
  values?: number[];
  labels?: string[];
}

/** One built-in package (the Rust `EffectPackageInfo`). */
export interface EffectPackageInfo {
  id: string;
  name: string;
  kind: "effect" | "filter" | "transition" | "audio" | "generator";
  category: string;
  description: string;
  intensity: string | null;
  shelves?: string[];
  params: EffectParamInfo[];
}

/** One effect in a chain (the Rust `ClipEffectInfo`). */
export interface ClipEffect {
  id: string;
  package: string;
  enabled: boolean;
  params: Record<string, number>;
}

/** One cut-in transition on a clip (the Rust `ClipTransitionInfo`). */
export interface ClipTransition extends ClipEffect {
  seconds: number;
}

/** The clip shape `EffectsPanel` needs from `ProjectInfo`. */
export interface ProjectClip {
  id: string;
  name: string;
  effects: ClipEffect[];
  transition: ClipTransition | null;
  audioFilters: ClipEffect[];
}

/** Which package list the picker offers. */
export type PickerKind = "visual" | "transition" | "audio";

const PACKAGE_KINDS: Record<PickerKind, string[]> = {
  visual: ["effect", "filter"],
  transition: ["transition"],
  audio: ["audio"],
};

const PICKER_LABELS: Record<
  PickerKind,
  "composeGenerator.visualEffects" | "composeGenerator.transition" | "composeGenerator.audioFilters"
> = {
  visual: "composeGenerator.visualEffects",
  transition: "composeGenerator.transition",
  audio: "composeGenerator.audioFilters",
};

/** Four control points along the unit square (the engine's curve contract). */
const CURVE_X = [0, 0.25, 0.75, 1];
const CURVE_PRESETS: Array<{
  id: string;
  label:
    | "composeGenerator.curveLinear"
    | "composeGenerator.curveSoftS"
    | "composeGenerator.curveStrongS"
    | "composeGenerator.curveLift"
    | "composeGenerator.curveCrush";
  ys: [number, number, number, number];
}> = [
  { id: "linear", label: "composeGenerator.curveLinear", ys: [0, 0.25, 0.75, 1] },
  { id: "soft", label: "composeGenerator.curveSoftS", ys: [0, 0.18, 0.84, 1] },
  { id: "strong", label: "composeGenerator.curveStrongS", ys: [0, 0.08, 0.92, 1] },
  { id: "lift", label: "composeGenerator.curveLift", ys: [0.12, 0.34, 0.82, 1] },
  { id: "crush", label: "composeGenerator.curveCrush", ys: [0, 0.18, 0.66, 0.88] },
];

function formatParam(value: number, param: EffectParamInfo): string {
  const rounded = param.step >= 1 || Number.isInteger(value) ? Math.round(value) : Number(value.toFixed(2));
  return `${rounded}${param.unit}`;
}

function paramValue(params: Record<string, number>, draft: Record<string, number>, param: EffectParamInfo): number {
  return draft[param.key] ?? params[param.key] ?? param.default;
}

function compoundValue(
  params: Record<string, number>,
  draft: Record<string, number>,
  key: string,
  fallback: number,
): number {
  return draft[key] ?? params[key] ?? fallback;
}

/** Packed RGBA u32 → `#rrggbb` (the shader reads `(r<<24)|(g<<16)|(b<<8)|a`). */
function unpackHex(packed: number): string {
  const u = packed >>> 0;
  return `#${[(u >>> 24) & 255, (u >>> 16) & 255, (u >>> 8) & 255]
    .map((n) => n.toString(16).padStart(2, "0"))
    .join("")}`;
}

function packHex(hex: string): number {
  const r = parseInt(hex.slice(1, 3), 16);
  const g = parseInt(hex.slice(3, 5), 16);
  const b = parseInt(hex.slice(5, 7), 16);
  return (((r << 24) | (g << 16) | (b << 8) | 255) >>> 0) as number;
}

function curvePresetOf(params: Record<string, number>, key: string): string {
  const match = CURVE_PRESETS.find((preset) =>
    CURVE_X.every(
      (x, i) =>
        Math.abs((params[`${key}.${i}.x`] ?? x) - x) < 0.001 &&
        Math.abs((params[`${key}.${i}.y`] ?? preset.ys[i]) - preset.ys[i]) < 0.001,
    ),
  );
  return match?.id ?? "";
}

/** Controls for one effect's declared parameters, including compound knobs. */
function ParamControls({
  pkg,
  params,
  draft,
  disabled,
  onValues,
}: {
  pkg: EffectPackageInfo | undefined;
  params: Record<string, number>;
  draft: Record<string, number>;
  disabled: boolean;
  onValues: (values: Record<string, number>) => void;
}) {
  const { t } = useI18n();
  if (!pkg) return null;

  return (
    <div className="flex flex-col gap-2">
      {pkg.params.map((param) => {
        const value = paramValue(params, draft, param);
        const set = (values: Record<string, number>) => onValues(values);
        if (param.kind === "color") {
          return (
            <div className="flex items-center justify-between gap-2" key={param.key}>
              <span className="text-muted-foreground text-[0.6875rem]">{param.label}</span>
              <input
                aria-label={param.label}
                className="h-6 w-9 cursor-pointer rounded border bg-transparent p-0.5"
                disabled={disabled}
                onChange={(e) => set({ [param.key]: packHex(e.target.value) })}
                type="color"
                value={unpackHex(value)}
              />
            </div>
          );
        }
        if (param.kind === "wheel") {
          const x = compoundValue(params, draft, `${param.key}.x`, 0);
          const y = compoundValue(params, draft, `${param.key}.y`, 0);
          const master = compoundValue(params, draft, `${param.key}.m`, param.default);
          const move = (e: React.PointerEvent<HTMLDivElement>) => {
            const rect = e.currentTarget.getBoundingClientRect();
            let nx = ((e.clientX - rect.left) / rect.width) * 2 - 1;
            let ny = ((e.clientY - rect.top) / rect.height) * 2 - 1;
            const mag = Math.hypot(nx, ny);
            if (mag > 1) {
              nx /= mag;
              ny /= mag;
            }
            set({ [`${param.key}.x`]: nx, [`${param.key}.y`]: ny });
          };
          return (
            <div className="flex flex-col gap-1" key={param.key}>
              <span className="text-muted-foreground text-[0.6875rem]">{param.label}</span>
              <div
                className="bg-muted/40 relative h-16 w-full cursor-crosshair rounded border"
                onPointerDown={(e) => {
                  e.currentTarget.setPointerCapture(e.pointerId);
                  move(e);
                }}
                onPointerMove={(e) => {
                  if (e.buttons === 1) move(e);
                }}
              >
                <div
                  className="bg-primary pointer-events-none absolute size-2 -translate-x-1/2 -translate-y-1/2 rounded-full"
                  style={{ left: `${(x + 1) * 50}%`, top: `${(y + 1) * 50}%` }}
                />
              </div>
              <div className="flex items-center justify-between gap-2">
                <span className="text-muted-foreground text-[0.625rem]">{t("composeGenerator.wheelStrength")}</span>
                <input
                  aria-label={t("composeGenerator.wheelStrength")}
                  className="h-1.5 flex-1 accent-primary"
                  max={param.max}
                  min={param.min}
                  onChange={(e) => set({ [`${param.key}.m`]: Number(e.target.value) })}
                  step={param.step || 0.01}
                  type="range"
                  value={master}
                />
                <span className="font-mono text-[0.625rem]">{formatParam(master, param)}</span>
              </div>
            </div>
          );
        }
        if (param.kind === "curve") {
          const preset = curvePresetOf({ ...params, ...draft }, param.key);
          const presetLabel = CURVE_PRESETS.find((p) => p.id === preset)?.label;
          return (
            <div className="flex items-center justify-between gap-2" key={param.key}>
              <span className="text-muted-foreground text-[0.6875rem]">{param.label}</span>
              <Select
                disabled={disabled}
                onValueChange={(id) => {
                  const chosen = CURVE_PRESETS.find((p) => p.id === id);
                  if (!chosen) return;
                  const values: Record<string, number> = {};
                  CURVE_X.forEach((x, i) => {
                    values[`${param.key}.${i}.x`] = x;
                    values[`${param.key}.${i}.y`] = chosen.ys[i];
                  });
                  set(values);
                }}
                value={preset || undefined}
              >
                <SelectTrigger className="h-7 w-36 rounded-[6px] text-xs">
                  <span className="truncate">{presetLabel ? t(presetLabel) : t("composeGenerator.curveCustom")}</span>
                </SelectTrigger>
                <SelectContent>
                  {CURVE_PRESETS.map((p) => (
                    <SelectItem key={p.id} value={p.id}>
                      {t(p.label)}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
          );
        }
        if (param.kind === "point") {
          const x = compoundValue(params, draft, `${param.key}.x`, 0.5);
          const y = compoundValue(params, draft, `${param.key}.y`, 0.5);
          const move = (e: React.PointerEvent<HTMLDivElement>) => {
            const rect = e.currentTarget.getBoundingClientRect();
            const nx = Math.min(1, Math.max(0, (e.clientX - rect.left) / rect.width));
            const ny = Math.min(1, Math.max(0, (e.clientY - rect.top) / rect.height));
            set({ [`${param.key}.x`]: nx, [`${param.key}.y`]: ny });
          };
          return (
            <div className="flex flex-col gap-1" key={param.key}>
              <div className="flex items-center justify-between gap-2">
                <span className="text-muted-foreground text-[0.6875rem]">{param.label}</span>
                <span className="text-muted-foreground font-mono text-[0.625rem]">
                  {x.toFixed(2)}, {y.toFixed(2)}
                </span>
              </div>
              <div
                aria-label={param.label}
                aria-valuemax={1}
                aria-valuemin={0}
                aria-valuenow={Number(x.toFixed(2))}
                aria-valuetext={`${x.toFixed(2)}, ${y.toFixed(2)}`}
                className={`bg-muted/40 relative h-16 w-full touch-none rounded border ${disabled ? "opacity-50" : "cursor-crosshair"}`}
                onPointerDown={(e) => {
                  if (disabled) return;
                  e.currentTarget.setPointerCapture(e.pointerId);
                  move(e);
                }}
                onPointerMove={(e) => {
                  if (!disabled && e.buttons === 1) move(e);
                }}
                role="slider"
                tabIndex={disabled ? -1 : 0}
              >
                <div
                  className="bg-primary pointer-events-none absolute size-2 -translate-x-1/2 -translate-y-1/2 rounded-full"
                  style={{ left: `${x * 100}%`, top: `${y * 100}%` }}
                />
              </div>
            </div>
          );
        }
        if (param.kind === "bool") {
          return (
            <div className="flex items-center justify-between gap-2" key={param.key}>
              <span className="text-muted-foreground text-[0.6875rem]">{param.label}</span>
              <Switch
                aria-label={param.label}
                checked={value !== 0}
                disabled={disabled}
                onCheckedChange={(checked) => set({ [param.key]: checked ? 1 : 0 })}
              />
            </div>
          );
        }
        if (param.kind === "enum" && param.values?.length) {
          return (
            <div className="flex items-center justify-between gap-2" key={param.key}>
              <span className="text-muted-foreground text-[0.6875rem]">{param.label}</span>
              <Select
                disabled={disabled}
                onValueChange={(raw) => set({ [param.key]: Number(raw) })}
                value={String(value)}
              >
                <SelectTrigger className="h-7 w-32 rounded-[6px] text-xs">
                  <span className="truncate">
                    {param.labels?.[param.values.indexOf(value)] ?? formatParam(value, param)}
                  </span>
                </SelectTrigger>
                <SelectContent>
                  {param.values.map((option, optionIndex) => (
                    <SelectItem key={option} value={String(option)}>
                      {param.labels?.[optionIndex] ?? formatParam(option, param)}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
          );
        }
        return (
          <div className="flex flex-col gap-0.5" key={param.key}>
            <div className="flex items-center justify-between gap-2">
              <span className="text-muted-foreground text-[0.6875rem]">{param.label}</span>
              <span className="font-mono text-[0.6875rem]">{formatParam(value, param)}</span>
            </div>
            <input
              aria-label={param.label}
              className="h-1.5 w-full accent-primary"
              disabled={disabled}
              max={param.max}
              min={param.min}
              onChange={(e) => set({ [param.key]: Number(e.target.value) })}
              step={param.step || (param.kind === "int" ? 1 : 0.01)}
              type="range"
              value={value}
            />
          </div>
        );
      })}
    </div>
  );
}

/** One editable effect chain (visual effects or audio filters). */
export function EffectChainEditor({
  effects,
  catalog,
  busy,
  label,
  onChange,
}: {
  effects: ClipEffect[];
  catalog: EffectPackageInfo[];
  busy: boolean;
  label: string;
  onChange: (effects: ClipEffect[]) => void;
}) {
  const { t } = useI18n();
  const [drafts, setDrafts] = useState<Record<string, Record<string, number>>>({});
  const draftsRef = useRef(drafts);
  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const onChangeRef = useRef(onChange);
  onChangeRef.current = onChange;

  useEffect(
    () => () => {
      if (timerRef.current) clearTimeout(timerRef.current);
    },
    [],
  );

  const byId = new Map(catalog.map((pkg) => [pkg.id, pkg]));
  const commit = (next: ClipEffect[]) => {
    onChangeRef.current(next);
    draftsRef.current = {};
    setDrafts({});
  };

  const changeParams = (index: number, values: Record<string, number>) => {
    const key = `${effects[index]?.id || effects[index]?.package}:${index}`;
    const merged = { ...(draftsRef.current[key] ?? {}), ...values };
    draftsRef.current = { ...draftsRef.current, [key]: merged };
    setDrafts(draftsRef.current);
    if (timerRef.current) clearTimeout(timerRef.current);
    timerRef.current = setTimeout(() => {
      timerRef.current = null;
      const captured = draftsRef.current;
      const next = effects.map((effect, i) => {
        const draft = captured[`${effect.id || effect.package}:${i}`];
        return draft ? { ...effect, params: { ...effect.params, ...draft } } : effect;
      });
      commit(next);
    }, 180);
  };

  return (
    <div className="flex flex-col gap-1.5">
      <Label className="text-muted-foreground text-[0.8125rem] font-medium">{label}</Label>
      {effects.length === 0 ? (
        <p className="text-muted-foreground text-xs">{t("composeGenerator.noChainEffects")}</p>
      ) : (
        effects.map((effect, index) => {
          const pkg = byId.get(effect.package);
          const draftKey = `${effect.id || effect.package}:${index}`;
          const occurrence = effects.slice(0, index).filter((e) => e.package === effect.package).length;
          return (
            <div
              className="flex flex-col gap-2 rounded-[6px] border px-2 py-2"
              key={effect.id || `${effect.package}-${occurrence}`}
            >
              <div className="flex items-center justify-between gap-2">
                <div className="min-w-0">
                  <span className="text-xs font-medium">{pkg?.name ?? effect.package}</span>
                  {pkg?.description && (
                    <p className="text-muted-foreground text-[0.6875rem] leading-snug">{pkg.description}</p>
                  )}
                </div>
                <div className="flex shrink-0 items-center gap-1">
                  <Switch
                    aria-label={t("composeGenerator.effectEnabled")}
                    checked={effect.enabled}
                    disabled={busy}
                    onCheckedChange={(checked) =>
                      commit(effects.map((e, i) => (i === index ? { ...e, enabled: checked } : e)))
                    }
                  />
                  <Button
                    aria-label={t("composeGenerator.effectUp")}
                    disabled={busy || index === 0}
                    onClick={() =>
                      commit(
                        effects.map((e, i) =>
                          i === index - 1 ? effects[index] : i === index ? effects[index - 1] : e,
                        ),
                      )
                    }
                    size="icon"
                    type="button"
                    variant="ghost"
                  >
                    <Icon name="arrow-up" className="size-3.5" />
                  </Button>
                  <Button
                    aria-label={t("composeGenerator.effectDown")}
                    disabled={busy || index === effects.length - 1}
                    onClick={() =>
                      commit(
                        effects.map((e, i) =>
                          i === index + 1 ? effects[index] : i === index ? effects[index + 1] : e,
                        ),
                      )
                    }
                    size="icon"
                    type="button"
                    variant="ghost"
                  >
                    <Icon name="arrow-down" className="size-3.5" />
                  </Button>
                  <Button
                    aria-label={t("composeGenerator.removeEffect")}
                    disabled={busy}
                    onClick={() => commit(effects.filter((_, i) => i !== index))}
                    size="icon"
                    type="button"
                    variant="ghost"
                  >
                    <Icon name="trash-2" className="size-3.5" />
                  </Button>
                </div>
              </div>
              <ParamControls
                disabled={busy}
                draft={drafts[draftKey] ?? {}}
                onValues={(values) => changeParams(index, values)}
                params={effect.params}
                pkg={pkg}
              />
            </div>
          );
        })
      )}
    </div>
  );
}

/** The cut-in transition editor for one clip. */
export function TransitionEditor({
  clip,
  catalog,
  busy,
  onChange,
}: {
  clip: ProjectClip;
  catalog: EffectPackageInfo[];
  busy: boolean;
  onChange: (transition: ClipTransition | null) => void;
}) {
  const { t } = useI18n();
  const [drafts, setDrafts] = useState<Record<string, number>>({});
  const draftsRef = useRef(drafts);
  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const onChangeRef = useRef(onChange);
  onChangeRef.current = onChange;

  useEffect(
    () => () => {
      if (timerRef.current) clearTimeout(timerRef.current);
    },
    [],
  );

  const transition = clip.transition;
  const transitionPkg = transition ? catalog.find((pkg) => pkg.id === transition.package) : undefined;
  const commitTransition = (next: ClipTransition) => {
    onChangeRef.current(next);
    draftsRef.current = {};
    setDrafts({});
  };
  const changeTransitionParam = (values: Record<string, number>) => {
    if (!transition) return;
    const merged = { ...draftsRef.current, ...values };
    draftsRef.current = merged;
    setDrafts(merged);
    if (timerRef.current) clearTimeout(timerRef.current);
    timerRef.current = setTimeout(() => {
      timerRef.current = null;
      if (!transition) return;
      commitTransition({ ...transition, params: { ...transition.params, ...draftsRef.current } });
    }, 180);
  };

  return (
    <div className="flex flex-col gap-1.5">
      <Label className="text-muted-foreground text-[0.8125rem] font-medium">{t("composeGenerator.transition")}</Label>
      {!transition ? (
        <p className="text-muted-foreground text-xs">{t("composeGenerator.noTransition")}</p>
      ) : (
        <div className="flex flex-col gap-2 rounded-[6px] border px-2 py-2">
          <div className="flex items-center justify-between gap-2">
            <div className="min-w-0">
              <span className="text-xs font-medium">{transitionPkg?.name ?? transition.package}</span>
              {transitionPkg?.description && (
                <p className="text-muted-foreground text-[0.6875rem] leading-snug">{transitionPkg.description}</p>
              )}
            </div>
            <div className="flex shrink-0 items-center gap-1">
              <Switch
                aria-label={t("composeGenerator.effectEnabled")}
                checked={transition.enabled}
                disabled={busy}
                onCheckedChange={(checked) => commitTransition({ ...transition, enabled: checked })}
              />
              <Button
                aria-label={t("composeGenerator.removeEffect")}
                disabled={busy}
                onClick={() => onChange(null)}
                size="icon"
                type="button"
                variant="ghost"
              >
                <Icon name="trash-2" className="size-3.5" />
              </Button>
            </div>
          </div>
          <div className="flex flex-col gap-0.5">
            <div className="flex items-center justify-between gap-2">
              <span className="text-muted-foreground text-[0.6875rem]">{t("composeGenerator.transitionSeconds")}</span>
              <span className="font-mono text-[0.6875rem]">{transition.seconds.toFixed(2)}s</span>
            </div>
            <input
              aria-label={t("composeGenerator.transitionSeconds")}
              className="h-1.5 w-full accent-primary"
              max={10}
              min={0.05}
              onChange={(e) => commitTransition({ ...transition, seconds: Number(e.target.value) })}
              step={0.05}
              type="range"
              value={transition.seconds}
            />
          </div>
          <ParamControls
            disabled={busy}
            draft={drafts}
            onValues={changeTransitionParam}
            params={transition.params}
            pkg={transitionPkg}
          />
        </div>
      )}
    </div>
  );
}

const FAVOURITES_KEY = "kawai-compose-favourites";

function readFavourites(): string[] {
  try {
    const raw = window.localStorage.getItem(FAVOURITES_KEY);
    const parsed: unknown = raw ? JSON.parse(raw) : [];
    return Array.isArray(parsed) ? parsed.filter((item): item is string => typeof item === "string") : [];
  } catch {
    return [];
  }
}

function writeFavourites(ids: string[]): void {
  try {
    window.localStorage.setItem(FAVOURITES_KEY, JSON.stringify(ids));
  } catch {
    // Storage unavailable (private mode) — favourites stay in memory.
  }
}

/** Catalogue picker: kind tabs (when more than one kind applies), search,
 *  category / shelf filters and persisted favourites; `onPick` reports the
 *  package and the kind it was picked from. */
export function EffectPicker({
  catalog,
  kinds,
  busy,
  onPick,
}: {
  catalog: EffectPackageInfo[];
  kinds: PickerKind[];
  busy: boolean;
  onPick: (pkg: EffectPackageInfo, kind: PickerKind) => void;
}) {
  const { t } = useI18n();
  const [pickerKind, setPickerKind] = useState<PickerKind>(kinds[0]);
  const [query, setQuery] = useState("");
  const [category, setCategory] = useState("");
  const [shelf, setShelf] = useState("");
  const [onlyFavourites, setOnlyFavourites] = useState(false);
  const [favourites, setFavourites] = useState<string[]>(readFavourites);

  const activeKind = kinds.includes(pickerKind) ? pickerKind : kinds[0];
  const kindPackages = catalog.filter((pkg) => PACKAGE_KINDS[activeKind].includes(pkg.kind));
  const categories = Array.from(new Set(kindPackages.map((pkg) => pkg.category))).sort((a, b) => a.localeCompare(b));
  const shelves = Array.from(new Set(kindPackages.flatMap((pkg) => pkg.shelves ?? []))).sort((a, b) =>
    a.localeCompare(b),
  );
  const lowered = query.trim().toLowerCase();
  const filtered = kindPackages
    .filter((pkg) => {
      if (category && pkg.category !== category) return false;
      if (shelf && !(pkg.shelves ?? []).includes(shelf)) return false;
      if (onlyFavourites && !favourites.includes(pkg.id)) return false;
      if (!lowered) return true;
      return (
        pkg.name.toLowerCase().includes(lowered) ||
        pkg.id.toLowerCase().includes(lowered) ||
        pkg.category.toLowerCase().includes(lowered) ||
        (pkg.description ?? "").toLowerCase().includes(lowered)
      );
    })
    .sort((a, b) => Number(favourites.includes(b.id)) - Number(favourites.includes(a.id)))
    .slice(0, 60);

  const toggleFavourite = (id: string) => {
    setFavourites((prev) => {
      const next = prev.includes(id) ? prev.filter((item) => item !== id) : [...prev, id];
      writeFavourites(next);
      return next;
    });
  };

  return (
    <div className="flex flex-col gap-1.5 border-t pt-2">
      {kinds.length > 1 && (
        <div className="flex gap-1">
          {kinds.map((kind) => (
            <button
              className={`flex-1 rounded-[6px] border px-2 py-1 text-xs ${
                activeKind === kind ? "border-primary font-medium" : "text-muted-foreground"
              }`}
              key={kind}
              onClick={() => {
                setPickerKind(kind);
                setCategory("");
                setShelf("");
              }}
              type="button"
            >
              {t(PICKER_LABELS[kind])}
            </button>
          ))}
        </div>
      )}
      <div className="flex gap-2">
        <Input
          className="h-8 flex-1 rounded-[8px] text-xs"
          onChange={(e) => setQuery(e.target.value)}
          placeholder={t("composeGenerator.searchEffects")}
          value={query}
        />
        <Select onValueChange={(next) => setCategory(next === "__all" ? "" : next)} value={category || "__all"}>
          <SelectTrigger className="h-8 w-32 rounded-[8px] text-xs">
            <span className="truncate">{category || t("composeGenerator.allCategories")}</span>
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="__all">{t("composeGenerator.allCategories")}</SelectItem>
            {categories.map((item) => (
              <SelectItem key={item} value={item}>
                {item}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
      {(shelves.length > 0 || favourites.length > 0) && (
        <div className="flex gap-2">
          {shelves.length > 0 && (
            <Select onValueChange={(next) => setShelf(next === "__all" ? "" : next)} value={shelf || "__all"}>
              <SelectTrigger className="h-8 flex-1 rounded-[8px] text-xs">
                <span className="truncate">{shelf || t("composeGenerator.allShelves")}</span>
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="__all">{t("composeGenerator.allShelves")}</SelectItem>
                {shelves.map((item) => (
                  <SelectItem key={item} value={item}>
                    {item}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          )}
          <button
            aria-pressed={onlyFavourites}
            className={`rounded-[6px] border px-2 py-1 text-xs ${
              onlyFavourites ? "border-primary font-medium" : "text-muted-foreground"
            }`}
            onClick={() => setOnlyFavourites((value) => !value)}
            type="button"
          >
            ★ {t("composeGenerator.favourites")}
          </button>
        </div>
      )}
      <div className="flex max-h-40 flex-col gap-0.5 overflow-y-auto rounded-[6px] border p-1">
        {filtered.length === 0 ? (
          <p className="text-muted-foreground px-1 py-2 text-xs">{t("composeGenerator.noMatchingEffects")}</p>
        ) : (
          filtered.map((pkg) => {
            const favourite = favourites.includes(pkg.id);
            return (
              <div className="flex items-start gap-1" key={pkg.id}>
                <button
                  className="flex flex-1 flex-col items-start rounded-[4px] px-2 py-1 text-left hover:bg-accent disabled:opacity-50"
                  disabled={busy}
                  onClick={() => onPick(pkg, activeKind)}
                  type="button"
                >
                  <span className="text-xs font-medium">
                    {pkg.name} <span className="text-muted-foreground text-[0.625rem] font-normal">{pkg.category}</span>
                  </span>
                  {pkg.description && (
                    <span className="text-muted-foreground line-clamp-2 text-[0.6875rem]">{pkg.description}</span>
                  )}
                </button>
                <button
                  aria-label={favourite ? t("composeGenerator.unfavourite") : t("composeGenerator.favourite")}
                  className={`px-1 text-xs ${favourite ? "text-accent" : "text-muted-foreground hover:text-foreground"}`}
                  onClick={() => toggleFavourite(pkg.id)}
                  type="button"
                >
                  {favourite ? "★" : "☆"}
                </button>
              </div>
            );
          })
        )}
      </div>
    </div>
  );
}
