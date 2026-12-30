import { useEffect, useRef, useState } from "react";
import { toast } from "sonner";

import { Icon } from "@/components/shared/icon";
import { ReportAiDialog } from "@/components/shared/report-ai-dialog";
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
import { cn } from "@/lib/utils";
import {
  ChoiceChip,
  EmptyResults,
  GeneratorLayout,
  NumberStepper,
  SEGMENTED_LIST,
  detailLine,
  segmentClass,
  useResultsPaneTab,
} from "./generator-shell";
import { saveStoredFile } from "./result-actions";

/**
 * The animation lane: a prompt (or a hand-written ManimGX scene) rendered
 * locally to an MP4 plus its storyboard sheets. Desktop only — the pill is
 * gated in `app/modes.ts` and the backend reports `supported: false`
 * everywhere else.
 *
 * Prompt mode is the lane's front door, like every other media lane:
 * `manimgx_generate` streams one run — the model writes the scene, the CLI
 * inspects it, the model repairs the layout problems it reported, and the
 * repaired scene goes through the same render as the Code tab. Code mode
 * (`manimgx_render`) is the advanced surface for scenes the user already has.
 *
 * The lane has no jobs, no billing and no poll: one stream ends in a single
 * `rendered` event carrying the stored file ids. The source stays in the
 * editor on failure; the last successful result stays in the pane.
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
      type: "script";
      script: string;
      scene: string | null;
      attempt: number;
      compiles: boolean;
      layoutOk: boolean;
      layout: string;
      issues: string[];
    }
  | {
      type: "rendered";
      fileId: string;
      fileName: string;
      storyboardFileId: string | null;
      report: string;
      durationSeconds: number | null;
      resolution: string | null;
      fps: number | null;
      issues: string[];
    }
  | { type: "error"; message: string };

/** One write/repair attempt the scene writer produced (the `script` event). */
type WrittenScene = {
  script: string;
  scene: string | null;
  attempt: number;
  compiles: boolean;
  layoutOk: boolean;
  layout: string;
  issues: string[];
};

type RenderedResult = {
  fileId: string;
  fileName: string;
  storyboardFileId: string | null;
  report: string;
  durationSeconds: number | null;
  resolution: string | null;
  fps: number | null;
  issues: string[];
};

/** What the lane opens on: a prompt, not a Python file. */
type LaneMode = "prompt" | "code";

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

/** Starter prompts for the prompt tab — short enough to read as chips, and
 *  also the exact text handed to the scene writer when picked. */
const PROMPT_EXAMPLES: readonly TranslationKey[] = [
  "generator.animation.exampleArea",
  "generator.animation.exampleSquareCircle",
  "generator.animation.exampleSine",
];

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
  const [reportDialogOpen, setReportDialogOpen] = useState(false);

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
          <Button onClick={() => setReportDialogOpen(true)} size="sm" variant="outline">
            <Icon className="size-3.5" name="alert-circle" />
            {t("reportAI.menuItem")}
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
        {result.issues.length > 0 && (
          <div className="rounded-[8px] border border-amber-500/30 bg-amber-500/5 p-2">
            <p className="text-muted-foreground mb-1 text-xs font-medium">{t("generator.animation.layoutIssues")}</p>
            <ul className="space-y-1 font-mono text-[0.6875rem] leading-relaxed break-words">
              {result.issues.map((issue) => (
                <li key={issue}>{issue}</li>
              ))}
            </ul>
          </div>
        )}
      </div>
      <ReportAiDialog excerpt={result.fileName} onOpenChange={setReportDialogOpen} open={reportDialogOpen} />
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

/** The scene the writer produced, shown while the run is still going (or after
 *  it fails): the status of the last write, the CLI's numbered layout problems,
 *  and the code — with a shortcut into the Code tab to fix it by hand. */
