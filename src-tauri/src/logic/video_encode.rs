//! The ffmpeg sidecar seam — everything the video lane does with the pinned
//! minimal LGPL ffmpeg binary lives HERE, so a future Android encoder
//! (MediaCodec + MediaMuxer via JNI) slots in beside `encode` behind the same
//! call shape and nothing else in the lane touches a subprocess.
//!
//! The binary is NEVER linked into the Cargo graph: it runs as a subprocess
//! beside the app (clean LGPL aggregation, Android/iOS builds stay C-free).
//! Sources, in order: `KAWAI_FFMPEG_PATH` → the installed copy under
//! `<data_root>/ffmpeg/bin/` (what [`setup_stream`] produces, marked by
//! `installed.json`) → the dev build `scripts/ffmpeg/build-minimal.sh`
//! produces (`scripts/ffmpeg/out/`, a compile-time path that only exists in a
//! dev checkout). Recipe + source pins: `scripts/ffmpeg/LOCK`.
//!
//! Android: no sidecar there — Android 10+ W^X forbids `exec()` from
//! app-writable dirs, so encoding goes through `logic::video_encoder` (the
//! platform MediaCodec + MediaMuxer backend over JNI); image-backed
//! storyboards need no encoder at all.
#![cfg_attr(target_os = "android", allow(dead_code, unused_imports))]

/// Android MediaCodec accepts planar YUV420 (I420) frames; this pure-Rust
/// conversion keeps PNG decode/frame preparation out of JNI and pins the
/// chroma sampling contract on every host. The Android bridge consumes Y,
/// then U, then V planes with 2×2 averaged chroma.
// Only the Android encoder and the tests below call it.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn rgba_to_i420(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
        return Err(format!("I420 needs non-zero even dimensions, got {width}x{height}"));
    }
    let pixels = width as usize * height as usize;
    if rgba.len() != pixels * 4 {
        return Err(format!("RGBA byte length {} does not match {width}x{height}", rgba.len()));
    }

    let mut out = vec![0_u8; pixels + pixels / 2];
    let (y_plane, chroma) = out.split_at_mut(pixels);
    let (u_plane, v_plane) = chroma.split_at_mut(pixels / 4);
    let w = width as usize;
    let h = height as usize;
    for row in 0..h {
        for col in 0..w {
            let base = (row * w + col) * 4;
            let (r, g, b) = (rgba[base] as i32, rgba[base + 1] as i32, rgba[base + 2] as i32);
            y_plane[row * w + col] = (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16).clamp(0, 255) as u8;
        }
    }
    for row in (0..h).step_by(2) {
        for col in (0..w).step_by(2) {
            let mut u_sum = 0_i32;
            let mut v_sum = 0_i32;
            for dy in 0..2 {
                for dx in 0..2 {
                    let base = ((row + dy) * w + col + dx) * 4;
                    let (r, g, b) = (rgba[base] as i32, rgba[base + 1] as i32, rgba[base + 2] as i32);
                    u_sum += ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
                    v_sum += ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
                }
            }
            let at = (row / 2) * (w / 2) + col / 2;
            u_plane[at] = (u_sum / 4).clamp(0, 255) as u8;
            v_plane[at] = (v_sum / 4).clamp(0, 255) as u8;
        }
    }
    Ok(out)
}

use std::path::{Path, PathBuf};

use futures_util::Stream;
use serde::Serialize;
use tokio::io::AsyncBufReadExt as _;
use tokio_util::sync::CancellationToken;

/// The pinned source version the sidecar must be built from
/// (`scripts/ffmpeg/LOCK`). Recorded in `installed.json` so a stale dev
/// binary is visible in `status()`.
pub const FFMPEG_TAG: &str = "n8.1";

pub const UNSUPPORTED_MESSAGE: &str =
    "Video hanya tersedia di aplikasi desktop dan Android — perangkat ini tidak bisa menjalankan encoder.";

/// The lane runs wherever an encoder exists: desktop hosts use the pinned
/// ffmpeg sidecar; Android uses the platform MediaCodec backend
/// (`logic::video_encoder`). A Cargo feature cannot express this —
/// `release-android` inherits `release-desktop`.
pub fn supported() -> bool {
    !cfg!(any(target_os = "android", target_os = "ios")) || crate::logic::video_encoder::supported()
}

fn exe_name() -> &'static str {
    if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    }
}

