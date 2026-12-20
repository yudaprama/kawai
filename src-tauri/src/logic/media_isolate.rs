//! Voice-isolation lane — the engine behind the `media_isolate` agent tool
//! and op (features "vision-ai" + "media-edit").
//!
//! One Library audio clip splits into its singing and everything else, as two
//! WAVs that add back up to the song: the vocals are the song's spectrum under
//! a vocal mask, and the accompaniment is the song less them, sample for
//! sample — so nothing is lost from both stems, and what lies above the
//! networks' hearing stays with the rest. Inference is Deezer's Spleeter,
//! two stems (MIT), through the SAME on-device MNN seam as the other vision
//! lanes (`ocr_rs::mnn::InferenceEngine`) — no ONNX Runtime, no subprocess,
//! no cloud call. The DSP below is the port of `concat-speech`'s proven
//! `vocals.rs` (its streaming FFmpeg decoder becomes one in-memory decode
//! through the media-codec seam; desktop MVP accepts the memory that costs).
//!
//! The networks' contract (proven by the conversion spike, MNNConvert 3.6.2):
//! input `x` = magnitudes `[2, 1, 512, 1024]` f32 (two channels, 512 frames,
//! the low 1024 bins of a 4096-point STFT at 44.1 kHz — up to 11 kHz — f32),
//! output `y` = the same shape, the stem's magnitude. The graph's channel
//! dim is dynamic, so the engine runs through `run_dynamic_raw`. The two
//! answers make a ratio mask, as Spleeter makes it; blocks of 512 frames are
//! worked side by side, each answering 448 frames and fading into the next
//! over 64.
//!
//! Both model files are pinned artifacts (`tests/fixtures/spleeter-2stems-*.mnn`,
//! sha256 below, verified on every load); runtime resolution is
//! `KAWAI_ISOLATE_MODEL_DIR` (a directory holding both files — the smoke's
//! seam) → the shared model store. A missing model is a guidance error naming
//! the files, never a download. The runtime predicate is [`supported`]:
//! desktop-only, always off in a web-bearing process.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use serde::{Deserialize, Serialize};
use sha2::Digest;

use kawai_office::store::{self, ArtifactKind};

/// The two converted U-Nets (Deezer Spleeter two-stems, MIT, sherpa-onnx
/// export), as converted by MNNConvert 3.6.2.
pub const VOCALS_MODEL_FILENAME: &str = "spleeter-2stems-vocals.mnn";
pub const ACCOMPANIMENT_MODEL_FILENAME: &str = "spleeter-2stems-accompaniment.mnn";

/// sha256 of the two model files. Verified on every load.
pub const VOCALS_MODEL_SHA256: &str =
    "5650513650e047a972a27d9beeb1cce896cdf16e0d4fead32e0f192ad9795aee";
pub const ACCOMPANIMENT_MODEL_SHA256: &str =
    "069501c22868beea256f7767a5edb271613e9c07185dbbecd6cb2851f1d0cbe2";

/// Returned instead of isolating when the process cannot run the lane.
pub const UNSUPPORTED_MESSAGE: &str = "voice isolation is not available in this build";

/// The networks' rate, and the stems'.
pub const RATE: u32 = 44_100;
const FFT: usize = 4096;
const HOP: usize = 1024;
const BINS: usize = FFT / 2 + 1;
/// The bins the networks hear: up to 11 kHz.
const HEARD: usize = 1024;
/// Frames the networks take at once.
const SPLIT: usize = 512;
/// Frames a block fades into the next over.
const FADE: usize = 64;
/// Frames a block answers for alone.
const CHUNK: usize = SPLIT - FADE;
/// The sum of the Hann window's squares at a quarter overlap.
const OVERLAP_GAIN: f32 = 1.5;
/// The whole clip is decoded into memory: bound it where that stays sane
/// (ten minutes of stereo f32 is ~210 MB). Longer clips are refused naming
/// the limit.
const MAX_DURATION_SECS: f64 = 600.0;

/// Whether this process can isolate: the features are linked AND the process
/// is neither the web server nor a mobile build. The audio decode rides the
/// media-edit FFmpeg seam, so this lane needs that feature on top of
/// `vision-ai` (same pairing as the captions lane).
pub fn supported() -> bool {
    cfg!(all(
        feature = "vision-ai",
        feature = "media-edit",
        not(feature = "web"),
        not(target_os = "android"),
        not(target_os = "ios"),
    ))
}

