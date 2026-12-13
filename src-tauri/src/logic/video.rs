//! The video lane — a storyboard manifest becomes ONE MP4 in the office
//! Library.
//!
//! Input is the machine-readable manifest `media_storyboard` stores beside
//! its index document (`storyboard::StoryboardManifest`), so a video costs an
//! ENCODE only — the posed stills and narration clips are never re-rendered;
//! they come from the Library by id.
//!
//! The encoder is the ffmpeg sidecar (`logic::ffmpeg`) — desktop only, behind
//! the same runtime rules as the storyboard lane. A future Android encoder
//! (MediaCodec + MediaMuxer via JNI) slots in behind `ffmpeg::encode`'s call
//! shape; nothing else in this file would change.
//!
//! v1 is the slideshow: one still per shot held for the narration's duration
//! at 24 fps. The seam (`ffmpeg::EncodeSpec` takes arbitrary per-shot inputs)
//! is deliberately frame-ready for a later motion pass (`at`-posed frames per
//! shot); only this module's input builder would grow.

use futures_util::Stream;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::logic::{ffmpeg, storyboard};
use kawai_office::store::{self, ArtifactKind};

pub const DEFAULT_FPS: u32 = 24;

/// One encode request: the storyboard manifest's Library id.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoRequest {
    pub manifest_file_id: String,
    /// Frames per second. Defaults to the manifest's, then [`DEFAULT_FPS`].
    pub fps: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoOutcome {
    pub file_id: String,
    pub file_name: String,
    /// Declared duration: the manifest's shot-second sum — the encode holds
    /// each still for exactly its narration (`-shortest`), so this is the
    /// clip's length without an ffprobe round-trip (the minimal sidecar ships
    /// no ffprobe).
    pub total_seconds: f64,
    pub fps: u32,
    pub width: u32,
    pub height: u32,
    pub size_bytes: u64,
    pub shots: usize,
    pub elapsed_ms: u64,
    pub note: Option<String>,
}

/// `video_render` stream events. Terminal: `rendered` / `error` — the same
/// shape as `manimgx::RenderEvent`, so the panel wires it like the animation
/// lane.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum VideoEvent {
    #[serde(rename_all = "camelCase")]
    Stage { stage: String, message: String },
    #[serde(rename_all = "camelCase")]
    Progress {
        percent: f64,
        frame: u64,
        total_frames: u64,
    },
    #[serde(rename_all = "camelCase")]
    Rendered {
        file_id: String,
        file_name: String,
        total_seconds: f64,
        fps: u32,
        width: u32,
        height: u32,
        size_bytes: u64,
        shots: usize,
        elapsed_ms: u64,
        note: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Error { message: String },
}

/// Serialize one encode per process. Dropping the returned stream aborts the
/// worker — and with it the ffmpeg child (`kill_on_drop`).
pub fn render_stream(user_id: &str, request: VideoRequest) -> impl Stream<Item = VideoEvent> {
    let user_id = user_id.to_string();
    async_stream::stream! {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<VideoEvent>();
        struct AbortOnDrop(tokio::task::JoinHandle<()>);
        impl Drop for AbortOnDrop {
            fn drop(&mut self) {
                self.0.abort();
            }
        }
        let worker = {
            let progress_tx = tx.clone();
            let on_progress = move |frame: u64, total_frames: u64| {
                let percent = if total_frames == 0 {
                    0.0
                } else {
                    (frame as f64 / total_frames as f64).min(1.0)
                };
                let _ = progress_tx.send(VideoEvent::Progress { percent, frame, total_frames });
            };
            let tx = tx.clone();
            tokio::spawn(async move {
                let event = match run_video(&user_id, request, on_progress).await {
                    Ok(outcome) => VideoEvent::Rendered {
                        file_id: outcome.file_id,
                        file_name: outcome.file_name,
                        total_seconds: outcome.total_seconds,
                        fps: outcome.fps,
                        width: outcome.width,
                        height: outcome.height,
                        size_bytes: outcome.size_bytes,
                        shots: outcome.shots,
                        elapsed_ms: outcome.elapsed_ms,
                        note: outcome.note,
                    },
                    Err(message) => VideoEvent::Error { message },
                };
                let _ = tx.send(event);
            })
        };
        drop(tx);
        let mut _abort = AbortOnDrop(worker);
        while let Some(event) = rx.recv().await {
            yield event;
        }
    }
}