// ── layout ──────────────────────────────────────────────────────────────────

fn root() -> PathBuf {
    kawai_paths::data_root().join("ffmpeg")
}

fn installed_bin() -> PathBuf {
    root().join("bin").join(exe_name())
}

fn marker_path() -> PathBuf {
    root().join("installed.json")
}

fn work_root() -> PathBuf {
    root().join("work")
}

/// Where a dev checkout's own build lands (`scripts/ffmpeg/build-minimal.sh`).
/// Compile-time path: resolves in dev, silently absent in a packaged app.
fn dev_bin() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../scripts/ffmpeg/out")
        .join(exe_name())
}

fn dev_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(path) = std::env::var("KAWAI_FFMPEG_PATH") {
        if !path.trim().is_empty() {
            candidates.push(PathBuf::from(path));
        }
    }
    candidates.push(dev_bin());
    candidates
}

// ── wire types ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FfmpegStatus {
    pub supported: bool,
    pub ready: bool,
    pub version: Option<String>,
    /// Where the binary was found: `installed` | `dev` | `env` | null.
    pub source: Option<String>,
    pub error: Option<String>,
}

/// Cheap readiness for toolset construction: the marker plus the binary
/// exist, or a dev candidate file exists. No subprocess.
pub fn ready_fast() -> bool {
    if !supported() {
        return false;
    }
    #[cfg(target_os = "android")]
    {
        crate::logic::video_encoder::ready()
    }
    #[cfg(not(target_os = "android"))]
    {
        installed_bin().exists() || dev_candidates().iter().any(|p| p.exists())
    }
}

async fn version_of(bin: &Path) -> Result<String, String> {
    let output = tokio::process::Command::new(bin)
        .arg("-version")
        .output()
        .await
        .map_err(|e| format!("gagal menjalankan {}: {e}", bin.display()))?;
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines()
        .next()
        .map(str::to_owned)
        .ok_or_else(|| format!("{} tidak mengembalikan versi", bin.display()))
}

fn marker_version() -> Option<String> {
    let bytes = std::fs::read(marker_path()).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    value.get("version").and_then(serde_json::Value::as_str).map(str::to_owned)
}

/// Answer of `ffmpeg_status`. `ready` probes the binary only when the install
/// marker is absent (dev layouts), so an installed app pays no subprocess on
/// mount.
pub async fn status() -> FfmpegStatus {
    if !supported() {
        return FfmpegStatus::default();
    }
    #[cfg(target_os = "android")]
    {
        FfmpegStatus {
            supported: true,
            ready: crate::logic::video_encoder::ready(),
            version: Some("platform:mediacodec".to_string()),
            source: Some("platform".to_string()),
            error: None,
        }
    }
    #[cfg(not(target_os = "android"))]
    {
        status_sidecar().await
    }
}

/// Desktop arm of [`status`]: probe the sidecar install.
#[cfg(not(target_os = "android"))]
async fn status_sidecar() -> FfmpegStatus {
    if marker_version().is_some() && installed_bin().exists() {
        return FfmpegStatus {
            supported: true,
            ready: true,
            version: marker_version(),
            source: Some("installed".to_string()),
            error: None,
        };
    }
    for candidate in dev_candidates() {
        if candidate.exists() {
            if let Ok(version) = version_of(&candidate).await {
                return FfmpegStatus {
                    supported: true,
                    ready: true,
                    version: Some(version),
                    source: Some(if std::env::var("KAWAI_FFMPEG_PATH").is_ok() {
                        "env".to_string()
                    } else {
                        "dev".to_string()
                    }),
                    error: None,
                };
            }
        }
    }
    FfmpegStatus {
        supported: true,
        ready: false,
        version: None,
        source: None,
        error: Some(
            "Encoder video belum terpasang. Bangun biner sidecar dengan \
             scripts/ffmpeg/build-minimal.sh (butuh sekali saja, ±1 menit) lalu \
             jalankan ffmpeg_setup."
                .to_string(),
        ),
    }
}

// ── setup ───────────────────────────────────────────────────────────────────

/// `ffmpeg_setup` — locate → install → verify, as a stream so the panel wires
/// it exactly like `manimgx_setup`. One pass, no network (the binary is built
/// or bundled; the download path arrives with the release workflow).
pub fn setup_stream() -> impl Stream<Item = SetupEvent> {
    async_stream::stream! {
        match run_setup().await {
            Ok(version) => yield SetupEvent::Ready { version },
            Err(message) => yield SetupEvent::Error { message },
        }
    }
}

