/** Inline citation chip — the numbered source link the deliverable writer's
 *  `⟦cite:s2:0⟧` tokens become (resolved server-side into `[[1]](destination)`).
 *
 *  A link whose text is the bracketed number renders as a small chip: on a
 *  pointer device a hover card, on touch a bottom sheet with one explicit
 *  action (tapping a plain link would leave the deliverable). The card carries
 *  whatever the run knows about the source (title, site, date, snippet —
 *  looked up in the same `RunSource` list the "Used N sources" panel renders);
 *  with no provider — the stored `.md` preview — it falls back to the link's
 *  own title and host. Any other link stays a normal anchor.
 *
 *  Two destination kinds, one chip: an `http(s)` page opens in a new tab, a
 *  stored document (`kawai-doc://<fileId>`, an excerpt the agent read from the
 *  user's own library) opens the file preview in place — it has no URL to
 *  navigate to and must never leave the app.
 *
 *  `MarkdownWithCharts` installs the override for the deliverable body and
 *  `file-preview` for a stored markdown file, so both read the same. */

import { createContext, useContext, useEffect, useMemo, useState, type ComponentProps, type ReactNode } from "react";

import { Icon } from "@/components/shared/icon";
import { Dialog, DialogContent, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { HoverCard, HoverCardContent, HoverCardTrigger } from "@/components/ui/hover-card";
import { useI18n } from "@/hooks/use-i18n";
import { emitOpenPreview } from "@/lib/preview-bridge";
import type { StreamdownProps } from "@/lib/streamdown";

import { citationNumber, findCitedSource, isCitationDestination } from "../lib/citations";
import { documentFileId, formatSourceDate, sourceHostname, type SourceKind, type RunSource } from "../lib/run-sources";

const NO_SOURCES: RunSource[] = [];
const CitationSourcesContext = createContext<RunSource[]>(NO_SOURCES);

/** The run's sources, for the chips inside the body. */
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
/** The sheet's one action — an explicit tap, never a navigation on the chip. */
const OPEN_CLASS =
  "border-border/70 text-primary hover:bg-primary/10 inline-flex items-center justify-center rounded-md border px-3 py-2 text-[0.8125rem] font-medium no-underline transition-colors";

/** Hover cards are a pointer affordance; on touch the chip opens a sheet. */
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

/** One card's worth of metadata, resolved once for both surfaces. */
interface CiteCard {
  number: number;
  kind: SourceKind;
  url: string;
  /** Office-store id for a document; null for a page. */
  fileId: string | null;
  title: string;
  /** Site name for a page; the excerpt's locator for a document. */
  site: string;
  date: string | null;
  snippet: string;
}

/** The card body — shared by the hover card and the touch sheet so both
 *  surfaces show the same thing. `onActed` fires after the one action; the
 *  sheet passes a close so opening the preview does not leave the sheet on
 *  top of it (on Android the sheet is the only caller that shows an action). */
function CiteCardBody({ card, openLabel, onActed }: { card: CiteCard; openLabel: string; onActed?: () => void }) {
  const openDocument = () => {
    if (card.fileId != null) emitOpenPreview(card.fileId, card.title);
    onActed?.();
  };
  return (
    <>
      <div className="flex items-start gap-2">
        <span className="text-muted-foreground mt-px shrink-0 font-mono text-[0.625rem]">[{card.number}]</span>
        <span className="text-foreground line-clamp-2 text-[0.8125rem] leading-snug font-medium">{card.title}</span>
      </div>
      <div className="text-muted-foreground flex items-center gap-1.5 font-mono text-[0.625rem]">
        <span className="truncate">{card.site}</span>
        {card.date != null && (
          <>
            <span aria-hidden="true">·</span>
            <span className="shrink-0">{card.date}</span>
          </>
        )}
      </div>
      {card.snippet !== "" && (
        <p className="text-muted-foreground line-clamp-4 text-[0.6875rem] leading-relaxed">{card.snippet}</p>
      )}
      <div className="text-muted-foreground/70 flex items-center gap-1 font-mono text-[0.625rem]">
        <Icon className="size-3 shrink-0" name={card.kind === "document" ? "file-text" : "external-link"} />
        {/* A document has no URL to show — its locator is the site line. */}
        <span className="truncate">{card.kind === "document" ? card.site : card.url}</span>
      </div>
      {openLabel !== "" &&
        (card.kind === "document" ? (
          <button className={OPEN_CLASS} onClick={openDocument} type="button">
            {openLabel}
          </button>
        ) : (
          <a className={OPEN_CLASS} href={card.url} onClick={onActed} rel="noreferrer" target="_blank">
            {openLabel}
          </a>
        ))}
    </>
  );
}

/** Touch: the chip cannot hover, so tapping opens a bottom sheet with the
 *  source card and one explicit action. A plain link would navigate away from
 *  the deliverable on the first tap. */
function TouchCitationChip({ card, openLabel }: { card: CiteCard; openLabel: string }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button
        aria-label={`[${card.number}] ${card.title}`}
        className={CHIP_CLASS}
        onClick={() => setOpen(true)}
        title={card.title}
        type="button"
      >
        {card.number}
      </button>
      <Dialog onOpenChange={setOpen} open={open}>
        <DialogContent className="bottom-0 left-0 top-auto w-full max-w-full translate-x-0 translate-y-0 gap-3 rounded-t-2xl rounded-b-none border-b-0 p-4 pb-[calc(env(safe-area-inset-bottom,0px)+1.5rem)]">
          <DialogHeader className="space-y-0">
            <DialogTitle className="sr-only">
              [{card.number}] {card.title}
            </DialogTitle>
          </DialogHeader>
          <CiteCardBody card={card} onActed={() => setOpen(false)} openLabel={openLabel} />
        </DialogContent>
      </Dialog>
    </>
  );
}

