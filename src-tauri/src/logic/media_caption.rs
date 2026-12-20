//! Captions lane — whole-clip speech-to-text on-device.
//!
//! A Library audio/video file is decoded to 16 kHz mono f32 PCM by the
//! media-edit FFmpeg seam (`media_codec::decode_audio`) and transcribed by
//! the LiteRT-LM Omni engine (qwen3-asr) through the `liblitert-omni` C shim
//! (`local_llm::omni`). Nothing spawns a process and nothing goes to the
//! cloud: the same on-device stack as the chat lane.
//!
//! Two contracts worth stating:
//!
//! * **Timings are proportional, not measured.** The Omni seam returns plain
//!   text — the engine's sliding windows do not expose per-window timestamps
//!   through the C API — so segments are allocated across the clip's real
//!   duration by chunk character share. The envelope says
//!   `timingsEstimated: true`; the SRT/VTT exports carry the same estimate.
//! * **The runtime predicate is [`supported`], not the Cargo feature**, for
//!   the same reasons as every platform-gated lane: a feature cannot express
//!   "not the web build" (`linux-check` compiles `release-desktop,web`) nor
//!   "desktop only" (`release-android` inherits `release-desktop`).
//!
//! The 915 MB model bundle is fetched on first use from HuggingFace
//! (`litert-community/Qwen3-ASR-0.6B`, ungated) into `~/.kawai/models/` with
//! resume support — the same store and flow as the on-device LLM.

use std::path::{Path, PathBuf};
use std::time::Instant;

use futures_util::Stream;
use kawai_office::store::{self, ArtifactKind};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

/// Returned instead of transcribing when the process cannot run the seam.
pub const UNSUPPORTED_MESSAGE: &str = "captions are not available in this build";

/// Model bundle filename (915 MB INT8, 5 s window, `id` among the languages).
/// The dots in the stem are part of the upstream name.
pub const MODEL_FILENAME: &str = "qwen3_asr_0.6b_5s_i8.litertlm";
/// HuggingFace repo the bundle is fetched from (public, ungated).
pub const MODEL_REPO: &str = "litert-community/Qwen3-ASR-0.6B";
/// The models' input rate. The Omni shim refuses anything else.
pub const SAMPLE_RATE_HZ: u32 = 16000;
/// Audio extensions a caption source may name.
pub const AUDIO_EXTS: &[&str] = &["wav", "m4a", "mp3", "aac", "ogg", "oga", "flac"];
/// Video extensions a caption source may name (its audio track is decoded).
pub const VIDEO_EXTS: &[&str] = &["mp4", "webm", "mov", "m4v"];

/// Whether this process can caption: the feature is linked AND the process is
/// neither the web server nor a mobile build. Desktop-only until Android gets
/// the static FFmpeg + staged litert-omni .so.
pub fn supported() -> bool {
    cfg!(all(
        feature = "captions",
        not(feature = "web"),
        not(target_os = "android"),
        not(target_os = "ios"),
    ))
}

/// Model presence, answered by a file lookup (no engine load). One op serves
/// both UI gates: `supported` (this build can caption at all) and `installed`
/// (the model bundle is on disk).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelStatus {
    pub supported: bool,
    pub installed: bool,
    pub path: Option<String>,
    pub model_filename: &'static str,
    pub model_repo: &'static str,
}

/// RPC: whether this build captions and the ASR bundle is already on disk.
pub fn model_status() -> ModelStatus {
    let installed = kawai_paths::find_model(MODEL_FILENAME);
    ModelStatus {
        supported: supported(),
        installed: installed.is_some(),
        path: installed.map(|path| path.to_string_lossy().into_owned()),
        model_filename: MODEL_FILENAME,
        model_repo: MODEL_REPO,
    }
}

/// A caption request (camelCase on the wire).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CaptionRequest {
    /// Library id of a stored audio or video file.
    pub file_id: String,
    /// BCP-47 language hint (e.g. `"id"`); the default lets the model decide.
    pub language: Option<String>,
    /// Output base name; defaults to the source stem + `-captions`.
    pub name: Option<String>,
    /// Export an SRT document beside the envelope (default true).
    pub srt: Option<bool>,
    /// Also export a WebVTT document (default false).
    pub vtt: Option<bool>,
}

