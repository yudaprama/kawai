//! Still-image cutout lane — the engine behind the `media_cutout` agent tool
//! and op (feature "vision-ai").
//!
//! One Library still (png/jpg/jpeg/webp) becomes a transparent PNG: an
//! on-device MNN segmentation network answers a per-pixel foreground
//! probability, the lane multiplies it into the source's own alpha and stores
//! the result in the office Library. Inference runs through the SAME seam the
//! OCR and TTS stacks use (`ocr_rs::mnn::InferenceEngine`) — no ONNX Runtime,
//! no subprocess, no cloud call.
//!
//! Contracts:
//!
//! * **The model is a pinned artifact, not a guess.** The converted graph is
//!   committed at `tests/fixtures/selfie-segmentation.mnn`; its sha256 is
//!   recorded in [`MODEL_SHA256`] and verified on every load. At runtime the
//!   file resolves through `KAWAI_CUTOUT_MODEL` (a path override, the smoke's
//!   seam) → the shared model store (`kawai_paths::find_model`). A missing
//!   model is a guidance error naming the file, never a surprise download.
//! * **The tensor contract is the one proven by the conversion spike**
//!   (MNNConvert 3.6.2, 2026-12-20): input `pixel_values` = NCHW
//!   `[1, 3, 256, 256]`, RGB in `0..=1`, the whole source stretched to the
//!   model's square (the MediaPipe convention — the mask covers the source
//!   one-to-one on the way out); output `alphas` = `[1, 1, 256, 256]`
//!   foreground probabilities already in `0..=1` (sigmoid in-graph), upscaled
//!   bilinearly back over the source.
//! * **The runtime predicate is [`supported`], not the Cargo feature** (same
//!   rule as `media_edit`): desktop-only until Android MNN memory and model
//!   delivery are decided, and always off in a web-bearing process.

use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use sha2::Digest;

use kawai_office::store::{self, ArtifactKind};

/// The converted segmentation graph (MediaPipe selfie segmentation, 256×256,
/// Apache-2.0 — see `concat/src/crates/concat-vision/models/NOTICE.md` for the
/// upstream attribution).
pub const MODEL_FILENAME: &str = "selfie-segmentation.mnn";

/// sha256 of [`MODEL_FILENAME`] as converted by MNNConvert 3.6.2. Verified on
/// every load, so a corrupted or substituted file never runs.
pub const MODEL_SHA256: &str =
    "d7f377f8f03f5ff534579cf7d6876bc622af982f39e546e172b89a5684435c40";

/// Returned instead of cutting out when the process cannot run the lane.
pub const UNSUPPORTED_MESSAGE: &str = "image cutout is not available in this build";

/// The model's fixed input edge.
const MODEL_SIZE: u32 = 256;

/// Still extensions a cutout source may name.
pub const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "webp"];

/// Whether this process can cut out: the feature is linked AND the process is
/// neither the web server nor a mobile build.
pub fn supported() -> bool {
    cfg!(all(
        feature = "vision-ai",
        not(feature = "web"),
        not(target_os = "android"),
        not(target_os = "ios"),
    ))
}

/// Resolves the segmentation model: `KAWAI_CUTOUT_MODEL` (explicit file path —
/// the smoke's seam) → the shared model store. A miss is a guidance error
/// naming the file, never a download.
pub fn resolve_model_path() -> Result<PathBuf, String> {
    if let Some(path) = kawai_paths::from_env("KAWAI_CUTOUT_MODEL") {
        if path.is_file() {
            return Ok(path);
        }
    }
    kawai_paths::find_model(MODEL_FILENAME).ok_or_else(|| {
        format!(
            "cutout model not found: install {MODEL_FILENAME} in the model store \
             (~/.kawai/models/ or the app models dir), sha256 {MODEL_SHA256}"
        )
    })
}

/// A cutout request (camelCase on the wire).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CutoutRequest {
    /// Library id of a stored still (png/jpg/jpeg/webp).
    pub file_id: String,
    /// Output file name (always stored as `.png`; default `<source>-cutout`).
    pub name: Option<String>,
}

