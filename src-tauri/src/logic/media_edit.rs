//! Video-editing lane — the engine behind the `media_edit` agent tool and op.
//!
//! Clips from the office Library are composed into ONE H.264 MP4 through the
//! in-process FFmpeg seam (`media-codec`, built on the vendored Concat
//! crates). A clip is either a still image held for a number of seconds or a
//! trimmed stretch of a stored video; zero or more audio overlays (each with
//! its own source trim, in-clip start, speed/pitch, gain and fades) are mixed
//! over the timeline, and zero or more sound layers ([`EditBus`], a filter
//! chain treating the mixed sum over a span) can shape that mix. An
//! `audioOnly` request skips the video encode and lands just the mixed WAV —
//! a soundtrack audition. Nothing here spawns a process: both the edit lane
//! and the desktop storyboard/video lane encode through this same in-process
//! seam.
//!
//! Two contracts worth stating:
//!
//! * **Durations are probed here, never trusted from the caller.** A video's
//!   trim range is clamped into its real duration and a still must say how
//!   long it lasts, so a bad request fails with a message naming the clip
//!   instead of producing a truncated render.
//! * **The runtime predicate is [`supported`], not the Cargo feature.** A
//!   feature cannot express "not the web build" (`linux-check` compiles
//!   `release-desktop,web`) nor "desktop only" (`release-android` inherits
//!   `release-desktop`), so the op, the toolset and the UI control all ask
//!   this one function.

use std::path::PathBuf;
use std::time::Instant;

use kawai_office::store::{self, ArtifactKind};
use media_codec::{AudioBus, AudioOverlay, RenderSpec, Segment};
use serde::{Deserialize, Serialize};

/// Returned instead of editing when the process cannot run the FFmpeg seam.
pub const UNSUPPORTED_MESSAGE: &str = "video editing is not available in this build";

/// Image extensions a still clip may name.
pub const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "svg"];
/// Video extensions a video clip may name.
pub const VIDEO_EXTS: &[&str] = &["mp4", "webm", "mov", "m4v"];
/// Audio extensions an audio overlay may name.
pub const AUDIO_EXTS: &[&str] = &["wav", "m4a", "mp3", "aac", "ogg", "oga", "flac"];

/// Whether this process can edit video: the feature is linked AND the process
/// is neither the web server nor a mobile build. Desktop-only for now; Android
/// needs an FFmpeg prefix first (PLAN-concat-editor.md §8.4).
pub fn supported() -> bool {
    cfg!(all(
        feature = "media-edit",
        not(feature = "web"),
        not(target_os = "android"),
        not(target_os = "ios"),
    ))
}

/// One clip of an edit (camelCase on the wire).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EditClip {
    /// Library id of a stored image (still) or video.
    pub file_id: String,
    /// Timeline length. Required for a still; optional for a video, where it
    /// is clamped to what the trim range still has.
    pub seconds: Option<f64>,
    /// Video only: source second where the clip starts (default 0).
    pub trim_start: Option<f64>,
    /// Video only: source second where the clip ends (default the duration).
    pub trim_end: Option<f64>,
    /// Optional audio overlays mixed over this clip's span; several mix together.
    pub audios: Vec<EditAudio>,
}

/// One audio overlay mixed over a clip's span (camelCase on the wire).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EditAudio {
    /// Library id of a stored audio file (or a video that carries sound).
    pub file_id: String,
    /// Source second where the overlay starts (default 0).
    pub trim_start: Option<f64>,
    /// Source second where the overlay ends (default the source duration).
    pub trim_end: Option<f64>,
    /// Seconds into the clip where the overlay starts (default 0).
    pub at: Option<f64>,
    /// Source seconds consumed per timeline second (default 1).
    pub speed: Option<f64>,
    /// Keep pitch while changing speed (default true; false is the tape effect).
    pub preserve_pitch: Option<bool>,
    /// Linear gain (default 1.0).
    pub volume: Option<f64>,
    /// Fade in over this many seconds from the overlay's start (default 0).
    pub fade_in: Option<f64>,
    /// Fade out over this many seconds into the overlay's end (default 0).
    pub fade_out: Option<f64>,
}