/// `ffmpeg_setup` stream events — same shape as `manimgx::SetupEvent`.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SetupEvent {
    #[serde(rename_all = "camelCase")]
    Stage { stage: String, message: String },
    #[serde(rename_all = "camelCase")]
    Progress { received: u64, total: u64 },
    #[serde(rename_all = "camelCase")]
    Ready { version: String },
    #[serde(rename_all = "camelCase")]
    Error { message: String },
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Locate a working binary (candidates first, the installed copy second),
/// install it under `<data_root>/ffmpeg/bin/`, and write the marker. Returns
/// the `ffmpeg -version` first line.
pub async fn run_setup() -> Result<String, String> {
    if !supported() {
        return Err(UNSUPPORTED_MESSAGE.to_string());
    }
    #[cfg(target_os = "android")]
    {
        Ok("platform:mediacodec".to_string())
    }
    #[cfg(not(target_os = "android"))]
    {
        run_setup_sidecar().await
    }
}

/// Desktop arm of [`run_setup`]: locate → install → verify the sidecar.
#[cfg(not(target_os = "android"))]
async fn run_setup_sidecar() -> Result<String, String> {
    let mut source: Option<(PathBuf, &'static str)> = None;
    if installed_bin().exists() {
        source = Some((installed_bin(), "installed"));
    }
    if source.is_none() {
        for candidate in dev_candidates() {
            if candidate.exists() {
                let label = if std::env::var("KAWAI_FFMPEG_PATH").is_ok() {
                    "env"
                } else {
                    "dev"
                };
                source = Some((candidate, label));
                break;
            }
        }
    }
    let (found, label) =
        source.ok_or_else(|| "tidak menemukan biner ffmpeg — bangun dengan scripts/ffmpeg/build-minimal.sh".to_string())?;

    let version = version_of(&found).await?;
    if label != "installed" {
        let bin_dir = root().join("bin");
        std::fs::create_dir_all(&bin_dir).map_err(|e| format!("gagal membuat dir encoder: {e}"))?;
        let bytes = std::fs::read(&found).map_err(|e| format!("gagal membaca {}: {e}", found.display()))?;
        let dest = installed_bin();
        std::fs::write(&dest, &bytes).map_err(|e| format!("gagal menulis {}: {e}", dest.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755));
        }
        let marker = serde_json::json!({
            "version": version,
            "tag": FFMPEG_TAG,
            "sha256": sha256_hex(&bytes),
            "source": label,
        });
        std::fs::write(marker_path(), marker.to_string())
            .map_err(|e| format!("gagal menulis marker: {e}"))?;
    }
    Ok(version)
}

// ── encode ──────────────────────────────────────────────────────────────────

/// One shot's inputs, already resolved to disk paths by the lane.
#[derive(Debug, Clone)]
pub struct ShotInput {
    pub png: PathBuf,
    pub wav: PathBuf,
    /// Screen time of this shot (the narration clip's duration).
    pub seconds: f64,
    /// A motion shot's per-frame PNGs, in order — the shot's narration is
    /// spread across them. `None` (or empty) holds `png` for the whole
    /// `seconds`, the still behaviour.
    pub frames: Option<Vec<PathBuf>>,
}

#[derive(Debug, Clone)]
pub struct EncodeSpec {
    pub shots: Vec<ShotInput>,
    pub fps: u32,
    pub width: u32,
    pub height: u32,
}

/// The frame count a shot occupies at `fps` (at least one frame). The one
/// definition both encoder arms and the motion renderer share: a motion sweep
/// renders exactly this many frames, so the clip's length stays the narration's.
pub fn shot_frame_count(seconds: f64, fps: u32) -> u64 {
    ((seconds.max(0.0) * fps as f64).round() as u64).max(1)
}

/// The most frames ONE moving shot may render, answered by the active encoder
/// backend. On desktop a frame is one PNG the concat demuxer reads from disk,
/// so the cap is a render-time budget (240 = 10 s at 24 fps). The Android
/// MediaCodec bridge hands Kotlin EVERY decoded frame up front (a 720p I420
/// frame is 1.3 MB, held twice while the JNI arrays copy), so the phone budget
/// is memory, not time — four seconds of 24 fps is about as much as a normal
/// app heap carries.
pub fn max_motion_shot_frames() -> u64 {
    if cfg!(target_os = "android") {
        96
    } else {
        240
    }
}

