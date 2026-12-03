import { Icon } from "@/components/shared/icon";
import { lazy, Suspense, useCallback, useEffect, useState } from "react";
import type { BundledLanguage } from "shiki";
import { MessageResponse } from "@/components/ai-elements/message";
import { renderDataSchema } from "@/components/ai-elements/tool-renderers/data";
import { Button } from "@/components/ui/button";
import { Spinner } from "@/components/ui/spinner";
import { useI18n } from "@/hooks/use-i18n";
import type { TranslationKey, TranslationParams } from "@/lib/i18n";
import { call, errText, tauriOpenFile } from "@/lib/api";
import { downloadDataUrl } from "@/lib/base64";
import { isTabularExt } from "@/lib/extensions";
import { type FileKind, fileExtension, fileKind, shikiLanguage } from "@/lib/file-types";
import { logWarn } from "@/lib/logger";
import { type PreviewFile, useFilePreview } from "@/lib/preview-file";
import { runningInTauri } from "@/platform";
// The deliverable writer's citation links render as chips here too — an
// exported/stored `.md` reads the same as the canvas it came from. No
// `CitationSourcesProvider` here: the preview has no run, so a chip's card
// falls back to the link's own title and host — a document citation still
// carries its file id in the destination, so it opens the document.
import { CITE_COMPONENTS } from "@/features/workbench/components/cite-link";

// code-block.tsx statically imports the shiki plugin — a CDN module. It must
// load dynamically so the entry chunk stays CDN-free (see
// components/shared/lazy-streamdown.tsx); raw text holds the pane while the
// highlighter chunk fetches.
const CodeBlock = lazy(() => import("@/components/ai-elements/code-block").then((m) => ({ default: m.CodeBlock })));

function fallbackReason(t: (key: TranslationKey, params?: TranslationParams) => string, kind: FileKind): string {
  const reasons: Record<string, TranslationKey> = {
    "video-fallback": "preview.videoFallback",
    office: "preview.office",
    "video-native": "preview.videoLoadFailed",
    "audio-native": "preview.audioLoadFailed",
    image: "preview.imageLoadFailed",
    pdf: "preview.pdfLoadFailed",
    unknown: "preview.unavailable",
  };
  return t(reasons[kind] ?? "preview.unavailable");
}

/**
 * Dispatches to a renderer based on the file's kind (by extension). Images,
 * video and PDFs embed the resolved `data:` URL; text and markdown decode the
 * bytes. Anything the browser can't render natively shows a download fallback.
 */
export function FilePreview({ file }: { file: PreviewFile }) {
  // Tabular data files (csv/tsv/parquet/xlsx) preview their schema via the
  // analytics engine instead of raw bytes — parquet/xlsx have no browser
  // renderer and a raw csv dump doesn't show dtypes.
  if (isTabularExt(fileExtension(file.name))) return <DataPreviewPane file={file} />;
  const kind = fileKind(file.name);
  switch (kind) {
    case "image":
      return <ImagePreview file={file} />;
    case "video-native":
      return <VideoPreview file={file} />;
    case "audio-native":
      return <AudioPreview file={file} />;
    case "pdf":
      return <PdfPreview file={file} />;
    case "html":
      return <HtmlPreview file={file} />;
    case "markdown":
      return <TextPreview file={file} render="markdown" />;
    case "text":
      return <TextPreview file={file} render="code" />;
    default:
      return <FallbackPreview file={file} kind={kind} />;
  }
}

function useMediaPreview(file: PreviewFile, fallbackKind: FileKind) {
  const [errored, setErrored] = useState(false);
  const { data, isLoading, error } = useFilePreview(file);
  if (errored || error) return { status: "fallback" as const, fallbackKind, onError: setErrored };
  if (isLoading || !data?.dataUrl) return { status: "loading" as const, fallbackKind, onError: setErrored };
  return { status: "ready" as const, dataUrl: data.dataUrl, fallbackKind, onError: setErrored };
}

/**
 * Shared shell for direct-embed media previews (image/video): resolves the
 * `data:` URL, shows the fallback/loading states, and centers the rendered
 * media element. The media element itself is media-specific and passed via
 * the render callback.
 */
