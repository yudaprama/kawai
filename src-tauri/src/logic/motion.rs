//! Motion shots — a storyboard shot's still becomes a MOVING shot at video
//! time.
//!
//! The storyboard resolves the request once (`storyboard::ShotMotion` rides the
//! manifest); this module does the two jobs that need the renderer:
//!
//! * **`resolve`** — validate a shot's `motion` request and turn it into the
//!   concrete range the manifest carries. Called at storyboard time, where a
//!   bad range can still fail the shot instead of a video encode minutes later.
//! * **`render_frames`** — render the frame sweep into a SCRATCH directory at
//!   encode time. Frames never land in the office Library: a 3 s shot at 24 fps
//!   is 72 PNGs, and storing them would bury the Library and cost more than the
//!   clip itself. The still stays the shot's poster frame.
//!
//! Both kinds drive the same renderer and the same framing as
//! `media_3d_render`:
//!
//! * `pose` — sample a rigged `.glb`'s clip across `from`..`to` seconds (the
//!   frames of a BoneDry walking/talking export). Each frame is a pose-bake, so
//!   each frame is its own import.
//! * `orbit` — sweep the generated camera's azimuth across `from`..`to`
//!   degrees. ONE import, then a camera-only re-eval per frame: the session
//!   reuses its cached BVH and baked environment, so a frame costs a render,
//!   not a re-parse.
//!
//! The engine is blocking (`render_scene_with_cache` has no cancel hook), so
//! every sweep runs on one `spawn_blocking` task and checks the token between
//! frames — a cancel stops at the next frame instead of after the shot.

use std::path::{Path, PathBuf};

use jolteon_dsl::Session;
use tokio_util::sync::CancellationToken;

use crate::logic::storyboard::{MotionRequest, ShotMotion};
use crate::logic::{glb_pose, jolteon};
use kawai_office::store;

/// Meshes the renderer can import — the same set `media_3d_render` accepts.
const MESH_EXTENSIONS: [&str; 4] = ["glb", "gltf", "obj", "stl"];

/// Validate a shot's motion request against the stored model it names.
///
/// `pose` reads the glb header through [`glb_pose::bake`] at the start time,
/// which is what makes the defaults honest: `to` defaults to the clip's own
/// duration and both ends clamp into it. A glb with no skin and no animation is
/// refused with a pointer at `orbit` — there is nothing to sample.
pub fn resolve(
    user_id: &str,
    file_id: &str,
    request: &MotionRequest,
    azimuth: Option<f32>,
    elevation: Option<f32>,
) -> Result<ShotMotion, String> {
    let (path, info) = store::resolve(user_id, file_id)
        .map_err(|e| format!("model file {file_id}: {e}"))?;
    let ext = Path::new(&info.original_name)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let kind = request.kind.trim().to_ascii_lowercase();

    let (from, to) = match kind.as_str() {
        "pose" => {
            if ext != "glb" {
                return Err(format!(
                    "motion \"pose\" samples a rigged .glb — {file_id} is a .{ext}; use \
                     \"orbit\" for a static .{ext}"
                ));
            }
            let bytes =
                std::fs::read(&path).map_err(|e| format!("gagal membaca model: {e}"))?;
            let start = request.from.unwrap_or(0.0);
            let Some(bake) = glb_pose::bake(&bytes, start, None)? else {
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
            (from, to)
        }
        "orbit" => {
            if !MESH_EXTENSIONS.contains(&ext.as_str()) {
                return Err(format!(
                    "{file_id} is a .{ext} file — the renderer reads {}",
                    MESH_EXTENSIONS.join(" / ")
                ));
            }
            orbit_range(request, azimuth)?
        }
        other => {
            return Err(format!(
                "unknown motion kind \"{other}\" — use \"pose\" (sample a rigged .glb) or \
                 \"orbit\" (sweep the camera)"
            ))
        }
    };

    Ok(ShotMotion {
        kind,
        from,
        to,
        file_id: file_id.to_string(),
        azimuth: azimuth.unwrap_or(22.0),
        elevation: elevation.unwrap_or(18.0),
    })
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

/// Render the sweep. Returns the frame paths in order (the caller hands them to
/// the encoder, which reads them before the scratch dir is removed).
pub async fn render_frames(
    request: FrameRequest<'_>,
    token: CancellationToken,
) -> Result<Vec<PathBuf>, String> {
    if !jolteon::supported() {
        return Err(jolteon::UNSUPPORTED_MESSAGE.to_string());
    }
    let (path, _info) = store::resolve(request.user_id, &request.motion.file_id)
        .map_err(|e| format!("model file {}: {e}", request.motion.file_id))?;
    let motion = request.motion.clone();
    let dir = request.dir.to_path_buf();
    let (width, height, frames) = (request.width, request.height, request.frames.max(1));

    tokio::task::spawn_blocking(move || {
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("gagal membuat direktori frame: {e}"))?;
        match motion.kind.as_str() {
            "pose" => pose_frames(&path, &motion, width, height, frames, &dir, &token),
            "orbit" => orbit_frames(&path, &motion, width, height, frames, &dir, &token),
            other => Err(format!("unknown motion kind \"{other}\"")),
        }
    })
    .await
    .map_err(|e| format!("render frame gerak gagal: {e}"))?
}

/// Pose sweep: bake the rigged clip at each sampled time, import it, render.
fn pose_frames(
    path: &Path,
    motion: &ShotMotion,
    width: u32,
    height: u32,
    frames: u64,
    dir: &Path,
    token: &CancellationToken,
) -> Result<Vec<PathBuf>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("gagal membaca model: {e}"))?;
    let mut out = Vec::with_capacity(frames as usize);
    for index in 0..frames {
        if token.is_cancelled() {
            return Err("render gerak dibatalkan".to_string());
        }
        let at = sample(motion, frames, index);
        let bake = glb_pose::bake(&bytes, at, None)?.ok_or_else(|| {
            format!(
                "{} carries no skin and no animation to pose",
                motion.file_id
            )
        })?;
        let mut session = Session::new();
        session.load_bytes("hero", "glb", &bake.glb)?;
        // `load_bytes` frames the camera itself; this statement replaces it
        // with the shot's own framing, so every frame shares the still's view.
        let eval = session.eval(
            &framing(width, height, motion.azimuth, motion.elevation),
            false,
        );
        if !eval.rendered {
            return Err(format!("frame {}: {}", index + 1, eval.summary));
        }
        out.push(export(&mut session, dir, index)?);
    }
    Ok(out)
}

