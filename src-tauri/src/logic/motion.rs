//! Motion shots — a storyboard shot's still becomes a MOVING shot at video
//! time.
//!
//! The storyboard resolves the request once (`storyboard::ShotMotion` rides the
//! manifest); this module does the two jobs that make the still move:
//!
//! * **`resolve`** — validate a shot's `motion` request and turn it into the
//!   concrete range the manifest carries. Called at storyboard time, where a
//!   bad range can still fail the shot instead of a video encode minutes later.
//! * **`render_frames`** — render the frame sweep into a SCRATCH directory at
//!   encode time. Frames never land in the office Library: a 3 s shot at 24 fps
//!   is 72 PNGs, and storing them would bury the Library and cost more than the
//!   clip itself. The still stays the shot's poster frame.
//!
//! Three kinds, two engines:
//!
//! * `kenburns` — a slow zoom across the shot's own Library image (the classic
//!   documentary push-in over a photograph). The source is decoded ONCE and
//!   each frame is a centered crop at the interpolated zoom, bilinearly
//!   resampled to the frame size. Needs NO renderer — this is the one motion
//!   that works on Android (and everywhere else), and the whole reason the
//!   module compiles unconditionally.
//! * `pose` — sample a rigged `.glb`'s clip across `from`..`to` seconds (the
//!   frames of a BoneDry walking/talking export). Each frame is a pose-bake, so
//!   each frame is its own import. Jolteon-gated.
//! * `orbit` — sweep the generated camera's azimuth across `from`..`to`
//!   degrees. ONE import, then a camera-only re-eval per frame: the session
//!   reuses its cached BVH and baked environment, so a frame costs a render,
//!   not a re-parse. Jolteon-gated.
//!
//! The 3D engine is blocking (`render_scene_with_cache` has no cancel hook), so
//! every sweep runs on one `spawn_blocking` task and checks the token between
//! frames — a cancel stops at the next frame instead of after the shot.

use std::path::{Path, PathBuf};

use tokio_util::sync::CancellationToken;

#[cfg(feature = "jolteon")]
use jolteon_dsl::Session;

use crate::logic::storyboard::{MotionRequest, ShotMotion};
#[cfg(feature = "jolteon")]
use crate::logic::jolteon;
use crate::logic::glb_pose;
use kawai_office::store;

/// Meshes the renderer can import — the same set `media_3d_render` accepts.
const MESH_EXTENSIONS: [&str; 4] = ["glb", "gltf", "obj", "stl"];

/// Images `kenburns` can sweep — exactly the decoders the shared `image`
/// feature set compiles (the same declaration office_oxide carries). A `.gif`
/// in the Library is a valid artifact but not decodable here, so it is refused
/// with the supported set instead of failing at frame time.
const IMAGE_EXTENSIONS: [&str; 4] = ["png", "jpg", "jpeg", "webp"];

