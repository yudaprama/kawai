//! The storyboard lane — a shot list becomes a timed sequence of frames and
//! narrated audio, all landing in the office Library.
//!
//! An image frame (`imageFileId`) is reused verbatim and works wherever local
//! speech works, including Android. Desktop builds additionally accept a
//! Jolteon model or scene and render it into the frame. Every frame gets one
//! Supertonic narration clip whose duration IS the shot's screen time. The
//! deliverable is a flat envelope plus a markdown index and machine-readable
//! manifest in the Library, so video encoding consumes stored stills — a shot
//! that declared `motion` grows its frames there.
//!
//! A shot may also ask to MOVE (`motion`): a stored model is posed across its
//! clip (`pose`) or the camera is swept around it (`orbit`). The request is
//! validated HERE — where a bad one can still fail the shot — and the resolved
//! motion rides the manifest; the frames themselves are rendered by the video
//! lane at encode time (see `logic::motion`), never stored as PNGs.

use std::time::Instant;

use serde::Deserialize;

#[cfg(feature = "jolteon")]
use crate::logic::jolteon;
use crate::logic::tts;
use kawai_office::store::{self, ArtifactKind};

/// One still render per shot (a contact sheet would multiply the cost for
/// information the shot card already carries: the image itself).
#[cfg(feature = "jolteon")]
const NO_SHEET: &str = "off";

/// The lane's runtime gate: on-device speech, no web server. The RENDERER is
/// per-shot, not per-lane: an image shot (`imageFileId` — any Library image,
/// e.g. a Civitai result on Android) runs anywhere speech runs, while a
/// render-source shot (`script`/`fileId` → Jolteon) additionally requires the
/// desktop renderer and fails with a clear message elsewhere.
pub fn supported() -> bool {
    tts::available()
}

pub const UNSUPPORTED_MESSAGE: &str =
    "storyboard is not available in this build (needs on-device speech)";

/// Hard shot cap. Each shot is a cold render (~1.5–2.5 s at 720p) plus a
/// synthesis pass; eight is a scene, sixteen is a film — and the tool budget
/// is bounded, not unbounded.
pub const MAX_SHOTS: usize = 8;

/// Narration cap per shot. A storyboard line is one to three sentences;
/// anything longer belongs to the deliverable text, not a shot card.
pub const MAX_SHOT_CHARS: usize = 600;

/// One storyboard request: an ordered shot list plus shared knobs.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StoryboardRequest {
    /// Ordered shots. Empty is an error; more than [`MAX_SHOTS`] is an error.
    pub shots: Vec<ShotRequest>,
    /// Story title; names every artifact (`<name>-01-<shot>.png` …) and the
    /// index document. Defaults to `storyboard-<millis>`.
    pub name: Option<String>,
    /// `WIDTHxHEIGHT` for every shot still. Default 1280x720.
    pub resolution: Option<String>,
    /// Supertonic voice for every narration clip (`M1`–`F5`, default `M1`).
    pub voice: Option<String>,
}

/// One shot: exactly one render source (like `media_3d_render`), one
/// narration line.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ShotRequest {
    /// Shot label; names the artifacts. Defaults to `shot-N`.
    pub name: Option<String>,
    /// Narration spoken over the shot. Required — a silent shot is the 3D
    /// stills lane's job, not the storyboard's.
    pub narration: String,
    /// A stored model (`.glb`/`.gltf`/`.obj`/`.stl`); with `at`, a rigged
    /// `.glb` is posed mid-clip. Requires the desktop renderer. Mutually
    /// exclusive with `script` and `imageFileId`.
    pub file_id: Option<String>,
    /// A full Jolteon-Pipe scene (its camera IS the shot). Requires the
    /// desktop renderer. Mutually exclusive with `fileId` and `imageFileId`.
    pub script: Option<String>,
    /// Any image already in the Library (a Civitai result, an import) — the
    /// shot's frame, verbatim, no render. The one source available where the
    /// desktop renderer is absent (Android). Mutually exclusive with the
    /// other two.
    pub image_file_id: Option<String>,
    /// Seconds into the rig's clip to pose at (`fileId` + `.glb` only).
    pub at: Option<f64>,
    /// Orbit angle for the generated camera, degrees.
    pub azimuth: Option<f32>,
    /// Camera elevation for the generated camera, degrees.
    pub elevation: Option<f32>,
    /// Make the frame MOVE for the shot's whole screen time. `kenburns` (a
    /// slow zoom) sweeps an `imageFileId` shot's own Library image and needs
    /// no renderer; `pose`/`orbit` sweep a stored model (`fileId`) through the
    /// desktop renderer. Rendered by the video lane — the still here stays the
    /// shot's poster frame.
    pub motion: Option<MotionRequest>,
}