/// Everything the tool and the op need for the flat envelope.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CutoutOutcome {
    pub file_id: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub width: u32,
    pub height: u32,
    /// Fraction of the output whose alpha is at least half (the subject, at
    /// the 0.5 cut) — a cheap sanity signal for the caller: near 0 or near 1
    /// means the picture had no clear person.
    pub foreground_frac: f64,
    pub elapsed_ms: u64,
    pub note: Option<String>,
}

/// `name` with any extension replaced by `.png`, or the source stem +
/// `-cutout.png`.
fn output_name(name: Option<&str>, source_name: &str) -> String {
    let stem_of = |text: &str| match text.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem.to_string(),
        _ => text.to_string(),
    };
    match name.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => format!("{}.png", stem_of(name)),
        None => format!("{}-cutout.png", stem_of(source_name)),
    }
}

fn ext_in(ext: &str, list: &[&str]) -> bool {
    list.contains(&ext)
}

/// sha256 of `bytes`, lowercase hex.
fn sha256_hex(bytes: &[u8]) -> String {
    let digest = sha2::Sha256::digest(bytes);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

/// Loads the engine, verifying the pinned sha256 first: a corrupted or
/// substituted file never runs. One MNN session per cutout: the model is
/// 453 KB and the session build is a few milliseconds, so a per-call load
/// keeps "install the model, retry" working without a restart — a cached
/// engine would pin a missing-model error forever.
fn load_engine(model_path: &Path) -> Result<ocr_rs::mnn::InferenceEngine, String> {
    let model_bytes = std::fs::read(model_path)
        .map_err(|e| format!("read {}: {e}", model_path.display()))?;
    let actual = sha256_hex(&model_bytes);
    if actual != MODEL_SHA256 {
        return Err(format!(
            "cutout model hash mismatch at {}: expected {MODEL_SHA256}, got {actual}",
            model_path.display()
        ));
    }
    tracing::debug!(model = %model_path.display(), "media_cutout: MNN model in use");
    ocr_rs::mnn::InferenceEngine::from_buffer(&model_bytes, None)
        .map_err(|e| format!("cutout engine load: {e}"))
}

/// The heavy half, on the blocking pool: decode → 256×256 NCHW planes → MNN
/// inference → alpha multiply → RGBA PNG bytes. Returns
/// `(png, width, height, foreground_frac)`.
fn render_cutout(model_path: &Path, source: &[u8]) -> Result<(Vec<u8>, u32, u32, f64), String> {
    use image::imageops::FilterType;

    let engine = load_engine(model_path)?;
    let decoded = image::load_from_memory(source).map_err(|e| format!("decode still: {e}"))?;
    let (width, height) = (decoded.width(), decoded.height());
    if width == 0 || height == 0 {
        return Err("decode still: empty image".to_string());
    }

    // In: RGB planes in 0..=1, the source stretched to the model's square.
    let small = image::imageops::resize(&decoded.to_rgb8(), MODEL_SIZE, MODEL_SIZE, FilterType::Triangle);
    let plane = (MODEL_SIZE * MODEL_SIZE) as usize;
    let mut input = vec![0.0f32; plane * 3];
    for (index, pixel) in small.pixels().enumerate() {
        let image::Rgb([r, g, b]) = *pixel;
        input[index] = f32::from(r) / 255.0;
        input[plane + index] = f32::from(g) / 255.0;
        input[plane * 2 + index] = f32::from(b) / 255.0;
    }

    let out_len = engine
        .output_shape()
        .iter()
        .product::<usize>()
        .max(plane);
    let mut output = vec![0.0f32; out_len];
    engine
        .run_raw(&input, &mut output)
        .map_err(|e| format!("cutout inference: {e}"))?;

    // Out: one foreground-probability plane; the mask covers the whole source.
    let mask: image::GrayImage =
        image::GrayImage::from_raw(MODEL_SIZE, MODEL_SIZE, output[..plane].iter().map(|&p| (p.clamp(0.0, 1.0) * 255.0 + 0.5) as u8).collect())
            .ok_or_else(|| "cutout inference: mask is the wrong size".to_string())?;
    let mask_full = image::imageops::resize(&mask, width, height, FilterType::Triangle);

    // Alpha = the model's foreground probability × the source's own alpha, so
    // a still that already had transparency keeps it and soft edges survive.
    let mut rgba = decoded.to_rgba8();
    let mut subject = 0usize;
    for (pixel, mask_pixel) in rgba.pixels_mut().zip(mask_full.pixels()) {
        let alpha = f32::from(pixel.0[3]) / 255.0 * f32::from(mask_pixel.0[0]) / 255.0;
        pixel.0[3] = (alpha * 255.0 + 0.5) as u8;
        if pixel.0[3] >= 128 {
            subject += 1;
        }
    }
    let foreground_frac = subject as f64 / f64::from(width * height);

    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(rgba)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|e| format!("encode cutout png: {e}"))?;
    Ok((png, width, height, foreground_frac))
}