function WrittenSceneCard({ onEdit, scene }: { onEdit: () => void; scene: WrittenScene }) {
  const { t } = useI18n();
  const [codeOpen, setCodeOpen] = useState(false);
  const status = !scene.compiles
    ? { tone: "text-destructive", label: t("generator.animation.writtenBroken") }
    : scene.layoutOk
      ? { tone: "text-emerald-600 dark:text-emerald-400", label: t("generator.animation.writtenClean") }
      : {
          tone: "text-amber-600 dark:text-amber-400",
          label: t("generator.animation.writtenIssues", { n: scene.issues.length }),
        };

  return (
    <div className="mb-3 rounded-[8px] border p-3">
      <div className="flex items-start justify-between gap-2">
        <div className="min-w-0">
          <p className="text-sm font-medium">{t("generator.animation.writtenTitle")}</p>
          <p className={cn("mt-0.5 text-xs", status.tone)}>{status.label}</p>
          {scene.scene && (
            <p className="text-muted-foreground mt-0.5 truncate font-mono text-[0.6875rem]">{scene.scene}</p>
          )}
        </div>
        <Button className="shrink-0 gap-1.5" onClick={onEdit} size="sm" variant="outline">
          <Icon className="size-3.5" name="pencil" />
          {t("generator.animation.openInEditor")}
        </Button>
      </div>
      {scene.issues.length > 0 && (
        <div className="mt-2 rounded-[8px] border border-amber-500/30 bg-amber-500/5 p-2">
          <p className="text-muted-foreground mb-1 text-xs font-medium">{t("generator.animation.layoutIssues")}</p>
          <ul className="space-y-1 font-mono text-[0.6875rem] leading-relaxed break-words">
            {scene.issues.map((issue) => (
              <li key={issue}>{issue}</li>
            ))}
          </ul>
        </div>
      )}
      <Collapsible className="mt-2" onOpenChange={setCodeOpen} open={codeOpen}>
        <CollapsibleTrigger className="group text-muted-foreground hover:text-foreground flex items-center gap-1 text-xs font-medium">
          <Icon className="size-3.5 transition-transform group-data-[state=open]:rotate-180" name="chevron-down" />
          {t("generator.animation.writtenCode")}
        </CollapsibleTrigger>
        <CollapsibleContent>
          <pre className="bg-muted/60 mt-2 max-h-64 overflow-auto rounded-[8px] p-2 font-mono text-[0.6875rem] leading-relaxed whitespace-pre-wrap">
            {scene.script}
          </pre>
        </CollapsibleContent>
      </Collapsible>
    </div>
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

  // Lane state
  const [mode, setMode] = useState<LaneMode>("prompt");
  const [prompt, setPrompt] = useState("");
  const [advancedOpen, setAdvancedOpen] = useState(false);

  // Editor state — the Code tab, and the writer's output once a Generate lands.
  const [starterId, setStarterId] = useState<Starter["id"]>("square");
  const [script, setScript] = useState(STARTERS[0].source);
  const [sceneName, setSceneName] = useState<string | null>(null);
  const [resolution, setResolution] = useState<(typeof RESOLUTIONS)[number]>("1280x720");
  const [fps, setFps] = useState<(typeof FRAME_RATES)[number]>(30);
  const [preset, setPreset] = useState<Preset>("medium");
  const [crf, setCrf] = useState(23);

  // Run state — one stream for both surfaces, so there is one Stop and one rail.
  const [busy, setBusy] = useState(false);
  const [runStage, setRunStage] = useState<string | null>(null);
  const [runLog, setRunLog] = useState<string[]>([]);
  const [runError, setRunError] = useState<string | null>(null);
  const [written, setWritten] = useState<WrittenScene | null>(null);
  const [result, setResult] = useState<RenderedResult | null>(null);
  const runStream = useRef<StreamControl | null>(null);
  const stopRequested = useRef(false);

  useEffect(
    () => () => {
      setupStream.current?.cancel();
      runStream.current?.cancel();
    },
    [],
  );

  const pane = useResultsPaneTab({ busy, count: result ? 1 : 0 });

  const applyStarter = (starter: Starter) => {
    setStarterId(starter.id);
    setScript(starter.source);
    setSceneName(starter.scene);
  };

  /** One run of either surface: identical event folding, one Stop. */
  const run = (operation: "manimgx_generate" | "manimgx_render", args: Record<string, unknown>) => {
    stopRequested.current = false;
    setBusy(true);
    setRunError(null);
    setRunStage(null);
    setRunLog([]);
    setWritten(null);
    runStream.current = streamOperation<RenderEvent>(operation, args, {
      isTerminal: (e) => e.type === "rendered",
      onEvent: (e) => {
        switch (e.type) {
          case "stage":
            setRunStage(e.message);
            break;
          case "log":
            setRunLog((prev) => [...prev, e.line].slice(-MAX_LOG_LINES));
            break;
          case "script":
            setWritten({
              script: e.script,
              scene: e.scene,
              attempt: e.attempt,
              compiles: e.compiles,
              layoutOk: e.layoutOk,
              layout: e.layout,
              issues: e.issues ?? [],
            });
            // The written scene IS the Code tab's content from here on: the
            // user can fix what the writer left dirty and re-render it.
            setScript(e.script);
            setSceneName(e.scene);
            break;
          case "rendered":
            setBusy(false);
            setRunStage(null);
            setResult({
              fileId: e.fileId,
              fileName: e.fileName,
              storyboardFileId: e.storyboardFileId,
              report: e.report,
              durationSeconds: e.durationSeconds,
              resolution: e.resolution,
              fps: e.fps,
              issues: e.issues ?? [],
            });
            break;
        }
      },
      onError: (err) => {
        setBusy(false);
        setRunStage(null);
        setRunError(err.message);
      },
      onDone: () => {
        setBusy(false);
        setRunStage(null);
        if (!stopRequested.current) {
          setRunError((prev) => prev ?? t("generator.animation.runIncomplete"));
        }
      },
    });
  };

  const generate = () => {
    if (busy || !prompt.trim()) return;
    run("manimgx_generate", { prompt: prompt.trim(), resolution, fps, preset, crf });
  };

  const renderScene = () => {
    if (busy || !script.trim()) return;
    run("manimgx_render", {
      script,
      ...(sceneName ? { scene: sceneName } : {}),
      resolution,
      fps,
      preset,
      crf,
    });
  };

  const stopRun = () => {
    stopRequested.current = true;
    runStream.current?.cancel();
    setBusy(false);
    setRunStage(null);
  };

  const openInEditor = () => {
    if (written) {
      setScript(written.script);
      setSceneName(written.scene);
    }
    setMode("code");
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
    <div className="flex flex-col gap-4 p-4 max-lg:px-0">
      <div className={SEGMENTED_LIST}>
        {(["prompt", "code"] as const).map((m) => (
          <button
            aria-pressed={mode === m}
            className={segmentClass(mode === m)}
            key={m}
            onClick={() => setMode(m)}
            type="button"
          >
            {m === "prompt" ? t("generator.animation.modePrompt") : t("generator.animation.modeCode")}
          </button>
        ))}
      </div>

      {mode === "prompt" ? (
        <>
          <div className="flex flex-col gap-1.5">
            <Label className="text-muted-foreground text-[0.8125rem] font-medium" htmlFor="animation-prompt">
              {t("generator.animation.promptLabel")}
            </Label>
            <Textarea
              className="min-h-24 rounded-[8px]"
              id="animation-prompt"
              maxLength={6000}
              onChange={(e) => setPrompt(e.target.value)}
              placeholder={t("generator.animation.promptPlaceholder")}
              value={prompt}
            />
            <p className="text-muted-foreground text-[0.6875rem] leading-relaxed">
              {t("generator.animation.promptHint")}
            </p>
          </div>

          <div className="flex flex-col gap-1.5">
            <Label className="text-muted-foreground text-[0.8125rem] font-medium">
              {t("generator.animation.examplePrompts")}
            </Label>
            <div className="flex flex-wrap gap-1.5">
              {PROMPT_EXAMPLES.map((key) => (
                <ChoiceChip active={false} key={key} onClick={() => setPrompt(t(key))}>
                  {t(key)}
                </ChoiceChip>
              ))}
            </div>
          </div>

          <p className="text-muted-foreground/70 text-[0.625rem] leading-relaxed">
            {t("generator.animation.promptCost")}
          </p>
        </>
      ) : (
        <>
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
            <Label className="text-muted-foreground text-[0.8125rem] font-medium">
              {t("generator.animation.source")}
            </Label>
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
        </>
      )}

      {/* Knobs sit under Advanced: the defaults (720p · 30 fps · balanced · 23)
          produce a good file, and nobody opens this to render a first draft. */}
      <Collapsible onOpenChange={setAdvancedOpen} open={advancedOpen}>
        <CollapsibleTrigger className="group text-muted-foreground flex items-center gap-1 text-[0.8125rem] font-medium">
          <Icon className="size-4 transition-transform group-data-[state=open]:rotate-180" name="chevron-down" />{" "}
          {t("generator.advanced")}
        </CollapsibleTrigger>
        <CollapsibleContent className="flex flex-col gap-3 pt-2">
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
            <Label className="text-muted-foreground text-[0.8125rem] font-medium">
              {t("generator.animation.preset")}
            </Label>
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
        </CollapsibleContent>
      </Collapsible>
    </div>
  );

  const footer = (
    <div className="border-t p-3">
      {busy ? (
        <Button className="w-full gap-2" onClick={stopRun} variant="outline">
          <Icon className="size-3.5" name="square" />
          {t("generator.animation.stop")}
        </Button>
      ) : mode === "prompt" ? (
        <Button className="w-full gap-2" disabled={!prompt.trim()} onClick={generate}>
          <Icon className="size-3.5" name="sparkles" />
          {t("generator.animation.generate")}
        </Button>
      ) : (
        <Button className="w-full gap-2" disabled={!script.trim()} onClick={renderScene}>
          <Icon className="size-3.5" name="clapperboard" />
          {t("generator.animation.render")}
        </Button>
      )}
    </div>
  );

  return (
    <GeneratorLayout
      busy={busy}
      footer={footer}
      form={form}
      header={
        <div className="flex items-center justify-between gap-2 border-b px-3 py-2 max-lg:px-0">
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
      <div className="min-h-0 flex-1 overflow-y-auto overscroll-auto p-3 pb-24 max-lg:px-0 lg:overscroll-contain lg:pb-3">
        {runError && (
          <div className="border-destructive/40 bg-destructive/10 mb-3 rounded-[8px] border p-3">
            <p className="text-destructive text-sm font-medium">{t("generator.animation.errorTitle")}</p>
            <p className="text-destructive/90 mt-1 text-xs break-words">{runError}</p>
            {mode === "prompt" && (
              <Button className="mt-2 gap-1.5" onClick={openInEditor} size="sm" variant="outline">
                <Icon className="size-3.5" name="pencil" />
                {t("generator.animation.openInEditor")}
              </Button>
            )}
          </div>
        )}

        {busy && (
          <div className="mb-3 rounded-[8px] border p-3">
            <div className="flex items-center gap-2 text-sm">
              <Spinner className="size-4" />
              {runStage ?? (mode === "prompt" ? t("generator.animation.writing") : t("generator.animation.rendering"))}
            </div>
            {runLog.length > 0 && (
              <LogPanel className="mt-3" lines={runLog} title={t("generator.animation.renderLog")} />
            )}
          </div>
        )}

        {written && <WrittenSceneCard onEdit={openInEditor} scene={written} />}

        {result ? (
          <ResultCard result={result} />
        ) : (
          !busy &&
          !runError &&
          !written && (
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
