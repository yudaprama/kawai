import type { CSSProperties } from "react";
import type { ResolvedTheme } from "@/hooks/use-theme";

/**
 * The omp design skin (oh-my-pi `collab-web` `styles/tokens.css`, ported
 * value-for-value — see PLAN-omp-webui.md §10) applied as a FORCED skin on
 * the Coding page: the tokens ride inline on the page's root element, so
 * everything rendered inside it — shadcn components, the ported `tr-*`/
 * `tv-*` chrome, the `sh-*` shell — resolves to omp's exact palette while
 * the rest of the app keeps the user's palette. Light/dark follow the app
 * mode (the same resolved mode the palette layer paints).
 *
 * Two name families live in one map:
 *  - shadcn semantic names (`--foreground`, `--primary`, …) re-skinned with
 *    omp values, so every existing component inside the page flips with
 *    zero component code — the `--tv-*`/`--tr-*` bridges read them too;
 *  - `--sh-*` names for the ported shell chrome (`omp-shell.css`). omp's
 *    own names are prefixed because two collide with kawai's semantics:
 *    omp `--accent` (the pink lead accent) vs shadcn `--accent` (hover
 *    surface), and omp `--border` roles vs the shared semantic layer.
 */

const DARK: Record<string, string> = {
  // shadcn semantics ← omp dark values
  "--background": "#000000",
  "--foreground": "#ededef",
  "--card": "#0e0e10",
  "--card-foreground": "#ededef",
  "--popover": "#17171a",
  "--popover-foreground": "#ededef",
  "--primary": "#f068c8",
  "--primary-foreground": "#ffffff",
  "--secondary": "#17171a",
  "--secondary-foreground": "#ededef",
  "--muted": "#060607",
  "--muted-foreground": "#a0a0a8",
  "--accent": "rgba(255, 255, 255, 0.035)",
  "--accent-foreground": "#ededef",
  "--destructive": "#ff6166",
  "--border": "rgba(255, 255, 255, 0.07)",
  "--input": "rgba(255, 255, 255, 0.13)",
  "--ring": "#5ad8e6",
  "--success": "#3ecf8e",
  "--warning": "#f5a524",

  // shell chrome ← omp's own names, `--sh-` prefixed
  "--sh-bg": "#000000",
  "--sh-panel": "#09090a",
  "--sh-raised": "#0e0e10",
  "--sh-inset": "#060607",
  "--sh-overlay": "#17171a",
  "--sh-glass": "rgba(14, 14, 16, 0.78)",
  "--sh-hover": "rgba(255, 255, 255, 0.035)",
  "--sh-selected": "rgba(255, 255, 255, 0.075)",
  "--sh-fg": "#ededef",
  "--sh-fg-muted": "#a0a0a8",
  "--sh-faint": "#6c6c74",
  "--sh-fg-inverse": "#0a0a0b",
  "--sh-accent-a": "#5ad8e6",
  "--sh-accent-b": "#ed4abf",
  "--sh-accent": "#f068c8",
  "--sh-accent-fg": "#ffffff",
  "--sh-accent-muted": "rgba(237, 74, 191, 0.14)",
  "--sh-accent-gradient": "linear-gradient(100deg, var(--sh-accent-a), var(--sh-accent-b))",
  // Brand-mark gradient stops (omp `--mark-*`): mode-agnostic, shared by both blocks.
  "--sh-mark-a": "oklch(0.7 0.24 340)",
  "--sh-mark-b": "oklch(0.62 0.21 295)",
  "--sh-mark-c": "oklch(0.81 0.14 200)",
  "--sh-ambient-a": "rgba(90, 216, 230, 0.07)",
  "--sh-ambient-b": "rgba(237, 74, 191, 0.06)",
  "--sh-ok": "#3ecf8e",
  "--sh-live": "#3ecf8e",
  "--sh-warn": "#f5a524",
  "--sh-err": "#ff6166",
  "--sh-border": "rgba(255, 255, 255, 0.07)",
  "--sh-border-strong": "rgba(255, 255, 255, 0.13)",
  "--sh-edge-top": "rgba(255, 255, 255, 0.14)",
  "--sh-edge-bottom": "rgba(255, 255, 255, 0.05)",
  "--sh-ring": "#5ad8e6",
  "--sh-ring-soft": "rgba(90, 216, 230, 0.18)",
  "--sh-radius-sm": "6px",
  "--sh-radius": "8px",
  "--sh-radius-lg": "12px",
  "--sh-radius-xl": "16px",
  "--sh-topbar-h": "52px",
  "--sh-ease-out": "cubic-bezier(0.16, 1, 0.3, 1)",
  "--sh-shadow-card": "0 1px 2px rgba(0, 0, 0, 0.5)",
  "--sh-shadow-overlay": "0 24px 64px rgba(0, 0, 0, 0.7), 0 1px 0 rgba(255, 255, 255, 0.06) inset",
  "--sh-backdrop": "rgba(0, 0, 0, 0.55)",
  "--sh-font-ui": "var(--font-sans)",
  "--sh-font-mono": "var(--font-mono)",
};