/// The most frames one moving run may render across every shot. A board past
/// this keeps the remaining shots as stills; the note says so instead of
/// quietly changing the rate.
pub fn max_motion_run_frames() -> u64 {
    if cfg!(target_os = "android") {
        144
    } else {
        720
    }
}

fn escape_concat_path(path: &Path) -> String {
    // The concat demuxer reads single-quoted paths; a literal quote is
    // written as '\'' (close, escaped, reopen).
    let text = path.to_string_lossy();
    let mut out = String::with_capacity(text.len() + 2);
    out.push('\'');
    for ch in text.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

fn shots_file_text(spec: &EncodeSpec) -> String {
    // Flatten to frame entries: a motion shot contributes one entry per
    // rendered frame, a still shot one entry held for its narration.
    let mut entries: Vec<(&Path, f64)> = Vec::new();
    for shot in &spec.shots {
        match &shot.frames {
            Some(frames) if !frames.is_empty() => {
                // Spread the shot's narration across its frames instead of
                // holding each for exactly 1/fps: the sweep's video time then
                // EQUALS the narration, so a rounded frame count never leaves
                // a cumulative sub-frame deficit that `-shortest` pays for by
                // cutting the end of the clip. `-vsync cfr` resamples the
                // timeline at the encode fps, so the frames still land on
                // frame boundaries.
                let hold = (shot.seconds / frames.len() as f64).max(0.001);
                for frame in frames {
                    entries.push((frame.as_path(), hold));
                }
            }
            _ => entries.push((shot.png.as_path(), shot.seconds)),
        }
    }

    let mut text = String::new();
    let last = entries.len().saturating_sub(1);
    for (index, (path, seconds)) in entries.iter().enumerate() {
        text.push_str(&format!("file {}\n", escape_concat_path(path)));
        // EVERY entry carries its duration — the demuxer ignores the
        // directive on the final entry, which is why the last file repeats:
        // the repeat makes the intended last entry non-final (probe-verified:
        // a missing duration truncated the whole clip to the first shot).
        // Six decimals: a per-frame hold is a fraction of a second, and three
        // would drift visibly over a long sweep.
        text.push_str(&format!("duration {seconds:.6}\n"));
        if index == last {
            text.push_str(&format!("file {}\n", escape_concat_path(path)));
        }
    }
    text
}

/// Concat the shots' 16-bit mono PCM WAVs into one clip. A sample-rate or
/// channel mismatch between shots is an error, never a silent resample — the
/// narration all comes from one Supertonic engine, so a mismatch means a
/// corrupted input.
pub fn stitch_wavs(wavs: &[PathBuf]) -> Result<(Vec<u8>, u32), String> {
    if wavs.is_empty() {
        return Err("tidak ada klip narasi".to_string());
    }
    let mut sample_rate = 0_u32;
    let mut channels = 0_u16;
    let mut data: Vec<u8> = Vec::new();
    for path in wavs {
        let (rate, chans, chunk) = read_wav_pcm16(path)?;
        if sample_rate == 0 {
            sample_rate = rate;
            channels = chans;
        } else if rate != sample_rate || chans != channels {
            return Err(format!(
                "format narasi tidak seragam ({path:?}: {rate} Hz × {channels} ch vs {sample_rate} Hz × {chans} ch)"
            ));
        }
        data.extend_from_slice(&chunk);
    }
    if data.is_empty() || data.len() % 2 != 0 {
        return Err("data PCM tidak utuh".to_string());
    }
    Ok((write_wav_pcm16(&data, sample_rate, channels), sample_rate))
}

/// Parse one 16-bit PCM WAV: `(sample_rate, channels, data chunk)`.
fn read_wav_pcm16(path: &Path) -> Result<(u32, u16, Vec<u8>), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("gagal membaca {}: {e}", path.display()))?;
    let err = |msg: String| format!("{path:?}: {msg}");
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(err("bukan file WAV".to_string()));
    }
    let mut offset = 12_usize;
    let (mut rate, mut chans, mut bits, mut pcm) = (0_u32, 0_u16, 0_u16, None);
    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let size = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap()) as usize;
        let body = offset + 8;
        if body + size > bytes.len() {
            return Err(err("chunk tidak utuh".to_string()));
        }
        match id {
            b"fmt " => {
                if size < 16 {
                    return Err(err("fmt chunk terlalu pendek".to_string()));
                }
                chans = u16::from_le_bytes(bytes[body + 2..body + 4].try_into().unwrap());
                rate = u32::from_le_bytes(bytes[body + 4..body + 8].try_into().unwrap());
                bits = u16::from_le_bytes(bytes[body + 14..body + 16].try_into().unwrap());
            }
            b"data" => pcm = Some(bytes[body..body + size].to_vec()),
            _ => {}
        }
        offset = body + size + (size & 1); // chunks are word-aligned
    }
    if rate == 0 || chans == 0 {
        return Err(err("fmt chunk tidak ditemukan".to_string()));
    }
    if bits != 16 {
        return Err(err(format!("bukan PCM 16-bit ({bits} bit)")));
    }
    let pcm = pcm.ok_or_else(|| err("data chunk tidak ditemukan".to_string()))?;
    Ok((rate, chans, pcm))
}

