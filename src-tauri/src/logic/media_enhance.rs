//! Still-image enhance lane — the engine behind the `media_enhance` agent
//! tool and op (feature "vision-ai").
//!
//! One Library still is restored and enlarged through an on-device MNN
//! network (Real-ESRGAN's compact general x4 model) — no ONNX Runtime, no
//! subprocess, no cloud call. The whole frame at once is more memory than a
//! restore wants and a shape accelerators compile for badly, so the frame is
//! cut into fixed 256-px tiles, each run with a 16-px margin of its
//! neighbours around it so the seams do not show, and the answers are pasted
//! back; the tiling below is the port of `concat-vision`'s proven
//! `enhance.rs` (the pure half the plan keeps; its ONNX Runtime `WindowRunner`
//! becomes the MNN one here).
//!
//! Contracts:
//!
//! * **The model is a pinned artifact** (`tests/fixtures/realesr-general-x4v3.mnn`,
//!   sha256 in [`MODEL_SHA256`], verified on every load; upstream BSD-3-Clause,
//!   pinned via `concat/models/manifest.toml`). Runtime resolution is
//!   `KAWAI_ENHANCE_MODEL` → the shared model store; a missing model is a
//!   guidance error naming the file, never a download.
//! * **The tensor contract is the one proven by the conversion spike**
//!   (MNNConvert 3.6.2): input `input` = NCHW `[1, 3, 288, 288]`, RGB in
//!   `0..=1`, the window with its edge repeated past the picture's edge; the
//!   graph's sides are dynamic, so the engine runs through `run_dynamic_raw`
//!   and answers `[1, 3, 1152, 1152]` — values slightly past `0..=1` are
//!   clamped on paste, exactly like the ONNX path does.
//! * **Enlarge is bounded.** Nothing comes out past 2K (`MAX_LONG`×
//!   `MAX_SHORT`): a picture already past it is restored at its own size.
//!   The model's 4× answer is averaged down to the exact asked size, and
//!   `strength` blends it back towards a bicubic enlargement of the original,
//!   so the restoration arrives without waxing every pore.
//! * **The runtime predicate is [`supported`], not the Cargo feature** (same
//!   rule as `media_cutout`): desktop-only, always off in a web-bearing
//!   process.

use std::path::{Path, PathBuf};
use std::time::Instant;

use image::imageops::FilterType;
use serde::{Deserialize, Serialize};
use sha2::Digest;

use kawai_office::store::{self, ArtifactKind};

/// The converted restoration network (Real-ESRGAN general x4 v3, BSD-3-Clause).
pub const MODEL_FILENAME: &str = "realesr-general-x4v3.mnn";

/// sha256 of [`MODEL_FILENAME`] as converted by MNNConvert 3.6.2. Verified on
/// every load, so a corrupted or substituted file never runs.
pub const MODEL_SHA256: &str =
    "beb3a0768daaa8f83a4b536d07b4057f0ab74697a14e03042e6c2c1e6551f537";

/// Returned instead of enhancing when the process cannot run the lane.
pub const UNSUPPORTED_MESSAGE: &str = "image enhance is not available in this build";

/// How much larger the model's answer is than what it read.
pub const SCALE: u32 = 4;
/// The square of source pixels one run restores.
pub const CORE: u32 = 256;
/// The margin of neighbouring pixels read around a tile and thrown away
/// after, so the tile's edge is restored knowing what is past it.
pub const PAD: u32 = 16;
/// The square the model actually reads: the tile and its margin.
pub const WINDOW: u32 = CORE + 2 * PAD;
/// The longest side Enhance will make: 2K's. A picture already past it is
/// restored at its own size rather than enlarged.
pub const MAX_LONG: u32 = 2560;
/// The shorter side's limit, 2K's 1440.
pub const MAX_SHORT: u32 = 1440;
/// The smallest step a scale is asked in.
pub const SCALE_STEP: f32 = 0.05;

/// Still extensions an enhance source may name.
pub const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "webp"];

/// Whether this process can enhance: the feature is linked AND the process is
/// neither the web server nor a mobile build.
pub fn supported() -> bool {
    cfg!(all(
        feature = "vision-ai",
        not(feature = "web"),
        not(target_os = "android"),
        not(target_os = "ios"),
    ))
}

