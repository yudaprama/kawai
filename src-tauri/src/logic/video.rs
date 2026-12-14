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
//! The default clip is the slideshow: one still per shot held for the
//! narration's duration at 24 fps. A shot that declares `motion` (v2
//! manifests) gets a frame sweep instead: [`crate::logic::motion`] renders
//! `round(seconds × fps)` frames into a SCRATCH directory at encode time — the
//! still stays the shot's poster and Library artifact, the frames are never
//! stored. A sweep that cannot run (no desktop renderer, a shot over the frame
//! cap) keeps the still and lands a line in `issues`; the rate is never
//! silently changed.

use futures_util::Stream;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;
use tokio::sync::mpsc::UnboundedSender;

use crate::logic::{ffmpeg, storyboard};
use kawai_office::store::{self, ArtifactKind};

#[cfg(feature = "jolteon")]
use crate::logic::{jolteon, motion};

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
    /// How many shots encoded as a motion sweep instead of a held still.
    pub motion_shots: usize,
    pub elapsed_ms: u64,
    /// Shots that fell back to their still (a refused or failed sweep) — a
    /// moving shot that could not run is a note, never a failed encode.
    pub issues: Vec<String>,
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
        motion_shots: usize,
        elapsed_ms: u64,
        issues: Vec<String>,
        note: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Error { message: String },
}

