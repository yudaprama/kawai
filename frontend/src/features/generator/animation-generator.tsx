import { useEffect, useRef, useState } from "react";
import { toast } from "sonner";

import { Icon } from "@/components/shared/icon";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import { Label } from "@/components/ui/label";
import { Progress } from "@/components/ui/progress";
import { Select, SelectContent, SelectItem, SelectTrigger } from "@/components/ui/select";
import { Spinner } from "@/components/ui/spinner";
import { Textarea } from "@/components/ui/textarea";
import { AssetShell } from "@/features/assets/components/asset-shell";
import { useI18n } from "@/hooks/use-i18n";
import { call, errText } from "@/lib/api";
import type { TranslationKey } from "@/lib/i18n";
import { emitOpenPreview } from "@/lib/preview-bridge";
import { useFilePreview } from "@/lib/preview-file";
import { streamOperation, type StreamControl } from "@/lib/stream";
import {
  ChoiceChip,
  EmptyResults,
  GeneratorLayout,
  NumberStepper,
  detailLine,
  useResultsPaneTab,
} from "./generator-shell";
import { saveStoredFile } from "./result-actions";

/**
 * The animation lane: ManimGX scenes (Python source) rendered locally to an
 * MP4 plus a storyboard PNG. Desktop only — the pill is gated in
 * `app/modes.ts` and the backend reports `supported: false` everywhere else.
 *
 * The lane has no jobs, no billing and no poll: `manimgx_render` streams the
 * render log and settles on a single `rendered` event carrying the stored
 * file ids. The source stays in the editor on failure; the last successful
 * result stays in the pane until the next render lands.
 */

type ManimgxStatus = {
  supported: boolean;
  ready: boolean;
  version: string | null;
  error: string | null;
};

type SetupEvent =
  | { type: "stage"; stage: string; message: string }
  | { type: "progress"; received: number; total: number }
  | { type: "log"; line: string }
  | { type: "ready"; version: string }
  | { type: "error"; message: string };

type RenderEvent =
  | { type: "stage"; stage: string; message: string }
  | { type: "log"; line: string }
  | {
      type: "rendered";
      fileId: string;
      fileName: string;
      storyboardFileId: string | null;
      report: string;
      durationSeconds: number | null;
      resolution: string | null;
      fps: number | null;
    }
  | { type: "error"; message: string };

type RenderedResult = {
  fileId: string;
  fileName: string;
  storyboardFileId: string | null;
  report: string;
  durationSeconds: number | null;
  resolution: string | null;
  fps: number | null;
};

type Preset =
  | "ultrafast"
  | "superfast"
  | "veryfast"
  | "faster"
  | "fast"
  | "medium"
  | "slow"
  | "slower"
  | "veryslow"
  | "placebo";

const PRESETS: readonly Preset[] = [
  "ultrafast",
  "superfast",
  "veryfast",
  "faster",
  "fast",
  "medium",
  "slow",
  "slower",
  "veryslow",
  "placebo",
];
/** Wire values stay ffmpeg-native (the backend passes them through); only the
 *  display names are user-facing — "placebo" is x264 insider slang. */
const PRESET_LABELS: Record<Preset, string> = {
  ultrafast: "Fastest",
  superfast: "Super fast",
  veryfast: "Very fast",
  faster: "Faster",
  fast: "Fast",
  medium: "Balanced",
  slow: "Slow",
  slower: "Slower",
  veryslow: "Very slow",
  placebo: "Slowest",
};

const RESOLUTIONS = ["854x480", "1280x720", "1920x1080"] as const;
const FRAME_RATES = [15, 30, 60] as const;
/** Keeps a runaway render/verbose backend from growing the DOM without bound. */
const MAX_LOG_LINES = 400;

type Starter = {
  id: "square" | "text" | "multi";
  label: TranslationKey;
  /** Class name to pass when the file defines more than one scene. */
  scene: string | null;
  source: string;
};

