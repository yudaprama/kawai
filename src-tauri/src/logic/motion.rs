//! Validation and per-frame sweep coordination for moving shots.
//!
//! `resolve` validates a shot's [`MotionRequest`] against the stored asset
//! through the shared [`frame_source`] registry so a bad range fails the
//! storyboard call instead of a video encode minutes later. `render_frames`
//! hands the sweep to `frame_source::render_sweep` — this module knows no
//! image/FFmpeg/renderer details (`PLAN-concat-editor.md` §5.1).

use std::path::{Path, PathBuf};

use tokio_util::sync::CancellationToken;

use crate::logic::frame_source;
use crate::logic::storyboard::{MotionRequest, MotionTransform, ShotMotion};
use kawai_office::store;

/// One frame sweep: what to render, at which size, into which scratch dir.
pub struct FrameRequest<'a> {
    pub user_id: &'a str,
    pub motion: &'a ShotMotion,
    pub width: u32,
    pub height: u32,
    /// Frames to render — one per video frame of the shot.
    pub frames: u64,
    /// Scratch target; frames land as `frame-0001.png` … and are swept by the
    /// caller after the encode.
    pub dir: &'a Path,
}

/// Validates a motion request against the stored asset and resolves its
/// interpolated transform into the manifest's [`ShotMotion`].
pub fn resolve(
    user_id: &str,
    file_id: &str,
    request: &MotionRequest,
    azimuth: Option<f32>,
    elevation: Option<f32>,
) -> Result<ShotMotion, String> {
    let (path, info) = store::resolve(user_id, file_id)?;
    let ext = Path::new(&info.original_name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let asset = frame_source::classify_ext(&ext).ok_or_else(|| {
        format!(
            "{file_id} is a .{ext} file — frame sources are images ({}), videos ({}) or meshes ({})",
            frame_source::IMAGE_EXTENSIONS.join("/"),
            frame_source::VIDEO_EXTENSIONS.join("/"),
            frame_source::MESH_EXTENSIONS.join("/")
        )
    })?;
    let kind = request.kind.trim().to_ascii_lowercase();

    let (from, to) = match (asset, kind.as_str()) {
        (frame_source::AssetKind::Image | frame_source::AssetKind::Video, "kenburns" | "zoom") => {
            kenburns_range(request)?
        }
        (frame_source::AssetKind::Image | frame_source::AssetKind::Video, "pan") => {
            let from = request.from.unwrap_or(-0.3);
            let to = request.to.unwrap_or(0.3);
            if !(-1.0..=1.0).contains(&from) || !(-1.0..=1.0).contains(&to) {
                return Err("pan from/to must be in -1..=1".to_string());
            }
            (from, to)
        }
        (frame_source::AssetKind::Image | frame_source::AssetKind::Video, "rotate") => {
            let from = request.from.unwrap_or(0.0);
            let to = request.to.unwrap_or(15.0);
            if !(-360.0..=360.0).contains(&from) || !(-360.0..=360.0).contains(&to) {
                return Err("rotate from/to must be in -360..=360 degrees".to_string());
            }
            (from, to)
        }
        (frame_source::AssetKind::Image | frame_source::AssetKind::Video, "transform") => {
            let spec = request
                .transform
                .clone()
                .unwrap_or_default();
            validate_transform(&spec)?;
            (0.0, 0.0)
        }
        (frame_source::AssetKind::Video, "video") => {
            #[cfg(feature = "media-edit")]
            {
                video_range(&path, request)?
            }
            #[cfg(not(feature = "media-edit"))]
            {
                let _ = (&path, request);
                return Err("video frame sources need the in-process media-codec build".to_string());
            }
        }
        (frame_source::AssetKind::Mesh, "pose") => {
            if ext != "glb" {
                return Err(format!(
                    "motion \"pose\" samples a rigged .glb — {file_id} is a .{ext}; use \
                     \"orbit\" for a static .{ext}"
                ));
            }
            pose_range(&path, file_id, request)?
        }
        (frame_source::AssetKind::Mesh, "orbit") => orbit_range(request, azimuth)?,
        (frame_source::AssetKind::Image, "video") => {
            return Err(format!(
                "motion \"video\" needs a stored video clip — {file_id} is an image; \
                 use \"kenburns\", \"pan\", \"rotate\" or \"transform\""
            ));
        }
        (asset, other) => {
            return Err(format!(
                "unknown or incompatible motion \"{other}\" for this {:?} source ({file_id}) — \
                 use kenburns/zoom/pan/rotate/transform, video, pose or orbit",
                asset
            ));
        }
    };

    let mut transform = request.transform.clone();
    if transform.is_none()
        && (request.pan_x.is_some()
            || request.pan_y.is_some()
            || request.rotate_deg.is_some()
            || request.opacity.is_some())
    {
        let mut spec = MotionTransform::default();
        match kind.as_str() {
            "kenburns" | "zoom" => (spec.zoom_from, spec.zoom_to) = (from, to),
            "pan" => (spec.pan_x_from, spec.pan_x_to) = (from, to),
            "rotate" => (spec.rotate_from, spec.rotate_to) = (from, to),
            _ => {}
        }
        if let Some(pan_x) = request.pan_x {
            (spec.pan_x_from, spec.pan_x_to) = (pan_x, pan_x);
        }
        if let Some(pan_y) = request.pan_y {
            (spec.pan_y_from, spec.pan_y_to) = (pan_y, pan_y);
        }
        if let Some(rotate) = request.rotate_deg {
            (spec.rotate_from, spec.rotate_to) = (rotate, rotate);
        }
        if let Some(opacity) = request.opacity {
            spec.opacity = opacity;
        }
        validate_transform(&spec)?;
        transform = Some(spec);
    }

    let overlay_file_id = match &request.overlay_file_id {
        Some(file_id) => {
            store::resolve(user_id, file_id)?;
            Some(file_id.clone())
        }
        None => None,
    };

    Ok(ShotMotion {
        kind,
        from,
        to,
        file_id: file_id.to_string(),
        azimuth: azimuth.unwrap_or(22.0),
        elevation: elevation.unwrap_or(18.0),
        transform,
        overlay_file_id,
    })
}

fn validate_transform(spec: &MotionTransform) -> Result<(), String> {
    let fields = [
        spec.zoom_from,
        spec.zoom_to,
        spec.pan_x_from,
        spec.pan_x_to,
        spec.pan_y_from,
        spec.pan_y_to,
        spec.rotate_from,
        spec.rotate_to,
        spec.opacity,
    ];
    if !fields.iter().all(|f| f.is_finite()) {
        return Err("transform values must be finite".to_string());
    }
    if !(1.0..=8.0).contains(&spec.zoom_from) || !(1.0..=8.0).contains(&spec.zoom_to) {
        return Err("zoom must be in 1.0..=8.0".to_string());
    }
    for value in [spec.pan_x_from, spec.pan_x_to, spec.pan_y_from, spec.pan_y_to] {
        if !(-1.0..=1.0).contains(&value) {
            return Err("pan must be in -1..=1".to_string());
        }
    }
    for value in [spec.rotate_from, spec.rotate_to] {
        if !(-360.0..=360.0).contains(&value) {
            return Err("rotate must be in -360..=360 degrees".to_string());
        }
    }
    if !(0.0..=1.0).contains(&spec.opacity) {
        return Err("opacity must be in 0..=1".to_string());
    }
    Ok(())
}

/// The orbit's azimuth sweep, degrees: from the shot's own camera by default,
/// one full turn when `to` is absent.
fn orbit_range(request: &MotionRequest, azimuth: Option<f32>) -> Result<(f64, f64), String> {
    let from = request.from.unwrap_or(azimuth.unwrap_or(22.0) as f64);
    let to = request.to.unwrap_or(from + 360.0);
    if (to - from).abs() < 1.0 {
        return Err(format!(
            "motion \"orbit\" sweeps {from:.0}°→{to:.0}° — widen `from`/`to` to at least 1°"
        ));
    }
    Ok((from, to))
}

/// The Ken Burns zoom sweep: `from`/`to` are zoom FACTORS — 1.0× is the
/// untouched frame, larger crops tighter.
fn kenburns_range(request: &MotionRequest) -> Result<(f64, f64), String> {
    let from = request.from.unwrap_or(1.0);
    let to = request.to.unwrap_or(1.2);
    if !(1.0..=4.0).contains(&from) || !(1.0..=4.0).contains(&to) {
        return Err(format!(
            "zoom factors {from:.2}→{to:.2} are out of range — use 1.0–4.0"
        ));
    }
    if (to - from).abs() < 0.01 {
        return Err(format!(
            "zoom {from:.2}→{to:.2} is too shallow — widen `from`/`to` to at least 0.01"
        ));
    }
    Ok((from, to))
}

/// A video clip's source-time sweep, clamped into its probed duration.
#[cfg(feature = "media-edit")]
fn video_range(path: &Path, request: &MotionRequest) -> Result<(f64, f64), String> {
    let duration = media_codec::probe(path)?.duration_secs;
    let from = request.from.unwrap_or(0.0).clamp(0.0, duration);
    let to = request.to.unwrap_or(duration).clamp(0.0, duration);
    if to <= from {
        return Err(format!(
            "video motion \"to\" ({to:.2}s) must be after \"from\" ({from:.2}s) — the clip runs {duration:.2}s"
        ));
    }
    Ok((from, to))
}

/// Pose samples the rig's clip; its defaults come from the glb header.
fn pose_range(
    path: &Path,
    file_id: &str,
    request: &MotionRequest,
) -> Result<(f64, f64), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("gagal membaca model: {e}"))?;
    let start = request.from.unwrap_or(0.0);
    let Some(bake) = crate::logic::glb_pose::bake(&bytes, start, None)? else {
        return Err(format!(
            "{file_id} carries no skin and no animation to pose — use motion kind \
             \"orbit\" to sweep the camera instead"
        ));
    };
    if bake.duration <= 0.0 {
        return Err(format!("{file_id}: the rigged clip has no duration"));
    }
    let from = start.clamp(0.0, bake.duration);
    let to = request.to.unwrap_or(bake.duration).clamp(0.0, bake.duration);
    if to <= from {
        return Err(format!(
            "motion \"to\" ({to:.2}s) must be after \"from\" ({from:.2}s) — the clip \
             runs {:.2}s",
            bake.duration
        ));
    }
    Ok((from, to))
}