function MediaPreview({
  file,
  fallbackKind,
  children,
}: {
  file: PreviewFile;
  fallbackKind: FileKind;
  children: (preview: { dataUrl: string; onError: () => void }) => React.ReactNode;
}) {
  const preview = useMediaPreview(file, fallbackKind);
  if (preview.status === "fallback") return <FallbackPreview file={file} kind={preview.fallbackKind} />;
  if (preview.status === "loading") return <PreviewLoading />;
  return (
    <div className="flex min-h-0 flex-1 items-center justify-center p-4">
      {children({ dataUrl: preview.dataUrl, onError: () => preview.onError(true) })}
    </div>
  );
}

function ImagePreview({ file }: { file: PreviewFile }) {
  return (
    <MediaPreview file={file} fallbackKind="image">
      {({ dataUrl, onError }) => (
        <img
          src={dataUrl}
          alt={file.name}
          onError={onError}
          className="max-h-full max-w-full rounded-lg object-contain"
        />
      )}
    </MediaPreview>
  );
}

function VideoPreview({ file }: { file: PreviewFile }) {
  return (
    <MediaPreview file={file} fallbackKind="video-native">
      {({ dataUrl, onError }) => (
        <video
          src={dataUrl}
          controls
          aria-label={file.name}
          onError={onError}
          className="max-h-full max-w-full rounded-lg"
        >
          <track kind="captions" />
        </video>
      )}
    </MediaPreview>
  );
}

function AudioPreview({ file }: { file: PreviewFile }) {
  return (
    <MediaPreview file={file} fallbackKind="audio-native">
      {({ dataUrl, onError }) => (
        <audio src={dataUrl} controls aria-label={file.name} onError={onError} className="w-full max-w-xl rounded-lg">
          <track kind="captions" />
        </audio>
      )}
    </MediaPreview>
  );
}

function PdfPreview({ file }: { file: PreviewFile }) {
  // Inside the Tauri shell (desktop AND mobile app builds) the file is
  // handed to the OS viewer — Android/iOS WebView has no PDF renderer, so
  // the iframe embed would show a blank frame there. Outside Tauri (web
  // browsers) the iframe embed renders natively. The branch happens in a
  // wrapper so `useFilePreview` stays unconditional inside whichever child
  // actually renders (rules of hooks).
  if (runningInTauri) return <ExternalFileOpen file={file} />;
  return <PdfEmbedPreview file={file} />;
}

function PdfEmbedPreview({ file }: { file: PreviewFile }) {
  return <IframePreview file={file} sandbox="allow-scripts allow-same-origin allow-downloads" fallbackKind="pdf" />;
}

function IframePreview({
  file,
  sandbox,
  fallbackKind,
}: {
  file: PreviewFile;
  sandbox: string;
  fallbackKind: FileKind;
}) {
  const { data, isLoading, error } = useFilePreview(file);
  if (isLoading) return <PreviewLoading />;
  if (error || !data?.dataUrl) {
    logWarn("file-preview", error);
    return <FallbackPreview file={file} kind={fallbackKind} />;
  }
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <iframe
        src={data.dataUrl}
        title={file.name}
        sandbox={sandbox}
        className="h-full min-h-0 w-full flex-1 rounded-lg border"
      />
    </div>
  );
}

/**
 * Decks and other html files render in a sandboxed iframe over the `data:`
 * URL. Scripts run (the deck runtime needs them) but the document stays in an
 * opaque origin with no access to the app — deck bodies are sanitized
 * server-side before the file is ever stored.
 */
function HtmlPreview({ file }: { file: PreviewFile }) {
  return <IframePreview file={file} sandbox="allow-scripts" fallbackKind="html" />;
}

/**
 * Native open: resolves the file's on-disk path and opens it in the OS
 * default viewer via Tauri's `opener`. Auto-attempts once on mount; a
 * failure (e.g. the opener plugin can't serve app-sandbox paths on
 * Android) leaves a status panel with a re-open / download fallback (the
 * latter still needs the `data:` URL, so we reuse the preview fetch).
 */