function CitationChip({ number, url, fallbackTitle }: { number: number; url: string; fallbackTitle: string }) {
  const { t } = useI18n();
  const sources = useContext(CitationSourcesContext);
  const hoverCapable = useHoverCapable();
  const source = useMemo(() => findCitedSource(sources, url), [sources, url]);

  const fileId = documentFileId(url);
  const isDocument = fileId != null;
  const untitled =
    source?.title.trim() ||
    fallbackTitle.trim() ||
    source?.site.trim() ||
    t("workbench.deliverableViewer.sources.untitled");
  const card: CiteCard = {
    number,
    kind: isDocument ? "document" : "web",
    url,
    fileId,
    title: untitled,
    site: source?.site.trim() || (isDocument ? t("workbench.deliverableViewer.sources.document") : sourceHostname(url)),
    date: isDocument ? null : formatSourceDate(source?.publishedAt),
    snippet: source?.snippet.trim() ?? "",
  };
  const openLabel = t(
    isDocument ? "workbench.deliverableViewer.sources.openDocument" : "workbench.deliverableViewer.sources.open",
  );
  const openDocument = () => {
    if (fileId != null) emitOpenPreview(fileId, card.title);
  };

  if (!hoverCapable) return <TouchCitationChip card={card} openLabel={openLabel} />;

  return (
    <HoverCard closeDelay={80} openDelay={120}>
      <HoverCardTrigger asChild>
        {isDocument ? (
          <button
            aria-label={`[${number}] ${card.title}`}
            className={CHIP_CLASS}
            onClick={openDocument}
            title={card.title}
            type="button"
          >
            {number}
          </button>
        ) : (
          <a
            aria-label={`[${number}] ${card.title}`}
            className={CHIP_CLASS}
            href={url}
            rel="noreferrer"
            target="_blank"
            title={card.title}
          >
            {number}
          </a>
        )}
      </HoverCardTrigger>
      <HoverCardContent align="center" className="w-80 space-y-2" side="top">
        <CiteCardBody card={card} openLabel="" />
      </HoverCardContent>
    </HoverCard>
  );
}

function CiteLink({ href, children, title }: ComponentProps<"a">) {
  const number = citationNumber(flattenText(children));
  if (number == null || !isCitationDestination(href)) {
    return (
      <a className={LINK_CLASS} href={href} rel="noreferrer" target="_blank" title={title}>
        {children}
      </a>
    );
  }
  return <CitationChip fallbackTitle={title ?? ""} number={number} url={href.trim()} />;
}

/** Stable map (module scope) — Streamdown memoizes per component identity. */
export const CITE_COMPONENTS = { a: CiteLink } as NonNullable<StreamdownProps["components"]>;
