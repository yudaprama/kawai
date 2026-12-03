import { useEffect, useState } from "react";
import uiIcons from "@/assets/ui-icons.json";
import { platform } from "@/platform";

const LUCIDE_CDN = "https://unpkg.com/lucide-static@latest/icons";

// Shared in-memory cache: name → SVG markup string
const cache = new Map<string, string>();

function iconSrc(name: string): string {
  const mapped = uiIcons[name as keyof typeof uiIcons];
  return `${LUCIDE_CDN}/${(mapped ?? name).replace("lucide/", "")}.svg`;
}

async function fetchSvg(name: string): Promise<string> {
  const cached = cache.get(name);
  if (cached !== undefined) return cached;
  const res = await fetch(iconSrc(name), { redirect: "follow" });
  const text = await res.text();
  const cleaned = text
    .replace(/<svg([^>]*)>/, (_m, attrs: string) => {
      const sansDimensions = attrs.replace(/\bwidth="[^"]*"/, "").replace(/\bheight="[^"]*"/, "");
      return `<svg${sansDimensions}>`;
    })
    .replace(/stroke="[^"]*"/, 'stroke="currentColor"');
  cache.set(name, cleaned);
  return cleaned;
}

// Pre-warm common icons
for (const n of [
  "loader-circle",
  "check",
  "x",
  "plus",
  "trash",
  "search",
  "pencil",
  "chevron-down",
  "chevron-right",
  "external-link",
  "wrench",
  "copy",
]) {
  fetchSvg(n).catch(() => {});
}

export interface IconProps {
  name: string;
  className?: string;
}

export function Icon({ name, className = "size-4 shrink-0" }: IconProps) {
  const [svg, setSvg] = useState(() => cache.get(name) ?? null);

  useEffect(() => {
    const cached = cache.get(name);
    if (cached !== undefined) {
      setSvg(cached);
      return;
    }
    let cancelled = false;
    fetchSvg(name).then((s) => {
      if (!cancelled) setSvg(s);
    });
    return () => {
      cancelled = true;
    };
  }, [name]);

  // Android WebView renders this icon inconsistently — suppress it there.
  if (platform.target === "mobile" && name === "zap") return null;

  if (svg) {
    // inline-block, never bare inline: an inline span ignores width/height,
    // and the injected SVG has its width/height attributes stripped — so an
    // icon in a plain text block falls back to 100% of its container and
    // renders huge. Inline-block makes size-* apply everywhere; flex/grid
    // parents blockify it either way.
    return (
      <span
        className={`inline-block ${className}`}
        aria-hidden="true"
        // biome-ignore lint/security/noDangerouslySetInnerHtml: markup is fetched from the pinned lucide-static CDN and stripped of dimension/stroke attributes before caching
        dangerouslySetInnerHTML={{ __html: svg }}
      />
    );
  }

  return (
    <img src={iconSrc(name)} alt="" loading="lazy" className={`pointer-events-none object-contain ${className}`} />
  );
}
