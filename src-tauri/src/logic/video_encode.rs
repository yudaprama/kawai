//! The video-encoder seam — one `encode` call shape for the storyboard/video
//! lane, with one backend per platform:
//!
//! * **Desktop** (feature `media-edit`): in-process through [`media_codec`],
//!   the FFmpeg seam shared with the editing lane — stills held, a moving
//!   shot's frame sequence spread across its narration, narration WAVs mixed
//!   as audio overlays and muxed into one H.264/AAC MP4. Nothing spawns a
//!   child process.
//! * **Android**: the platform MediaCodec + MediaMuxer bridge
//!   (`logic::video_encoder`) over JNI — Android 10+ W^X forbids `exec()` from
//!   writable storage, and no FFmpeg prefix exists there.
//!
//! [`supported`] is the runtime predicate: `media-edit` on a non-web desktop
//! process, or the Android MediaCodec bridge. A feature cannot express
//! "desktop only" (`release-android` inherits `release-desktop`) or "not web"
//! (`linux-check` compiles `release-desktop,web`), so every surface asks this
//! function, never the feature alone.
#![cfg_attr(target_os = "android", allow(dead_code, unused_imports))]

use std::path::PathBuf;
use tokio_util::sync::CancellationToken;

/// Android MediaCodec accepts planar YUV420 (I420) frames; this pure-Rust
/// conversion keeps PNG decode/frame preparation out of JNI and pins the
/// chroma sampling contract on every host. The Android bridge consumes Y,
/// then U, then V planes with 2×2 averaged chroma.
// Only the Android encoder and the tests below call it.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn rgba_to_i420(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
        return Err(format!(
            "I420 needs non-zero even dimensions, got {width}x{height}"
        ));
    }
    let pixels = width as usize * height as usize;
    if rgba.len() != pixels * 4 {
        return Err(format!(
            "RGBA byte length {} does not match {width}x{height}",
            rgba.len()
        ));
    }

    let mut out = vec![0_u8; pixels + pixels / 2];
    let (y_plane, chroma) = out.split_at_mut(pixels);
    let (u_plane, v_plane) = chroma.split_at_mut(pixels / 4);
    let w = width as usize;
    let h = height as usize;
    for row in 0..h {
        for col in 0..w {
            let base = (row * w + col) * 4;
            let (r, g, b) = (
                rgba[base] as i32,
                rgba[base + 1] as i32,
                rgba[base + 2] as i32,
            );
            y_plane[row * w + col] =
                (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16).clamp(0, 255) as u8;
        }
    }
    for row in (0..h).step_by(2) {
        for col in (0..w).step_by(2) {
            let mut u_sum = 0_i32;
            let mut v_sum = 0_i32;
            for dy in 0..2 {
                for dx in 0..2 {
                    let base = ((row + dy) * w + col + dx) * 4;
                    let (r, g, b) = (
                        rgba[base] as i32,
                        rgba[base + 1] as i32,
                        rgba[base + 2] as i32,
                    );
                    u_sum += ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
                    v_sum += ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
                }
            }
            let at = (row / 2) * (w / 2) + col / 2;
            u_plane[at] = (u_sum / 4).clamp(0, 255) as u8;
            v_plane[at] = (v_sum / 4).clamp(0, 255) as u8;
        }
    }
    Ok(out)
}

pub const UNSUPPORTED_MESSAGE: &str =
    "Video hanya tersedia di aplikasi desktop dan Android — perangkat ini tidak bisa menjalankan encoder.";

