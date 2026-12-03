/** "Used N sources" panel under a finished deliverable.
 *
 *  Lists every source the run consulted — the `web_search` hits and `web_read`
 *  pages, plus the stored documents a `knowledge_search` excerpt came from,
 *  all resolved by `useRunSources`. Collapsed by default: the answer is the
 *  content, the bibliography is proof the reader can act on. Nothing here
 *  reads the deliverable text — the list comes from the run's step outputs, so
 *  it survives a restart with no schema behind it. */

import { useMemo, useState } from "react";

import { Icon } from "@/components/shared/icon";
import { Sources, SourcesContent, SourcesTrigger } from "@/components/ai-elements/sources";
import { useI18n } from "@/hooks/use-i18n";
import { emitOpenPreview } from "@/lib/preview-bridge";

import { citationNumbersByUrl } from "../lib/citations";
import { formatSourceDate, sourceHostname, sourceKey, type RunSource } from "../lib/run-sources";

/** DuckDuckGo's favicon service — the same icon host the SERP itself uses,
 *  no API key. A miss falls back to the globe glyph rather than a broken
 *  image (unreachable host, offline, icons disabled). */
function SourceFavicon({ url }: { url: string }) {
  const [failed, setFailed] = useState(false);
  const host = useMemo(() => sourceHostname(url), [url]);
  if (failed || host === "") {
    return <Icon className="text-muted-foreground mt-0.5 size-4 shrink-0" name="globe" />;
  }
  return (
    <img
      alt=""
      className="mt-0.5 size-4 shrink-0 rounded-sm object-contain"
      loading="lazy"
      onError={() => setFailed(true)}
      referrerPolicy="no-referrer"
      src={`https://icons.duckduckgo.com/ip3/${host}.ico`}
    />
  );
}

const CARD_CLASS =
  "group border-border/60 bg-card/40 hover:border-border hover:bg-card flex w-full items-start gap-2.5 rounded-lg border p-2.5 text-left transition-colors";

function SourceCard({
  source,
  untitled,
  citedAs,
  number,
}: {
  source: RunSource;
  untitled: string;
  /** Badge label — "Cited as [1]"; the chip's own aria text. */
  citedAs: string;
  /** The number this source carries in the deliverable, when it is cited. */
  number?: number;
}) {
  const { t } = useI18n();
  const date = formatSourceDate(source.publishedAt);
  const fileId = source.kind === "document" ? (source.fileId ?? null) : null;
  const isDocument = fileId != null;
  const title =
    source.title.trim() !== ""
      ? source.title
      : source.site.trim() !== ""
        ? source.site
        : isDocument
          ? t("workbench.deliverableViewer.sources.document")
          : untitled;

  const body = (
    <>
      {number != null && (
        <span
          className="border-primary/40 bg-primary/10 text-primary mt-0.5 inline-flex min-w-[1.6rem] shrink-0 items-center justify-center rounded-[0.3rem] border px-1 py-px font-mono text-[0.625rem] leading-[1.1] font-medium"
          title={citedAs}
        >
          [{number}]
        </span>
      )}
      {isDocument ? (
        <Icon className="text-muted-foreground mt-0.5 size-4 shrink-0" name="file-text" />
      ) : (
        <SourceFavicon url={source.url} />
      )}
      <span className="min-w-0 flex-1">
        <span className="text-foreground group-hover:text-primary line-clamp-1 block text-[0.8125rem] leading-snug font-medium">
          {title}
        </span>
        <span className="text-muted-foreground mt-0.5 flex items-center gap-1.5 font-mono text-[0.625rem]">
          {/* A document has no host: its locators are the only meta line. */}
          <span className="truncate">
            {isDocument && source.site.trim() === "" ? t("workbench.deliverableViewer.sources.document") : source.site}
          </span>
          {date != null && (
            <>
              <span aria-hidden="true">·</span>
              <span className="shrink-0">{date}</span>
            </>
          )}
        </span>
        {source.snippet.trim() !== "" && (
          <span className="text-muted-foreground mt-1 line-clamp-2 block text-[0.6875rem] leading-relaxed">
            {source.snippet}
          </span>
        )}
      </span>
      <Icon
        className="text-muted-foreground/50 group-hover:text-primary mt-0.5 size-3 shrink-0"
        name={isDocument ? "chevron-right" : "external-link"}
      />
    </>
  );

  // A document opens the in-app preview — it has no URL, so it must not be an
  // anchor (a `kawai-doc://` href would do nothing at best).
  if (fileId != null) {
    return (
      <button className={CARD_CLASS} onClick={() => emitOpenPreview(fileId, title)} title={source.title} type="button">
        {body}
      </button>
    );
  }
  return (
    <a className={CARD_CLASS} href={source.url} rel="noreferrer" target="_blank" title={source.url}>
      {body}
    </a>
  );
}

/** `markdown` is the body as shown (original or translated) — its citation
 *  links tell the panel which sources the text actually cites, so a card can
 *  carry the same number the reader clicked in the text. */
export function DeliverableSources({ sources, markdown }: { sources: RunSource[]; markdown?: string }) {
  const { t } = useI18n();
  const numbers = useMemo(() => citationNumbersByUrl(markdown ?? ""), [markdown]);
  if (sources.length === 0) return null;
  return (
    <Sources className="mt-6 mb-0 text-xs">
      <SourcesTrigger
        className="hit-44 text-muted-foreground hover:text-foreground group w-full cursor-pointer items-center gap-1.5 font-mono text-[0.6875rem] tracking-wide uppercase"
        count={sources.length}
      >
        <Icon className="size-3 transition-transform group-data-[state=open]:rotate-90" name="chevron-right" />
        <span>{t("workbench.deliverableViewer.sources.used", { count: sources.length })}</span>
      </SourcesTrigger>
      <SourcesContent className="w-full gap-2">
        {sources.map((source) => {
          const number = numbers.get(sourceKey(source.url));
          return (
            <SourceCard
              citedAs={number == null ? "" : t("workbench.deliverableViewer.sources.citedAs", { number })}
              key={source.url}
              number={number}
              source={source}
              untitled={t("workbench.deliverableViewer.sources.untitled")}
            />
          );
        })}
      </SourcesContent>
    </Sources>
  );
}
