//! Standalone chroma-key and noise-reduction lanes for `builtin.generator`.
//!
//! Both reuse the exact definitions from the vendored `concat-effects`
//! catalogue: chroma key ports `concat.chroma-key`'s parameters and keying
//! math to CPU pixels (so a still works on Android too), and denoise renders
//! `concat.denoise`'s FFmpeg filter chain through the shared `media-codec`
//! seam. Timeline effects and these standalone lanes therefore agree on one
//! set of knobs (`PLAN-concat-editor.md` §3 Fase 3).

use std::collections::BTreeMap;
use std::time::Instant;

use concat_effects::Catalogue;
use kawai_frame::{FrameTransform, RgbaFrame};
use kawai_office::store::{self, ArtifactKind};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

/// Package defining the chroma-key knobs (and the CPU port's reference).
pub const CHROMA_PACKAGE: &str = "concat.chroma-key";
/// Package defining the audio denoise FFmpeg chain.
pub const DENOISE_PACKAGE: &str = "concat.denoise";

pub const UNSUPPORTED_MESSAGE: &str =
    "media effects are not available in this build";

/// Runtime gate: desktop builds with `media-fx`, never a web process.
pub fn supported() -> bool {
    cfg!(all(feature = "media-fx", not(feature = "web")))
}

/// Parameters of the CPU chroma key, defaults taken from the
/// `concat.chroma-key` manifest so both surfaces agree.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ChromaParams {
    /// Optional picked key colour `0xRRGGBB`. `None` auto-detects the green
    /// or blue screen from the picture, exactly like the shader's default.
    pub color: Option<u32>,
    /// How hard the screen is taken out (50–200%, default 100).
    pub strength: f64,
    /// How much darker than the key a screen patch may be (0–90%, default 50).
    pub shadows: f64,
    /// Which of the two other channels the screen is measured against (0–100%, default 50).
    pub balance: f64,
    /// Matte clipping floor (0–50%, default 10).
    pub clip_black: f64,
    /// Matte clipping ceiling (50–100%, default 85).
    pub clip_white: f64,
    /// Screen colour cast cleaned off the subject (0–100%, default 100).
    pub spill: f64,
}

impl Default for ChromaParams {
    fn default() -> Self {
        let defaults = manifest_defaults(CHROMA_PACKAGE);
        Self {
            color: None,
            strength: defaults.get("strength").copied().unwrap_or(100.0),
            shadows: defaults.get("shadows").copied().unwrap_or(50.0),
            balance: defaults.get("balance").copied().unwrap_or(50.0),
            clip_black: defaults.get("clip_black").copied().unwrap_or(10.0),
            clip_white: defaults.get("clip_white").copied().unwrap_or(85.0),
            spill: defaults.get("spill").copied().unwrap_or(100.0),
        }
    }
}

impl ChromaParams {
    pub fn validate(&self) -> Result<(), String> {
        let finite = [
            self.strength,
            self.shadows,
            self.balance,
            self.clip_black,
            self.clip_white,
            self.spill,
        ]
        .iter()
        .all(|f| f.is_finite());
        if !finite {
            return Err("chroma key parameters must be finite".to_string());
        }
        if !(50.0..=200.0).contains(&self.strength) {
            return Err("strength must be in 50..=200".to_string());
        }
        if !(0.0..=90.0).contains(&self.shadows) {
            return Err("shadows must be in 0..=90".to_string());
        }
        if !(0.0..=100.0).contains(&self.balance)
            || !(0.0..=100.0).contains(&self.spill)
            || !(0.0..=50.0).contains(&self.clip_black)
            || !(50.0..=100.0).contains(&self.clip_white)
            || self.clip_white <= self.clip_black + 1.0
        {
            return Err("chroma key balance/clip/spill values are out of range".to_string());
        }
        Ok(())
    }
}

fn manifest_defaults(id: &str) -> BTreeMap<String, f64> {
    Catalogue::builtin()
        .get(id)
        .map(|package| package.params_at(concat_effects::catalogue::At::Default))
        .unwrap_or_default()
}

/// Request for `media_chroma_key`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ChromaRequest {
    pub file_id: String,
    pub name: Option<String>,
    #[serde(flatten)]
    pub params: ChromaParams,
}

/// Flat, `kind`-tagged envelope for the chroma-key tool.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChromaOutcome {
    pub kind: &'static str,
    pub file_id: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub width: u32,
    pub height: u32,
    pub foreground_frac: f64,
    pub key_rgb: [u8; 3],
    pub elapsed_ms: u64,
    pub note: String,
}