/// One sound layer over the mixed sum (camelCase on the wire): a filter chain
/// that hears only what plays inside its span and, by `strength`, replaces the
/// untreated mix there — the reading a picture layer gets over the tracks
/// beneath it, given to sound. A bus over the sum is not the same chain copied
/// onto every clip under it: a compressor or limiter over the sum is a
/// different sound from one on each part, and a reverb over the sum is one room
/// rather than several.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EditBus {
    /// Timeline second where the span starts (default 0).
    pub start: Option<f64>,
    /// How long the span runs (default the rest of the timeline).
    pub duration: Option<f64>,
    /// The FFmpeg audio filter chain run over the mix; required and non-empty.
    pub chain: Option<String>,
    /// How much of the treated sound replaces the untreated, `0..=1` (default 1).
    pub strength: Option<f64>,
    /// Seconds over which the treatment comes in from the span's start (default 0).
    pub fade_in: Option<f64>,
    /// Seconds over which it goes out into the span's end (default 0).
    pub fade_out: Option<f64>,
}

/// An edit request (camelCase on the wire).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EditRequest {
    /// Clips in timeline order; at least one.
    pub clips: Vec<EditClip>,
    /// Output file name; defaults to `media-edit-<millis>`.
    pub name: Option<String>,
    /// `WIDTHxHEIGHT` (default `1280x720`), both sides even.
    pub resolution: Option<String>,
    /// Output frame rate (default 24).
    pub fps: Option<u32>,
    /// Sound layers treating the mixed sum over their spans; several layer.
    pub buses: Vec<EditBus>,
    /// When true, mix only the audio to a WAV and skip the video encode — a
    /// soundtrack audition (the same overlays and buses, heard alone).
    pub audio_only: Option<bool>,
}

/// Everything the tool needs to build its flat envelope.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditOutcome {
    pub file_id: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub duration_secs: f64,
    pub clips: usize,
    pub audio_clips: usize,
    pub audio_buses: usize,
    pub audio_only: bool,
    pub resolution: String,
    pub elapsed_ms: u64,
    pub note: Option<String>,
}

fn millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// Parses `WIDTHxHEIGHT` (`x`, `X` or `×`), defaulting to 1280x720.
pub fn parse_resolution(text: Option<&str>) -> Result<(u32, u32), String> {
    let Some(text) = text.map(str::trim).filter(|text| !text.is_empty()) else {
        return Ok((media_codec::DEFAULT_WIDTH, media_codec::DEFAULT_HEIGHT));
    };
    let normalized = text.replace('×', "x").replace('X', "x");
    let (width, height) = normalized
        .split_once('x')
        .ok_or_else(|| format!("resolution '{text}' must look like 1280x720"))?;
    let width: u32 = width
        .trim()
        .parse()
        .map_err(|_| format!("resolution '{text}': '{}' is not a number", width.trim()))?;
    let height: u32 = height
        .trim()
        .parse()
        .map_err(|_| format!("resolution '{text}': '{}' is not a number", height.trim()))?;
    Ok((width, height))
}

/// `name` with any extension replaced by `.mp4`, or a timestamped default.
fn output_name(name: Option<&str>) -> String {
    match name.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => {
            let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
            let stem = if stem.is_empty() { "media-edit" } else { stem };
            format!("{stem}.mp4")
        }
        None => format!("media-edit-{}.mp4", millis()),
    }
}

/// The rendered MP4's name with its extension swapped for `.wav` — the
/// audition's output.
fn preview_name(name: &str) -> String {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let stem = if stem.is_empty() { "media-edit" } else { stem };
    format!("{stem}.wav")
}

/// A per-run scratch directory. Its drop sweeps the render's intermediates;
/// a process killed mid-run leaves one directory that a later run removes.
struct Scratch {
    dir: PathBuf,
}

impl Scratch {
    fn new() -> Self {
        let root = kawai_paths::data_root().join("media-edit");
        sweep_stale(&root);
        Self {
            dir: root.join(format!("run-{}", millis())),
        }
    }