/// Which movement, and its range. Both kinds interpolate across the shot's
/// narration duration at the encode's fps.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MotionRequest {
    /// `"pose"` — sample a rigged `.glb`'s clip; `"orbit"` — sweep the camera
    /// around the model; `"kenburns"` — slow-zoom the shot's own image.
    pub kind: String,
    /// Pose: first sampled second (default 0). Orbit: starting azimuth in
    /// degrees (default the shot's `azimuth`, else 22). KenBurns: starting
    /// zoom factor (default 1.0 — the untouched frame).
    pub from: Option<f64>,
    /// Pose: last sampled second (default the clip's duration). Orbit: ending
    /// azimuth in degrees (default `from` + 360). KenBurns: ending zoom factor
    /// (default 1.2; 1.0–4.0, zoom-out allowed).
    pub to: Option<f64>,
}

/// The resolved motion, carried in the manifest so the video lane renders the
/// frames without re-asking the storyboard. `from`/`to` are seconds for a
/// pose, degrees for an orbit, and zoom factors for kenburns.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShotMotion {
    /// `"pose"`, `"orbit"`, or `"kenburns"`.
    pub kind: String,
    pub from: f64,
    pub to: f64,
    /// The stored model the frames render from.
    pub file_id: String,
    /// Camera azimuth for a pose frame (the still's own camera), degrees.
    pub azimuth: f32,
    /// Camera elevation, degrees.
    pub elevation: f32,
}

/// One landed shot.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShotOutcome {
    pub name: String,
    pub narration: String,
    /// True when the narration was cut to [`MAX_SHOT_CHARS`] — the model
    /// should shorten its next draft instead of losing the ending silently.
    pub truncated: bool,
    /// Seconds of narration audio = the shot's screen time.
    pub seconds: f64,
    /// The sampled pose time, when the shot posed a rigged model.
    pub posed_at: Option<f64>,
    pub width: u32,
    pub height: u32,
    pub image_file_id: String,
    pub image_file_name: String,
    pub audio_file_id: String,
    pub audio_file_name: String,
    /// The resolved movement for this shot, when it moves. Absent on a still —
    /// v1 manifests simply never carry the key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion: Option<ShotMotion>,
}

/// Machine-readable twin of the index document — the input
/// `media_video_render` consumes. `version` rides the payload so a shape
/// change is answered with a clear message instead of a mis-read: v1 is the
/// all-stills slideshow, v2 adds per-shot `motion`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoryboardManifest {
    pub version: u32,
    pub title: String,
    pub fps: Option<u32>,
    pub total_seconds: f64,
    pub shots: Vec<ShotOutcome>,
}

/// The version this build writes. `motion` is the v2 addition; a v1 manifest
/// still encodes (the video lane accepts the whole range) because every added
/// field is optional on the wire.
pub const MANIFEST_VERSION: u32 = 2;

/// The oldest manifest the video lane still encodes.
pub const MIN_MANIFEST_VERSION: u32 = 1;

pub fn manifest_json(title: &str, shots: &[ShotOutcome]) -> StoryboardManifest {
    StoryboardManifest {
        version: MANIFEST_VERSION,
        title: title.to_string(),
        fps: None,
        total_seconds: shots.iter().map(|s| s.seconds).sum(),
        shots: shots.to_vec(),
    }
}

/// What the tool envelope and the smoke read.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoryboardOutcome {
    pub file_id: String,
    pub file_name: String,
    /// The machine-readable manifest `media_video_render` consumes — stored
    /// beside the index document so a video needs no re-render of the stills.
    pub manifest_file_id: String,
    pub manifest_file_name: String,
    /// The shots that LANDED, in order. Failed shots ride `issues` instead —
    /// a storyboard with five of six shots is still a storyboard the user can
    /// judge (and re-run for the missing one).
    pub shots: Vec<ShotOutcome>,
    pub total_seconds: f64,
    pub issues: Vec<String>,
    pub ok: bool,
    pub elapsed_ms: u64,
    pub note: Option<String>,
}