/// Cuts the subject out of a Library still, storing a transparent PNG.
pub async fn cutout(user_id: &str, request: CutoutRequest) -> Result<CutoutOutcome, String> {
    let started = Instant::now();
    if !supported() {
        return Err(UNSUPPORTED_MESSAGE.to_string());
    }
    if request.file_id.is_empty() {
        return Err("fileId is required".to_string());
    }
    let (path, info) = store::resolve(user_id, &request.file_id)?;
    if !ext_in(&info.ext, IMAGE_EXTS) {
        return Err(format!(
            "cutout needs a still image (png/jpg/jpeg/webp), got .{}",
            info.ext
        ));
    }
    let name = output_name(request.name.as_deref(), &info.original_name);
    let source =
        std::fs::read(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let model_path = resolve_model_path()?;

    let (png, width, height, foreground_frac) =
        tokio::task::spawn_blocking(move || render_cutout(&model_path, &source))
            .await
            .map_err(|e| format!("cutout task: {e}"))??;

    let size_bytes = png.len() as u64;
    let file = store::import_as(
        user_id,
        &name,
        &png,
        ArtifactKind::for_ext("png"),
        "media_cutout",
        None,
    )?;
    let file_link = file.id.clone();
    let pct = (foreground_frac * 100.0).round() as u64;
    Ok(CutoutOutcome {
        file_id: file.id,
        file_name: file.original_name,
        size_bytes,
        width,
        height,
        foreground_frac,
        elapsed_ms: started.elapsed().as_millis() as u64,
        note: Some(format!(
            "Latar dihapus ({width}×{height}, {pct}% subjek) tersimpan di Library — kawai-file://{file_link}"
        )),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_name_defaults_to_the_source_stem() {
        assert_eq!(output_name(None, "foto keluarga.jpg"), "foto keluarga-cutout.png");
        assert_eq!(output_name(None, "noext"), "noext-cutout.png");
    }

    #[test]
    fn output_name_forces_the_png_extension() {
        assert_eq!(output_name(Some("karakter.png"), "src.jpg"), "karakter.png");
        assert_eq!(output_name(Some("karakter.jpg"), "src.jpg"), "karakter.png");
        assert_eq!(output_name(Some("  "), "src.jpg"), "src-cutout.png");
    }

    #[test]
    fn only_stills_are_accepted() {
        assert!(ext_in("png", IMAGE_EXTS));
        assert!(ext_in("jpg", IMAGE_EXTS));
        assert!(ext_in("jpeg", IMAGE_EXTS));
        assert!(ext_in("webp", IMAGE_EXTS));
        assert!(!ext_in("mp4", IMAGE_EXTS));
        assert!(!ext_in("md", IMAGE_EXTS));
        assert!(!ext_in("gif", IMAGE_EXTS));
    }

    #[test]
    fn the_missing_model_is_a_guidance_error_naming_the_file() {
        // No KAWAI_CUTOUT_MODEL, no model store in the test root: the resolve
        // must refuse with the filename + sha, never a download.
        let err = resolve_model_path().err().expect("no model in tests");
        assert!(err.contains(MODEL_FILENAME), "{err}");
        assert!(err.contains(MODEL_SHA256), "{err}");
    }
}