/// One caption segment, seconds from the clip start.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CaptionSegment {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// Everything the tool and the op need for the flat envelope.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptionsEnvelope {
    pub text: String,
    pub segments: Vec<CaptionSegment>,
    pub duration_secs: f64,
    pub language: Option<String>,
    pub srt_file_id: Option<String>,
    pub vtt_file_id: Option<String>,
    pub timings_estimated: bool,
    pub elapsed_ms: u64,
    pub note: Option<String>,
}

/// Stream events for `media_caption`. Terminal variants are `finished` /
/// `error` (invariant: `#[serde(tag = "type")]`).
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type")]
pub enum MediaCaptionEvent {
    Started { file_name: String },
    ModelDownload { received: u64, total: u64 },
    Progress { confirmed: String, unconfirmed: String },
    Finished { captions: CaptionsEnvelope },
    Error { message: String },
}

/// Fast path: the bundle is already in the model store.
pub fn resolve_model_path() -> Result<PathBuf, String> {
    kawai_paths::find_model(MODEL_FILENAME)
        .ok_or_else(|| format!("model not found: install {MODEL_FILENAME} in ~/.kawai/models/"))
}

/// Ensures the ASR bundle is on disk, downloading with resume when missing.
/// `on_progress(received, total)` fires per chunk; the token is polled
/// between chunks so a cancelled stream stops the HTTP body. Public so the
/// headless smoke shares the app's exact fetch path.
pub async fn ensure_model(
    token: &CancellationToken,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<PathBuf, String> {
    if let Some(path) = kawai_paths::find_model(MODEL_FILENAME) {
        return Ok(path);
    }
    let model_dir = kawai_paths::user_models_dir()
        .ok_or_else(|| "HOME not set — cannot download the captions model".to_string())?;
    std::fs::create_dir_all(&model_dir)
        .map_err(|e| format!("create model dir {}: {e}", model_dir.display()))?;
    let target = model_dir.join(MODEL_FILENAME);
    let part = model_dir.join(format!("{MODEL_FILENAME}.part"));
    let url = format!("https://huggingface.co/{MODEL_REPO}/resolve/main/{MODEL_FILENAME}");

    let existing = std::fs::metadata(&part).ok().map(|m| m.len()).unwrap_or(0);
    let client = kawai_http_client::builder()
        .build()
        .map_err(|e| format!("http client: {e}"))?;
    let response = if existing > 0 {
        client
            .get(&url)
            .header("Range", format!("bytes={existing}-"))
            .send()
            .await
            .map_err(|e| format!("captions model request (resume): {e}"))?
    } else {
        client
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("captions model request: {e}"))?
    };
    if !response.status().is_success() && response.status() != reqwest::StatusCode::PARTIAL_CONTENT
    {
        return Err(format!("captions model download answered {}", response.status()));
    }
    let total = response.content_length().unwrap_or(0) + existing;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&part)
        .map_err(|e| format!("open {}: {e}", part.display()))?;
    let mut received = existing;
    use std::io::Write;
    let mut stream = response.bytes_stream();
    use futures_util::StreamExt;
    loop {
        tokio::select! {
            _ = token.cancelled() => {
                return Err("cancelled".to_string());
            }
            chunk = stream.next() => {
                let Some(chunk) = chunk else { break };
                let chunk = chunk.map_err(|e| format!("captions model download: {e}"))?;
                file.write_all(&chunk)
                    .map_err(|e| format!("write {}: {e}", part.display()))?;
                received += chunk.len() as u64;
                on_progress(received, total);
            }
        }
    }
    std::fs::rename(&part, &target)
        .map_err(|e| format!("finalize {}: {e}", target.display()))?;
    Ok(target)
}

/// Accumulates confirmed windows and carries cancellation into the sink.
struct Sink<'a> {
    token: &'a CancellationToken,
    chunks: Vec<String>,
    on_progress: Box<dyn FnMut(&str, &str) + Send + 'a>,
}

impl local_llm::omni::ProgressSink for Sink<'_> {
    fn on_progress(&mut self, progress: local_llm::omni::AsrProgress<'_>) -> bool {
        if !progress.confirmed.is_empty() {
            self.chunks.push(progress.confirmed.trim().to_string());
        }
        (self.on_progress)(&progress.confirmed, &progress.unconfirmed);
        !self.token.is_cancelled()
    }
}