/// Compose the storyboard and land every artifact in the office Library.
pub async fn storyboard(user_id: &str, request: StoryboardRequest) -> Result<StoryboardOutcome, String> {
    if !supported() {
        return Err(UNSUPPORTED_MESSAGE.to_string());
    }
    let started = Instant::now();
    if request.shots.is_empty() {
        return Err("shots is empty — a storyboard needs at least one shot".to_string());
    }
    if request.shots.len() > MAX_SHOTS {
        return Err(format!(
            "{} shots is past the cap of {MAX_SHOTS} — split the story and run it twice",
            request.shots.len()
        ));
    }
    let title = request
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("storyboard")
        .to_string();

    let mut shots = Vec::with_capacity(request.shots.len());
    let mut issues = Vec::new();
    for (index, shot) in request.shots.iter().enumerate() {
        let label = shot
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("shot-{:02}", index + 1));
        let artifact_stem = format!(
            "{}-{:02}-{}",
            slug(&title),
            index + 1,
            slug(&label)
        );
        match render_shot(user_id, &request, shot, &label, &artifact_stem).await {
            Ok(outcome) => shots.push(outcome),
            Err(e) => issues.push(format!("{label}: {e}")),
        }
    }
    if shots.is_empty() {
        return Err(format!(
            "every shot failed — {}",
            issues.first().map(String::as_str).unwrap_or("no detail")
        ));
    }

    let total_seconds: f64 = shots.iter().map(|s| s.seconds).sum();
    let (doc_file_name, markdown) = index_markdown(&title, &shots, &issues);
    let file = store::import_as(
        user_id,
        &doc_file_name,
        markdown.as_bytes(),
        ArtifactKind::Markdown,
        "storyboard",
        None,
    )?;
    let manifest = manifest_json(&title, &shots);
    let manifest_name = format!("{}-manifest.json", slug(&title));
    let manifest_file = store::import_as(
        user_id,
        &manifest_name,
        serde_json::to_string(&manifest)
            .map_err(|e| format!("manifest serialize: {e}"))?
            .as_bytes(),
        ArtifactKind::Document,
        "storyboard",
        None,
    )?;

    let note = if issues.is_empty() {
        format!(
            "Storyboard {} adegan ({} detik) tersimpan di Library — gambar dan narasi per \
             adegan bisa diputar dari kartu, dokumen rangkuman: kawai-file://{}.",
            shots.len(),
            format_seconds(total_seconds),
            file.id
        )
    } else {
        format!(
            "Storyboard tersimpan dengan {} dari {} adegan ({} masalah di `issues`) — dokumen \
             rangkuman: kawai-file://{}.",
            shots.len(),
            shots.len() + issues.len(),
            issues.len(),
            file.id
        )
    };

    Ok(StoryboardOutcome {
        file_id: file.id,
        file_name: file.original_name,
        manifest_file_id: manifest_file.id,
        manifest_file_name: manifest_file.original_name,
        shots,
        total_seconds,
        issues,
        ok: true,
        elapsed_ms: started.elapsed().as_millis() as u64,
        note: Some(note),
    })
}

/// One shot's frame source, resolved from the request's three mutually
/// exclusive inputs.
#[derive(Debug, Clone)]
enum ShotSource {
    /// A Library image, used verbatim — the only source on a host without the
    /// desktop renderer.
    Image { file_id: String },
    /// A stored model rendered by Jolteon.
    Model,
    /// A Jolteon-Pipe scene.
    Script,
}

fn shot_source(shot: &ShotRequest) -> Result<ShotSource, String> {
    let given = [
        shot.image_file_id.is_some(),
        shot.file_id.is_some(),
        shot.script.is_some(),
    ];
    let count = given.iter().filter(|p| **p).count();
    if count == 0 {
        return Err("no frame source — pass one of imageFileId / fileId / script".to_string());
    }
    if count > 1 {
        return Err(
            "exactly one frame source — imageFileId, fileId and script are mutually exclusive"
                .to_string(),
        );
    }
    if let Some(file_id) = &shot.image_file_id {
        return Ok(ShotSource::Image {
            file_id: file_id.clone(),
        });
    }
    if shot.file_id.is_some() {
        return Ok(ShotSource::Model);
    }
    Ok(ShotSource::Script)
}