/// Resolves the restoration model: `KAWAI_ENHANCE_MODEL` (explicit file path —
/// the smoke's seam) → the shared model store. A miss is a guidance error
/// naming the file, never a download.
pub fn resolve_model_path() -> Result<PathBuf, String> {
    if let Some(path) = kawai_paths::from_env("KAWAI_ENHANCE_MODEL") {
        if path.is_file() {
            return Ok(path);
        }
    }
    kawai_paths::find_model(MODEL_FILENAME).ok_or_else(|| {
        format!(
            "enhance model not found: install {MODEL_FILENAME} in the model store \
             (~/.kawai/models/ or the app models dir), sha256 {MODEL_SHA256}"
        )
    })
}

/// One tile: a rectangle of source pixels restored in one run. Every tile but
/// the last in a row or column is [`CORE`] square.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tile {
    /// Left edge, in source pixels.
    pub x: u32,
    /// Top edge, in source pixels.
    pub y: u32,
    /// Width, in source pixels: [`CORE`], or what is left of the row.
    pub width: u32,
    /// Height, in source pixels: [`CORE`], or what is left of the column.
    pub height: u32,
}

/// The tiles of a `width` by `height` picture, row by row: they cover it
/// exactly, and no pixel is in two. Empty for an empty picture.
pub fn tiles(width: u32, height: u32) -> Vec<Tile> {
    let mut tiles = Vec::new();
    let mut y = 0;
    while y < height {
        let mut x = 0;
        while x < width {
            tiles.push(Tile {
                x,
                y,
                width: CORE.min(width - x),
                height: CORE.min(height - y),
            });
            x += CORE;
        }
        y += CORE;
    }
    tiles
}

/// `scale` on the [`SCALE_STEP`] grid, rounded down so it never steps past
/// the limit it was clamped to.
fn on_grid(scale: f32) -> f32 {
    ((scale / SCALE_STEP) + 1e-3).floor() * SCALE_STEP
}

/// The most a `width` by `height` picture may be enlarged: as far as 2K on
/// both sides allows, never past the model's own four times, never under once.
pub fn max_scale(width: u32, height: u32) -> f32 {
    let (long, short) = (width.max(height), width.min(height));
    if long == 0 || short == 0 {
        return SCALE as f32;
    }
    let most = (MAX_LONG as f32 / long as f32)
        .min(MAX_SHORT as f32 / short as f32)
        .min(SCALE as f32);
    most.max(1.0)
}

/// Auto: twice, or as much as 2K leaves when that is less.
pub fn auto_scale(width: u32, height: u32) -> f32 {
    max_scale(width, height).min(2.0)
}

/// How many times larger a `width` by `height` picture comes out when the
/// caller asked for `asked`: zero, negative or NaN is Auto, otherwise the ask
/// on the [`SCALE_STEP`] grid, held between once and [`max_scale`].
pub fn scale_of(asked: f32, width: u32, height: u32) -> f32 {
    if asked.is_nan() || asked <= 0.0 {
        return auto_scale(width, height);
    }
    let most = max_scale(width, height);
    // The top of the slider is the limit itself, which is off the grid.
    if asked >= most - SCALE_STEP / 2.0 {
        return most;
    }
    on_grid(asked + 1e-4).clamp(1.0, most)
}

/// The size a `width` by `height` picture comes out at `scale`: each side
/// rounded and made even, which a video encoder wants, and never under 2.
pub fn size_at(width: u32, height: u32, scale: f32) -> (u32, u32) {
    let side = |length: u32| {
        let scaled = (length as f32 * scale.max(1.0)).round() as u32;
        (scaled & !1).max(2)
    };
    (side(width), side(height))
}

/// The model's input for one tile: the [`WINDOW`] square around it as three
/// planes of `0..=1`, red then green then blue, row-major. Past the picture's
/// edge the edge pixel repeats, which is what a restoration network expects to
/// see there.
pub fn window_planes(frame: &image::RgbaImage, tile: Tile) -> Vec<f32> {
    let (fw, fh) = (frame.width() as i64, frame.height() as i64);
    let side = WINDOW as usize;
    let mut planes = vec![0f32; 3 * side * side];
    for wy in 0..side {
        let sy = (tile.y as i64 + wy as i64 - PAD as i64).clamp(0, fh - 1) as u32;
        for wx in 0..side {
            let sx = (tile.x as i64 + wx as i64 - PAD as i64).clamp(0, fw - 1) as u32;
            let pixel = frame.get_pixel(sx, sy).0;
            for (c, value) in pixel.iter().take(3).enumerate() {
                planes[(c * side + wy) * side + wx] = f32::from(*value) / 255.0;
            }
        }
    }
    planes
}

