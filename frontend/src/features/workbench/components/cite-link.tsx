/** Inline citation chip — the numbered source link the deliverable writer's
 *  `⟦cite:s2:0⟧` tokens become (resolved server-side into `[[1]](https://…)`).
 *
 *  `MarkdownWithCharts` overrides Streamdown's anchor for the deliverable
 *  body only: a link whose text is the bracketed number renders as a small
 *  chip with a hover card carrying whatever the run knows about the page
 *  (title, site, date, snippet — looked up in the same `RunSource` list the
 *  "Used N sources" panel renders). Any other link stays a normal anchor. */

import { createContext, useContext, useEffect, useMemo, useState, type ComponentProps, type ReactNode } from "react";

import { Icon } from "@/components/shared/icon";
import { HoverCard, HoverCardContent, HoverCardTrigger } from "@/components/ui/hover-card";
import { useI18n } from "@/hooks/use-i18n";
import type { StreamdownProps } from "@/lib/streamdown";

import { citationNumber, findCitedSource, isHttpUrl } from "../lib/citations";
import { formatSourceDate, sourceHostname, type RunSource } from "../lib/run-sources";

const NO_SOURCES: RunSource[] = [];
const CitationSourcesContext = createContext<RunSource[]>(NO_SOURCES);

/** The run's public-web sources, for the chips inside the body. */
export function CitationSourcesProvider({ sources, children }: { sources?: RunSource[]; children: ReactNode }) {
  return <CitationSourcesContext.Provider value={sources ?? NO_SOURCES}>{children}</CitationSourcesContext.Provider>;
}

/** Link text as one string — a citation marker is a single text node, never
 *  markup, so anything else is an ordinary link. */
function flattenText(node: ReactNode): string {
  if (typeof node === "string") return node;
  if (typeof node === "number") return String(node);
  if (Array.isArray(node)) return node.map(flattenText).join("");
  return "";
}

/** Chips are an inline badge, not a text link: no underline, baseline nudged
 *  so the number reads like a citation marker. `hit-44` widens the tap area
 *  without changing layout. */
const CHIP_CLASS =
  "hit-44 relative -top-[0.1em] inline-flex min-w-[1.15em] items-center justify-center rounded-[0.3rem] border border-border/70 bg-muted/60 px-1 py-px align-baseline font-mono text-[0.625rem] leading-none font-medium text-muted-foreground no-underline transition-colors hover:border-primary/60 hover:bg-primary/10 hover:text-primary";
const LINK_CLASS = "wrap-anywhere font-medium text-primary underline";

/** Hover cards are a pointer affordance; on touch the chip stays a link. */
function useHoverCapable(): boolean {
  const query = "(hover: hover)";
  const [hover, setHover] = useState(() => typeof window !== "undefined" && window.matchMedia(query).matches);
  useEffect(() => {
    const media = window.matchMedia(query);
    const sync = () => setHover(media.matches);
    media.addEventListener("change", sync);
    return () => media.removeEventListener("change", sync);
  }, []);
  return hover;
}

function CitationChip({ number, url, fallbackTitle }: { number: number; url: string; fallbackTitle: string }) {
  const { t } = useI18n();
  const sources = useContext(CitationSourcesContext);
  const hoverCapable = useHoverCapable();
  const source = useMemo(() => findCitedSource(sources, url), [sources, url]);

  const untitled = t("workbench.deliverableViewer.sources.untitled");
  const title = source?.title.trim() || fallbackTitle.trim() || source?.site.trim() || untitled;
  const site = source?.site.trim() || sourceHostname(url);
  const date = formatSourceDate(source?.publishedAt);
  const snippet = source?.snippet.trim() ?? "";
  const label = `[${number}] ${title}`;

  const chip = (
    <a aria-label={label} className={CHIP_CLASS} href={url} rel="noreferrer" target="_blank" title={title}>
      {number}
    </a>
  );
  if (!hoverCapable) return chip;

  return (
    <HoverCard closeDelay={80} openDelay={120}>
      <HoverCardTrigger asChild>{chip}</HoverCardTrigger>
      <HoverCardContent align="center" className="w-80 space-y-2" side="top">
        <div className="flex items-start gap-2">
          <span className="text-muted-foreground mt-px shrink-0 font-mono text-[0.625rem]">[{number}]</span>
          <span className="text-foreground line-clamp-2 text-[0.8125rem] leading-snug font-medium">{title}</span>
        </div>
        <div className="text-muted-foreground flex items-center gap-1.5 font-mono text-[0.625rem]">
          <span className="truncate">{site}</span>
          {date != null && (
            <>
              <span aria-hidden="true">·</span>
              <span className="shrink-0">{date}</span>
            </>
          )}
        </div>
        {snippet !== "" && (
          <p className="text-muted-foreground line-clamp-4 text-[0.6875rem] leading-relaxed">{snippet}</p>
        )}
        <div className="text-muted-foreground/70 flex items-center gap-1 font-mono text-[0.625rem]">
          <Icon className="size-3 shrink-0" name="external-link" />
          <span className="truncate">{url}</span>
        </div>
      </HoverCardContent>
    </HoverCard>
  );
}

function CiteLink({ href, children, title }: ComponentProps<"a">) {
  const number = citationNumber(flattenText(children));
  if (number == null || !isHttpUrl(href)) {
    return (
      <a className={LINK_CLASS} href={href} rel="noreferrer" target="_blank" title={title}>
        {children}
      </a>
    );
  }
  return <CitationChip fallbackTitle={title ?? ""} number={number} url={href} />;
}

/** Stable map (module scope) — Streamdown memoizes per component identity. */
export const CITE_COMPONENTS = { a: CiteLink } as NonNullable<StreamdownProps["components"]>;