/// One blocking transcription. `pcm` must be 16 kHz mono f32 — the caller
/// decodes and resamples through the media-edit seam.
fn transcribe<'p>(
    model_path: &Path,
    pcm: &[f32],
    language: Option<&str>,
    token: &CancellationToken,
    on_progress: impl FnMut(&str, &str) + Send + 'p,
) -> Result<(String, Vec<String>), String> {
    let mut config = local_llm::omni::OmniAsrConfig::new(
        model_path.to_string_lossy().into_owned(),
    );
    config.language = language.map(str::to_string);
    let mut sink = Sink {
        token,
        chunks: Vec::new(),
        on_progress: Box::new(on_progress),
    };
    match local_llm::omni::run_asr(&config, pcm, &mut sink) {
        Ok(text) => Ok((text, sink.chunks)),
        Err(error) => {
            if token.is_cancelled() {
                return Err("cancelled".to_string());
            }
            Err(format!("omni asr: {error}"))
        }
    }
}

/// Allocates `chunks` proportionally across `duration` by character share —
/// the engine's windows carry no timestamps, so equal speech density per
/// character is the estimate (the envelope flags it).
pub fn segments_from_chunks(chunks: &[String], duration: f64) -> Vec<CaptionSegment> {
    if chunks.is_empty() || duration <= 0.0 {
        return Vec::new();
    }
    let total_chars: f64 = chunks
        .iter()
        .map(|chunk| chunk.chars().count().max(1) as f64)
        .sum();
    let mut segments = Vec::with_capacity(chunks.len());
    let mut start = 0.0;
    for chunk in chunks {
        let chars = chunk.chars().count().max(1) as f64;
        let span = duration * chars / total_chars;
        let end = (start + span).min(duration);
        segments.push(CaptionSegment {
            start,
            end,
            text: chunk.clone(),
        });
        start = end;
    }
    if let Some(last) = segments.last_mut() {
        last.end = duration;
    }
    segments
}

/// SRT timestamp: `HH:MM:SS,mmm`.
fn srt_clock(seconds: f64) -> String {
    vtt_like_clock(seconds, ',')
}

/// WebVTT timestamp: `HH:MM:SS.mmm`.
fn vtt_clock(seconds: f64) -> String {
    vtt_like_clock(seconds, '.')
}

fn vtt_like_clock(seconds: f64, millis_sep: char) -> String {
    let clamped = seconds.max(0.0);
    let total_millis = (clamped * 1000.0).round() as u64;
    let millis = total_millis % 1000;
    let total_seconds = total_millis / 1000;
    let (h, m, s) = (total_seconds / 3600, (total_seconds / 60) % 60, total_seconds % 60);
    format!("{h:02}:{m:02}:{s:02}{millis_sep}{millis:03}")
}

/// Serializes segments as an SRT document.
pub fn build_srt(segments: &[CaptionSegment]) -> String {
    let mut out = String::new();
    for (index, segment) in segments.iter().enumerate() {
        out.push_str(&format!(
            "{}\n{} --> {}\n{}\n\n",
            index + 1,
            srt_clock(segment.start),
            srt_clock(segment.end),
            segment.text
        ));
    }
    out
}

/// Serializes segments as a WebVTT document.
pub fn build_vtt(segments: &[CaptionSegment]) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for (index, segment) in segments.iter().enumerate() {
        out.push_str(&format!(
            "{}\n{} --> {}\n{}\n\n",
            index + 1,
            vtt_clock(segment.start),
            vtt_clock(segment.end),
            segment.text
        ));
    }
    out
}

/// Imports a subtitle document into the Library.
fn import_subtitle(
    user_id: &str,
    name: &str,
    ext: &str,
    body: String,
) -> Result<String, String> {
    let file = store::import_as(
        user_id,
        &format!("{name}.{ext}"),
        body.as_bytes(),
        ArtifactKind::for_ext(ext),
        "media_caption",
        None,
    )?;
    Ok(file.id)
}

fn output_name(request_name: Option<&str>, source_stem: &str) -> String {
    let base = request_name
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("{source_stem}-captions"));
    base.trim_end_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '_')
        .to_string()
}

/// Whole-clip captioning for the agent tool (one call, no streaming): model
/// must already be on disk (the tool's message tells how to get it), audio is
/// decoded, transcribed, and the SRT/VTT land in the Library.
pub async fn caption(user_id: &str, request: CaptionRequest) -> Result<CaptionsEnvelope, String> {
    if !supported() {
        return Err(UNSUPPORTED_MESSAGE.to_string());
    }
    let owner = user_id.to_string();
    tokio::task::spawn_blocking(move || caption_blocking(&owner, request))
        .await
        .map_err(|e| format!("captioning failed: {e}"))?
}