/// Resolves both models from one directory: `KAWAI_ISOLATE_MODEL_DIR` (the
/// smoke's seam) → the shared model store. A miss is a guidance error naming
/// the files, never a download.
pub fn resolve_model_paths() -> Result<(PathBuf, PathBuf), String> {
    let from_dir = |dir: &Path| (dir.join(VOCALS_MODEL_FILENAME), dir.join(ACCOMPANIMENT_MODEL_FILENAME));
    if let Some(dir) = kawai_paths::from_env("KAWAI_ISOLATE_MODEL_DIR") {
        let (vocals, accompaniment) = from_dir(&dir);
        if vocals.is_file() && accompaniment.is_file() {
            return Ok((vocals, accompaniment));
        }
    }
    match (
        kawai_paths::find_model(VOCALS_MODEL_FILENAME),
        kawai_paths::find_model(ACCOMPANIMENT_MODEL_FILENAME),
    ) {
        (Some(vocals), Some(accompaniment)) => Ok((vocals, accompaniment)),
        _ => Err(format!(
            "isolation models not found: install {VOCALS_MODEL_FILENAME} and \
             {ACCOMPANIMENT_MODEL_FILENAME} in the model store (~/.kawai/models/ or the app \
             models dir), sha256 {VOCALS_MODEL_SHA256} / {ACCOMPANIMENT_MODEL_SHA256}"
        )),
    }
}

/// An isolate request (camelCase on the wire).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct IsolateRequest {
    /// Library id of a stored audio clip (or a video's sound).
    pub file_id: String,
    /// Stems' base name; the vocals land as `<name>-vocals.wav`, the rest as
    /// `<name>-accompaniment.wav` (default the source stem).
    pub name: Option<String>,
}

/// Everything the tool and the op need for the flat envelope.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IsolateOutcome {
    pub vocals_file_id: String,
    pub vocals_file_name: String,
    pub accompaniment_file_id: String,
    pub accompaniment_file_name: String,
    pub duration_secs: f64,
    pub sample_rate: u32,
    pub blocks: usize,
    pub elapsed_ms: u64,
    pub note: Option<String>,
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

/// Reads and hash-verifies one pinned model, then loads it.
fn load_engine(model_path: &Path, expected: &str, what: &str) -> Result<ocr_rs::mnn::InferenceEngine, String> {
    let model_bytes = std::fs::read(model_path)
        .map_err(|e| format!("read {}: {e}", model_path.display()))?;
    let actual = sha256_hex(&model_bytes);
    if actual != expected {
        return Err(format!(
            "isolation model hash mismatch at {}: expected {expected}, got {actual}",
            model_path.display()
        ));
    }
    tracing::debug!(model = %model_path.display(), "media_isolate: MNN model in use");
    ocr_rs::mnn::InferenceEngine::from_buffer(&model_bytes, None)
        .map_err(|e| format!("isolation engine load ({what}): {e}"))
}

/// The stem file names off a request: `X-vocals.wav` / `X-accompaniment.wav`.
fn stem_names(name: Option<&str>, source_name: &str) -> (String, String) {
    let stem_of = |text: &str| match text.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem.to_string(),
        _ => text.to_string(),
    };
    let base = match name.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => stem_of(name),
        None => stem_of(source_name),
    };
    (format!("{base}-vocals.wav"), format!("{base}-accompaniment.wav"))
}

/// Periodic Hann forward/inverse pair over [`FFT`]-sample frames.
struct Dsp {
    window: Vec<f32>,
    forward: Arc<dyn RealToComplex<f32>>,
    inverse: Arc<dyn ComplexToReal<f32>>,
}

impl Dsp {
    fn new() -> Dsp {
        let mut planner = RealFftPlanner::<f32>::new();
        Dsp {
            // Periodic Hann, as Spleeter's STFT has it.
            window: (0..FFT)
                .map(|i| {
                    (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / FFT as f64).cos()) as f32
                })
                .collect(),
            forward: planner.plan_fft_forward(FFT),
            inverse: planner.plan_fft_inverse(FFT),
        }
    }

    fn analyse(&self, frame: &[f32], out: &mut [realfft::num_complex::Complex32]) {
        let mut windowed: Vec<f32> = frame.iter().zip(&self.window).map(|(s, w)| s * w).collect();
        let _ = self.forward.process(&mut windowed, out);
    }

    /// One frame back, windowed and scaled for overlap-add at a quarter hop.
    fn synthesise(&self, spectrum: &[realfft::num_complex::Complex32], out: &mut [f32]) {
        let mut bins = spectrum.to_vec();
        bins[0].im = 0.0;
        bins[BINS - 1].im = 0.0;
        let _ = self.inverse.process(&mut bins, out);
        let scale = 1.0 / (FFT as f32 * OVERLAP_GAIN);
        for (sample, weight) in out.iter_mut().zip(&self.window) {
            *sample *= weight * scale;
        }
    }
}

