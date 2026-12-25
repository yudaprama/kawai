//! The video-encoder seam — one `encode` call shape for the storyboard/video
//! lane, backed on every supported platform by the same in-process
//! [`media_codec`] FFmpeg engine (feature `media-edit`): stills held, a moving
//! shot's frame sequence spread across its narration, narration WAVs mixed as
//! audio overlays and muxed into one H.264/AAC MP4. Desktop links FFmpeg
//! shared libraries; Android links a static arm64 prefix with MediaCodec JNI
//! (`scripts/ffmpeg/build-android.sh`). Nothing spawns a child process.
//!
//! [`supported`] is the runtime predicate: `media-edit` linked and not a web
//! or iOS process. A feature cannot express "not web" (`linux-check` compiles
//! `release-desktop,web`), so every surface asks this function.

use std::path::PathBuf;
use tokio_util::sync::CancellationToken;

pub const UNSUPPORTED_MESSAGE: &str =
    "Video hanya tersedia di aplikasi desktop dan Android — perangkat ini tidak bisa menjalankan encoder.";

/// The lane runs where the in-process FFmpeg encoder is linked.
pub fn supported() -> bool {
    cfg!(all(
        feature = "media-edit",
        not(feature = "web"),
        not(target_os = "ios")
    ))
}

/// One shot's inputs, already resolved to disk paths by the lane.
#[derive(Debug, Clone)]
pub struct ShotInput {
    pub png: PathBuf,
    pub wav: PathBuf,
    /// Screen time of this shot (the narration clip's duration).
    pub seconds: f64,
    /// A motion shot's per-frame PNGs, in order — the shot's narration is
    /// spread across them. `None` (or empty) holds `png` for the whole
    /// `seconds`, the still behaviour.
    pub frames: Option<Vec<PathBuf>>,
}

#[derive(Debug, Clone)]
pub struct EncodeSpec {
    pub shots: Vec<ShotInput>,
    pub fps: u32,
    pub width: u32,
    pub height: u32,
}

/// The frame count a shot occupies at `fps` (at least one frame). The one
/// definition both encoder arms and the motion renderer share: a motion sweep
/// renders exactly this many frames, so the clip's length stays the narration's.
pub fn shot_frame_count(seconds: f64, fps: u32) -> u64 {
    ((seconds.max(0.0) * fps as f64).round() as u64).max(1)
}

/// The most frames ONE moving shot may render. A frame is one pre-rendered PNG
/// the in-process encode reads from disk, so the cap is a render-time budget
/// (240 = 10 s at 24 fps) on both desktop and Android.
pub fn max_motion_shot_frames() -> u64 {
    240
}

/// The most frames one moving run may render across every shot. A board past
/// this keeps the remaining shots as stills; the note says so instead of
/// quietly changing the rate.
pub fn max_motion_run_frames() -> u64 {
    720
}

/// Encode the storyboard into one MP4. Reports progress as encoded frames out
/// of the timeline's total and honors `token` — cancellation stops the
/// in-process encode between frames (and the audio mix). Returns the encoded
/// bytes; the scratch run dir (and the MP4 inside it) is swept on return, so
/// the caller must store what it is handed.
pub async fn encode(
    spec: &EncodeSpec,
    on_progress: impl Fn(u64, u64) + Send + 'static,
    token: &CancellationToken,
) -> Result<Vec<u8>, String> {
    #[cfg(feature = "media-edit")]
    {
        encode_in_process(spec, on_progress, token).await
    }
    #[cfg(not(feature = "media-edit"))]
    {
        let _ = (spec, on_progress, token);
        Err(UNSUPPORTED_MESSAGE.to_string())
    }
}

/// Blocking in-process encode on `spawn_blocking` so the tokio worker stays
/// free while it renders.
#[cfg(feature = "media-edit")]
async fn encode_in_process(
    spec: &EncodeSpec,
    on_progress: impl Fn(u64, u64) + Send + 'static,
    token: &CancellationToken,
) -> Result<Vec<u8>, String> {
    let spec = spec.clone();
    let token = token.clone();
    tokio::task::spawn_blocking(move || encode_blocking(&spec, &on_progress, &token))
        .await
        .map_err(|error| format!("task encode berhenti: {error}"))?
}