fn write_wav_pcm16(data: &[u8], rate: u32, channels: u16) -> Vec<u8> {
    let bits: u16 = 16;
    let byte_rate = rate * channels as u32 * bits as u32 / 8;
    let block_align = channels * bits / 8;
    let data_size = data.len() as u32;
    let mut wav = Vec::with_capacity(44 + data.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_size).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16_u32.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&channels.to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&block_align.to_le_bytes());
    wav.extend_from_slice(&bits.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_size.to_le_bytes());
    wav.extend_from_slice(data);
    wav
}

/// Encode the storyboard into one MP4. Blocks until the ffmpeg child exits
/// (or the token cancels it — the child is killed, never left burning CPU).
/// Reports progress as a 0..1 fraction of the expected frame count and
/// returns the encoded bytes — the run dir (and the MP4 inside it) is swept
/// on return, so the caller must store what it is handed.
pub async fn encode(
    spec: &EncodeSpec,
    total_seconds: f64,
    on_progress: impl Fn(u64, u64) + Send,
    token: &CancellationToken,
) -> Result<Vec<u8>, String> {
    #[cfg(target_os = "android")]
    {
        crate::logic::video_encoder::encode(spec, total_seconds, on_progress, token).await
    }
    #[cfg(not(target_os = "android"))]
    {
        encode_sidecar(spec, total_seconds, on_progress, token).await
    }
}

/// Desktop arm of [`encode`]: run the pinned sidecar in a swept run dir.
#[cfg(not(target_os = "android"))]
async fn encode_sidecar(
    spec: &EncodeSpec,
    total_seconds: f64,
    on_progress: impl Fn(u64, u64) + Send,
    token: &CancellationToken,
) -> Result<Vec<u8>, String> {
    let bin = bin_path().await?;
    let total_frames = ((total_seconds * spec.fps as f64).ceil() as u64).max(1);

    let run_dir = work_root().join(format!(
        "encode-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or_default()
    ));
    std::fs::create_dir_all(&run_dir).map_err(|e| format!("gagal membuat dir kerja: {e}"))?;
    let out_path = run_dir.join("video.mp4");
    let result = encode_in(&run_dir, &bin, &out_path, spec, total_frames, &on_progress, token).await;
    if std::env::var("KAWAI_FFMPEG_KEEP").as_deref() != Ok("1") {
        let _ = std::fs::remove_dir_all(&run_dir);
    } else {
        eprintln!("[ffmpeg] run dir kept: {}", run_dir.display());
    }
    result
}

/// The binary the encode uses: the installed copy when marked, else the first
/// dev candidate that actually runs. Public because the smoke verifies the
/// produced MP4 by running `-i` through the same binary.
pub async fn bin_path() -> Result<PathBuf, String> {
    if marker_version().is_some() && installed_bin().exists() {
        return Ok(installed_bin());
    }
    for candidate in dev_candidates() {
        if candidate.exists() {
            if version_of(&candidate).await.is_ok() {
                return Ok(candidate);
            }
        }
    }
    Err(
        "Encoder video belum terpasang — jalankan ffmpeg_setup (butuh biner dari \
         scripts/ffmpeg/build-minimal.sh)."
            .to_string(),
    )
}