/// Frame `t` starts three hops before `t * HOP`, so a frame's centre lands on
/// its hop.
fn first_sample(frame: usize) -> isize {
    (frame * HOP) as isize - (FFT - HOP) as isize
}

/// The vocal mask over `[2][frames][HEARD]` magnitudes: the two networks'
/// answers made a ratio, as Spleeter makes it.
fn vocal_mask(
    vocals: &ocr_rs::mnn::InferenceEngine,
    accompaniment: &ocr_rs::mnn::InferenceEngine,
    magnitudes: Vec<f32>,
) -> Result<Vec<f32>, String> {
    let (v, v_shape) = vocals
        .run_dynamic_raw(&magnitudes, &[2, 1, SPLIT, HEARD])
        .map_err(|e| format!("isolation inference (vocals): {e}"))?;
    let (a, a_shape) = accompaniment
        .run_dynamic_raw(&magnitudes, &[2, 1, SPLIT, HEARD])
        .map_err(|e| format!("isolation inference (accompaniment): {e}"))?;
    if v_shape != [2, 1, SPLIT, HEARD] || a_shape != [2, 1, SPLIT, HEARD] {
        return Err(format!(
            "isolation inference: answered {v_shape:?} / {a_shape:?}, not [2, 1, {SPLIT}, {HEARD}]"
        ));
    }
    Ok(v.iter()
        .zip(a)
        .map(|(v, a)| (v * v + 5e-11) / (v * v + a * a + 1e-10))
        .collect())
}

/// A 44.1 kHz stereo 16-bit PCM WAV built in memory (the stems' container).
fn wav_bytes(samples: &[f32], channels: u16, rate: u32) -> Vec<u8> {
    let frames = samples.len() / channels as usize;
    let data_len = frames * channels as usize * 2;
    let mut out = Vec::with_capacity(44 + data_len);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
    out.extend_from_slice(&(channels * 2).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data_len as u32).to_le_bytes());
    for frame in samples.chunks_exact(channels as usize) {
        for sample in frame {
            let clamped = sample.clamp(-1.0, 1.0);
            out.extend_from_slice(&((clamped * 32767.0) as i16).to_le_bytes());
        }
    }
    out
}