/// The tool path's synchronous body. Cheap cancellation: none — a tool call
/// is one shot; the op path is the cancellable one.
fn caption_blocking(user_id: &str, request: CaptionRequest) -> Result<CaptionsEnvelope, String> {
    let started = Instant::now();
    let token = CancellationToken::new();
    let model_path = resolve_model_path()?;
    let source = store::file_path(user_id, &request.file_id)?;
    let stem = Path::new(&source)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("clip")
        .to_string();
    let pcm = media_codec::decode_audio(&source, SAMPLE_RATE_HZ, 1, &|| false)?;
    let duration = pcm.len() as f64 / SAMPLE_RATE_HZ as f64;
    let (text, chunks) = transcribe(
        &model_path,
        &pcm,
        request.language.as_deref(),
        &token,
        |_, _| {},
    )?;
    finish(user_id, &request, &stem, duration, text, chunks, started)
}

/// The streaming op: model download (with progress) → decode → engine with
/// live partials → Library exports. Exactly one terminal event.
pub fn caption_stream(
    user_id: &str,
    request: CaptionRequest,
    token: CancellationToken,
) -> impl Stream<Item = MediaCaptionEvent> {
    let owner = user_id.to_string();
    async_stream::stream! {
        if !supported() {
            yield MediaCaptionEvent::Error { message: UNSUPPORTED_MESSAGE.to_string() };
            return;
        }
        if request.file_id.is_empty() {
            yield MediaCaptionEvent::Error { message: "media_caption needs a fileId".to_string() };
            return;
        }
        let started = Instant::now();
        // 1. locate the source file
        let source = match store::file_path(&owner, &request.file_id) {
            Ok(path) => path,
            Err(error) => {
                yield MediaCaptionEvent::Error { message: error };
                return;
            }
        };
        let stem = Path::new(&source)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("clip")
            .to_string();
        yield MediaCaptionEvent::Started { file_name: stem.clone() };

        // 2. model bundle — download events ride the same mpsc pattern as the
        // update lane so the UI sees a progress bar on the 915 MB fetch.
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(u64, u64)>();
        let model_path = {
            let fetch_token = token.clone();
            let handle = tokio::task::spawn(async move {
                ensure_model(&fetch_token, |received, total| {
                    let _ = tx.send((received, total));
                })
                .await
            });
            let fetched: Result<PathBuf, String> = loop {
                tokio::select! {
                    _ = token.cancelled() => {
                        handle.abort();
                        yield MediaCaptionEvent::Error { message: "cancelled".to_string() };
                        return;
                    }
                    maybe = rx.recv() => match maybe {
                        Some((received, total)) => {
                            yield MediaCaptionEvent::ModelDownload { received, total };
                        }
                        // All senders dropped: the fetch task has finished.
                        None => break handle
                            .await
                            .map_err(|e| format!("model fetch: {e}"))
                            .and_then(|inner| inner),
                    },
                }
            };
            match fetched {
                Ok(path) => path,
                Err(error) => {
                    yield MediaCaptionEvent::Error { message: error };
                    return;
                }
            }
        };

        // 3. decode + transcribe on the blocking pool; partials stream back.
        let (event_tx, mut event_rx) =
            tokio::sync::mpsc::unbounded_channel::<MediaCaptionEvent>();
        let decode_token = token.clone();
        let decode_source = source.clone();
        let language = request.language.clone();
        let mut task = tokio::task::spawn_blocking(move || {
            let pcm = media_codec::decode_audio(&decode_source, SAMPLE_RATE_HZ, 1, &|| {
                decode_token.is_cancelled()
            })?;
            if decode_token.is_cancelled() {
                return Err("cancelled".to_string());
            }
            let duration = pcm.len() as f64 / SAMPLE_RATE_HZ as f64;
            let (text, chunks) = transcribe(
                &model_path,
                &pcm,
                language.as_deref(),
                &decode_token,
                |confirmed, unconfirmed| {
                    let _ = event_tx.send(MediaCaptionEvent::Progress {
                        confirmed: confirmed.to_string(),
                        unconfirmed: unconfirmed.to_string(),
                    });
                },
            )?;
            Ok((duration, text, chunks))
        });

        let outcome = loop {
            tokio::select! {
                _ = token.cancelled() => {
                    task.abort();
                    yield MediaCaptionEvent::Error { message: "cancelled".to_string() };
                    return;
                }
                maybe = event_rx.recv() => {
                    if let Some(event) = maybe {
                        yield event;
                    }
                }
                result = &mut task => {
                    break result.map_err(|e| format!("captioning failed: {e}")).and_then(|r| r);
                }
            }
        };

        let (duration, text, chunks) = match outcome {
            Ok(parts) => parts,
            Err(error) => {
                yield MediaCaptionEvent::Error { message: error };
                return;
            }
        };
        match finish(&owner, &request, &stem, duration, text, chunks, started) {
            Ok(captions) => yield MediaCaptionEvent::Finished { captions },
            Err(error) => yield MediaCaptionEvent::Error { message: error },
        }
    }
}