/// Encode body: map the shot list onto `media_codec` segments (stills or frame
/// sequences) and audio overlays (one per shot at its timeline position),
/// render into a scratch run dir, then read the bytes back before the dir drops.
#[cfg(feature = "media-edit")]
fn encode_blocking(
    spec: &EncodeSpec,
    on_progress: &impl Fn(u64, u64),
    token: &CancellationToken,
) -> Result<Vec<u8>, String> {
    if spec.shots.is_empty() {
        return Err("tidak ada shot untuk di-encode".to_string());
    }
    let render_spec = media_codec::RenderSpec {
        width: spec.width,
        height: spec.height,
        fps: spec.fps,
    };
    let total_frames: u64 = spec
        .shots
        .iter()
        .map(|shot| media_codec::frames_for(shot.seconds, spec.fps))
        .sum();
    let total_seconds = total_frames as f64 / f64::from(spec.fps);
    let mut segments = Vec::with_capacity(spec.shots.len());
    let mut overlays = Vec::with_capacity(spec.shots.len());
    let mut frames_before = 0_u64;
    for shot in &spec.shots {
        let at = frames_before as f64 / f64::from(spec.fps);
        let remaining = (total_seconds - at).max(0.0);
        match &shot.frames {
            Some(paths) if !paths.is_empty() => segments.push(media_codec::Segment::Frames {
                paths: paths.clone(),
                seconds: shot.seconds,
            }),
            _ => segments.push(media_codec::Segment::Still {
                path: shot.png.clone(),
                seconds: shot.seconds,
            }),
        }
        overlays.push(media_codec::AudioOverlay {
            path: shot.wav.clone(),
            at,
            source_start: 0.0,
            seconds: shot.seconds.min(remaining),
            speed: 1.0,
            preserve_pitch: true,
            volume: 1.0,
            fade_in: 0.0,
            fade_out: 0.0,
        });
        frames_before += media_codec::frames_for(shot.seconds, spec.fps);
    }

    let dir = EncodeDir::new()?;
    let out_path = dir.output();
    let progress = |done: u64, total: u64| on_progress(done, total);
    let cancelled = || token.is_cancelled();
    if let Err(error) = media_codec::render_with(
        &render_spec,
        &segments,
        &overlays,
        &[],
        &out_path,
        &progress,
        &cancelled,
    ) {
        if token.is_cancelled() {
            return Err("render video dibatalkan".to_string());
        }
        return Err(error);
    }
    let bytes =
        std::fs::read(&out_path).map_err(|error| format!("gagal membaca hasil: {error}"))?;
    if bytes.is_empty() {
        return Err("encoder tidak menghasilkan file".to_string());
    }
    Ok(bytes)
}

#[cfg(feature = "media-edit")]
static ENCODE_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A per-run scratch directory under `<data_root>/video-encode/`. Dropping it
/// sweeps the MP4 and any intermediates; a process killed mid-run leaves one
/// directory swept on a later run after six hours.
#[cfg(feature = "media-edit")]
struct EncodeDir {
    dir: PathBuf,
}

#[cfg(feature = "media-edit")]
impl EncodeDir {
    fn new() -> Result<Self, String> {
        let root = kawai_paths::data_root().join("video-encode");
        sweep_stale(&root);
        let millis = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or_default();
        let serial = ENCODE_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = root.join(format!("encode-{millis}-{serial}"));
        std::fs::create_dir_all(&dir)
            .map_err(|error| format!("gagal membuat dir kerja: {error}"))?;
        Ok(Self { dir })
    }

    fn output(&self) -> PathBuf {
        self.dir.join("video.mp4")
    }
}

#[cfg(feature = "media-edit")]
impl Drop for EncodeDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Remove run directories older than six hours — the same backstop the motion
/// scratch and 3D stills lane keep for a process killed mid-render.
#[cfg(feature = "media-edit")]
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

// ── tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shots_frame_count_follows_the_narration_at_the_encode_fps() {
        assert_eq!(shot_frame_count(3.0, 24), 72);
        assert_eq!(shot_frame_count(1.5, 30), 45);
        assert_eq!(shot_frame_count(0.01, 24), 1, "never zero frames");
        assert_eq!(shot_frame_count(-1.0, 24), 1, "never negative");
    }
}