/// Orbit sweep: one import, then a camera-only re-eval per frame.
fn orbit_frames(
    path: &Path,
    motion: &ShotMotion,
    width: u32,
    height: u32,
    frames: u64,
    dir: &Path,
    token: &CancellationToken,
) -> Result<Vec<PathBuf>, String> {
    let path_text = path.to_string_lossy().replace('\\', "/");
    if path_text.contains('"') {
        return Err("the stored model's path contains a quote; rename the file".to_string());
    }
    let mut session = Session::new();
    // Import once with the FIRST frame's camera: the session caches the BVH and
    // the baked environment, so the rest of the sweep pays a render only.
    let first_azimuth = motion.from;
    let setup = format!(
        "import(\"{path_text}\", as=\"hero\")\n{}",
        framing(width, height, first_azimuth as f32, motion.elevation)
    );
    let eval = session.eval(&setup, false);
    if !eval.rendered {
        return Err(eval.summary);
    }
    let mut out = Vec::with_capacity(frames as usize);
    out.push(export(&mut session, dir, 0)?);

    for index in 1..frames {
        if token.is_cancelled() {
            return Err("render gerak dibatalkan".to_string());
        }
        let azimuth = sample(motion, frames, index) as f32;
        let eval = session.eval(
            &format!(
                "cam = camera(fov=40) | frame(hero, fill=0.78, az={azimuth:.3}, el={:.3})",
                motion.elevation
            ),
            false,
        );
        if !eval.rendered {
            return Err(format!("frame {}: {}", index + 1, eval.summary));
        }
        out.push(export(&mut session, dir, index)?);
    }
    Ok(out)
}

/// The generated still camera, plus the render statement that sets the size and
/// tone. Mirrors `jolteon::import_script` so a motion frame matches the poster.
fn framing(width: u32, height: u32, azimuth: f32, elevation: f32) -> String {
    format!(
        "env(\"studio_3point\", ev=0.0, rot=25)\n\
         cam = camera(fov=40) | frame(hero, fill=0.78, az={azimuth:.3}, el={elevation:.3})\n\
         render(engine=\"fast\", res=({width}, {height}), tone=\"agx\", bloom=0.03, strict=false)\n"
    )
}

/// The value the frame interpolates to: seconds for a pose, degrees for an
/// orbit. A single-frame sweep sits at the range's start.
fn sample(motion: &ShotMotion, frames: u64, index: u64) -> f64 {
    let t = if frames <= 1 {
        0.0
    } else {
        index as f64 / (frames - 1) as f64
    };
    motion.from + (motion.to - motion.from) * t
}

fn export(session: &mut Session, dir: &Path, index: u64) -> Result<PathBuf, String> {
    let path = dir.join(format!("frame-{:04}.png", index + 1));
    session.export_png_to_path(&path)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn orbit(from: Option<f64>, to: Option<f64>) -> MotionRequest {
        MotionRequest {
            kind: "orbit".to_string(),
            from,
            to,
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
    fn a_sweep_samples_both_ends_inclusive() {
        let motion = ShotMotion {
            kind: "orbit".to_string(),
            from: 0.0,
            to: 360.0,
            file_id: "doc_glb".to_string(),
            azimuth: 0.0,
            elevation: 18.0,
        };
        assert_eq!(sample(&motion, 3, 0), 0.0);
        assert_eq!(sample(&motion, 3, 1), 180.0);
        assert_eq!(sample(&motion, 3, 2), 360.0);
        assert_eq!(sample(&motion, 1, 0), 0.0, "one frame sits at the start");
    }
}
