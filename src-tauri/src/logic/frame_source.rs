//! One frame-source registry for every generator lane.
//!
//! A stored `fileId` — a PNG from Jolteon/Clipen/media_title/Civitai, a video
//! clip, or a 3D mesh — resolves to a [`FrameSource`] that yields
//! [`kawai_frame::RgbaFrame`] at normalized time `t ∈ 0..=1`. One set of
//! [`FrameTransform`]s (zoom, pan, rotate, opacity, alpha-over overlay) and one
//! PNG writer sit behind every source, so `motion.rs` and `video.rs` never
//! branch on which engine produced the asset (`PLAN-concat-editor.md` §5.1).

use std::path::{Path, PathBuf};

use kawai_frame::{FrameTransform, RgbaFrame};
use tokio_util::sync::CancellationToken;

use crate::logic::storyboard::ShotMotion;
#[cfg(test)]
use crate::logic::storyboard::MotionTransform;

/// Still images any generator lane can land in the office Library.
pub const IMAGE_EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "webp", "gif"];
/// Video containers the in-process FFmpeg seam can seek and decode.
pub const VIDEO_EXTENSIONS: [&str; 4] = ["mp4", "webm", "mov", "m4v"];
/// Meshes the desktop Jolteon renderer can import.
pub const MESH_EXTENSIONS: [&str; 4] = ["glb", "gltf", "obj", "stl"];

/// What kind of asset a stored `fileId` points at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssetKind {
    Image,
    Video,
    Mesh,
}

/// Resolves a Library filename's extension to one of the three source kinds.
pub fn classify_ext(ext: &str) -> Option<AssetKind> {
    let ext = ext.trim().to_ascii_lowercase();
    if IMAGE_EXTENSIONS.contains(&ext.as_str()) {
        Some(AssetKind::Image)
    } else if VIDEO_EXTENSIONS.contains(&ext.as_str()) {
        Some(AssetKind::Video)
    } else if MESH_EXTENSIONS.contains(&ext.as_str()) {
        Some(AssetKind::Mesh)
    } else {
        None
    }
}

/// One resolved source, opened once per shot sweep. `render(t, width, height)`
/// produces the base frame at normalized time `t` before transforms and
/// overlay compositing; the caller applies [`transform_at`] uniformly.
pub trait FrameSource: Send {
    fn render(
        &mut self,
        t: f64,
        width: u32,
        height: u32,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<RgbaFrame, String>;
}

/// A still image decoded once, then transformed per frame.
struct StillSource {
    frame: RgbaFrame,
}

impl FrameSource for StillSource {
    fn render(
        &mut self,
        _t: f64,
        _width: u32,
        _height: u32,
        _cancelled: &dyn Fn() -> bool,
    ) -> Result<RgbaFrame, String> {
        Ok(self.frame.clone())
    }
}

/// A video clip sampled at `from..to` seconds through the shared in-process
/// FFmpeg seam.
#[cfg(feature = "media-edit")]
struct VideoSource {
    path: PathBuf,
    from: f64,
    to: f64,
}

#[cfg(feature = "media-edit")]
impl FrameSource for VideoSource {
    fn render(
        &mut self,
        t: f64,
        width: u32,
        height: u32,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<RgbaFrame, String> {
        if cancelled() {
            return Err("render frame gerak dibatalkan".to_string());
        }
        let seconds = self.from + (self.to - self.from) * t;
        let pixels = media_codec::decode_video_frame_at(&self.path, seconds, width, height)?;
        RgbaFrame::from_rgba(width, height, pixels)
    }
}

/// A stored 3D mesh swept through the desktop Jolteon renderer (`pose` samples
/// a rigged `.glb`, `orbit` sweeps the camera). Only constructed where the
/// renderer is linked.
#[cfg(feature = "jolteon")]
struct MeshSource {
    path: PathBuf,
    motion: ShotMotion,
    /// `orbit` imports once and re-evaluates the camera per frame, sharing the
    /// cached BVH and baked environment.
    session: Option<jolteon_dsl::Session>,
}

#[cfg(feature = "jolteon")]
impl MeshSource {
    fn framing(width: u32, height: u32, azimuth: f32, elevation: f32) -> String {
        format!(
            "env(\"studio_3point\", ev=0.0, rot=25)\n\
             cam = camera(fov=40) | frame(hero, fill=0.78, az={azimuth:.3}, el={elevation:.3})\n\
             render(engine=\"fast\", res=({width}, {height}), tone=\"agx\", bloom=0.03, strict=false)\n"
        )
    }