function ExternalFileOpen({ file }: { file: PreviewFile }) {
  const { t } = useI18n();
  const [error, setError] = useState<string | null>(null);
  const { data } = useFilePreview(file);

  const open = useCallback(async () => {
    setError(null);
    try {
      await tauriOpenFile(file.id);
    } catch (e) {
      setError(errText(e));
    }
  }, [file.id]);

  useEffect(() => {
    open();
  }, [open]);

  return (
    <div className="text-muted-foreground flex flex-1 flex-col items-center justify-center gap-3 p-8 text-center">
      <div className="bg-muted flex size-12 items-center justify-center rounded-lg">
        <Icon name="external-link" className="size-5" />
      </div>
      <div className="space-y-1">
        <p className="text-foreground text-sm font-medium">
          {error ? t("preview.openFailed") : t("preview.openedInDefaultApp")}
        </p>
        <p className="text-xs">{error ?? t("preview.openedElsewhere", { file: file.name })}</p>
      </div>
      <div className="flex gap-2">
        <Button variant="secondary" size="sm" onClick={open}>
          <Icon name="external-link" className="size-4" /> {t("preview.openAgain")}
        </Button>
        {data?.dataUrl && (
          <Button variant="secondary" size="sm" onClick={() => void downloadDataUrl(data.dataUrl, file.name)}>
            <Icon name="download" className="size-4" /> {t("common.download")}
          </Button>
        )}
      </div>
    </div>
  );
}

function TextPreview({ file, render }: { file: PreviewFile; render: "markdown" | "code" }) {
  const { data, isLoading, error } = useFilePreview(file);

  if (isLoading) return <PreviewLoading />;

  if (error || !data?.text) {
    logWarn("file-preview", error);
    return <FallbackPreview file={file} kind={render === "markdown" ? "markdown" : "text"} />;
  }

  const text = data.text;

  if (render === "markdown") {
    return (
      <div className="streamdown flex-1 overflow-auto p-4">
        <MessageResponse components={CITE_COMPONENTS} mode="static">
          {text}
        </MessageResponse>
      </div>
    );
  }

  return (
    <div className="min-h-0 flex-1 overflow-auto">
      <Suspense fallback={<PreviewLoading />}>
        <CodeBlock
          code={text}
          language={shikiLanguage(file.name) as BundledLanguage}
          showLineNumbers
          className="rounded-none border-0"
        />
      </Suspense>
    </div>
  );
}

function PreviewLoading() {
  const { t } = useI18n();
  return (
    <div className="text-muted-foreground flex flex-1 items-center justify-center gap-2 p-8 text-sm">
      <Spinner className="size-4" /> {t("common.loading")}
    </div>
  );
}

/**
 * Tabular files render their discovered schema (columns, dtypes, samples)
 * via the same renderer as the data_schema tool card. Falls back to the
 * generic download card when the analytics feature is absent or the file
 * can't be discovered.
 */
function DataPreviewPane({ file }: { file: PreviewFile }) {
  const [data, setData] = useState<unknown>(null);
  const [isLoading, setIsLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    setIsLoading(true);
    setData(null);
    setError(null);
    call<unknown>("data_preview", { fileId: file.id })
      .then((d) => {
        if (!cancelled) setData(d);
      })
      .catch((e) => {
        if (!cancelled) setError(errText(e));
      })
      .finally(() => {
        if (!cancelled) setIsLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [file.id]);

  if (isLoading) return <PreviewLoading />;
  const rendered = data != null ? renderDataSchema(data) : null;
  if (rendered == null) {
    if (error) logWarn("data_preview", error);
    return <FallbackPreview file={file} kind="unknown" />;
  }
  return <div className="min-h-0 flex-1 overflow-auto p-4">{rendered}</div>;
}

function FallbackPreview({ file, kind }: { file: PreviewFile; kind: FileKind }) {
  const { t } = useI18n();
  const { data } = useFilePreview(file);
  const href = data?.dataUrl;
  const reason = fallbackReason(t, kind);

  return (
    <div className="text-muted-foreground flex flex-1 flex-col items-center justify-center gap-3 p-8 text-center">
      <div className="bg-muted flex size-12 items-center justify-center rounded-lg">
        <Icon name="file-warning" className="size-5" />
      </div>
      <div className="space-y-1">
        <p className="text-foreground text-sm font-medium">{t("preview.cantPreview")}</p>
        <p className="text-xs">{reason}</p>
      </div>
      {href ? (
        <Button asChild variant="secondary" size="sm">
          <a href={href} target="_blank" rel="noreferrer" download={file.name}>
            <Icon name="download" className="size-4" /> {t("common.download")}
          </a>
        </Button>
      ) : (
        <Button variant="secondary" size="sm" disabled aria-disabled="true">
          <Icon name="download" className="size-4" /> {t("common.download")}
        </Button>
      )}
    </div>
  );
}