/// Request for `media_denoise`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DenoiseRequest {
    pub file_id: String,
    pub name: Option<String>,
    /// Noise-reduction strength (0–100%, default from `concat.denoise`).
    pub strength: Option<f64>,
}

/// Flat, `kind`-tagged envelope for the denoise tool.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DenoiseOutcome {
    pub kind: &'static str,
    pub file_id: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub duration_secs: f64,
    pub filter: String,
    pub elapsed_ms: u64,
    pub note: String,
}

/// Renders `concat.denoise`'s FFmpeg chain for `strength` (0–100%).
/// Loading the chain from the effect catalogue keeps the standalone lane and
/// the Timeline effect on one noise-reduction definition.
pub fn denoise_chain(strength: f64) -> Result<String, String> {
    if !strength.is_finite() || !(0.0..=100.0).contains(&strength) {
        return Err("denoise strength must be in 0..=100".to_string());
    }
    let package = Catalogue::builtin().get(DENOISE_PACKAGE).ok_or_else(|| {
        format!("{DENOISE_PACKAGE} is missing from the effect catalogue")
    })?;
    let mut params = manifest_defaults(DENOISE_PACKAGE);
    params.insert("strength".to_string(), strength);
    package
        .ffmpeg_fragment(&params, 0)
        .map_err(|e| format!("render {DENOISE_PACKAGE} chain: {e}"))?
        .ok_or_else(|| format!("{DENOISE_PACKAGE} has no FFmpeg chain"))
}

/// Keys out a green or blue screen from a Library still, returning a
/// transparent PNG in the Library.
pub async fn chroma_key(user_id: &str, request: ChromaRequest) -> Result<ChromaOutcome, String> {
    if !supported() {
        return Err(UNSUPPORTED_MESSAGE.to_string());
    }
    request.params.validate()?;
    let owner = user_id.to_string();
    let token = CancellationToken::new();
    kawai_heavy::run(&token, None, move |cancelled| {
        chroma_key_blocking(&owner, request, cancelled)
    })
    .await
}

fn chroma_key_blocking(
    user_id: &str,
    request: ChromaRequest,
    cancelled: &dyn Fn() -> bool,
) -> Result<ChromaOutcome, String> {
    if cancelled() {
        return Err(kawai_heavy::CANCELLED.to_string());
    }
    let started = Instant::now();
    let (path, info) = store::resolve(user_id, &request.file_id)?;
    if !matches!(info.ext.as_str(), "png" | "jpg" | "jpeg" | "webp") {
        return Err(format!(
            "chroma key needs a still image (png/jpg/jpeg/webp), got .{}",
            info.ext
        ));
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("read image: {e}"))?;
    let frame = RgbaFrame::decode(&bytes)?;
    let (out, key_rgb, foreground_frac) = apply_chroma_key(&frame, &request.params);
    let name = output_name(request.name.as_deref(), &info.original_name, "chroma");
    let png = out.to_png()?;
    let file = store::import_as(
        user_id,
        &name,
        &png,
        ArtifactKind::for_ext("png"),
        "media_chroma_key",
        None,
    )?;
    Ok(ChromaOutcome {
        kind: "media_chroma",
        file_id: file.id,
        file_name: file.original_name,
        size_bytes: png.len() as u64,
        width: out.width(),
        height: out.height(),
        foreground_frac,
        key_rgb,
        elapsed_ms: started.elapsed().as_millis() as u64,
        note: "Kunci warna latar selesai — PNG transparan siap dipakai sebagai overlay atau shot."
            .to_string(),
    })
}

/// Cleans hum and hiss from a Library audio/video file using the
/// `concat.denoise` FFmpeg chain, storing the result as a WAV.
pub async fn denoise(user_id: &str, request: DenoiseRequest) -> Result<DenoiseOutcome, String> {
    if !supported() {
        return Err(UNSUPPORTED_MESSAGE.to_string());
    }
    let strength = request.strength.unwrap_or_else(|| {
        manifest_defaults(DENOISE_PACKAGE)
            .get("strength")
            .copied()
            .unwrap_or(50.0)
    });
    let chain = denoise_chain(strength)?;
    let owner = user_id.to_string();
    let token = CancellationToken::new();
    kawai_heavy::run(&token, None, move |cancelled| {
        denoise_blocking(&owner, request, chain, cancelled)
    })
    .await
}