/// Render the sweep. Returns the frame paths in order (the caller hands them
/// to the encoder, which reads them before the scratch dir is removed).
pub async fn render_frames(
    request: FrameRequest<'_>,
    token: CancellationToken,
) -> Result<Vec<PathBuf>, String> {
    frame_source::render_sweep(
        request.user_id,
        request.motion,
        request.width,
        request.height,
        request.frames,
        request.dir,
        token,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn orbit(from: Option<f64>, to: Option<f64>) -> MotionRequest {
        MotionRequest {
            kind: "orbit".to_string(),
            from,
            to,
            ..Default::default()
        }
    }

    fn kenburns(from: Option<f64>, to: Option<f64>) -> MotionRequest {
        MotionRequest {
            kind: "kenburns".to_string(),
            from,
            to,
            ..Default::default()
        }
    }

    #[test]
    fn orbit_defaults_to_the_still_camera_and_one_full_turn() {
        let (from, to) = orbit_range(&orbit(None, None), Some(30.0)).expect("defaults");
        assert!((from - 30.0).abs() < 1e-9, "{from}");
        assert!((to - 390.0).abs() < 1e-9, "{to}");
    }

    #[test]
    fn an_orbit_shallower_than_one_degree_is_refused() {
        let err = orbit_range(&orbit(Some(10.0), Some(10.5)), Some(30.0)).unwrap_err();
        assert!(err.contains("1°"), "{err}");
    }

    #[test]
    fn kenburns_defaults_to_the_classic_slow_push_in() {
        let (from, to) = kenburns_range(&kenburns(None, None)).expect("defaults");
        assert!((from - 1.0).abs() < 1e-9, "{from}");
        assert!((to - 1.2).abs() < 1e-9, "{to}");
    }

    #[test]
    fn kenburns_zoom_out_of_range_is_refused() {
        for value in [0.5, 4.5] {
            let err = kenburns_range(&kenburns(Some(value), Some(1.2))).unwrap_err();
            assert!(err.contains("1.0"), "{err}");
        }
    }

    #[test]
    fn a_kenburns_shallower_than_one_hundredth_is_refused() {
        let err = kenburns_range(&kenburns(Some(1.0), Some(1.005))).unwrap_err();
        assert!(err.contains("widen"), "{err}");
    }

    #[test]
    fn kenburns_zoom_out_is_allowed() {
        let (from, to) = kenburns_range(&kenburns(Some(1.3), Some(1.0))).expect("zoom out");
        assert!((from - 1.3).abs() < 1e-9, "{from}");
        assert!((to - 1.0).abs() < 1e-9, "{to}");
    }
}