const STARTERS: readonly Starter[] = [
  {
    id: "square",
    label: "generator.animation.starterSquare",
    scene: null,
    source: `import manimgx as m


class SquareToCircle(m.Scene):
    def construct(self) -> None:
        square = m.Square(side_length=2)
        circle = m.Circle(radius=1.2, color=m.BLUE)
        self.play(m.Create(square))
        self.wait(0.5)
        self.play(m.FadeOut(square))
        self.play(m.Create(circle))
        self.wait(0.5)
`,
  },
  {
    id: "text",
    label: "generator.animation.starterText",
    scene: null,
    source: `import manimgx as m


class TextAndShape(m.Scene):
    def construct(self) -> None:
        title = m.Text("Made with ManimGX")
        self.play(m.Write(title))
        self.wait(1)
        self.play(m.FadeOut(title))
`,
  },
  {
    id: "multi",
    label: "generator.animation.starterMulti",
    scene: "Steps",
    source: `import manimgx as m


class Hello(m.Scene):
    def construct(self) -> None:
        self.play(m.Write(m.Text("Hello from ManimGX")))
        self.wait(1)


class Steps(m.Scene):
    def construct(self) -> None:
        square = m.Square(side_length=1.5)
        circle = m.Circle(radius=1)
        self.play(m.Create(square))
        self.wait(0.3)
        self.play(m.FadeOut(square))
        self.play(m.Create(circle))
        self.wait(0.5)
`,
  },
];

const mb = (bytes: number): string => `${Math.round(bytes / 1024 / 1024)} MB`;