/// The model's answer for one tile — three planes of [`WINDOW`] * [`SCALE`]
/// square, red then green then blue — pasted into `out`, which is the source
/// picture's size times [`SCALE`]. The margin is dropped: only the tile's own
/// pixels, enlarged, land. Values past `0..=1` are clamped.
pub fn paste(out: &mut image::RgbaImage, tile: Tile, answer: &[f32]) -> Result<(), String> {
    let side = (WINDOW * SCALE) as usize;
    if answer.len() != 3 * side * side {
        return Err(format!(
            "enhance: the model answered {} values for a tile, not {}",
            answer.len(),
            3 * side * side
        ));
    }
    let (tw, th) = ((tile.width * SCALE) as usize, (tile.height * SCALE) as usize);
    let (ox, oy) = ((tile.x * SCALE) as usize, (tile.y * SCALE) as usize);
    let margin = (PAD * SCALE) as usize;
    for y in 0..th {
        for x in 0..tw {
            let base = ((y + margin) * side + (x + margin)) as usize;
            out.put_pixel(
                (ox + x) as u32,
                (oy + y) as u32,
                image::Rgba([
                    (answer[base].clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
                    (answer[side * side + base].clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
                    (answer[2 * side * side + base].clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
                    255,
                ]),
            );
        }
    }
    Ok(())
}

/// `frame` enlarged to `width` by `height` with a Catmull-Rom bicubic filter —
/// the picture as an ordinary resize gives it, which is what `strength`
/// blends the model's answer towards. The `image` crate's `CatmullRom` is the
/// same filter the ported original hand-rolled.
pub fn resize_bicubic(
    frame: &image::RgbaImage,
    width: u32,
    height: u32,
) -> image::RgbaImage {
    image::imageops::resize(frame, width, height, FilterType::CatmullRom)
}

/// `frame` shrunk (or grown) to `width` by `height` with a box filter at any
/// ratio: a shrink averages every pixel it drops, so the model's 4× answer
/// comes down to the exact asked size keeping the restoration, dropping only
/// the pixels. Ported from the original's `area_resize`.
pub fn area_resize(frame: &image::RgbaImage, width: u32, height: u32) -> image::RgbaImage {
    let (fw, fh) = (frame.width() as usize, frame.height() as usize);
    if fw == 0 || fh == 0 || width == 0 || height == 0 {
        return image::RgbaImage::new(width, height);
    }
    let (ow, oh) = (width as usize, height as usize);
    // For each output sample along one side, the source span it covers.
    let span = |from: usize, to: usize| -> Vec<(usize, usize)> {
        (0..to)
            .map(|i| {
                let start = i as f64 * from as f64 / to as f64;
                let end = (i + 1) as f64 * from as f64 / to as f64;
                (start.floor() as usize, (end.ceil() as usize).max(start.floor() as usize + 1))
            })
            .collect()
    };
    let across = span(fw, ow);
    let down = span(fh, oh);
    let mut out = image::RgbaImage::new(width, height);
    for y in 0..oh {
        let (y0, y1) = down[y];
        for x in 0..ow {
            let (x0, x1) = across[x];
            let count = ((x1 - x0) * (y1 - y0)) as f32;
            let mut sum = [0f32; 4];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let pixel = frame.get_pixel(sx as u32, sy as u32).0;
                    for (s, value) in sum.iter_mut().zip(pixel) {
                        *s += f32::from(value);
                    }
                }
            }
            out.put_pixel(
                x as u32,
                y as u32,
                image::Rgba([
                    ((sum[0] / count + 0.5) as u8).clamp(0, 255),
                    ((sum[1] / count + 0.5) as u8).clamp(0, 255),
                    ((sum[2] / count + 0.5) as u8).clamp(0, 255),
                    ((sum[3] / count + 0.5) as u8).clamp(0, 255),
                ]),
            );
        }
    }
    out
}

/// `strength` of the way from `plain` to `enhanced`, pixel by pixel: 0 is
/// `plain`, 1 is `enhanced`. The two must be one size.
pub fn blend(
    enhanced: &image::RgbaImage,
    plain: &image::RgbaImage,
    strength: f32,
) -> image::RgbaImage {
    let strength = strength.clamp(0.0, 1.0);
    let mut out = enhanced.clone();
    for (out_pixel, plain_pixel) in out.pixels_mut().zip(plain.pixels()) {
        for (channel, plain_value) in out_pixel.0.iter_mut().zip(plain_pixel.0) {
            let e = f32::from(*channel);
            let p = f32::from(plain_value);
            *channel = ((e + (p - e) * strength) + 0.5).clamp(0.0, 255.0) as u8;
        }
    }
    out
}

/// An enhance request (camelCase on the wire).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EnhanceRequest {
    /// Library id of a stored still (png/jpg/jpeg/webp).
    pub file_id: String,
    /// Enlargement asked, in hundredths (`2` = twice, `0`/absent = Auto).
    pub scale: Option<f64>,
    /// How much of the restoration survives against the plain enlargement,
    /// `0..=1` (default 0.8: most of the restore, some texture left in).
    pub strength: Option<f64>,
    /// Output file name (always stored as `.png`; default `<source>-enhanced`).
    pub name: Option<String>,
}