    fn prepare(&self, file_name: &str) -> Result<PathBuf, String> {
        std::fs::create_dir_all(&self.dir)
            .map_err(|e| format!("create scratch {}: {e}", self.dir.display()))?;
        Ok(self.dir.join(file_name))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Remove run directories older than six hours (a killed process never dropped
/// its own).
fn sweep_stale(root: &std::path::Path) {
    const STALE: std::time::Duration = std::time::Duration::from_secs(6 * 3600);
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        let stale = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age > STALE);
        if stale {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

fn ext_in(ext: &str, list: &[&str]) -> bool {
    list.contains(&ext)
}

/// One clip resolved into what the renderer needs.
struct PlannedClip {
    segment: Segment,
    seconds: f64,
    audios: Vec<AudioOverlay>,
}

fn plan_clip(user_id: &str, index: usize, clip: &EditClip, at: f64) -> Result<PlannedClip, String> {
    let file_id = clip.file_id.trim();
    if file_id.is_empty() {
        return Err(format!("clip {index}: fileId is required"));
    }
    let (path, file) =
        store::resolve(user_id, file_id).map_err(|e| format!("clip {index}: {e}"))?;
    let ext = file.ext.to_lowercase();

    let (segment, seconds) = if ext_in(&ext, IMAGE_EXTS) {
        if clip.trim_start.is_some() || clip.trim_end.is_some() {
            return Err(format!(
                "clip {index}: '{}' is a still image — trimStart/trimEnd apply to video only; \
                 use seconds",
                file.original_name
            ));
        }
        let seconds = clip.seconds.ok_or_else(|| {
            format!(
                "clip {index}: '{}' is a still image and needs `seconds` (how long it stays)",
                file.original_name
            )
        })?;
        (
            Segment::Still {
                path: path.clone(),
                seconds,
            },
            seconds,
        )
    } else if ext_in(&ext, VIDEO_EXTS) {
        let summary = media_codec::probe(&path)
            .map_err(|e| format!("clip {index} ('{}'): {e}", file.original_name))?;
        if !summary.has_video {
            return Err(format!(
                "clip {index}: '{}' has no video stream",
                file.original_name
            ));
        }
        if summary.duration_secs <= 0.0 {
            return Err(format!(
                "clip {index}: '{}' reports no duration",
                file.original_name
            ));
        }
        let duration = summary.duration_secs;
        let trim_start = clip.trim_start.unwrap_or(0.0).clamp(0.0, duration);
        let trim_end = clip
            .trim_end
            .map(|end| end.clamp(0.0, duration))
            .unwrap_or(duration);
        if !(trim_end > trim_start) {
            return Err(format!(
                "clip {index}: trim range {trim_start:.3}s..{trim_end:.3}s is empty \
                 (source is {duration:.3}s)"
            ));
        }
        let available = trim_end - trim_start;
        let seconds = clip.seconds.map_or(available, |s| s.min(available));
        if !(seconds > 0.0) {
            return Err(format!("clip {index}: seconds must be positive"));
        }
        (
            Segment::Video {
                path: path.clone(),
                trim_start,
                seconds,
            },
            seconds,
        )
    } else {
        return Err(format!(
            "clip {index}: '{}' (.{ext}) is not a clip source — use an image ({}) or video ({})",
            file.original_name,
            IMAGE_EXTS.join(", "),
            VIDEO_EXTS.join(", ")
        ));
    };

    let mut audios = Vec::with_capacity(clip.audios.len());
    for (audio_index, audio) in clip.audios.iter().enumerate() {
        audios.push(plan_audio(user_id, index, audio_index, audio, seconds, at)?);
    }
    Ok(PlannedClip {
        segment,
        seconds,
        audios,
    })
}

fn plan_audio(
    user_id: &str,
    index: usize,
    audio_index: usize,
    audio: &EditAudio,
    clip_seconds: f64,
    clip_at: f64,
) -> Result<AudioOverlay, String> {
    let label = format!("clip {index} audio {audio_index}");
    let audio_id = audio.file_id.trim();
    if audio_id.is_empty() {
        return Err(format!("{label}: fileId is required"));
    }
    let (path, file) = store::resolve(user_id, audio_id).map_err(|e| format!("{label}: {e}"))?;
    let ext = file.ext.to_lowercase();
    if !ext_in(&ext, AUDIO_EXTS) && !ext_in(&ext, VIDEO_EXTS) {
        return Err(format!(
            "{label}: '{}' (.{ext}) is not audio ({})",
            file.original_name,
            AUDIO_EXTS.join(", ")
        ));
    }
    let summary = media_codec::probe(&path)
        .map_err(|e| format!("{label} ('{}'): {e}", file.original_name))?;
    if !summary.has_audio {
        return Err(format!(
            "{label}: '{}' has no audio stream",
            file.original_name
        ));
    }
    if summary.duration_secs <= 0.0 {
        return Err(format!(
            "{label}: '{}' reports no duration",
            file.original_name
        ));
    }
    let source_start = audio
        .trim_start
        .unwrap_or(0.0)
        .clamp(0.0, summary.duration_secs);
    let source_end = audio
        .trim_end
        .map(|end| end.clamp(0.0, summary.duration_secs))
        .unwrap_or(summary.duration_secs);
    if !(source_end > source_start) {
        return Err(format!(
            "{label}: trim range {source_start:.3}s..{source_end:.3}s is empty (source is {:.3}s)",
            summary.duration_secs
        ));
    }
    let offset = audio.at.unwrap_or(0.0);
    if !offset.is_finite() || offset < 0.0 {
        return Err(format!("{label}: at must be >= 0 (got {offset})"));
    }
    if offset >= clip_seconds {
        return Err(format!(
            "{label}: at {offset:.3}s is not inside the clip's {clip_seconds:.3}s"
        ));
    }
    let speed = audio.speed.unwrap_or(1.0);
    if !speed.is_finite() || !media_codec::AUDIO_SPEED_RANGE.contains(&speed) {
        return Err(format!(
            "{label}: speed must be between {} and {} (got {speed})",
            media_codec::AUDIO_SPEED_RANGE.start(),
            media_codec::AUDIO_SPEED_RANGE.end()
        ));
    }
    let volume = audio.volume.unwrap_or(1.0);
    if !volume.is_finite() || volume < 0.0 {
        return Err(format!("{label}: volume must be >= 0 (got {volume})"));
    }
    let seconds = ((source_end - source_start) / speed).min(clip_seconds - offset);
    let fade_in = audio.fade_in.unwrap_or(0.0);
    let fade_out = audio.fade_out.unwrap_or(0.0);
    for (name, value) in [("fadeIn", fade_in), ("fadeOut", fade_out)] {
        if !value.is_finite() || value < 0.0 {
            return Err(format!("{label}: {name} must be >= 0 (got {value})"));
        }
        if value > seconds {
            return Err(format!(
                "{label}: {name} {value:.3}s exceeds the overlay's {seconds:.3}s"
            ));
        }
    }
    Ok(AudioOverlay {
        path,
        at: clip_at + offset,
        source_start,
        seconds,
        speed,
        preserve_pitch: audio.preserve_pitch.unwrap_or(true),
        volume,
        fade_in,
        fade_out,
    })
}

/// Resolves the requested sound layers against the timeline: each needs a
/// non-empty chain, a span inside the timeline (clamped like an overlay, never
/// silently dropped), a strength in `0..=1` and non-negative fades. The chain
/// is validated by the seam (`media_codec::AudioBus`), so a filter that would
/// escape its slot is refused there with the bus index.
fn plan_buses(buses: &[EditBus], duration_secs: f64) -> Result<Vec<AudioBus>, String> {
    let mut planned = Vec::with_capacity(buses.len());
    for (index, bus) in buses.iter().enumerate() {
        let chain = bus.chain.as_deref().map(str::trim).unwrap_or("");
        if chain.is_empty() {
            return Err(format!(
                "bus {index}: chain is required (an FFmpeg audio filter chain, e.g. acompressor)"
            ));
        }
        let start = bus.start.unwrap_or(0.0);
        if !start.is_finite() || start < 0.0 {
            return Err(format!("bus {index}: start must be >= 0 (got {start})"));
        }
        if start >= duration_secs {
            return Err(format!(
                "bus {index}: start {start:.3}s is not inside the {duration_secs:.3}s timeline"
            ));
        }
        let left = duration_secs - start;
        let duration = bus.duration.unwrap_or(left);
        if !duration.is_finite() || duration <= 0.0 {
            return Err(format!(
                "bus {index}: duration must be a positive number (got {duration})"
            ));
        }
        let duration = duration.min(left);
        let strength = bus.strength.unwrap_or(1.0);
        if !strength.is_finite() || !(0.0..=1.0).contains(&strength) {
            return Err(format!(
                "bus {index}: strength must be between 0 and 1 (got {strength})"
            ));
        }
        let mut fade_in = bus.fade_in.unwrap_or(0.0);
        let mut fade_out = bus.fade_out.unwrap_or(0.0);
        for (name, value) in [("fadeIn", fade_in), ("fadeOut", fade_out)] {
            if !value.is_finite() || value < 0.0 {
                return Err(format!("bus {index}: {name} must be >= 0 (got {value})"));
            }
        }
        fade_in = fade_in.min(duration);
        fade_out = fade_out.min(duration);
        planned.push(AudioBus {
            start,
            duration,
            filter_chain: chain.to_string(),
            strength,
            fade_in,
            fade_out,
        });
    }
    Ok(planned)
}

/// Edits the requested clips into one MP4 in the Library.
pub async fn edit(user_id: &str, request: EditRequest) -> Result<EditOutcome, String> {
    if !supported() {
        return Err(UNSUPPORTED_MESSAGE.to_string());
    }
    if request.clips.is_empty() {
        return Err("media_edit needs at least one clip".to_string());
    }
    let (width, height) = parse_resolution(request.resolution.as_deref())?;
    let fps = request.fps.unwrap_or(media_codec::DEFAULT_FPS);
    let spec = RenderSpec { width, height, fps };
    spec.validate()?;
    let name = output_name(request.name.as_deref());
    let owner = user_id.to_string();
    tokio::task::spawn_blocking(move || run(&owner, &request, spec, name))
        .await
        .map_err(|e| format!("video editing failed: {e}"))?
}

fn run(
    user_id: &str,
    request: &EditRequest,
    spec: RenderSpec,
    name: String,
) -> Result<EditOutcome, String> {
    let started = Instant::now();

    // 1. plan every clip (probing durations) before anything renders
    let mut planned = Vec::with_capacity(request.clips.len());
    let mut frames = 0u64;
    for (index, clip) in request.clips.iter().enumerate() {
        let at = frames as f64 / f64::from(spec.fps);
        let entry = plan_clip(user_id, index, clip, at)?;
        frames += media_codec::frames_for(entry.seconds, spec.fps);
        planned.push(entry);
    }
    let segments: Vec<Segment> = planned.iter().map(|entry| entry.segment.clone()).collect();
    let duration_secs = frames as f64 / f64::from(spec.fps);
    // An overlay never runs past the timeline: its clip span was rounded to
    // whole frames, so clamp to what is left and drop a spent one.
    let mut overlays: Vec<AudioOverlay> = planned
        .iter()
        .flat_map(|entry| entry.audios.iter().cloned())
        .collect();
    for overlay in &mut overlays {
        let left = (duration_secs - overlay.at).max(0.0);
        overlay.seconds = overlay.seconds.min(left);
        overlay.fade_in = overlay.fade_in.min(overlay.seconds);
        overlay.fade_out = overlay.fade_out.min(overlay.seconds);
    }
    overlays.retain(|overlay| overlay.seconds > 0.0);

    // Sound layers treat the mixed sum over their spans, clamped into the
    // same timeline the overlays were.
    let buses = plan_buses(&request.buses, duration_secs)?;

    let audio_only = request.audio_only.unwrap_or(false);
    if audio_only && overlays.is_empty() {
        return Err("audioOnly needs at least one audio overlay to mix".to_string());
    }

    // 2. render (or mix) into a scratch dir, then land the bytes in the Library
    let scratch = Scratch::new();

    if audio_only {
        let preview = scratch.prepare("preview.wav")?;
        media_codec::mix_audio(&overlays, &buses, duration_secs, &preview, &|| false)?;
        let bytes =
            std::fs::read(&preview).map_err(|e| format!("read mix {}: {e}", preview.display()))?;
        drop(scratch);
        let size_bytes = bytes.len() as u64;
        let file = store::import_as(
            user_id,
            &preview_name(&name),
            &bytes,
            ArtifactKind::for_ext("wav"),
            "media_edit",
            None,
        )?;
        let file_link = file.id.clone();
        let audio_clips = overlays.len();
        return Ok(EditOutcome {
            file_id: file.id,
            file_name: file.original_name,
            size_bytes,
            width: 0,
            height: 0,
            fps: spec.fps,
            duration_secs,
            clips: planned.len(),
            audio_clips,
            audio_buses: buses.len(),
            audio_only: true,
            resolution: format!("{}x{}", spec.width, spec.height),
            elapsed_ms: started.elapsed().as_millis() as u64,
            note: Some(format!(
                "Pratinjau audio {duration_secs:.1} detik ({audio_clips} klip audio, {} bus) \
                 tersimpan di Library — kawai-file://{file_link}",
                buses.len()
            )),
        });
    }

    let rendered = scratch.prepare("output.mp4")?;
    media_codec::render(&spec, &segments, &overlays, &buses, &rendered)?;
    let bytes =
        std::fs::read(&rendered).map_err(|e| format!("read render {}: {e}", rendered.display()))?;
    drop(scratch);

    let size_bytes = bytes.len() as u64;
    let file = store::import_as(
        user_id,
        &name,
        &bytes,
        ArtifactKind::for_ext("mp4"),
        "media_edit",
        None,
    )?;

    let audio_clips = overlays.len();
    let audio_buses = buses.len();
    let clips = segments.len();
    let resolution = format!("{}x{}", spec.width, spec.height);
    let file_link = file.id.clone();
    Ok(EditOutcome {
        file_id: file.id,
        file_name: file.original_name,
        size_bytes,
        width: spec.width,
        height: spec.height,
        fps: spec.fps,
        duration_secs,
        clips,
        audio_clips,
        audio_buses,
        audio_only: false,
        resolution,
        elapsed_ms: started.elapsed().as_millis() as u64,
        note: Some(format!(
            "Video {clips} klip ({duration_secs:.1} detik, {} fps) tersimpan di Library — kawai-file://{file_link}",
            spec.fps
        )),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolution_parsing_accepts_x_and_defaults() {
        assert_eq!(parse_resolution(None).unwrap(), (1280, 720));
        assert_eq!(parse_resolution(Some("")).unwrap(), (1280, 720));
        assert_eq!(parse_resolution(Some("1920x1080")).unwrap(), (1920, 1080));
        assert_eq!(parse_resolution(Some(" 640×360 ")).unwrap(), (640, 360));
        assert_eq!(parse_resolution(Some("640X360")).unwrap(), (640, 360));
        assert!(parse_resolution(Some("1920")).is_err());
        assert!(parse_resolution(Some("axb")).is_err());
        assert!(parse_resolution(Some("1920x")).is_err());
    }

    #[test]
    fn output_names_are_always_mp4() {
        assert_eq!(output_name(Some("cut")), "cut.mp4");
        assert_eq!(output_name(Some("cut.mov")), "cut.mp4");
        assert!(output_name(Some("  ")).ends_with(".mp4"));
        assert!(output_name(None).starts_with("media-edit-"));
        assert!(output_name(None).ends_with(".mp4"));
    }

    #[test]
    fn request_deserializes_camel_case() {
        let request: EditRequest = serde_json::from_str(
            r#"{"clips":[{"fileId":"a","trimStart":1.5,"audios":[
                    {"fileId":"b","trimEnd":3,"at":0.5,"speed":2.0,
                     "preservePitch":false,"volume":0.5,"fadeIn":0.1,"fadeOut":0.2}
                ]}],
                "resolution":"640x360","fps":30}"#,
        )
        .unwrap();
        assert_eq!(request.clips.len(), 1);
        assert_eq!(request.clips[0].file_id, "a");
        assert_eq!(request.clips[0].trim_start, Some(1.5));
        assert_eq!(request.clips[0].audios.len(), 1);
        let audio = &request.clips[0].audios[0];
        assert_eq!(audio.file_id, "b");
        assert_eq!(audio.trim_end, Some(3.0));
        assert_eq!(audio.at, Some(0.5));
        assert_eq!(audio.speed, Some(2.0));
        assert_eq!(audio.preserve_pitch, Some(false));
        assert_eq!(audio.volume, Some(0.5));
        assert_eq!(audio.fade_in, Some(0.1));
        assert_eq!(audio.fade_out, Some(0.2));
        assert_eq!(request.fps, Some(30));
        assert!(request.name.is_none());
    }

    #[test]
    fn buses_and_audio_only_deserialize_camel_case() {
        let request: EditRequest = serde_json::from_str(
            r#"{"clips":[{"fileId":"a","seconds":3}],
                "buses":[{"start":0.5,"duration":2,"chain":"acompressor","strength":0.7,
                          "fadeIn":0.1,"fadeOut":0.2}],
                "audioOnly":true}"#,
        )
        .unwrap();
        assert_eq!(request.buses.len(), 1);
        let bus = &request.buses[0];
        assert_eq!(bus.start, Some(0.5));
        assert_eq!(bus.duration, Some(2.0));
        assert_eq!(bus.chain.as_deref(), Some("acompressor"));
        assert_eq!(bus.strength, Some(0.7));
        assert_eq!(bus.fade_in, Some(0.1));
        assert_eq!(bus.fade_out, Some(0.2));
        assert_eq!(request.audio_only, Some(true));
        // The default request carries neither.
        assert!(EditRequest::default().buses.is_empty());
        assert_eq!(EditRequest::default().audio_only, None);
    }

    #[test]
    fn bus_planning_validates_and_clamps() {
        let bus = |patch: EditBus| patch;

        // Defaults: start 0, duration = the rest of the timeline, strength 1.
        let planned = plan_buses(
            &[bus(EditBus {
                chain: Some("acompressor".into()),
                ..EditBus::default()
            })],
            4.0,
        )
        .unwrap();
        assert_eq!(planned.len(), 1);
        assert_eq!(planned[0].start, 0.0);
        assert_eq!(planned[0].duration, 4.0);
        assert_eq!(planned[0].strength, 1.0);
        assert_eq!(planned[0].filter_chain, "acompressor");

        // An explicit span and fades are clamped into the timeline.
        let planned = plan_buses(
            &[bus(EditBus {
                start: Some(1.0),
                duration: Some(99.0),
                chain: Some("volume=2".into()),
                fade_in: Some(99.0),
                fade_out: Some(0.25),
                ..EditBus::default()
            })],
            4.0,
        )
        .unwrap();
        assert_eq!(planned[0].duration, 3.0);
        assert_eq!(planned[0].fade_in, 3.0);
        assert_eq!(planned[0].fade_out, 0.25);

        // A bus with no chain is refused (never a silent no-op).
        let err = plan_buses(&[EditBus::default()], 4.0).unwrap_err();
        assert!(err.contains("chain"), "{err}");

        // A start outside the timeline is named.
        let err = plan_buses(
            &[bus(EditBus {
                start: Some(9.0),
                chain: Some("acompressor".into()),
                ..EditBus::default()
            })],
            4.0,
        )
        .unwrap_err();
        assert!(err.contains("not inside"), "{err}");

        // Strength out of range and a negative fade are refused.
        let err = plan_buses(
            &[bus(EditBus {
                chain: Some("acompressor".into()),
                strength: Some(2.0),
                ..EditBus::default()
            })],
            4.0,
        )
        .unwrap_err();
        assert!(err.contains("strength"), "{err}");
        let err = plan_buses(
            &[bus(EditBus {
                chain: Some("acompressor".into()),
                fade_out: Some(-1.0),
                ..EditBus::default()
            })],
            4.0,
        )
        .unwrap_err();
        assert!(err.contains("fadeOut"), "{err}");
    }

    #[test]
    fn preview_names_swap_the_extension_for_wav() {
        assert_eq!(preview_name("cut.mp4"), "cut.wav");
        assert_eq!(preview_name("my edit"), "my edit.wav");
        assert_eq!(preview_name(""), "media-edit.wav");
    }

    #[tokio::test]
    async fn edit_refuses_empty_clips_and_bad_specs() {
        let err = edit("test-user", EditRequest::default()).await.unwrap_err();
        assert!(err.contains("at least one clip"), "{err}");

        let err = edit(
            "test-user",
            EditRequest {
                clips: vec![EditClip {
                    file_id: "x".into(),
                    ..EditClip::default()
                }],
                resolution: Some("1281x720".into()),
                ..EditRequest::default()
            },
        )
        .await
        .unwrap_err();
        assert!(err.contains("even"), "{err}");
    }

    #[test]
    fn the_gate_is_the_runtime_predicate() {
        // A desktop media-edit test build has the lane on. The predicate
        // itself is what every surface reads; on web/mobile it answers no.
        assert!(
            supported(),
            "a desktop media-edit test build must support the lane"
        );
    }
}
