//! NLE compose lane — the timeline editor's backend (feature "media-compose").
//!
//! A project is the JOSS document text produced by the vendored `concat-doc`
//! model (`crates/vendor/concat-doc`); the `media-compose` seam
//! (`crates/engines/media-compose`) is STATELESS and text-in/text-out — every
//! op takes the document and answers new text plus an inspection summary — so
//! the frontend owns the project text and nothing here keeps session state.
//! Preview answers one RGBA frame per call; export streams progress events and
//! renders an MP4 in-process through the concat compositor (wgpu/naga) and
//! `concat-media`'s FFmpeg encoders — no sidecar, no cloud call.
//!
//! Two contracts worth stating:
//!
//! * **The runtime predicate is [`supported`], not the Cargo feature**, for
//!   the same reason as every platform-gated lane: a feature cannot express
//!   "not the web build" (linux-check compiles `release-desktop,web`) and
//!   `release-android` inherits `release-desktop`. The web shape and Android
//!   never carry the wgpu graph, so the predicate answers false there.
//! * **No web route on purpose** (the deliberate two-wrappers break as
//!   `media_edit`): the shipped `kawai-web` shape compiles no `media-compose`,
//!   so a route would be dead code.
//!
//! Cancellation: `cancel_stream` breaks the token; a poller task flips the
//! `AtomicBool` the render loop checks between frames, so a cancelled export
//! stops at the next frame boundary instead of running to the end.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use base64::Engine as _;
use futures_util::Stream;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

// Seam types named in command/web signatures are re-exported so wrappers can
// write `logic::media_compose::<T>`; `Edit`/`RenderResult` stay private.
pub use media_compose::{ApplyOutcome, CreateOptions, CreateOutcome, EffectPackageInfo,
    ProjectInfo, RenderRequest};
use media_compose::{Edit, RenderResult};

/// Returned instead of composing when the process cannot run the lane.
pub const UNSUPPORTED_MESSAGE: &str = "the timeline editor is not available in this build";

/// Whether this process can compose: the feature is linked AND the process is
/// not the web server (and never a mobile shape — `release-android` omits the
/// feature, so the answer is structurally false there).
pub fn supported() -> bool {
    cfg!(all(feature = "media-compose", not(feature = "web")))
}

/// One answer for the UI gates: whether this build composes at all, which
/// export codecs the seam offers, and whether previews fall back to the CPU
/// rasteriser (no usable GPU adapter was found).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposeStatus {
    pub supported: bool,
    pub codecs: Vec<String>,
    pub previews_on_cpu: bool,
}

/// RPC: the lane's gates in one answer.
pub fn status() -> ComposeStatus {
    ComposeStatus {
        supported: supported(),
        codecs: media_compose::codec_names()
            .split(", ")
            .map(str::to_string)
            .collect(),
        previews_on_cpu: media_compose::previews_on_cpu(),
    }
}

/// All built-in `concat-effects` packages with their knobs: visual
/// `effect`/`filter`, `transition` cut-ins and `audio` filters. Static
/// catalogue — no user scope; each edit validates the package's kind.
pub fn effect_catalog() -> Vec<media_compose::EffectPackageInfo> {
    media_compose::effect_catalog()
}

/// Create a fresh one-timeline project. Answers the document TEXT the caller
/// stores (the seam is stateless — this text is the project).
pub fn create(options: &CreateOptions) -> Result<CreateOutcome, String> {
    media_compose::create(options)
}

/// Inspect a project's document text (timelines, lanes, clips, media, end).
pub fn inspect(document: &str) -> Result<ProjectInfo, String> {
    media_compose::inspect(document)
}

/// A batch of edits against a document. Stops at the first refused edit; on
/// error the INPUT text is still the project (a partial result never leaks).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyRequest {
    pub document: String,
    #[serde(default)]
    pub edits: Vec<Edit>,
}