/// Everything the tool and the op need for the flat envelope.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnhanceOutcome {
    pub file_id: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub width: u32,
    pub height: u32,
    pub source_width: u32,
    pub source_height: u32,
    pub scale: f64,
    pub strength: f64,
    pub tiles: usize,
    pub elapsed_ms: u64,
    pub note: Option<String>,
}

fn ext_in(ext: &str, list: &[&str]) -> bool {
    list.contains(&ext)
}

/// `name` with any extension replaced by `.png`, or the source stem +
/// `-enhanced.png`.
fn output_name(name: Option<&str>, source_name: &str) -> String {
    let stem_of = |text: &str| match text.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem.to_string(),
        _ => text.to_string(),
    };
    match name.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => format!("{}.png", stem_of(name)),
        None => format!("{}-enhanced.png", stem_of(source_name)),
    }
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

/// Loads the engine, verifying the pinned sha256 first. One MNN session per
/// enhance: a cached engine would pin a missing-model error forever.
fn load_engine(model_path: &Path) -> Result<ocr_rs::mnn::InferenceEngine, String> {
    let model_bytes = std::fs::read(model_path)
        .map_err(|e| format!("read {}: {e}", model_path.display()))?;
    let actual = sha256_hex(&model_bytes);
    if actual != MODEL_SHA256 {
        return Err(format!(
            "enhance model hash mismatch at {}: expected {MODEL_SHA256}, got {actual}",
            model_path.display()
        ));
    }
    tracing::debug!(model = %model_path.display(), "media_enhance: MNN model in use");
    ocr_rs::mnn::InferenceEngine::from_buffer(&model_bytes, None)
        .map_err(|e| format!("enhance engine load: {e}"))
}

/// The heavy half, on the blocking pool: tile → window planes → MNN → paste →
/// exact-size area downscale → strength blend. Returns the finished RGBA.
fn render_enhance(
    model_path: &Path,
    source: image::RgbaImage,
    scale: f32,
    strength: f32,
) -> Result<(image::RgbaImage, usize), String> {
    let engine = load_engine(model_path)?;
    let (sw, sh) = (source.width(), source.height());
    let (fw4, fh4) = (
        sw.checked_mul(SCALE).ok_or("enhance: picture too large to enlarge")?,
        sh.checked_mul(SCALE).ok_or("enhance: picture too large to enlarge")?,
    );
    let mut restored = image::RgbaImage::new(fw4, fh4);
    let tile_list = tiles(sw, sh);
    for tile in &tile_list {
        let planes = window_planes(&source, *tile);
        let (answer, shape) = engine
            .run_dynamic_raw(&planes, &[1, 3, WINDOW as usize, WINDOW as usize])
            .map_err(|e| format!("enhance inference: {e}"))?;
        if shape != [1, 3, (WINDOW * SCALE) as usize, (WINDOW * SCALE) as usize] {
            return Err(format!("enhance inference: answered {shape:?}, not a 4x window"));
        }
        paste(&mut restored, *tile, &answer)?;
    }

    let (ow, oh) = size_at(sw, sh, scale);
    let answer = if (ow, oh) == (fw4, fh4) {
        restored
    } else {
        area_resize(&restored, ow, oh)
    };
    let plain = resize_bicubic(&source, ow, oh);
    Ok((blend(&answer, &plain, strength), tile_list.len()))
}