/// Validate a shot's motion request against the stored file it names.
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
            if IMAGE_EXTENSIONS.contains(&ext.as_str()) {
                return Err(format!(
                    "{file_id} is an image — the only image motion is \"kenburns\" (a slow \
                     zoom); \"pose\" sweeps a rigged .glb"
                ));
            }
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
            if IMAGE_EXTENSIONS.contains(&ext.as_str()) {
                return Err(format!(
                    "{file_id} is an image — the only image motion is \"kenburns\" (a slow \
                     zoom); \"orbit\" sweeps a stored model"
                ));
            }
            if !MESH_EXTENSIONS.contains(&ext.as_str()) {
                return Err(format!(
                    "{file_id} is a .{ext} file — the renderer reads {}",
                    MESH_EXTENSIONS.join(" / ")
                ));
            }
            orbit_range(request, azimuth)?
        }
        "kenburns" => {
            if !IMAGE_EXTENSIONS.contains(&ext.as_str()) {
                return Err(format!(
                    "\"kenburns\" zooms a stored IMAGE ({}) — {file_id} is a .{ext}; a model \
                     moves via \"pose\"/\"orbit\"",
                    IMAGE_EXTENSIONS.join(" / ")
                ));
            }
            kenburns_range(request)?
        }
        other => {
            return Err(format!(
                "unknown motion kind \"{other}\" — use \"pose\" (sample a rigged .glb), \
                 \"orbit\" (sweep the camera), or \"kenburns\" (zoom a stored image)"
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

/// The Ken Burns zoom sweep: `from`/`to` are zoom FACTORS — 1.0× is the
/// untouched frame, larger crops tighter. Defaults to the classic slow
/// push-in (1.0× → 1.2×); zooming OUT (`to` < `from`, start tight, widen) is
/// allowed.
fn kenburns_range(request: &MotionRequest) -> Result<(f64, f64), String> {
    const MIN_ZOOM: f64 = 1.0;
    const MAX_ZOOM: f64 = 4.0;
    let from = request.from.unwrap_or(1.0);
    let to = request.to.unwrap_or(1.2);
    for (name, value) in [("from", from), ("to", to)] {
        if !(MIN_ZOOM..=MAX_ZOOM).contains(&value) {
            return Err(format!(
                "motion \"kenburns\" zoom {name}={value:.2}× is outside \
                 {MIN_ZOOM}–{MAX_ZOOM}× — 1.0× is the untouched frame"
            ));
        }
    }
    if (to - from).abs() < 0.01 {
        return Err(format!(
            "motion \"kenburns\" sweeps {from:.2}×→{to:.2}× — widen `from`/`to` to at least \
             0.01× of zoom"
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
    let (path, _info) = store::resolve(request.user_id, &request.motion.file_id)
        .map_err(|e| format!("model file {}: {e}", request.motion.file_id))?;
    let motion = request.motion.clone();
    let dir = request.dir.to_path_buf();
    let (width, height, frames) = (request.width, request.height, request.frames.max(1));

    tokio::task::spawn_blocking(move || {
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("gagal membuat direktori frame: {e}"))?;
        match motion.kind.as_str() {
            "kenburns" => kenburns_frames(&path, &motion, width, height, frames, &dir, &token),
            "pose" | "orbit" => {
                renderer_frames(&path, &motion, width, height, frames, &dir, &token)
            }
            other => Err(format!("unknown motion kind \"{other}\"")),
        }
    })
    .await
    .map_err(|e| format!("render frame gerak gagal: {e}"))?
}

/// Ken Burns sweep: a slow zoom across the shot's own Library image — the one
/// motion that needs no renderer, so it runs on Android too. The source is
/// decoded once; each frame is a centered crop at the interpolated zoom,
/// resampled to the frame size and encoded as a PNG.
fn kenburns_frames(
    path: &Path,
    motion: &ShotMotion,
    width: u32,
    height: u32,
    frames: u64,
    dir: &Path,
    token: &CancellationToken,
) -> Result<Vec<PathBuf>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("gagal membaca gambar: {e}"))?;
    let src = image::load_from_memory(&bytes)
        .map_err(|e| format!("gambar tidak bisa dibaca: {e}"))?
        .to_rgba8();
    let mut out = Vec::with_capacity(frames as usize);
    for index in 0..frames {
        if token.is_cancelled() {
            return Err("render gerak dibatalkan".to_string());
        }
        let zoom = sample(motion, frames, index);
        let rgba = sample_zoom(&src, zoom, width, height);
        out.push(export_rgba(&rgba, width, height, dir, index)?);
    }
    Ok(out)
}

/// Centered crop of `src` at `zoom`, bilinearly resampled to
/// `width`×`height`.
///
/// The source IS the shot still — its aspect equals the frame's, so a centered
/// window at any zoom keeps that aspect and the resample is a straight map of
/// the window onto the output grid. At zoom 1.0 with matching sizes this is
/// the identity; edge clamping keeps the corners inside the image.
fn sample_zoom(src: &image::RgbaImage, zoom: f64, width: u32, height: u32) -> Vec<u8> {
    let (sw, sh) = src.dimensions();
    let win_w = ((sw as f64 / zoom).round() as u32).clamp(1, sw);
    let win_h = ((sh as f64 / zoom).round() as u32).clamp(1, sh);
    let x0 = sw.saturating_sub(win_w) / 2;
    let y0 = sh.saturating_sub(win_h) / 2;
    let mut out = vec![0u8; (width as usize) * (height as usize) * 4];
    for oy in 0..height {
        // Output pixel center → window coordinate → source coordinate
        // (continuous; minus 0.5 turns a pixel-center coordinate into the
        // corner convention floor/frac sample between).
        let sy = (oy as f64 + 0.5) * (win_h as f64 / height as f64) + y0 as f64 - 0.5;
        let sy0 = sy.floor();
        let fy = sy - sy0;
        let ya = (sy0 as i64).clamp(0, sh as i64 - 1) as u32;
        let yb = (sy0 as i64 + 1).clamp(0, sh as i64 - 1) as u32;
        for ox in 0..width {
            let sx = (ox as f64 + 0.5) * (win_w as f64 / width as f64) + x0 as f64 - 0.5;
            let sx0 = sx.floor();
            let fx = sx - sx0;
            let xa = (sx0 as i64).clamp(0, sw as i64 - 1) as u32;
            let xb = (sx0 as i64 + 1).clamp(0, sw as i64 - 1) as u32;
            let base = ((oy as usize) * (width as usize) + (ox as usize)) * 4;
            for channel in 0..4 {
                let p00 = src.get_pixel(xa, ya)[channel] as f64;
                let p10 = src.get_pixel(xb, ya)[channel] as f64;
                let p01 = src.get_pixel(xa, yb)[channel] as f64;
                let p11 = src.get_pixel(xb, yb)[channel] as f64;
                let top = p00 + (p10 - p00) * fx;
                let bottom = p01 + (p11 - p01) * fx;
                let value = top + (bottom - top) * fy;
                out[base + channel] = value.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

/// Encode one RGBA buffer as the sweep's numbered frame PNG.
fn export_rgba(
    rgba: &[u8],
    width: u32,
    height: u32,
    dir: &Path,
    index: u64,
) -> Result<PathBuf, String> {
    let path = dir.join(format!("frame-{:04}.png", index + 1));
    let frame = image::RgbaImage::from_raw(width, height, rgba.to_vec())
        .ok_or_else(|| "ukuran buffer frame tidak cocok".to_string())?;
    let mut png = Vec::new();
    frame
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|e| format!("encode png: {e}"))?;
    std::fs::write(&path, png).map_err(|e| format!("gagal menulis frame: {e}"))?;
    Ok(path)
}

/// The renderer-backed sweep (`pose`/`orbit`) — feature-gated exactly like
/// `jolteon`, runtime-gated like every desktop-only tier.
#[cfg(feature = "jolteon")]
fn renderer_frames(
    path: &Path,
    motion: &ShotMotion,
    width: u32,
    height: u32,
    frames: u64,
    dir: &Path,
    token: &CancellationToken,
) -> Result<Vec<PathBuf>, String> {
    if !jolteon::supported() {
        return Err(jolteon::UNSUPPORTED_MESSAGE.to_string());
    }
    match motion.kind.as_str() {
        "pose" => pose_frames(path, motion, width, height, frames, dir, token),
        "orbit" => orbit_frames(path, motion, width, height, frames, dir, token),
        other => Err(format!("unknown motion kind \"{other}\"")),
    }
}

/// Without the renderer compiled in, only `kenburns` can sweep — `pose`/`orbit`
/// are refused with the lane's renderer message (the storyboard itself never
/// resolves them there).
#[cfg(not(feature = "jolteon"))]
fn renderer_frames(
    _path: &Path,
    _motion: &ShotMotion,
    _width: u32,
    _height: u32,
    _frames: u64,
    _dir: &Path,
    _token: &CancellationToken,
) -> Result<Vec<PathBuf>, String> {
    Err(
        "gerak pose/orbit butuh renderer desktop — gunakan \"kenburns\" (zoom gambar) di \
         build ini"
            .to_string(),
    )
}

/// Pose sweep: bake the rigged clip at each sampled time, import it, render.
#[cfg(feature = "jolteon")]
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
#[cfg(feature = "jolteon")]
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
#[cfg(feature = "jolteon")]
fn framing(width: u32, height: u32, azimuth: f32, elevation: f32) -> String {
    format!(
        "env(\"studio_3point\", ev=0.0, rot=25)\n\
         cam = camera(fov=40) | frame(hero, fill=0.78, az={azimuth:.3}, el={elevation:.3})\n\
         render(engine=\"fast\", res=({width}, {height}), tone=\"agx\", bloom=0.03, strict=false)\n"
    )
}

/// The value the frame interpolates to: seconds for a pose, degrees for an
/// orbit, a zoom factor for kenburns. A single-frame sweep sits at the range's
/// start.
fn sample(motion: &ShotMotion, frames: u64, index: u64) -> f64 {
    let t = if frames <= 1 {
        0.0
    } else {
        index as f64 / (frames - 1) as f64
    };
    motion.from + (motion.to - motion.from) * t
}

#[cfg(feature = "jolteon")]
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

    fn kenburns(from: Option<f64>, to: Option<f64>) -> MotionRequest {
        MotionRequest {
            kind: "kenburns".to_string(),
            from,
            to,
        }
    }

    /// A gradient image, `v = x + y * 4` per channel, so every pixel is
    /// distinct and interpolation values are hand-computable.
    fn gradient(w: u32, h: u32) -> image::RgbaImage {
        image::RgbaImage::from_fn(w, h, |x, y| {
            image::Rgba([(x + y * 4) as u8, (x + y * 4) as u8, (x + y * 4) as u8, 255])
        })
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

    #[test]
    fn sample_zoom_at_one_is_the_untouched_frame() {
        let src = gradient(4, 4);
        let out = sample_zoom(&src, 1.0, 4, 4);
        assert_eq!(out, src.into_raw(), "zoom 1.0 is the identity");
    }

    #[test]
    fn sample_zoom_tightens_to_the_center() {
        let src = gradient(4, 4);
        // Zoom 2.0 crops the centered 2×2 window (source pixels 1..2) back to
        // 4×4. Output pixel (2, 2) samples source coordinate 1.75 — a 0.75
        // blend of source pixels 1 and 2 on both axes: channels land on 9.
        let out = sample_zoom(&src, 2.0, 4, 4);
        let pixel = |x: u32, y: u32| -> [u8; 4] {
            let base = ((y as usize) * 4 + (x as usize)) * 4;
            out[base..base + 4].try_into().expect("pixel")
        };
        assert_eq!(pixel(2, 2), [9, 9, 9, 255], "center blends 5/6/9/10");
        // And output (0, 0) samples source 0.75 — 0.75 toward pixel 1: 3.75 → 4.
        assert_eq!(pixel(0, 0)[0], 4, "corner blends 0/1/4/5");
    }

    #[test]
    fn a_kenburns_sweep_encodes_every_frame_and_pushes_in() {
        let dir = std::env::temp_dir().join(format!("kawai-kenburns-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let src = gradient(8, 8);
        let path = dir.join("still.png");
        src.save(&path).expect("encode source png");

        let motion = ShotMotion {
            kind: "kenburns".to_string(),
            from: 1.0,
            to: 2.0,
            file_id: "doc_image".to_string(),
            azimuth: 0.0,
            elevation: 0.0,
        };
        let frames =
            kenburns_frames(&path, &motion, 8, 8, 3, &dir, &CancellationToken::new())
                .expect("sweep");
        assert_eq!(frames.len(), 3);
        assert!(
            frames.iter().enumerate().all(|(i, p)| {
                p.file_name().and_then(|n| n.to_str())
                    == Some(format!("frame-{:04}.png", i + 1).as_str())
            }),
            "numbered frames: {frames:?}"
        );

        // The first frame IS the untouched still; the last frame is zoomed.
        let first = image::open(&frames[0]).expect("decode").to_rgba8();
        assert_eq!(first.dimensions(), (8, 8));
        assert_eq!(*first.get_pixel(4, 4), *src.get_pixel(4, 4));
        let last = image::open(&frames[2]).expect("decode").to_rgba8();
        assert_ne!(*last.get_pixel(4, 4), *src.get_pixel(4, 4));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