async fn encode_in(
    run_dir: &Path,
    bin: &Path,
    out_path: &Path,
    spec: &EncodeSpec,
    total_frames: u64,
    on_progress: &(impl Fn(u64, u64) + Send),
    token: &CancellationToken,
) -> Result<Vec<u8>, String> {
    let shots_path = run_dir.join("shots.txt");
    std::fs::write(&shots_path, shots_file_text(spec))
        .map_err(|e| format!("gagal menulis daftar shot: {e}"))?;

    let wavs: Vec<PathBuf> = spec.shots.iter().map(|s| s.wav.clone()).collect();
    let (stitched, _rate) = stitch_wavs(&wavs)?;
    let audio_path = run_dir.join("narration.wav");
    std::fs::write(&audio_path, &stitched).map_err(|e| format!("gagal menulis narasi: {e}"))?;

    let mut command = tokio::process::Command::new(bin);
    command
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "concat",
            "-safe",
            "0",
            "-i",
        ])
        .arg(&shots_path)
        .arg("-i")
        .arg(&audio_path)
        .arg("-shortest")
        .arg("-vsync")
        .arg("cfr")
        .arg("-r")
        .arg(spec.fps.to_string())
        .args([
            "-c:v",
            "libopenh264",
            "-pix_fmt",
            "yuv420p",
            "-vf",
        ])
        .arg(format!("scale={}:{}", spec.width, spec.height))
        .args([
            "-c:a",
            "aac",
            "-b:a",
            "128k",
            "-movflags",
            "+faststart",
            "-progress",
            "pipe:1",
            "-nostats",
        ])
        .arg(out_path)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);

    let mut child = command
        .spawn()
        .map_err(|e| format!("gagal menjalankan encoder: {e}"))?;
    let stdout = child.stdout.take().ok_or("stdout encoder hilang")?;
    let mut stderr = child.stderr.take().ok_or("stderr encoder hilang")?;
    let stderr_task = tokio::spawn(async move {
        let mut text = String::new();
        let _ = tokio::io::AsyncReadExt::read_to_string(&mut stderr, &mut text).await;
        text
    });

    let mut frames_seen = 0_u64;
    let mut lines = tokio::io::BufReader::new(stdout).lines();
    loop {
        tokio::select! {
            _ = token.cancelled() => {
                let _ = child.kill().await;
                return Err("render video dibatalkan".to_string());
            }
            line = lines.next_line() => {
                match line {
                    Ok(Some(line)) => {
                        if let Some(frame) = line.strip_prefix("frame=") {
                            if let Ok(frame) = frame.trim().parse::<u64>() {
                                frames_seen = frames_seen.max(frame);
                                on_progress(frames_seen, total_frames);
                            }
                        }
                    }
                    Ok(None) => break,
                    Err(e) => return Err(format!("membaca progres encoder: {e}")),
                }
            }
        }
    }

    let status = child.wait().await.map_err(|e| format!("encoder berhenti: {e}"))?;
    let stderr_text = stderr_task.await.unwrap_or_default();
    if !status.success() {
        let collected: Vec<&str> = stderr_text.lines().collect();
        let start = collected.len().saturating_sub(6);
        let tail = collected[start..].join(" | ");
        return Err(format!("encoder gagal ({}): {}", status, tail));
    }
    let bytes = std::fs::read(out_path).map_err(|e| format!("gagal membaca hasil: {e}"))?;
    if bytes.is_empty() {
        return Err("encoder tidak menghasilkan file".to_string());
    }
    Ok(bytes)
}

// ── tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn write_wav(path: &Path, rate: u32, samples: &[i16]) {
        let mut bytes = Vec::new();
        for s in samples {
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        std::fs::write(path, write_wav_pcm16(&bytes, rate, 1)).unwrap();
    }

    #[test]
    fn stitching_concats_pcm_and_refuses_mismatches() {
        let dir = std::env::temp_dir().join(format!("kawai-ffmpeg-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.wav");
        let b = dir.join("b.wav");
        write_wav(&a, 44_100, &[100, -100]);
        write_wav(&b, 44_100, &[7, 7, 7, 7]);
        let (bytes, rate) = stitch_wavs(&[a.clone(), b.clone()]).unwrap();
        assert_eq!(rate, 44_100);
        // 6 samples × 2 bytes + 44 header
        assert_eq!(bytes.len(), 44 + 12);
        write_wav(&dir.join("c.wav"), 22_050, &[1, 2]);
        let err = stitch_wavs(&[a, dir.join("c.wav")]).unwrap_err();
        assert!(err.contains("tidak seragam"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shots_file_lists_every_file_and_repeats_the_last() {
        let spec = EncodeSpec {
            shots: vec![
                ShotInput { png: PathBuf::from("/tmp/one.png"), wav: PathBuf::from("/tmp/a.wav"), seconds: 2.0, frames: None },
                ShotInput { png: PathBuf::from("/tmp/two.png"), wav: PathBuf::from("/tmp/b.wav"), seconds: 1.5, frames: None },
            ],
            fps: 24,
            width: 1280,
            height: 720,
        };
        let text = shots_file_text(&spec);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "file '/tmp/one.png'");
        assert_eq!(lines[1], "duration 2.000000");
        assert_eq!(lines[2], "file '/tmp/two.png'");
        assert_eq!(lines[3], "duration 1.500000");
        assert_eq!(lines[4], "file '/tmp/two.png'", "the last file repeats");
        assert_eq!(lines.len(), 5);
    }

    #[test]
    fn a_motion_shot_flattens_to_one_entry_per_frame() {
        // A 1.5 s shot at 24 fps rounds to 36 frames, and the narration is
        // spread across them (1.5 / 36 s each) so the sweep's video time
        // equals the narration — the still is ignored when frames are present.
        let frames: Vec<PathBuf> = (1..=36)
            .map(|i| PathBuf::from(format!("/tmp/f{i:02}.png")))
            .collect();
        let spec = EncodeSpec {
            shots: vec![ShotInput {
                png: PathBuf::from("/tmp/poster.png"),
                wav: PathBuf::from("/tmp/a.wav"),
                seconds: 1.5,
                frames: Some(frames),
            }],
            fps: 24,
            width: 1280,
            height: 720,
        };
        let text = shots_file_text(&spec);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "file '/tmp/f01.png'");
        assert_eq!(lines[1], "duration 0.041667");
        assert_eq!(lines[70], "file '/tmp/f36.png'");
        assert_eq!(lines[71], "duration 0.041667");
        assert_eq!(lines[72], "file '/tmp/f36.png'", "the last frame repeats");
        assert_eq!(lines.len(), 73);
        assert!(!text.contains("poster.png"), "the poster is not an entry");
        let total: f64 = text
            .lines()
            .filter_map(|line| line.strip_prefix("duration "))
            .map(|value| value.parse::<f64>().expect("duration is a number"))
            .sum();
        assert!((total - 1.5).abs() < 1e-4, "frames span the narration: {total}");
    }

    #[test]
    fn an_empty_frame_list_falls_back_to_the_still() {
        let spec = EncodeSpec {
            shots: vec![ShotInput {
                png: PathBuf::from("/tmp/one.png"),
                wav: PathBuf::from("/tmp/a.wav"),
                seconds: 2.0,
                frames: Some(Vec::new()),
            }],
            fps: 24,
            width: 1280,
            height: 720,
        };
        let text = shots_file_text(&spec);
        assert_eq!(text.lines().next(), Some("file '/tmp/one.png'"));
    }

    #[test]
    fn a_shots_frame_count_follows_the_narration_at_the_encode_fps() {
        assert_eq!(shot_frame_count(3.0, 24), 72);
        assert_eq!(shot_frame_count(1.5, 30), 45);
        assert_eq!(shot_frame_count(0.01, 24), 1, "never zero frames");
        assert_eq!(shot_frame_count(-1.0, 24), 1, "never negative");
    }

    #[test]
    fn concat_paths_escape_quotes() {
        assert_eq!(escape_concat_path(Path::new("/a/b.png")), "'/a/b.png'");
        assert_eq!(escape_concat_path(Path::new("/a'c/b.png")), "'/a'\\''c/b.png'");
    }
    #[test]
    fn rgba_to_i420_is_planar_and_averages_chroma() {
        let red = [255, 0, 0, 255];
        let out = rgba_to_i420(&[red, red, red, red].concat(), 2, 2).unwrap();
        assert_eq!(&out[..4], &[82, 82, 82, 82]);
        assert_eq!(&out[4..], &[90, 240]);
    }

    #[test]
    fn rgba_to_i420_refuses_odd_or_wrong_sized_frames() {
        assert!(rgba_to_i420(&[], 1, 2).is_err());
        assert!(rgba_to_i420(&[0; 15], 2, 2).is_err());
    }

}