/// Enhances a Library still, storing an opaque PNG.
pub async fn enhance(user_id: &str, request: EnhanceRequest) -> Result<EnhanceOutcome, String> {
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
            "enhance needs a still image (png/jpg/jpeg/webp), got .{}",
            info.ext
        ));
    }
    let name = output_name(request.name.as_deref(), &info.original_name);
    let bytes = std::fs::read(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let model_path = resolve_model_path()?;

    let decoded = image::load_from_memory(&bytes)
        .map_err(|e| format!("decode still: {e}"))?
        .to_rgba8();
    let (sw, sh) = (decoded.width(), decoded.height());
    let scale = scale_of(request.scale.unwrap_or(0.0) as f32, sw, sh);
    let strength = request.strength.unwrap_or(0.8).clamp(0.0, 1.0) as f32;

    let (finished, tile_count) =
        tokio::task::spawn_blocking(move || render_enhance(&model_path, decoded, scale, strength))
            .await
            .map_err(|e| format!("enhance task: {e}"))??;

    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(finished)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|e| format!("encode enhanced png: {e}"))?;
    let (width, height) = size_at(sw, sh, scale);
    let size_bytes = png.len() as u64;
    let file = store::import_as(
        user_id,
        &name,
        &png,
        ArtifactKind::for_ext("png"),
        "media_enhance",
        None,
    )?;
    let file_link = file.id.clone();
    Ok(EnhanceOutcome {
        file_id: file.id,
        file_name: file.original_name,
        size_bytes,
        width,
        height,
        source_width: sw,
        source_height: sh,
        scale: scale as f64,
        strength: strength as f64,
        tiles: tile_count,
        elapsed_ms: started.elapsed().as_millis() as u64,
        note: Some(format!(
            "Dipulihkan {sw}×{sh} → {width}×{height} ({scale:.2}×, kekuatan {:.0}%, {tile_count} ubin) \
             tersimpan di Library — kawai-file://{file_link}",
            strength * 100.0
        )),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_cover_the_picture_exactly() {
        let all = tiles(500, 656);
        // ceil(500/256)=2 across, ceil(656/256)=3 down → 6 tiles.
        assert_eq!(all.len(), 6, "{all:?}");
        let area: u64 = all
            .iter()
            .map(|tile| u64::from(tile.width) * u64::from(tile.height))
            .sum();
        assert_eq!(area, 500 * 656, "no pixel in two, none lost");
        assert_eq!(all[0], Tile { x: 0, y: 0, width: 256, height: 256 });
        assert_eq!(all[1], Tile { x: 256, y: 0, width: 244, height: 256 });
    }

    #[test]
    fn scale_semantics_are_grid_and_bounded() {
        // Auto is twice, or what 2K leaves.
        assert_eq!(auto_scale(500, 656), 2.0);
        assert!((max_scale(1920, 1080) - 1.333333).abs() < 1e-4);
        // Past 2K: restored at its own size.
        assert_eq!(max_scale(3840, 2160), 1.0);
        assert_eq!(scale_of(0.0, 500, 656), 2.0);
        assert_eq!(scale_of(-1.0, 500, 656), 2.0);
        // On the grid, clamped: an absurd ask lands on max_scale — the
        // slider's top — which for 500×656 is 2K's 2.88, not Auto's 2.0.
        assert!((scale_of(1.37, 500, 656) - 1.35).abs() < 1e-4);
        assert!((scale_of(9.0, 500, 656) - 2.8804).abs() < 1e-3);
        assert!((scale_of(9.0, 500, 656) - max_scale(500, 656)).abs() < 1e-5);
        assert_eq!(scale_of(9.0, 3840, 2160), 1.0);
    }

    #[test]
    fn output_sides_are_even_and_positive() {
        assert_eq!(size_at(501, 333, 2.0), (1002, 666));
        // Rounded then made even, never under 2.
        assert_eq!(size_at(3, 5, 1.0), (2, 4));
    }

    #[test]
    fn area_resize_averages_every_pixel_it_drops() {
        let mut frame = image::RgbaImage::new(4, 4);
        for y in 0..4 {
            for x in 0..4 {
                let value = if y < 2 { 0u8 } else { 200u8 };
                frame.put_pixel(x, y, image::Rgba([value, value, value, 255]));
            }
        }
        let half = area_resize(&frame, 2, 2);
        // Each output row averages two source rows: 0..100, 200..100? rows 0-1
        // average to 0, rows 2-3 stay 200.
        assert_eq!(half.get_pixel(0, 0).0[0], 0);
        assert_eq!(half.get_pixel(0, 1).0[0], 200);
        let grown = area_resize(&frame, 8, 8);
        assert_eq!(grown.width(), 8);
    }

    #[test]
    fn the_missing_model_is_a_guidance_error_naming_the_file() {
        let err = resolve_model_path().err().expect("no model in tests");
        assert!(err.contains(MODEL_FILENAME), "{err}");
        assert!(err.contains(MODEL_SHA256), "{err}");
    }
}