/// Apply edits in order, answering the new document text plus inspection.
pub fn apply(request: ApplyRequest) -> Result<ApplyOutcome, String> {
    media_compose::apply(&request.document, &request.edits)
}

/// Add a Library file as timeline media: the fileId is resolved to its stored
/// path SERVER-SIDE (the browser never sees the filesystem), then the seam's
/// `addMedia` edit probes the file and records its facts in the project.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddMediaRequest {
    pub document: String,
    /// Library id of a stored audio/video/image file.
    pub file_id: String,
}

/// RPC: resolve a Library file into the project's media pool.
pub fn add_media(user_id: &str, request: AddMediaRequest) -> Result<ApplyOutcome, String> {
    if !supported() {
        return Err(UNSUPPORTED_MESSAGE.to_string());
    }
    if request.file_id.is_empty() {
        return Err("media_compose_add_media needs a fileId".to_string());
    }
    let path = kawai_office::store::file_path(user_id, &request.file_id)?;
    let edit = Edit::AddMedia { path };
    media_compose::apply(&request.document, &[edit])
}

/// One preview frame request: a moment on the showing timeline, optionally at
/// an explicit pixel size (defaults to the timeline's frame). The frontend
/// sizes the canvas — a full 1080p frame is 8 MB of RGBA.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewRequest {
    pub document: String,
    /// Seconds on the timeline.
    pub time: f64,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

/// One rendered preview frame: raw RGBA, base64 over the wire.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewFrame {
    pub width: u32,
    pub height: u32,
    pub time: f64,
    /// `width * height * 4` bytes of RGBA.
    pub rgba: String,
}

/// RPC: render one timeline moment to RGBA. Blocking compositor work runs on
/// `spawn_blocking`; the tokio worker never holds it.
pub async fn preview_frame(request: PreviewRequest) -> Result<PreviewFrame, String> {
    if !supported() {
        return Err(UNSUPPORTED_MESSAGE.to_string());
    }
    tokio::task::spawn_blocking(move || {
        let info = media_compose::inspect(&request.document)?;
        let width = request.width.unwrap_or(info.width);
        let height = request.height.unwrap_or(info.height);
        let rgba = media_compose::preview_frame(&request.document, request.time, Some(width), Some(height))?;
        Ok(PreviewFrame {
            width,
            height,
            time: request.time,
            rgba: base64::engine::general_purpose::STANDARD.encode(&rgba),
        })
    })
    .await
    .map_err(|e| format!("preview failed: {e}"))?
}

/// Where an export lands: an absolute path as asked (`~` expanded), else the
/// lane's scratch exports dir under the data root.
fn resolve_output(output: &str) -> Result<PathBuf, String> {
    if output.trim().is_empty() {
        let dir = kawai_paths::data_root().join("compose");
        let name = format!("compose-{}.mp4", std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0));
        return Ok(dir.join(name));
    }
    let expanded = kawai_paths::expand_tilde(std::path::Path::new(output));
    if !expanded.is_absolute() {
        return Err(format!(
            "output path must be absolute ({})", expanded.display()
        ));
    }
    Ok(expanded)
}

/// Stream events for `media_compose_render`. Terminal variants are `finished`
/// / `error` (invariant: `#[serde(tag = "type")]`). `finished` also carries
/// the Library copy of the MP4 (the raw output path stays machine-local).
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ComposeEvent {
    Started { output: String },
    Progress { done: i64, total: i64, stage: String },
    Finished {
        result: RenderResult,
        file_id: Option<String>,
        file_name: Option<String>,
        size_bytes: Option<u64>,
    },
    Error { message: String },
}

/// The Library import for a finished export: the MP4 bytes under the
/// `<stem>.mp4` name. Best-effort — the raw file exists regardless.
fn import_output(user_id: &str, output: &str) -> Result<kawai_office::store::OfficeFile, String> {
    let bytes = std::fs::read(output).map_err(|e| format!("read output: {e}"))?;
    let stem = PathBuf::from(output)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("timeline")
        .to_string();
    let safe: String = stem
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    kawai_office::store::import_as(
        user_id,
        &format!("{safe}.mp4"),
        &bytes,
        kawai_office::ArtifactKind::for_ext("mp4"),
        "compose",
        None,
    )
}