/// One shot = one frame (rendered or picked) + one narration clip.
async fn render_shot(
    user_id: &str,
    request: &StoryboardRequest,
    shot: &ShotRequest,
    label: &str,
    artifact_stem: &str,
) -> Result<ShotOutcome, String> {
    let narration = shot.narration.trim();
    if narration.is_empty() {
        return Err("narration is empty".to_string());
    }
    let (narration, truncated) = truncate_shot(narration);
    let source = shot_source(shot)?;

    // Motion is validated HERE so a bad range fails the shot instead of a
    // video encode minutes later; the resolved motion rides the manifest. The
    // file the frames sweep depends on the kind: `pose`/`orbit` sweep a stored
    // model (the desktop renderer), `kenburns` zooms the shot's own Library
    // image — the one motion available without the renderer.
    let motion = match (&shot.motion, &source) {
        (None, _) => None,
        (Some(_), ShotSource::Script) => {
            return Err(
                "an authored `script` scene carries its own camera — there is nothing to \
                 sweep; move it with pose/orbit motion on a `fileId` shot instead"
                    .to_string(),
            );
        }
        (Some(request), ShotSource::Image { file_id }) => {
            if request.kind.trim().to_ascii_lowercase() != "kenburns" {
                return Err(
                    "an imageFileId is a single frame — its only motion is \"kenburns\" (a \
                     slow zoom); pose/orbit need a stored model (`fileId`)"
                        .to_string(),
                );
            }
            Some(crate::logic::motion::resolve(
                user_id,
                file_id,
                request,
                shot.azimuth,
                shot.elevation,
            )?)
        }
        (Some(request), ShotSource::Model) => {
            #[cfg(feature = "jolteon")]
            {
                let file_id = shot
                    .file_id
                    .as_deref()
                    .ok_or("motion needs the shot's `fileId`")?;
                Some(crate::logic::motion::resolve(
                    user_id,
                    file_id,
                    request,
                    shot.azimuth,
                    shot.elevation,
                )?)
            }
            // Without the renderer the Model still fails below; nothing to
            // resolve.
            #[cfg(not(feature = "jolteon"))]
            {
                let _ = request;
                None
            }
        }
    };

    let (image_file_id, image_file_name, width, height, posed_at) = match source {
        ShotSource::Image { file_id } => {
            // The frame IS the Library image — dims read from the bytes, no
            // render, no renderer. Odd dimensions stay honest: the manifest
            // carries them and the video lane refuses them with a pointer.
            let (path, info) = store::resolve(user_id, &file_id)?;
            let bytes =
                std::fs::read(&path).map_err(|e| format!("gagal membaca gambar shot: {e}"))?;
            let (width, height) = store::image_dimensions(&bytes)?;
            (
                file_id,
                info.original_name,
                width,
                height,
                None,
            )
        }
        ShotSource::Model { .. } | ShotSource::Script { .. } => {
            #[cfg(not(feature = "jolteon"))]
            {
                let _ = &request;
                let _ = artifact_stem;
                return Err(
                    "render 3D hanya tersedia di aplikasi desktop — gunakan imageFileId \
                     (gambar dari Library) untuk shot ini"
                        .to_string(),
                );
            }
            #[cfg(feature = "jolteon")]
            {
                // The still. `sheet` is off: the storyboard card IS the
                // verification surface, and a 4-view sheet per shot would
                // quadruple the render cost.
                let still = jolteon::render_still(
                    user_id,
                    jolteon::StillRequest {
                        script: shot.script.clone(),
                        file_id: shot.file_id.clone(),
                        name: Some(artifact_stem.to_string()),
                        resolution: request.resolution.clone(),
                        azimuth: shot.azimuth,
                        elevation: shot.elevation,
                        sheet: Some(NO_SHEET.to_string()),
                        at: shot.at,
                    },
                )
                .await?;
                (
                    still.file_id.clone(),
                    still.file_name.clone(),
                    still.width,
                    still.height,
                    still.posed_at,
                )
            }
        }
    };

    // The narration clip.
    let (samples, sample_rate) = tts::synthesize(&narration, request.voice.as_deref(), None)
        .await
        .map_err(|e| format!("narration: {e}"))?;
    let wav = tts::pcm_to_wav(&samples, sample_rate);
    let seconds = samples.len() as f64 / sample_rate.max(1) as f64;
    let audio = store::import_as(
        user_id,
        &format!("{artifact_stem}.wav"),
        &wav,
        ArtifactKind::Audio,
        "storyboard",
        None,
    )
    .map_err(|e| format!("narration storage: {e}"))?;

    Ok(ShotOutcome {
        name: label.to_string(),
        narration: narration.to_string(),
        truncated,
        seconds,
        posed_at,
        width,
        height,
        image_file_id,
        image_file_name,
        audio_file_id: audio.id,
        audio_file_name: audio.original_name,
        motion,
    })
}

