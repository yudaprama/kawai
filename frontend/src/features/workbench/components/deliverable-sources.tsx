/** "Used N sources" panel under a finished deliverable.
 *
 *  Lists every public-web page the run consulted (the `web_search` hits and
 *  `web_read` pages resolved by `useRunSources`). Collapsed by default: the
 *  answer is the content, the bibliography is proof the reader can open.
 *  Nothing here reads the deliverable text — the list comes from the run's
 *  step outputs, so it survives a restart with no schema behind it. */

import { useMemo, useState } from "react";

import { Icon } from "@/components/shared/icon";
import { Sources, SourcesContent, SourcesTrigger } from "@/components/ai-elements/sources";
import { useI18n } from "@/hooks/use-i18n";

import { formatSourceDate, sourceHostname, type RunSource } from "../lib/run-sources";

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

function SourceCard({ source, untitled }: { source: RunSource; untitled: string }) {
  const date = formatSourceDate(source.publishedAt);
  const title = source.title.trim() !== "" ? source.title : source.site.trim() !== "" ? source.site : untitled;
  return (
    <a
      className="group border-border/60 bg-card/40 hover:border-border hover:bg-card flex items-start gap-2.5 rounded-lg border p-2.5 transition-colors"
      href={source.url}
      rel="noreferrer"
      target="_blank"
      title={source.url}
    >
      <SourceFavicon url={source.url} />
      <span className="min-w-0 flex-1">
        <span className="text-foreground group-hover:text-primary line-clamp-1 block text-[0.8125rem] leading-snug font-medium">
          {title}
        </span>
        <span className="text-muted-foreground mt-0.5 flex items-center gap-1.5 font-mono text-[0.625rem]">
          <span className="truncate">{source.site}</span>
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
      <Icon className="text-muted-foreground/50 group-hover:text-primary mt-0.5 size-3 shrink-0" name="external-link" />
    </a>
  );
}

export function DeliverableSources({ sources }: { sources: RunSource[] }) {
  const { t } = useI18n();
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
        {sources.map((source) => (
          <SourceCard key={source.url} source={source} untitled={t("workbench.deliverableViewer.sources.untitled")} />
        ))}
      </SourcesContent>
    </Sources>
  );
}