/// Video composition requires both an available storyboard lane and an encoder
/// backend. The desktop backend is the FFmpeg sidecar; Android gains this once
/// the MediaCodec implementation is wired behind `ffmpeg::supported()`.
pub fn supported() -> bool {
    storyboard::supported() && ffmpeg::supported()
}

async fn run_video(
    user_id: &str,
    request: VideoRequest,
    on_progress: impl Fn(u64, u64) + Send + Sync + 'static,
) -> Result<VideoOutcome, String> {
    let started = std::time::Instant::now();
    if !supported() {
        return Err(storyboard::UNSUPPORTED_MESSAGE.to_string());
    }
    if !ffmpeg::ready_fast() {
        return Err(
            "Encoder video belum terpasang — jalankan ffmpeg_setup sekali (biner \
             dibangun oleh scripts/ffmpeg/build-minimal.sh)."
                .to_string(),
        );
    }

    // 1. the manifest
    let (manifest_path, _) = store::resolve(user_id, &request.manifest_file_id)?;
    let bytes =
        std::fs::read(&manifest_path).map_err(|e| format!("gagal membaca manifest: {e}"))?;
    let manifest: storyboard::StoryboardManifest = serde_json::from_slice(&bytes)
        .map_err(|e| format!("manifest bukan storyboard yang sah: {e}"))?;
    if manifest.version != storyboard::MANIFEST_VERSION {
        return Err(format!(
            "versi manifest {} tidak didukung (butuh {}) — jalankan ulang media_storyboard",
            manifest.version,
            storyboard::MANIFEST_VERSION
        ));
    }
    if manifest.shots.is_empty() {
        return Err("manifest tidak membawa shot".to_string());
    }
    let (width, height) = {
        let first = &manifest.shots[0];
        let (w, h) = (first.width, first.height);
        if w == 0 || h == 0 || w % 2 != 0 || h % 2 != 0 {
            return Err(format!("resolusi still {w}x{h} tidak sah — encoder butuh dimensi genap"));
        }
        if manifest.shots.iter().any(|s| s.width != w || s.height != h) {
            return Err(
                "resolusi shot tidak seragam — jalankan ulang media_storyboard dengan satu resolusi"
                    .to_string(),
            );
        }
        (w, h)
    };

    // 2. resolve every shot's artifacts to disk paths
    let fps = request.fps.or(manifest.fps).unwrap_or(DEFAULT_FPS).clamp(8, 60);
    let mut inputs = Vec::with_capacity(manifest.shots.len());
    for shot in &manifest.shots {
        let (png, _) = store::resolve(user_id, &shot.image_file_id)?;
        let (wav, _) = store::resolve(user_id, &shot.audio_file_id)?;
        inputs.push(ffmpeg::ShotInput {
            png,
            wav,
            seconds: shot.seconds,
        });
    }
    let total_seconds: f64 = manifest.shots.iter().map(|s| s.seconds).sum();
    let spec = ffmpeg::EncodeSpec {
        shots: inputs,
        fps,
        width,
        height,
    };

    // 3. encode (progress flows through the channel; dropping the stream
    //    aborts this task and the ffmpeg child dies with it)
    let bytes = ffmpeg::encode(&spec, total_seconds, on_progress, &CancellationToken::new()).await?;

    // 4. into the Library
    let name = format!("{}.mp4", storyboard::slug(&manifest.title));
    let file = store::import_as(
        user_id,
        &name,
        &bytes,
        ArtifactKind::Video,
        "storyboard-video",
        None,
    )?;

    let file_id = file.id.clone();
    let file_link = file_id.clone();
    Ok(VideoOutcome {
        file_id,
        file_name: file.original_name,
        total_seconds,
        fps,
        width,
        height,
        size_bytes: bytes.len() as u64,
        shots: manifest.shots.len(),
        elapsed_ms: started.elapsed().as_millis() as u64,
        note: Some(format!(
            "Video {} shot ({total_seconds:.1} detik, {fps} fps) tersimpan di Library — kawai-file://{file_link}",
            manifest.shots.len(),
        )),
    })
}