fn denoise_blocking(
    user_id: &str,
    request: DenoiseRequest,
    chain: String,
    cancelled: &dyn Fn() -> bool,
) -> Result<DenoiseOutcome, String> {
    if cancelled() {
        return Err(kawai_heavy::CANCELLED.to_string());
    }
    let started = Instant::now();
    let (path, info) = store::resolve(user_id, &request.file_id)?;
    let summary = media_codec::probe(&path)?;
    if !summary.has_audio {
        return Err(format!(
            "denoise needs an audio track — .{} carries none",
            info.ext
        ));
    }
    let tmp = ScratchWav::new()?;
    media_codec::apply_audio_filter_to_file(&path, &tmp.0, &chain)?;
    let bytes = std::fs::read(&tmp.0).map_err(|e| format!("read filtered wav: {e}"))?;
    let name = output_name(request.name.as_deref(), &info.original_name, "denoised");
    let file = store::import_as(
        user_id,
        &name,
        &bytes,
        ArtifactKind::for_ext("wav"),
        "media_denoise",
        None,
    )?;
    Ok(DenoiseOutcome {
        kind: "media_denoise",
        file_id: file.id,
        file_name: file.original_name,
        size_bytes: bytes.len() as u64,
        duration_secs: summary.duration_secs,
        filter: chain,
        elapsed_ms: started.elapsed().as_millis() as u64,
        note: "Derau latar dibersihkan dengan filter FFmpeg yang sama dengan panel Timeline."
            .to_string(),
    })
}

/// RAII scratch WAV under `<data_root>/media-fx/`, swept on return.
struct ScratchWav(std::path::PathBuf);

impl ScratchWav {
    fn new() -> Result<Self, String> {
        static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = kawai_paths::data_root().join("media-fx");
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("create scratch dir {}: {e}", dir.display()))?;
        let serial = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(Self(
            dir.join(format!("denoise-{}-{serial}.wav", std::process::id())),
        ))
    }
}