    fn export(session: &mut jolteon_dsl::Session) -> Vec<u8> {
        session.export_png()
    }
}

#[cfg(feature = "jolteon")]
impl FrameSource for MeshSource {
    fn render(
        &mut self,
        t: f64,
        width: u32,
        height: u32,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<RgbaFrame, String> {
        if cancelled() {
            return Err("render frame gerak dibatalkan".to_string());
        }
        let png = match self.motion.kind.as_str() {
            "pose" => {
                let bytes = std::fs::read(&self.path)
                    .map_err(|e| format!("gagal membaca model: {e}"))?;
                let at = self.motion.from + (self.motion.to - self.motion.from) * t;
                let bake = crate::logic::glb_pose::bake(&bytes, at, None)?.ok_or_else(|| {
                    format!(
                        "{} carries no skin and no animation to pose",
                        self.motion.file_id
                    )
                })?;
                let mut session = jolteon_dsl::Session::new();
                session
                    .load_bytes("hero", "glb", &bake.glb)
                    .map_err(|e| format!("model load: {e}"))?;
                let script = Self::framing(width, height, self.motion.azimuth, self.motion.elevation);
                let eval = session.eval(&script, false);
                if !eval.rendered {
                    return Err(format!("frame: {}", eval.summary));
                }
                Self::export(&mut session)
            }
            "orbit" => {
                let path_text = self.path.to_string_lossy().replace('\\', "/");
                if path_text.contains('"') {
                    return Err("the stored model's path contains a quote; rename the file".to_string());
                }
                if self.session.is_none() {
                    let mut session = jolteon_dsl::Session::new();
                    let script = format!(
                        "import(\"{path_text}\", as=\"hero\")\n{}",
                        Self::framing(width, height, self.motion.from as f32, self.motion.elevation)
                    );
                    let eval = session.eval(&script, false);
                    if !eval.rendered {
                        return Err(eval.summary);
                    }
                    self.session = Some(session);
                }
                let session = self.session.as_mut().expect("orbit session");
                let azimuth = self.motion.from + (self.motion.to - self.motion.from) * t;
                let script = format!(
                    "cam = camera(fov=40) | frame(hero, fill=0.78, az={azimuth:.3}, el={:.3})",
                    self.motion.elevation
                );
                let eval = session.eval(&script, false);
                if !eval.rendered {
                    return Err(format!("frame: {}", eval.summary));
                }
                Self::export(session)
            }
            other => return Err(format!("unknown mesh motion \"{other}\"")),
        };
        RgbaFrame::decode(&png)
    }
}

/// Opens the source named by `motion` against this user's office Library.
pub fn open(
    user_id: &str,
    motion: &ShotMotion,
) -> Result<Box<dyn FrameSource>, String> {
    let (path, info) = kawai_office::store::resolve(user_id, &motion.file_id)?;
    let ext = Path::new(&info.original_name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let kind = classify_ext(&ext).ok_or_else(|| {
        format!(
            "{} is a .{ext} file — frame sources are images ({}), videos ({}) or meshes ({})",
            motion.file_id,
            IMAGE_EXTENSIONS.join("/"),
            VIDEO_EXTENSIONS.join("/"),
            MESH_EXTENSIONS.join("/")
        )
    })?;
    match (kind, motion.kind.as_str()) {
        (AssetKind::Image, "kenburns" | "zoom" | "pan" | "rotate" | "transform") => {
            let bytes = std::fs::read(&path).map_err(|e| format!("gagal membaca gambar: {e}"))?;
            Ok(Box::new(StillSource {
                frame: RgbaFrame::decode(&bytes)?,
            }))
        }
        (AssetKind::Video, "video" | "kenburns" | "zoom" | "pan" | "rotate" | "transform") => {
            #[cfg(feature = "media-edit")]
            {
                let info = media_codec::probe(&path)?;
                Ok(Box::new(VideoSource {
                    path,
                    from: motion.from.max(0.0),
                    to: if motion.to > motion.from {
                        motion.to.min(info.duration_secs.max(motion.from))
                    } else {
                        info.duration_secs
                    },
                }))
            }
            #[cfg(not(feature = "media-edit"))]
            {
                let _ = path;
                Err("video frame sources need the in-process media-codec build".to_string())
            }
        }
        (AssetKind::Mesh, "pose" | "orbit") => {
            #[cfg(feature = "jolteon")]
            {
                Ok(Box::new(MeshSource {
                    path,
                    motion: motion.clone(),
                    session: None,
                }))
            }
            #[cfg(not(feature = "jolteon"))]
            {
                let _ = path;
                Err(
                    "render 3D hanya tersedia di aplikasi desktop — gunakan imageFileId \
                     atau file video dari Library"
                        .to_string(),
                )
            }
        }
        (kind, motion_kind) => Err(format!(
            "motion \"{motion_kind}\" does not apply to this {:?} source ({})",
            kind, motion.file_id
        )),
    }
}

/// Interpolated frame transform at normalized time `t ∈ 0..=1`.
/// Structured transforms carry every knob; legacy `kenburns`/`from`/`to`
/// manifests stay valid and produce the same slow zoom as before.
pub fn transform_at(motion: &ShotMotion, t: f64) -> Result<FrameTransform, String> {
    let t = t.clamp(0.0, 1.0);
    let lerp = |from: f64, to: f64| from + (to - from) * t;
    let transform = if let Some(spec) = &motion.transform {
        FrameTransform {
            zoom: lerp(spec.zoom_from, spec.zoom_to),
            pan_x: lerp(spec.pan_x_from, spec.pan_x_to),
            pan_y: lerp(spec.pan_y_from, spec.pan_y_to),
            rotate_deg: lerp(spec.rotate_from, spec.rotate_to),
            opacity: spec.opacity,
        }
    } else {
        match motion.kind.as_str() {
            "kenburns" | "zoom" => FrameTransform {
                zoom: lerp(motion.from, motion.to),
                ..Default::default()
            },
            "pan" => FrameTransform {
                pan_x: lerp(motion.from, motion.to),
                ..Default::default()
            },
            "rotate" => FrameTransform {
                rotate_deg: lerp(motion.from, motion.to),
                ..Default::default()
            },
            _ => FrameTransform::default(),
        }
    };
    transform.validate()?;
    Ok(transform)
}

/// Renders `frames` PNGs for one shot into `dir`, in playback order.
/// Cancellation is checked between frames; a cancelled sweep returns an error
/// and the caller sweeps the scratch directory.
pub async fn render_sweep(
    user_id: &str,
    motion: &ShotMotion,
    width: u32,
    height: u32,
    frames: u64,
    dir: &Path,
    token: CancellationToken,
) -> Result<Vec<PathBuf>, String> {
    let motion = motion.clone();
    let dir = dir.to_path_buf();
    let owner = user_id.to_string();
    kawai_heavy::run(&token, None, move |cancelled| {
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("gagal membuat direktori frame: {e}"))?;
        let mut source = open(&owner, &motion)?;
        let overlay: Option<RgbaFrame> = match &motion.overlay_file_id {
            Some(file_id) => {
                let (path, _) = kawai_office::store::resolve(&owner, file_id)?;
                let bytes = std::fs::read(&path)
                    .map_err(|e| format!("gagal membaca overlay {file_id}: {e}"))?;
                Some(RgbaFrame::decode(&bytes)?.resize(width, height)?)
            }
            None => None,
        };
        let count = frames.max(1);
        let mut out = Vec::with_capacity(count as usize);
        for index in 0..count {
            if cancelled() {
                return Err("render frame gerak dibatalkan".to_string());
            }
            let t = if count <= 1 {
                0.0
            } else {
                index as f64 / (count - 1) as f64
            };
            let base = source.render(t, width, height, cancelled)?;
            let transform = transform_at(&motion, t)?;
            let mut frame = if transform == FrameTransform::default() {
                base.resize(width, height)?
            } else {
                transform.apply(&base, width, height)?
            };
            if let Some(layer) = &overlay {
                frame.composite(layer, 0, 0);
            }
            let path = dir.join(format!("frame-{:04}.png", index + 1));
            std::fs::write(&path, frame.to_png()?)
                .map_err(|e| format!("gagal menulis frame: {e}"))?;
            out.push(path);
        }
        Ok(out)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn motion(kind: &str, from: f64, to: f64) -> ShotMotion {
        ShotMotion {
            kind: kind.to_string(),
            from,
            to,
            file_id: "f".to_string(),
            azimuth: 22.0,
            elevation: 18.0,
            transform: None,
            overlay_file_id: None,
        }
    }

    #[test]
    fn classify_ext_covers_every_lane() {
        assert_eq!(classify_ext("PNG"), Some(AssetKind::Image));
        assert_eq!(classify_ext("webp"), Some(AssetKind::Image));
        assert_eq!(classify_ext("mp4"), Some(AssetKind::Video));
        assert_eq!(classify_ext("glb"), Some(AssetKind::Mesh));
        assert_eq!(classify_ext("pdf"), None);
    }

    #[test]
    fn legacy_kenburns_transform_interpolates_zoom() {
        let m = motion("kenburns", 1.0, 1.2);
        assert!((transform_at(&m, 0.0).unwrap().zoom - 1.0).abs() < 1e-9);
        assert!((transform_at(&m, 0.5).unwrap().zoom - 1.1).abs() < 1e-9);
        assert!((transform_at(&m, 1.0).unwrap().zoom - 1.2).abs() < 1e-9);
    }

    #[test]
    fn structured_transform_interpolates_every_knob() {
        let mut m = motion("transform", 0.0, 0.0);
        m.transform = Some(MotionTransform {
            zoom_from: 1.0,
            zoom_to: 2.0,
            pan_x_from: 0.0,
            pan_x_to: 1.0,
            pan_y_from: -1.0,
            pan_y_to: 1.0,
            rotate_from: 0.0,
            rotate_to: 90.0,
            opacity: 0.5,
        });
        let mid = transform_at(&m, 0.5).unwrap();
        assert!((mid.zoom - 1.5).abs() < 1e-9);
        assert!((mid.pan_x - 0.5).abs() < 1e-9);
        assert!((mid.pan_y - 0.0).abs() < 1e-9);
        assert!((mid.rotate_deg - 45.0).abs() < 1e-9);
        assert!((mid.opacity - 0.5).abs() < 1e-9);
    }
}