const LIGHT: Record<string, string> = {
  // shadcn semantics ← omp light values
  "--background": "#f2f2f3",
  "--foreground": "#151518",
  "--card": "#ffffff",
  "--card-foreground": "#151518",
  "--popover": "#ffffff",
  "--popover-foreground": "#151518",
  "--primary": "#c42596",
  "--primary-foreground": "#ffffff",
  "--secondary": "#f6f6f7",
  "--secondary-foreground": "#151518",
  "--muted": "#f6f6f7",
  "--muted-foreground": "#5a5a63",
  "--accent": "rgba(0, 0, 0, 0.03)",
  "--accent-foreground": "#151518",
  "--destructive": "#dc3a40",
  "--border": "rgba(0, 0, 0, 0.08)",
  "--input": "rgba(0, 0, 0, 0.14)",
  "--ring": "#1fa9bb",
  "--success": "#12a36b",
  "--warning": "#c77c02",

  // shell chrome ← omp's light block
  "--sh-bg": "#f2f2f3",
  "--sh-panel": "#ffffff",
  "--sh-raised": "#ffffff",
  "--sh-inset": "#f6f6f7",
  "--sh-overlay": "#ffffff",
  "--sh-glass": "rgba(255, 255, 255, 0.82)",
  "--sh-hover": "rgba(0, 0, 0, 0.03)",
  "--sh-selected": "rgba(0, 0, 0, 0.06)",
  "--sh-fg": "#151518",
  "--sh-fg-muted": "#5a5a63",
  "--sh-faint": "#8b8b94",
  "--sh-fg-inverse": "#ffffff",
  "--sh-accent-a": "#1fa9bb",
  "--sh-accent-b": "#d42ea3",
  "--sh-accent": "#c42596",
  "--sh-accent-fg": "#ffffff",
  "--sh-accent-muted": "rgba(212, 46, 163, 0.1)",
  "--sh-accent-gradient": "linear-gradient(100deg, var(--sh-accent-a), var(--sh-accent-b))",
  // omp's light block does not override the mark/gradient stops (shared values).
  "--sh-mark-a": "oklch(0.7 0.24 340)",
  "--sh-mark-b": "oklch(0.62 0.21 295)",
  "--sh-mark-c": "oklch(0.81 0.14 200)",
  "--sh-ambient-a": "rgba(31, 169, 187, 0.06)",
  "--sh-ambient-b": "rgba(212, 46, 163, 0.05)",
  "--sh-ok": "#12a36b",
  "--sh-live": "#12a36b",
  "--sh-warn": "#c77c02",
  "--sh-err": "#dc3a40",
  "--sh-border": "rgba(0, 0, 0, 0.08)",
  "--sh-border-strong": "rgba(0, 0, 0, 0.14)",
  "--sh-edge-top": "rgba(0, 0, 0, 0.1)",
  "--sh-edge-bottom": "rgba(0, 0, 0, 0.06)",
  "--sh-ring": "#1fa9bb",
  "--sh-ring-soft": "rgba(31, 169, 187, 0.16)",
  "--sh-radius-sm": "6px",
  "--sh-radius": "8px",
  "--sh-radius-lg": "12px",
  "--sh-radius-xl": "16px",
  "--sh-topbar-h": "52px",
  "--sh-ease-out": "cubic-bezier(0.16, 1, 0.3, 1)",
  "--sh-shadow-card": "0 1px 2px rgba(0, 0, 0, 0.04)",
  "--sh-shadow-overlay": "0 24px 64px rgba(0, 0, 0, 0.16)",
  "--sh-backdrop": "rgba(0, 0, 0, 0.25)",
  "--sh-font-ui": "var(--font-sans)",
  "--sh-font-mono": "var(--font-mono)",
};

/** omp tokens.css carries `--mark-*` brand gradient stops; the OmpMark glyph
 *  on the page header resolves them through the `--sh-mark-*` entries above. */
export function ompSkinVars(mode: ResolvedTheme): CSSProperties {
  return (mode === "dark" ? DARK : LIGHT) as CSSProperties;
}