/// Builds the envelope and lands the SRT/VTT exports in the Library.
#[allow(clippy::too_many_arguments)]
fn finish(
    user_id: &str,
    request: &CaptionRequest,
    stem: &str,
    duration: f64,
    text: String,
    chunks: Vec<String>,
    started: Instant,
) -> Result<CaptionsEnvelope, String> {
    let segments = segments_from_chunks(&chunks, duration);
    let name = output_name(request.name.as_deref(), stem);
    let mut srt_file_id = None;
    let mut vtt_file_id = None;
    if !segments.is_empty() {
        if request.srt.unwrap_or(true) {
            srt_file_id = Some(import_subtitle(user_id, &name, "srt", build_srt(&segments))?);
        }
        if request.vtt.unwrap_or(false) {
            vtt_file_id = Some(import_subtitle(user_id, &name, "vtt", build_vtt(&segments))?);
        }
    }
    let elapsed_ms = started.elapsed().as_millis() as u64;
    let note = if text.trim().is_empty() {
        Some("Tidak ada ucapan yang terdeteksi di klip ini.".to_string())
    } else {
        Some(format!(
            "Transkrip {duration:.1} detik dalam {} segmen — penanda waktu SRT/VTT diestimasi \
             proporsional (seam Omni mengembalikan teks tanpa cap waktu). Tersimpan di Library: \
             kawai-file://{}",
            segments.len(),
            srt_file_id.clone().unwrap_or_default()
        ))
    };
    Ok(CaptionsEnvelope {
        text,
        segments,
        duration_secs: duration,
        language: request.language.clone(),
        srt_file_id,
        vtt_file_id,
        timings_estimated: true,
        elapsed_ms,
        note,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_span_the_clip_proportionally() {
        let chunks = vec!["aaaa".to_string(), "bb".to_string()];
        let segments = segments_from_chunks(&chunks, 6.0);
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].start, 0.0);
        assert_eq!(segments[0].end, 4.0);
        assert_eq!(segments[1].start, 4.0);
        assert_eq!(segments[1].end, 6.0);
    }

    #[test]
    fn single_chunk_covers_the_whole_clip() {
        let segments = segments_from_chunks(&["halo".to_string()], 3.5);
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].start, 0.0);
        assert_eq!(segments[0].end, 3.5);
    }

    #[test]
    fn empty_chunks_have_no_segments() {
        assert!(segments_from_chunks(&[], 5.0).is_empty());
        assert!(segments_from_chunks(&["x".to_string()], 0.0).is_empty());
    }

    #[test]
    fn srt_and_vtt_clocks_differ_only_in_the_millis_separator() {
        let segments = vec![CaptionSegment {
            start: 1.0,
            end: 3.999,
            text: "halo".into(),
        }];
        let srt = build_srt(&segments);
        assert!(srt.contains("00:00:01,000 --> 00:00:03,999"), "{srt}");
        let vtt = build_vtt(&segments);
        assert!(vtt.starts_with("WEBVTT\n\n"));
        assert!(vtt.contains("00:00:01.000 --> 00:00:03.999"), "{vtt}");
    }

    #[test]
    fn clock_formats_pad_units() {
        assert_eq!(srt_clock(0.0), "00:00:00,000");
        assert_eq!(vtt_clock(3661.5), "01:01:01.500");
    }

    #[test]
    fn output_name_falls_back_to_the_source_stem() {
        assert_eq!(output_name(None, "clip"), "clip-captions");
        assert_eq!(output_name(Some(" utang q1 "), "clip"), "utang q1");
        assert_eq!(output_name(Some(""), "clip"), "clip-captions");
    }
}