/** A bounded, auto-scrolling monospace tail. */
function LogPanel({ className, lines, title }: { className?: string; lines: string[]; title: string }) {
  const ref = useRef<HTMLPreElement>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: `lines` is the trigger — new output is what must scroll the tail
  useEffect(() => {
    const el = ref.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [lines]);
  return (
    <div className={className}>
      <p className="text-muted-foreground text-[0.6875rem] font-medium tracking-wide uppercase">{title}</p>
      <pre
        className="bg-muted/60 mt-1 max-h-40 overflow-y-auto rounded-[8px] p-2 font-mono text-[0.6875rem] leading-relaxed whitespace-pre-wrap"
        ref={ref}
      >
        {lines.join("\n")}
      </pre>
    </div>
  );
}

/** One stored render: the MP4 inline, its storyboard as the poster, and the
 *  CLI report verbatim underneath. The video bytes come through the shared
 *  preview cache (`kawai-file://` has no URL the Tauri webview can fetch). */
function ResultCard({ result }: { result: RenderedResult }) {
  const { t } = useI18n();
  const video = useFilePreview({ id: result.fileId, name: result.fileName });
  const poster = useFilePreview(
    result.storyboardFileId
      ? { id: result.storyboardFileId, name: `${result.fileName}-storyboard.png` }
      : { id: "", name: "" },
  );
  const [downloading, setDownloading] = useState(false);
  const [reportOpen, setReportOpen] = useState(false);

  const download = async () => {
    if (downloading) return;
    setDownloading(true);
    try {
      const outcome = await saveStoredFile(result.fileId, result.fileName);
      if (outcome === "saved") toast.success(t("common.savedToDevice"));
      else if (outcome === "failed") toast.error(t("common.downloadFailed"));
    } catch (e) {
      toast.error(errText(e));
    } finally {
      setDownloading(false);
    }
  };

  const meta = detailLine(
    result.durationSeconds != null ? `${result.durationSeconds.toFixed(1)}s` : undefined,
    result.resolution,
    result.fps != null ? `${result.fps} fps` : undefined,
  );

  return (
    <div className="overflow-hidden rounded-[8px] border bg-secondary">
      <div className="relative flex aspect-video w-full items-center justify-center bg-black">
        {video.isLoading ? (
          <Spinner className="size-5 text-white" />
        ) : video.data?.dataUrl ? (
          <video
            className="h-full w-full object-contain"
            controls
            playsInline
            poster={poster.data?.dataUrl}
            preload="metadata"
          >
            <source src={video.data.dataUrl} type={video.data.mime || "video/mp4"} />
            <track kind="captions" />
          </video>
        ) : (
          <span className="text-muted-foreground px-4 text-center text-xs">
            {t("generator.animation.videoUnavailable")}
          </span>
        )}
      </div>
      <div className="flex flex-col gap-2 p-3">
        <div className="min-w-0">
          <p className="truncate text-sm font-medium" title={result.fileName}>
            {result.fileName}
          </p>
          {meta && <p className="text-muted-foreground text-xs">{meta}</p>}
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Button onClick={() => emitOpenPreview(result.fileId, result.fileName)} size="sm" variant="outline">
            <Icon className="size-3.5" name="maximize-2" />
            {t("generator.animation.openPreview")}
          </Button>
          <Button disabled={downloading} onClick={() => void download()} size="sm" variant="outline">
            {downloading ? <Spinner className="size-3.5" /> : <Icon className="size-3.5" name="download" />}
            {t("common.download")}
          </Button>
        </div>
        {result.report && (
          <Collapsible onOpenChange={setReportOpen} open={reportOpen}>
            <CollapsibleTrigger className="group text-muted-foreground hover:text-foreground flex items-center gap-1 text-xs font-medium">
              <Icon className="size-3.5 transition-transform group-data-[state=open]:rotate-180" name="chevron-down" />
              {t("generator.animation.report")}
            </CollapsibleTrigger>
            <CollapsibleContent>
              <pre className="bg-muted/60 mt-2 max-h-64 overflow-auto rounded-[8px] p-2 font-mono text-[0.6875rem] leading-relaxed whitespace-pre-wrap">
                {result.report}
              </pre>
            </CollapsibleContent>
          </Collapsible>
        )}
      </div>
    </div>
  );
}

/** The unsupported / not-installed / failing-to-check surface. */
function StatusCard({
  action,
  body,
  error,
  icon,
  title,
}: {
  action?: { label: string; onClick: () => void };
  body: string;
  error?: string | null;
  icon: string;
  title: string;
}) {
  return (
    <AssetShell>
      <div className="flex min-h-0 flex-1 items-center justify-center">
        <div className="w-full max-w-md rounded-[10px] border bg-card p-5">
          <div className="flex items-center gap-2 text-sm font-medium">
            <Icon className="size-4" name={icon} />
            {title}
          </div>
          <p className="text-muted-foreground mt-2 text-xs leading-relaxed">{body}</p>
          {error && <p className="text-destructive mt-2 text-xs break-words">{error}</p>}
          {action && (
            <Button className="mt-4 w-full" onClick={action.onClick}>
              {action.label}
            </Button>
          )}
        </div>
      </div>
    </AssetShell>
  );
}

export function AnimationGenerator() {
  const { t } = useI18n();

  const [status, setStatus] = useState<ManimgxStatus | null>(null);
  const [statusError, setStatusError] = useState<string | null>(null);
  const [statusAttempt, setStatusAttempt] = useState(0);

  // biome-ignore lint/correctness/useExhaustiveDependencies: statusAttempt is the Retry TRIGGER — bumping it re-runs the fetch
  useEffect(() => {
    let alive = true;
    setStatusError(null);
    call<ManimgxStatus>("manimgx_status").then(
      (next) => {
        if (alive) setStatus(next);
      },
      (e) => {
        if (alive) setStatusError(errText(e));
      },
    );
    return () => {
      alive = false;
    };
  }, [statusAttempt]);

  // Setup state
  const [setupBusy, setSetupBusy] = useState(false);
  const [setupMessage, setSetupMessage] = useState<string | null>(null);
  const [setupProgress, setSetupProgress] = useState<{ received: number; total: number } | null>(null);
  const [setupLog, setSetupLog] = useState<string[]>([]);
  const [setupError, setSetupError] = useState<string | null>(null);
  const setupStream = useRef<StreamControl | null>(null);

  const startSetup = () => {
    if (setupBusy) return;
    setSetupBusy(true);
    setSetupError(null);
    setSetupMessage(null);
    setSetupProgress(null);
    setSetupLog([]);
    setupStream.current = streamOperation<SetupEvent>(
      "manimgx_setup",
      {},
      {
        isTerminal: (e) => e.type === "ready",
        onEvent: (e) => {
          switch (e.type) {
            case "stage":
              setSetupMessage(e.message);
              break;
            case "progress":
              setSetupProgress({ received: e.received, total: e.total });
              break;
            case "log":
              setSetupLog((prev) => [...prev, e.line].slice(-MAX_LOG_LINES));
              break;
            case "ready":
              setSetupBusy(false);
              setSetupMessage(null);
              setStatus((prev) => (prev ? { ...prev, ready: true, version: e.version, error: null } : prev));
              // Confirm against the backend instead of trusting the event alone.
              setStatusAttempt((n) => n + 1);
              break;
          }
        },
        onError: (err) => {
          setSetupBusy(false);
          setSetupError(err.message);
        },
        onDone: () => {
          setSetupBusy(false);
          setSetupError((prev) => prev ?? t("generator.animation.setupIncomplete"));
        },
      },
    );
  };

  // Editor state
  const [starterId, setStarterId] = useState<Starter["id"]>("square");
  const [script, setScript] = useState(STARTERS[0].source);
  const [sceneName, setSceneName] = useState<string | null>(null);
  const [resolution, setResolution] = useState<(typeof RESOLUTIONS)[number]>("1280x720");
  const [fps, setFps] = useState<(typeof FRAME_RATES)[number]>(30);
  const [preset, setPreset] = useState<Preset>("medium");
  const [crf, setCrf] = useState(23);

  // Render state
  const [rendering, setRendering] = useState(false);
  const [renderStage, setRenderStage] = useState<string | null>(null);
  const [renderLog, setRenderLog] = useState<string[]>([]);
  const [renderError, setRenderError] = useState<string | null>(null);
  const [result, setResult] = useState<RenderedResult | null>(null);
  const renderStream = useRef<StreamControl | null>(null);
  const stopRequested = useRef(false);

  useEffect(
    () => () => {
      setupStream.current?.cancel();
      renderStream.current?.cancel();
    },
    [],
  );

  const pane = useResultsPaneTab({ busy: rendering, count: result ? 1 : 0 });

  const applyStarter = (starter: Starter) => {
    setStarterId(starter.id);
    setScript(starter.source);
    setSceneName(starter.scene);
  };

  const startRender = () => {
    if (rendering || !script.trim()) return;
    stopRequested.current = false;
    setRendering(true);
    setRenderError(null);
    setRenderStage(null);
    setRenderLog([]);
    const input = {
      script,
      ...(sceneName ? { scene: sceneName } : {}),
      resolution,
      fps,
      preset,
      crf,
    };
    renderStream.current = streamOperation<RenderEvent>("manimgx_render", input, {
      isTerminal: (e) => e.type === "rendered",
      onEvent: (e) => {
        switch (e.type) {
          case "stage":
            setRenderStage(e.message);
            break;
          case "log":
            setRenderLog((prev) => [...prev, e.line].slice(-MAX_LOG_LINES));
            break;
          case "rendered":
            setRendering(false);
            setRenderStage(null);
            setResult({
              fileId: e.fileId,
              fileName: e.fileName,
              storyboardFileId: e.storyboardFileId,
              report: e.report,
              durationSeconds: e.durationSeconds,
              resolution: e.resolution,
              fps: e.fps,
            });
            break;
        }
      },
      onError: (err) => {
        setRendering(false);
        setRenderStage(null);
        setRenderError(err.message);
      },
      onDone: () => {
        setRendering(false);
        setRenderStage(null);
        if (!stopRequested.current) {
          setRenderError((prev) => prev ?? t("generator.animation.renderIncomplete"));
        }
      },
    });
  };

  const stopRender = () => {
    stopRequested.current = true;
    renderStream.current?.cancel();
    setRendering(false);
    setRenderStage(null);
  };

  if (!status) {
    if (statusError) {
      return (
        <StatusCard
          action={{ label: t("generator.animation.retry"), onClick: () => setStatusAttempt((n) => n + 1) }}
          body={t("generator.animation.checkFailedBody")}
          error={statusError}
          icon="triangle-alert"
          title={t("generator.animation.errorTitle")}
        />
      );
    }
    return (
      <AssetShell>
        <div className="text-muted-foreground flex min-h-0 flex-1 items-center justify-center gap-2 text-sm">
          <Spinner className="size-4" />
          {t("generator.animation.checking")}
        </div>
      </AssetShell>
    );
  }

  if (!status.supported) {
    return (
      <StatusCard
        body={t("generator.animation.unsupportedBody")}
        icon="monitor"
        title={t("generator.animation.unsupportedTitle")}
      />
    );
  }

  if (!status.ready) {
    const pct =
      setupProgress && setupProgress.total > 0
        ? Math.round((setupProgress.received / setupProgress.total) * 100)
        : null;
    return (
      <AssetShell>
        <div className="flex min-h-0 flex-1 items-center justify-center">
          <div className="w-full max-w-md rounded-[10px] border bg-card p-5">
            <div className="flex items-center gap-2 text-sm font-medium">
              <Icon className="size-4" name="clapperboard" />
              {t("generator.animation.setupTitle")}
            </div>
            <p className="text-muted-foreground mt-2 text-xs leading-relaxed">{t("generator.animation.setupBody")}</p>
            {status.error && !setupBusy && <p className="text-destructive mt-2 text-xs break-words">{status.error}</p>}
            {setupMessage && <p className="text-muted-foreground mt-3 text-xs">{setupMessage}</p>}
            {pct != null && setupProgress && (
              <div className="mt-2 flex flex-col gap-1">
                <Progress value={pct} />
                <p className="text-muted-foreground text-right font-mono text-[0.6875rem]">
                  {mb(setupProgress.received)} / {mb(setupProgress.total)} · {pct}%
                </p>
              </div>
            )}
            {setupLog.length > 0 && (
              <LogPanel className="mt-3" lines={setupLog} title={t("generator.animation.setupLog")} />
            )}
            {setupError && <p className="text-destructive mt-2 text-xs break-words">{setupError}</p>}
            <Button className="mt-4 w-full gap-2" disabled={setupBusy} onClick={startSetup}>
              {setupBusy && <Spinner className="size-4" />}
              {setupBusy ? t("generator.animation.setupRunning") : t("generator.animation.setupButton")}
            </Button>
          </div>
        </div>
      </AssetShell>
    );
  }

  const form = (
    <div className="flex flex-col gap-4 p-4">
      <div className="flex flex-col gap-1.5">
        <Label className="text-muted-foreground text-[0.8125rem] font-medium">
          {t("generator.animation.starters")}
        </Label>
        <div className="flex flex-wrap gap-1.5">
          {STARTERS.map((starter) => (
            <ChoiceChip active={starterId === starter.id} key={starter.id} onClick={() => applyStarter(starter)}>
              {t(starter.label)}
            </ChoiceChip>
          ))}
        </div>
      </div>

      <div className="flex flex-col gap-1.5">
        <Label className="text-muted-foreground text-[0.8125rem] font-medium">{t("generator.animation.source")}</Label>
        <Textarea
          className="min-h-[22rem] max-md:min-h-[16rem] font-mono text-xs leading-relaxed"
          onChange={(e) => setScript(e.target.value)}
          spellCheck={false}
          value={script}
        />
        {sceneName && (
          <p className="text-muted-foreground text-[0.6875rem]">
            {t("generator.animation.multiSceneHint", { scene: sceneName })}
          </p>
        )}
      </div>

      <div className="flex flex-col gap-1.5">
        <Label className="text-muted-foreground text-[0.8125rem] font-medium">
          {t("generator.animation.resolution")}
        </Label>
        <div className="flex gap-1.5">
          {RESOLUTIONS.map((r) => (
            <ChoiceChip active={resolution === r} className="flex-1" key={r} onClick={() => setResolution(r)}>
              {r}
            </ChoiceChip>
          ))}
        </div>
      </div>

      <div className="flex flex-col gap-1.5">
        <Label className="text-muted-foreground text-[0.8125rem] font-medium">{t("generator.animation.fps")}</Label>
        <div className="flex gap-1.5">
          {FRAME_RATES.map((f) => (
            <ChoiceChip active={fps === f} className="flex-1" key={f} onClick={() => setFps(f)}>
              {f}
            </ChoiceChip>
          ))}
        </div>
      </div>

      <div className="flex flex-col gap-1.5">
        <Label className="text-muted-foreground text-[0.8125rem] font-medium">{t("generator.animation.preset")}</Label>
        <Select onValueChange={(value) => setPreset(value as Preset)} value={preset}>
          <SelectTrigger className="h-9 w-full rounded-[8px] text-xs max-md:h-11">
            {preset === "medium"
              ? t("generator.animation.presetDefault", { preset: PRESET_LABELS[preset] })
              : PRESET_LABELS[preset]}
          </SelectTrigger>
          <SelectContent className="z-[60] rounded-[8px]" position="popper">
            {PRESETS.map((value) => (
              <SelectItem key={value} value={value}>
                {value === "medium"
                  ? t("generator.animation.presetDefault", { preset: PRESET_LABELS[value] })
                  : PRESET_LABELS[value]}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <p className="text-muted-foreground text-[0.6875rem]">{t("generator.animation.presetHint")}</p>
      </div>

      <div className="flex flex-col gap-1.5">
        <Label className="text-muted-foreground text-[0.8125rem] font-medium" htmlFor="animation-crf">
          {t("generator.animation.crf")}
        </Label>
        <NumberStepper
          decrementLabel={t("generator.animation.crfDecrease")}
          id="animation-crf"
          incrementLabel={t("generator.animation.crfIncrease")}
          max={51}
          min={0}
          onChange={setCrf}
          value={crf}
        />
        <p className="text-muted-foreground text-[0.6875rem]">{t("generator.animation.crfHint")}</p>
      </div>
    </div>
  );

  const footer = (
    <div className="border-t p-3">
      {rendering ? (
        <Button className="w-full gap-2" onClick={stopRender} variant="outline">
          <Icon className="size-3.5" name="square" />
          {t("generator.animation.stop")}
        </Button>
      ) : (
        <Button className="w-full gap-2" disabled={!script.trim()} onClick={startRender}>
          <Icon className="size-3.5" name="clapperboard" />
          {t("generator.animation.render")}
        </Button>
      )}
    </div>
  );

  return (
    <GeneratorLayout
      busy={rendering}
      footer={footer}
      form={form}
      header={
        <div className="flex items-center justify-between gap-2 border-b px-3 py-2">
          <span className="text-sm font-medium">{t("generator.animation.output")}</span>
          {status.version && (
            <span className="text-muted-foreground font-mono text-[0.6875rem]">
              {t("generator.animation.version", { version: status.version })}
            </span>
          )}
        </div>
      }
      onSurfaceChange={pane.surface.set}
      resultCount={result ? 1 : 0}
      surface={pane.surface.active}
    >
      <div className="min-h-0 flex-1 overflow-y-auto overscroll-auto p-3 pb-24 lg:overscroll-contain lg:pb-3">
        {renderError && (
          <div className="border-destructive/40 bg-destructive/10 mb-3 rounded-[8px] border p-3">
            <p className="text-destructive text-sm font-medium">{t("generator.animation.errorTitle")}</p>
            <p className="text-destructive/90 mt-1 text-xs break-words">{renderError}</p>
          </div>
        )}

        {rendering && (
          <div className="mb-3 rounded-[8px] border p-3">
            <div className="flex items-center gap-2 text-sm">
              <Spinner className="size-4" />
              {renderStage ?? t("generator.animation.rendering")}
            </div>
            {renderLog.length > 0 && (
              <LogPanel className="mt-3" lines={renderLog} title={t("generator.animation.renderLog")} />
            )}
          </div>
        )}

        {result ? (
          <ResultCard result={result} />
        ) : (
          !rendering &&
          !renderError && (
            <div className="h-full">
              <EmptyResults
                description={t("generator.animation.emptyHint")}
                title={t("generator.animation.emptyTitle")}
              />
            </div>
          )
        )}
      </div>
    </GeneratorLayout>
  );
}