impl Drop for ScratchWav {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn output_name(requested: Option<&str>, source: &str, suffix: &str) -> String {
    let stem = std::path::Path::new(source)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("media");
    let raw = requested.filter(|s| !s.trim().is_empty()).unwrap_or(stem);
    let stem = std::path::Path::new(raw)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(raw);
    let clean: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .take(60)
        .collect();
    let base = clean.trim_matches('-');
    let base = if base.is_empty() { "media" } else { base };
    let ext = if suffix == "denoised" { "wav" } else { "png" };
    if requested.is_some() {
        format!("{base}.{ext}")
    } else if base.ends_with(suffix) {
        format!("{base}.{ext}")
    } else {
        format!("{base}-{suffix}.{ext}")
    }
}

/// sRGB byte → linear light (matching the shader's `from_display`).
fn to_linear(byte: u8) -> f64 {
    let c = byte as f64 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn shares(rgb: [f64; 3]) -> [f64; 3] {
    let sum = (rgb[0] + rgb[1] + rgb[2]).max(1e-6);
    [rgb[0] / sum, rgb[1] / sum, rgb[2] / sum]
}

/// Dominant channel of the key colour: 0 = red, 1 = green, 2 = blue.
fn dominant(rgb: [f64; 3]) -> usize {
    if rgb[1] >= rgb[0] && rgb[1] >= rgb[2] {
        1
    } else if rgb[2] >= rgb[0] {
        2
    } else {
        0
    }
}

fn screenish(rgb: [f64; 3], green: bool) -> bool {
    let max = rgb[0].max(rgb[1]).max(rgb[2]);
    let over = if green {
        rgb[1] - rgb[0].max(rgb[2])
    } else {
        rgb[2] - rgb[0].max(rgb[1])
    };
    over > (0.4 * max).max(0.004)
}

/// How far `rgb` stands above the two other channels on `p` (the shader's
/// `excess`), controlled by the manifest's `balance` knob.
fn excess(rgb: [f64; 3], p: usize, balance: f64) -> f64 {
    let others = [0, 1, 2].into_iter().filter(|&i| i != p).collect::<Vec<_>>();
    let (a, b) = (rgb[others[0]], rgb[others[1]]);
    let (low, high) = (a.min(b), a.max(b));
    let mix = balance / 100.0 * 2.0;
    let other = if mix <= 1.0 {
        low + (high - low) * mix
    } else {
        high
    };
    (rgb[p] - other) / rgb[p].max(1e-4)
}

fn linear_key(params: &ChromaParams, frame: &RgbaFrame) -> [f64; 3] {
    if let Some(color) = params.color {
        let r = ((color >> 16) & 0xff) as u8;
        let g = ((color >> 8) & 0xff) as u8;
        let b = (color & 0xff) as u8;
        return [to_linear(r), to_linear(g), to_linear(b)];
    }
    // Auto-detect on a 16×16 grid: majority of strongly green vs strongly
    // blue cells, then the mean of the cells near it in chromaticity.
    let (w, h) = (frame.width(), frame.height());
    let mut greens = [0.0; 3];
    let mut blues = [0.0; 3];
    let mut g_count = 0usize;
    let mut b_count = 0usize;
    let mut seen = 0usize;
    let sample_cell = |gx: u32, gy: u32| -> Option<[f64; 3]> {
        let x = ((gx as f64 + 0.5) * w as f64 / 16.0) as u32;
        let y = ((gy as f64 + 0.5) * h as f64 / 16.0) as u32;
        if x >= w || y >= h {
            return None;
        }
        let pixel = frame.as_image().get_pixel(x, y);
        if pixel[3] < 128 {
            return None;
        }
        Some([
            to_linear(pixel[0]),
            to_linear(pixel[1]),
            to_linear(pixel[2]),
        ])
    };
    for gy in 0..16 {
        for gx in 0..16 {
            let Some(rgb) = sample_cell(gx, gy) else { continue };
            seen += 1;
            if screenish(rgb, true) {
                for c in 0..3 {
                    greens[c] += rgb[c];
                }
                g_count += 1;
            }
            if screenish(rgb, false) {
                for c in 0..3 {
                    blues[c] += rgb[c];
                }
                b_count += 1;
            }
        }
    }
    let green = g_count >= b_count;
    let count = if green { g_count } else { b_count };
    if count < 2.max((seen as f64 * 0.02) as usize) {
        // No screen found: keep the picture whole by returning a key colour
        // that no pixel can match.
        return [0.0; 3];
    }
    let sum = if green { greens } else { blues };
    let mean = [sum[0] / count as f64, sum[1] / count as f64, sum[2] / count as f64];
    let first = shares(mean);
    let mut near = [0.0; 3];
    let mut near_count = 0usize;
    for gy in 0..16 {
        for gx in 0..16 {
            let Some(rgb) = sample_cell(gx, gy) else { continue };
            if !screenish(rgb, green) {
                continue;
            }
            let s = shares(rgb);
            let dist = ((s[0] - first[0]).powi(2)
                + (s[1] - first[1]).powi(2)
                + (s[2] - first[2]).powi(2))
            .sqrt();
            if dist < 0.12 {
                for c in 0..3 {
                    near[c] += rgb[c];
                }
                near_count += 1;
            }
        }
    }
    if near_count >= 1 {
        [
            near[0] / near_count as f64,
            near[1] / near_count as f64,
            near[2] / near_count as f64,
        ]
    } else {
        mean
    }
}

fn to_srgb_byte(linear: f64) -> u8 {
    let c = linear.max(0.0);
    let encoded = if c <= 0.0031308 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (encoded.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// CPU port of `concat.chroma-key`'s matte + despill. Returns the transparent
/// RGBA frame, the detected/picked linear key colour in sRGB bytes, and the
/// foreground share at the half-alpha cut. Pure — tested without any Library.
pub fn apply_chroma_key(
    frame: &RgbaFrame,
    params: &ChromaParams,
) -> (RgbaFrame, [u8; 3], f64) {
    let key = linear_key(params, frame);
    let p = dominant(key);
    let key_excess = excess(key, p, params.balance).max(1e-4);
    let black = params.clip_black / 100.0;
    let white = (params.clip_white / 100.0).max(black + 0.01);
    let shadow_floor = 1.0 - params.shadows / 100.0;
    let spill = params.spill / 100.0;
    let (w, h) = (frame.width(), frame.height());
    let mut out = vec![0u8; (w as usize) * (h as usize) * 4];
    let mut foreground = 0usize;

    for y in 0..h {
        for x in 0..w {
            let idx = ((y as usize) * (w as usize) + (x as usize)) * 4;
            let src = &frame.pixels()[idx..idx + 4];
            let mut rgb = [
                to_linear(src[0]),
                to_linear(src[1]),
                to_linear(src[2]),
            ];
            // 5×5 binomial smoothing (sigma ≈ 1 px), as in the shader's matte.
            let weights = [1.0, 4.0, 6.0, 4.0, 1.0];
            let mut smooth = [0.0; 3];
            let mut total = 0.0;
            for dy in -2i32..=2 {
                let sy = (y as i32 + dy).clamp(0, h as i32 - 1) as u32;
                for dx in -2i32..=2 {
                    let sx = (x as i32 + dx).clamp(0, w as i32 - 1) as u32;
                    let wt = weights[(dx + 2) as usize] * weights[(dy + 2) as usize];
                    let pixel = frame.as_image().get_pixel(sx, sy);
                    smooth[0] += to_linear(pixel[0]) * wt;
                    smooth[1] += to_linear(pixel[1]) * wt;
                    smooth[2] += to_linear(pixel[2]) * wt;
                    total += wt;
                }
            }
            for c in 0..3 {
                smooth[c] /= total;
            }
            // Local shadow allowance: a darker patch of screen still keys out.
            let local = excess(smooth, p, params.balance);
            let reach = if local / key_excess >= shadow_floor - 0.15 {
                local.max(1e-4)
            } else {
                key_excess
            };
            let raw = 1.0 - (params.strength / 100.0) * local / reach;
            let matte = ((raw - black) / (white - black)).clamp(0.0, 1.0);
            let alpha = matte * (src[3] as f64 / 255.0);
            if alpha >= 0.5 {
                foreground += 1;
            }

            // Despill: pull the screen's dominant channel toward the other two
            // by the matte's screen share, then restore the removed light.
            let others = [0, 1, 2].into_iter().filter(|&i| i != p).collect::<Vec<_>>();
            let keep = (rgb[others[0]] + rgb[others[1]]) * 0.5;
            let removed = (rgb[p] - keep).max(0.0) * spill * (1.0 - matte);
            rgb[p] = (rgb[p] - removed).max(0.0);
            let restore = (removed * 0.5 * (params.spill / 100.0)) * matte;
            for c in 0..3 {
                rgb[c] += restore;
            }
            out[idx] = to_srgb_byte(rgb[0]);
            out[idx + 1] = to_srgb_byte(rgb[1]);
            out[idx + 2] = to_srgb_byte(rgb[2]);
            out[idx + 3] = (alpha * 255.0).round() as u8;
        }
    }
    let key_rgb = key.map(to_srgb_byte);
    let result = RgbaFrame::from_rgba(w, h, out).expect("chroma output dimensions");
    let foreground_frac = foreground as f64 / (w as f64 * h as f64).max(1.0);
    (result, key_rgb, foreground_frac)
}

/// Keeps `FrameTransform` in the frame-source vocabulary for callers that
/// want to place the keyed PNG over another shot.
pub fn overlay_transform() -> FrameTransform {
    FrameTransform::default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::RgbaImage;

    fn frame_with(f: impl Fn(u32, u32) -> [u8; 4]) -> RgbaFrame {
        let (w, h) = (16u32, 16u32);
        let mut img = RgbaImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                img.put_pixel(x, y, image::Rgba(f(x, y)));
            }
        }
        RgbaFrame::from_image(img)
    }

    #[test]
    fn denoise_chain_comes_from_the_concat_denoise_package() {
        let chain = denoise_chain(50.0).expect("chain");
        assert!(chain.contains("afftdn"), "{chain}");
        assert_ne!(chain, denoise_chain(100.0).expect("chain 100"));
        assert!(denoise_chain(-1.0).is_err());
    }

    #[test]
    fn chroma_key_removes_a_green_screen_and_keeps_the_subject() {
        let src = frame_with(|x, _| {
            if x < 8 {
                [0, 255, 0, 255]
            } else {
                [200, 60, 40, 255]
            }
        });
        let (out, key, frac) = apply_chroma_key(&src, &ChromaParams::default());
        assert_eq!(key, [0, 255, 0]);
        assert!(out.pixels()[3] < 32, "green screen alpha should be near zero");
        assert!(
            out.pixels()[8 * 4 + 3] > 220,
            "subject alpha should stay solid"
        );
        assert!((frac - 0.5).abs() < 0.05, "foreground share {frac}");
    }

    #[test]
    fn chroma_key_honors_a_picked_blue_key_colour() {
        let src = frame_with(|x, _| {
            if x < 8 {
                [0, 40, 240, 255]
            } else {
                [220, 90, 50, 255]
            }
        });
        let params = ChromaParams {
            color: Some(0x0028_f0),
            ..Default::default()
        };
        let (out, key, _) = apply_chroma_key(&src, &params);
        assert_eq!(key, [0, 40, 240]);
        assert!(out.pixels()[3] < 32);
        assert!(out.pixels()[8 * 4 + 3] > 220);
    }
}