/// `truncate_for_speech` caps at the Listen control's 12k; a shot line is a
/// paragraph at most. Char-boundary safe.
fn truncate_shot(narration: &str) -> (String, bool) {
    if narration.chars().count() <= MAX_SHOT_CHARS {
        return (narration.to_string(), false);
    }
    (narration.chars().take(MAX_SHOT_CHARS).collect(), true)
}

/// The Library index document: one section per shot with both artifacts
/// linked, so the storyboard survives the session like any deliverable.
fn index_markdown(title: &str, shots: &[ShotOutcome], issues: &[String]) -> (String, String) {
    let mut md = format!("# {title}\n\n");
    md.push_str(&format!(
        "{} adegan · total {} detik.\n",
        shots.len(),
        format_seconds(shots.iter().map(|s| s.seconds).sum())
    ));
    for shot in shots {
        md.push_str(&format!(
            "\n## {}\n\n![{}]({})\n\n> {}\n\n- audio: {} ({})\n- durasi: {} detik\n",
            shot.name,
            shot.image_file_name,
            format!("kawai-file://{}", shot.image_file_id),
            shot.narration.replace('\n', " "),
            format!("kawai-file://{}", shot.audio_file_id),
            shot.audio_file_name,
            format_seconds(shot.seconds),
        ));
        if let Some(motion) = &shot.motion {
            md.push_str(&format!("- gerak: {}\n", motion_label(motion)));
        }
    }
    if !issues.is_empty() {
        md.push_str("\n## Masalah\n\n");
        for issue in issues {
            md.push_str(&format!("- {issue}\n"));
        }
    }
    (format!("{}-storyboard.md", slug(title)), md)
}

/// Artifact-name slug: lowercase, alphanumerics and dashes, everything else
/// collapsed. Keeps `import_as` names path-safe across shot titles.
pub(crate) fn slug(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last_dash = true;
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "story".to_string()
    } else {
        out
    }
}

fn format_seconds(seconds: f64) -> String {
    format!("{seconds:.1}")
}

/// One line naming a shot's movement, for the index document and the card.
pub fn motion_label(motion: &ShotMotion) -> String {
    match motion.kind.as_str() {
        "orbit" => format!("orbit {:.0}°→{:.0}°", motion.from, motion.to),
        "kenburns" => format!("kenburns {:.2}×→{:.2}×", motion.from, motion.to),
        _ => format!("pose {:.2}–{:.2} detik", motion.from, motion.to),
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn shot(image_file_id: Option<&str>, file_id: Option<&str>, script: Option<&str>) -> ShotRequest {
        ShotRequest {
            narration: "line".to_string(),
            image_file_id: image_file_id.map(str::to_string),
            file_id: file_id.map(str::to_string),
            script: script.map(str::to_string),
            ..ShotRequest::default()
        }
    }

    #[test]
    fn image_source_is_valid_without_the_renderer() {
        let source = shot_source(&shot(Some("doc_image"), None, None)).expect("image source");
        assert!(matches!(source, ShotSource::Image { file_id } if file_id == "doc_image"));
    }

    #[test]
    fn shot_requires_exactly_one_source() {
        assert!(shot_source(&shot(None, None, None)).is_err());
        assert!(shot_source(&shot(Some("doc_image"), Some("doc_model"), None)).is_err());
        assert!(shot_source(&shot(Some("doc_image"), None, Some("scene()"))).is_err());
    }
}