/// The streaming export: render the showing timeline to one MP4, streaming
/// progress (frames done / total, encode stage). The token bridges to the
/// render loop's `AtomicBool` through a poller task, so `cancel_stream` stops
/// the encode at the next frame. Exactly one terminal event.
pub fn render_stream(
    user_id: &str,
    document: String,
    request: RenderRequest,
    token: CancellationToken,
) -> impl Stream<Item = ComposeEvent> {
    let owner = user_id.to_string();
    async_stream::stream! {
        if !supported() {
            yield ComposeEvent::Error { message: UNSUPPORTED_MESSAGE.to_string() };
            return;
        }
        let mut request = request;
        let output = match resolve_output(&request.output) {
            Ok(path) => path,
            Err(message) => {
                yield ComposeEvent::Error { message };
                return;
            }
        };
        if let Some(parent) = output.parent() {
            if let Err(e) = std::fs::create_dir_all(parent) {
                yield ComposeEvent::Error { message: format!("create output dir: {e}") };
                return;
            }
        }
        request.output = output.to_string_lossy().into_owned();
        yield ComposeEvent::Started { output: request.output.clone() };

        // Bridge the cancellation token to the render loop's flag: the loop
        // polls the AtomicBool between frames; this task flips it the moment
        // the token breaks.
        let cancel = Arc::new(AtomicBool::new(false));
        let bridge = {
            let flag = cancel.clone();
            let token = token.clone();
            tokio::spawn(async move {
                token.cancelled().await;
                flag.store(true, Ordering::SeqCst);
            })
        };

        // Progress rides an unbounded channel from the render thread; the
        // stream drains it until the sender drops (render finished).
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(i64, i64, &'static str)>();
        let worker = tokio::task::spawn_blocking(move || {
            let mut on_progress = |done: i64, total: i64, stage: &'static str| {
                let _ = tx.send((done, total, stage));
            };
            media_compose::render(&document, &request, &mut on_progress, &cancel)
        });

        let outcome = loop {
            tokio::select! {
                _ = token.cancelled() => {
                    // The flag is set; let the encode wind down before
                    // reporting, so a cancelled render never detaches a
                    // thread still holding FFmpeg.
                    let _ = worker.await;
                    bridge.abort();
                    yield ComposeEvent::Error { message: "cancelled".to_string() };
                    break None;
                }
                maybe = rx.recv() => match maybe {
                    Some((done, total, stage)) => {
                        yield ComposeEvent::Progress { done, total, stage: stage.to_string() };
                    }
                    // Sender dropped: the render thread is done or dying.
                    None => {
                        bridge.abort();
                        break Some(worker.await);
                    }
                },
            }
        };

        match outcome {
            Some(Ok(Ok(result))) => {
                // The MP4 lands in the Library too (like every media lane's
                // output), so the result plays/shares through the same file
                // surfaces; a failed import costs the fileId, not the file.
                let imported = import_output(&owner, &result.output);
                yield ComposeEvent::Finished {
                    file_id: imported.as_ref().ok().map(|f| f.id.clone()),
                    file_name: imported.as_ref().ok().map(|f| f.original_name.clone()),
                    size_bytes: std::fs::metadata(&result.output).ok().map(|m| m.len()),
                    result,
                };
            }
            Some(Ok(Err(media_compose::RenderError::Cancelled))) => {
                yield ComposeEvent::Error { message: "cancelled".to_string() };
            }
            Some(Ok(Err(media_compose::RenderError::Failed(message)))) => {
                yield ComposeEvent::Error { message };
            }
            Some(Err(join)) => yield ComposeEvent::Error { message: format!("render failed: {join}") },
            None => {}
        }
    }
}