/// Splits `sides` (per-channel f32 samples) into vocals and accompaniment,
/// both the same length as the input, using the two networks. The whole clip
/// is in memory; the block scheduling and the fade overlap are the ported
/// original's.
fn separate(
    sides: &[Vec<f32>],
    vocals: &ocr_rs::mnn::InferenceEngine,
    accompaniment: &ocr_rs::mnn::InferenceEngine,
) -> Result<(Vec<Vec<f32>>, Vec<Vec<f32>>), String> {
    let channels = sides.len();
    let samples = sides[0].len();
    let frames = samples.div_ceil(HOP);
    let blocks = frames.div_ceil(CHUNK);
    let mut voice: Vec<Vec<f32>> = vec![vec![0.0f32; samples]; channels];
    let dsp = Dsp::new();
    let zero = realfft::num_complex::Complex32::new(0.0, 0.0);

    for index in 0..blocks {
        let last_block = index + 1 == blocks;
        let first = index * CHUNK;
        let last = (first + CHUNK).min(frames);
        let owned_to = if last_block { frames } else { (last + FADE).min(frames) };
        let count = owned_to - first;

        let start = first_sample(first);
        let end = first_sample(owned_to - 1) + FFT as isize;
        let from = start.max(0) as usize;
        let to = (end.max(0) as usize).min(samples);
        if to <= from {
            continue;
        }

        // The frames' spectra, per channel. Frame t starts three hops before
        // its hop ([`first_sample`]), zero-filled past the clip's edges —
        // the same read the streaming original makes out of its decoded span.
        let spectra: Vec<Vec<realfft::num_complex::Complex32>> = sides
            .iter()
            .map(|side| {
                let mut spectrum = vec![zero; count * BINS];
                for (i, out) in spectrum.chunks_exact_mut(BINS).enumerate() {
                    let frame_start = first_sample(first + i);
                    let from = frame_start.max(0) as usize;
                    let to = ((frame_start + FFT as isize).max(0) as usize).min(side.len());
                    let mut frame = vec![0.0f32; FFT];
                    if to > from {
                        let lead = (from as isize - frame_start) as usize;
                        frame[lead..lead + (to - from)].copy_from_slice(&side[from..to]);
                    }
                    dsp.analyse(&frame, out);
                }
                spectrum
            })
            .collect();

        // The networks take two channels: a mono clip is both (the decode
        // always hands two here, but the port keeps the original's shape).
        let mut magnitudes = vec![0.0f32; 2 * SPLIT * HEARD];
        for c in 0..2 {
            let spectrum = &spectra[c.min(channels - 1)];
            for t in 0..count {
                for f in 0..HEARD {
                    magnitudes[(c * SPLIT + t) * HEARD + f] = spectrum[t * BINS + f].norm();
                }
            }
        }
        let masks = vocal_mask(vocals, accompaniment, magnitudes)?;

        // The block's own frames answer alone; it fades into its neighbours
        // over FADE so the blocks' seams never click.
        let weight = |t: usize| -> f32 {
            let mut w = 1.0;
            if index > 0 && t < first + FADE {
                w = (t - first + 1) as f32 / (FADE + 1) as f32;
            }
            if !last_block && t >= last {
                w = 1.0 - (t - last + 1) as f32 / (FADE + 1) as f32;
            }
            w
        };
        let mut row = vec![zero; BINS];
        let mut frame_samples = vec![0.0f32; FFT];
        for (c, spectrum) in spectra.iter().enumerate() {
            for i in 0..count {
                row.copy_from_slice(&spectrum[i * BINS..(i + 1) * BINS]);
                for (f, bin) in row.iter_mut().enumerate() {
                    let gain = if f < HEARD {
                        if channels == 1 {
                            0.5 * (masks[i * HEARD + f] + masks[(SPLIT + i) * HEARD + f])
                        } else {
                            masks[(c * SPLIT + i) * HEARD + f]
                        }
                    } else {
                        // Past the networks' hearing: the mask is zero, so the
                        // high end stays with the accompaniment, not lost
                        // from both stems as a plain mask would lose it.
                        0.0
                    };
                    *bin *= gain;
                }
                dsp.synthesise(&row, &mut frame_samples);
                let w = weight(first + i);
                let offset = first_sample(first + i).max(0) as usize;
                for (s, sample) in frame_samples.iter().enumerate() {
                    let at = offset + s;
                    if at < samples {
                        voice[c][at] += sample * w;
                    }
                }
            }
        }
    }

    // The rest is the song less the vocals, sample for sample: the two stems
    // add back up to it. Returned per channel — the caller interleaves.
    let rest: Vec<Vec<f32>> = sides
        .iter()
        .zip(&voice)
        .map(|(side, voice)| side.iter().zip(voice).map(|(s, v)| s - v).collect())
        .collect();
    Ok((voice, rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stem_names_follow_the_source_or_the_ask() {
        let (vocals, accompaniment) = stem_names(None, "lagu.mp3");
        assert_eq!(vocals, "lagu-vocals.wav");
        assert_eq!(accompaniment, "lagu-accompaniment.wav");
        let (vocals, accompaniment) = stem_names(Some("versi akustik.wav"), "lagu.mp3");
        assert_eq!(vocals, "versi akustik-vocals.wav");
        assert_eq!(accompaniment, "versi akustik-accompaniment.wav");
        let (vocals, _) = stem_names(Some("  "), "lagu.mp3");
        assert_eq!(vocals, "lagu-vocals.wav");
    }

    #[test]
    fn wav_bytes_is_a_well_formed_stereo_pcm16_container() {
        let samples = vec![0.0f32, 0.5, -0.5, 1.0, -1.0, 0.25]; // 3 stereo frames
        let wav = wav_bytes(&samples, 2, RATE);
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(wav.len(), 44 + 3 * 2 * 2);
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 3 * 2 * 2);
        // Samples quantise to little-endian i16.
        assert_eq!(i16::from_le_bytes(wav[44..46].try_into().unwrap()), 0);
        assert_eq!(i16::from_le_bytes(wav[46..48].try_into().unwrap()), 16383);
    }

    #[test]
    fn the_missing_models_are_a_guidance_error_naming_both_files() {
        let err = resolve_model_paths().err().expect("no models in tests");
        assert!(err.contains(VOCALS_MODEL_FILENAME), "{err}");
        assert!(err.contains(ACCOMPANIMENT_MODEL_FILENAME), "{err}");
    }
}

/// Isolates the voice in a Library clip, storing both stems as WAVs.
pub async fn isolate(user_id: &str, request: IsolateRequest) -> Result<IsolateOutcome, String> {
    let started = Instant::now();
    if !supported() {
        return Err(UNSUPPORTED_MESSAGE.to_string());
    }
    if request.file_id.is_empty() {
        return Err("fileId is required".to_string());
    }
    let (vocals_model, accompaniment_model) = resolve_model_paths()?;
    let (path, info) = store::resolve(user_id, &request.file_id)?;
    let (vocals_name, accompaniment_name) = stem_names(request.name.as_deref(), &info.original_name);

    let pcm = tokio::task::spawn_blocking({
        let path = path.clone();
        move || media_codec::decode_audio(&path, RATE, 2, &|| false)
    })
    .await
    .map_err(|e| format!("isolate task: {e}"))??;
    if pcm.is_empty() {
        return Err("isolate needs a clip with sound".to_string());
    }
    let duration_secs = pcm.len() as f64 / 2.0 / f64::from(RATE);
    if duration_secs > MAX_DURATION_SECS {
        return Err(format!(
            "isolate accepts clips up to {MAX_DURATION_SECS:.0} minutes (got {duration_secs:.0}s) — \
             trim the clip first"
        ));
    }
    // Same scheduling the separation itself uses (media_isolate::separate).
    let frames = (pcm.len() / 2).div_ceil(HOP);
    let blocks = frames.div_ceil(CHUNK);

    let stems = tokio::task::spawn_blocking(move || -> Result<(Vec<u8>, Vec<u8>), String> {
        let sides: Vec<Vec<f32>> = vec![
            pcm.iter().step_by(2).copied().collect(),
            pcm.iter().skip(1).step_by(2).copied().collect(),
        ];
        let vocals = load_engine(&vocals_model, VOCALS_MODEL_SHA256, "vocals")?;
        let accompaniment =
            load_engine(&accompaniment_model, ACCOMPANIMENT_MODEL_SHA256, "accompaniment")?;
        let (voice, rest) = separate(&sides, &vocals, &accompaniment)?;
        let channels = 2u16;
        // The stems land interleaved, the WAV's sample order.
        let interleave = |planes: &[Vec<f32>]| {
            let frames = planes[0].len();
            let mut out = Vec::with_capacity(frames * channels as usize);
            for frame in 0..frames {
                for plane in planes {
                    out.push(plane[frame]);
                }
            }
            out
        };
        Ok((
            wav_bytes(&interleave(&voice), channels, RATE),
            wav_bytes(&interleave(&rest), channels, RATE),
        ))
    })
    .await
    .map_err(|e| format!("isolate task: {e}"))??;

    let vocals_file = store::import_as(
        user_id,
        &vocals_name,
        &stems.0,
        ArtifactKind::for_ext("wav"),
        "media_isolate",
        None,
    )?;
    let accompaniment_file = store::import_as(
        user_id,
        &accompaniment_name,
        &stems.1,
        ArtifactKind::for_ext("wav"),
        "media_isolate",
        None,
    )?;
    Ok(IsolateOutcome {
        vocals_file_id: vocals_file.id.clone(),
        vocals_file_name: vocals_file.original_name,
        accompaniment_file_id: accompaniment_file.id.clone(),
        accompaniment_file_name: accompaniment_file.original_name,
        duration_secs,
        sample_rate: RATE,
        blocks,
        elapsed_ms: started.elapsed().as_millis() as u64,
        note: Some(format!(
            "Vokal dan akompanimen terpisah ({duration_secs:.1} detik, {RATE} Hz, {blocks} blok) \
             tersimpan di Library — kawai-file://{} + kawai-file://{}",
            vocals_file.id, accompaniment_file.id
        )),
    })
}