/// Serialize one encode per process. Dropping the returned stream aborts the
/// worker — and with it the ffmpeg child (`kill_on_drop`). `token` is the
/// caller's cancellation (the panel's `cancel_stream`): it stops a frame sweep
/// between frames and kills the encoder.
pub fn render_stream(
    user_id: &str,
    request: VideoRequest,
    token: CancellationToken,
) -> impl Stream<Item = VideoEvent> {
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
            let tx = tx.clone();
            tokio::spawn(async move {
                let event = match run_video(&user_id, request, token, &tx).await {
                    Ok(outcome) => VideoEvent::Rendered {
                        file_id: outcome.file_id,
                        file_name: outcome.file_name,
                        total_seconds: outcome.total_seconds,
                        fps: outcome.fps,
                        width: outcome.width,
                        height: outcome.height,
                        size_bytes: outcome.size_bytes,
                        shots: outcome.shots,
                        motion_shots: outcome.motion_shots,
                        elapsed_ms: outcome.elapsed_ms,
                        issues: outcome.issues,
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
/// backend. The desktop backend is the FFmpeg sidecar; Android uses the
/// platform MediaCodec backend behind the same seam.
pub fn supported() -> bool {
    storyboard::supported() && ffmpeg::supported()
}

/// The manifest versions this lane encodes: the stills slideshow (v1) and the
/// motion-capable shape (v2). Anything else is refused with a pointer at the
/// storyboard tool, so a shape change can never be mis-read as a v2 board.
fn ensure_version(version: u32) -> Result<(), String> {
    if (storyboard::MIN_MANIFEST_VERSION..=storyboard::MANIFEST_VERSION).contains(&version) {
        return Ok(());
    }
    let expected = if storyboard::MIN_MANIFEST_VERSION == storyboard::MANIFEST_VERSION {
        storyboard::MANIFEST_VERSION.to_string()
    } else {
        format!(
            "{}–{}",
            storyboard::MIN_MANIFEST_VERSION,
            storyboard::MANIFEST_VERSION
        )
    };
    Err(format!(
        "versi manifest {version} tidak didukung (butuh {expected}) — jalankan ulang media_storyboard"
    ))
}

/// A per-run scratch directory for motion frames. The encoder reads the frames
/// before this drops, and the drop sweeps them: a 3 s shot is 72 PNGs, and none
/// of them belong in the Library. A process killed mid-run leaves one
/// directory under `<data_root>/storyboard-video/`, swept on a later run.
#[cfg(feature = "jolteon")]
struct Scratch {
    dir: std::path::PathBuf,
}

#[cfg(feature = "jolteon")]
impl Scratch {
    fn new() -> Self {
        let root = kawai_paths::data_root().join("storyboard-video");
        sweep_stale(&root);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or_default();
        Self {
            dir: root.join(format!("run-{stamp}")),
        }
    }
}

#[cfg(feature = "jolteon")]
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Remove run directories older than six hours — the same backstop the 3D
/// stills lane keeps for a process killed mid-render.
#[cfg(feature = "jolteon")]
fn sweep_stale(root: &std::path::Path) {
    const STALE: std::time::Duration = std::time::Duration::from_secs(6 * 3600);
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_dir() {
            continue;
        }
        let old = meta
            .modified()
            .ok()
            .and_then(|at| now.duration_since(at).ok())
            .is_some_and(|age| age > STALE);
        if old {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

async fn run_video(
    user_id: &str,
    request: VideoRequest,
    token: CancellationToken,
    tx: &UnboundedSender<VideoEvent>,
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
    ensure_version(manifest.version)?;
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

    // 2. resolve every shot's artifacts to disk paths, rendering a motion
    //    shot's frames into scratch first
    let fps = request.fps.or(manifest.fps).unwrap_or(DEFAULT_FPS).clamp(8, 60);
    let mut inputs = Vec::with_capacity(manifest.shots.len());
    let mut issues: Vec<String> = Vec::new();
    let mut motion_shots = 0_usize;
    #[cfg(feature = "jolteon")]
    let scratch = Scratch::new();
    #[cfg(feature = "jolteon")]
    let mut motion_budget = ffmpeg::max_motion_run_frames();
    for (index, shot) in manifest.shots.iter().enumerate() {
        if token.is_cancelled() {
            return Err("render video dibatalkan".to_string());
        }
        let (png, _) = store::resolve(user_id, &shot.image_file_id)?;
        let (wav, _) = store::resolve(user_id, &shot.audio_file_id)?;
        let mut frames = None;
        if let Some(moving) = &shot.motion {
            let label = format!("shot {}/{}", index + 1, manifest.shots.len());
            #[cfg(feature = "jolteon")]
            {
                let count = ffmpeg::shot_frame_count(shot.seconds, fps);
                let per_shot = ffmpeg::max_motion_shot_frames();
                if !jolteon::supported() {
                    issues.push(format!(
                        "{label}: gerak butuh renderer desktop — still dipakai"
                    ));
                } else if count > per_shot {
                    issues.push(format!(
                        "{label}: gerak butuh {count} frame, melewati batas {per_shot} per shot \
                         — still dipakai"
                    ));
                } else if count > motion_budget {
                    issues.push(format!(
                        "{label}: gerak butuh {count} frame, sisa anggaran run {motion_budget} — \
                         still dipakai"
                    ));
                } else {
                    let _ = tx.send(VideoEvent::Stage {
                        stage: "motion".to_string(),
                        message: format!(
                            "merender {count} frame gerak untuk {label} ({})",
                            storyboard::motion_label(moving)
                        ),
                    });
                    let dir = scratch.dir.join(format!("shot-{:02}", index + 1));
                    match motion::render_frames(
                        motion::FrameRequest {
                            user_id,
                            motion: moving,
                            width,
                            height,
                            frames: count,
                            dir: &dir,
                        },
                        token.clone(),
                    )
                    .await
                    {
                        Ok(paths) => {
                            motion_budget -= count;
                            motion_shots += 1;
                            frames = Some(paths);
                        }
                        Err(e) => {
                            if token.is_cancelled() {
                                return Err("render video dibatalkan".to_string());
                            }
                            issues.push(format!("{label}: gerak gagal ({e}) — still dipakai"));
                        }
                    }
                }
            }
            #[cfg(not(feature = "jolteon"))]
            {
                let _ = moving;
                issues.push(format!(
                    "{label}: gerak butuh renderer desktop — still dipakai"
                ));
            }
        }
        inputs.push(ffmpeg::ShotInput {
            png,
            wav,
            seconds: shot.seconds,
            frames,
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
    let _ = tx.send(VideoEvent::Stage {
        stage: "encode".to_string(),
        message: format!("meng-encode {} shot ke MP4", manifest.shots.len()),
    });
    let progress_tx = tx.clone();
    let on_progress = move |frame: u64, total_frames: u64| {
        let percent = if total_frames == 0 {
            0.0
        } else {
            (frame as f64 / total_frames as f64).min(1.0)
        };
        let _ = progress_tx.send(VideoEvent::Progress {
            percent,
            frame,
            total_frames,
        });
    };
    let bytes = ffmpeg::encode(&spec, total_seconds, on_progress, &token).await?;
    // The frames are no longer needed — sweep them before the store write.
    #[cfg(feature = "jolteon")]
    drop(scratch);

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

    let moving = if motion_shots == 0 {
        String::new()
    } else {
        format!(", {motion_shots} shot bergerak")
    };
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
        motion_shots,
        elapsed_ms: started.elapsed().as_millis() as u64,
        issues,
        note: Some(format!(
            "Video {} shot ({total_seconds:.1} detik, {fps} fps{moving}) tersimpan di Library — kawai-file://{file_link}",
            manifest.shots.len(),
        )),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lane_encodes_every_manifest_the_storyboard_writes() {
        for version in storyboard::MIN_MANIFEST_VERSION..=storyboard::MANIFEST_VERSION {
            assert!(ensure_version(version).is_ok(), "v{version}");
        }
    }

    #[test]
    fn an_unknown_manifest_version_is_refused_with_a_pointer_at_the_tool() {
        let err = ensure_version(storyboard::MANIFEST_VERSION + 1).unwrap_err();
        assert!(err.contains("media_storyboard"), "{err}");
        assert!(err.contains("1–2"), "{err}");
        assert!(ensure_version(0).is_err());
    }
}