/// The lane runs where an encoder backend exists: an in-process `media_codec`
/// encode on a non-web desktop process with `media-edit`, or the Android
/// MediaCodec bridge (`logic::video_encoder`).
pub fn supported() -> bool {
    if cfg!(target_os = "android") {
        crate::logic::video_encoder::supported() && !cfg!(feature = "web")
    } else {
        cfg!(all(
            feature = "media-edit",
            not(feature = "web"),
            not(target_os = "android"),
            not(target_os = "ios")
        ))
    }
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

/// The most frames ONE moving shot may render, answered by the active encoder
/// backend. On desktop a frame is one pre-rendered PNG the in-process encode
/// reads from disk, so the cap is a render-time budget (240 = 10 s at 24 fps).
/// The Android MediaCodec bridge hands Kotlin EVERY decoded frame up front (a
/// 720p I420 frame is 1.3 MB, held twice while the JNI arrays copy), so the
/// phone budget is memory, not time — four seconds of 24 fps is about as much
/// as a normal app heap carries.
pub fn max_motion_shot_frames() -> u64 {
    if cfg!(target_os = "android") {
        96
    } else {
        240
    }
}

/// The most frames one moving run may render across every shot. A board past
/// this keeps the remaining shots as stills; the note says so instead of
/// quietly changing the rate.
pub fn max_motion_run_frames() -> u64 {
    if cfg!(target_os = "android") {
        144
    } else {
        720
    }
}

/// Encode the storyboard into one MP4. Reports progress as encoded frames out
/// of the timeline's total and honors `token` — cancellation stops the
/// in-process encode between frames (and the audio mix) or signals the Android
/// bridge to cancel its job. Returns the encoded bytes; the scratch run dir
/// (and the MP4 inside it) is swept on return, so the caller must store what
/// it is handed.
pub async fn encode(
    spec: &EncodeSpec,
    on_progress: impl Fn(u64, u64) + Send + 'static,
    token: &CancellationToken,
) -> Result<Vec<u8>, String> {
    #[cfg(target_os = "android")]
    {
        crate::logic::video_encoder::encode(spec, on_progress, token).await
    }
    #[cfg(all(not(target_os = "android"), feature = "media-edit"))]
    {
        encode_in_process(spec, on_progress, token).await
    }
    #[cfg(all(not(target_os = "android"), not(feature = "media-edit")))]
    {
        let _ = (spec, on_progress, token);
        Err(UNSUPPORTED_MESSAGE.to_string())
    }
}

/// Desktop arm of [`encode`]: the blocking in-process encode runs on
/// `spawn_blocking` so the tokio worker stays free while it renders.
#[cfg(all(not(target_os = "android"), feature = "media-edit"))]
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

/// Desktop encode body: map the shot list onto `media_codec` segments (stills
/// or frame sequences) and audio overlays (one per shot at its timeline
/// position), render into a scratch run dir, then read the bytes back before
/// the dir drops.
#[cfg(all(not(target_os = "android"), feature = "media-edit"))]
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

#[cfg(all(not(target_os = "android"), feature = "media-edit"))]
static ENCODE_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A per-run scratch directory under `<data_root>/video-encode/`. Dropping it
/// sweeps the MP4 and any intermediates; a process killed mid-run leaves one
/// directory swept on a later run after six hours.
#[cfg(all(not(target_os = "android"), feature = "media-edit"))]
struct EncodeDir {
    dir: PathBuf,
}

#[cfg(all(not(target_os = "android"), feature = "media-edit"))]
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

#[cfg(all(not(target_os = "android"), feature = "media-edit"))]
impl Drop for EncodeDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Remove run directories older than six hours — the same backstop the motion
/// scratch and 3D stills lane keep for a process killed mid-render.
#[cfg(all(not(target_os = "android"), feature = "media-edit"))]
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

    #[test]
    fn rgba_to_i420_is_planar_and_averages_chroma() {
        let red = [255, 0, 0, 255];
        let out = rgba_to_i420(&[red, red, red, red].concat(), 2, 2).unwrap();
        assert_eq!(&out[..4], &[82, 82, 82, 82]);
        assert_eq!(&out[4..], &[90, 240]);
    }

    #[test]
    fn rgba_to_i420_refuses_odd_or_wrong_sized_frames() {
        assert!(rgba_to_i420(&[], 1, 2).is_err());
        assert!(rgba_to_i420(&[0; 15], 2, 2).is_err());
    }
}
