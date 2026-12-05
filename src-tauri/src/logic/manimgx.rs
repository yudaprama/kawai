//! ManimGX — the animation lane's scene renderer (Generator panel).
//!
//! A scene is Python source (Manim Community API) that the `manimgx` CLI
//! renders to an MP4 plus a storyboard PNG. Nothing about that runtime ships
//! with the app: at first use this module downloads a PINNED `uv` release
//! (sha256-verified against the digests below), lets `uv` provision its own
//! managed CPython and a private virtualenv under the app data root, and
//! installs `manimgx` there. The OS Python is never consulted and never needs
//! to exist — `--python-preference only-managed` makes uv download the
//! interpreter even when a matching system one is installed, so the runtime is
//! the same on every machine.
//!
//! Everything lives under `<data_root>/manimgx/` (per DEVICE, not per user —
//! like the model cache; the rendered artifacts land in the per-user office
//! store):
//!
//! ```text
//! uv/uv-<triple>/uv     the pinned installer (extracted release archive)
//! uv/version            which uv build was extracted here
//! python/               uv's managed CPython builds (UV_PYTHON_INSTALL_DIR)
//! cache/                uv's download/wheel cache (UV_CACHE_DIR)
//! env/                  the private virtualenv (manimgx lives here)
//! work/render-<ms>/     one render's scratch dir, deleted after the import
//! installed.json        the marker that keeps `status()` a cheap file read
//! last_error.txt        the last setup failure, surfaced by `status()`
//! ```
//!
//! Desktop hosts only. Android/iOS cannot execute a downloaded binary, so the
//! lane is offered on desktop builds and [`status`] answers `supported: false`
//! everywhere else — runtime-gated, deliberately NOT `#[cfg]`-gated (a Cargo
//! feature cannot express "desktop only": `release-android` inherits
//! `release-desktop`, and `desktop` sits in `default`).
//!
//! Rendering runs the CLI as a child process (`tokio::process`, no shell
//! plugin) with `kill_on_drop`, so a cancelled stream takes the renderer with
//! it, and a hard budget bounds a wedged one. Output parsing is contract, not
//! decoration — the CLI prints
//!
//! ```text
//! <file>  <dur> s, <WxH> at <fps> fps, <MB> MB (rendered in <s> s)
//! storyboard: <path>
//! layout: <report>
//! ```
//!
//! and `inspect` exits 1 for layout problems (a RESULT — layout problems are
//! reported, never a render blocker) while a script that cannot compile
//! produces no summary at all, which is the fast-fail path. Pure logic — no
//! tauri/axum types here.

use std::path::{Path, PathBuf};
use std::process::Stdio;
// The Windows archive branch reads entries through `std::io::Read`.
#[cfg(target_os = "windows")]
use std::io::Read as _;
use std::sync::Arc;
use std::time::Duration;
use std::future::Future;

use futures_util::{Stream, StreamExt as _};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest as _, Sha256};
use tokio::io::AsyncBufReadExt as _;
use tokio::sync::mpsc::UnboundedSender;

/// The pinned `uv` build. Bumping it means re-pinning every digest below.
const UV_VERSION: &str = "0.13.13";
/// The pinned ManimGX wheel. One version, so the CLI contract above stays true.
const MANIMGX_VERSION: &str = "0.1.1";
/// The interpreter uv provisions for the venv (its own build, never the OS one).
const PYTHON_VERSION: &str = "3.14";

/// Hard cap on one render (a heavy scene still finishes; a wedged engine does
/// not hold the child forever). Also the budget a plan step must declare
/// (`timeout_ms`) when it dispatches `media_animation_render`.
pub const RENDER_BUDGET: Duration = Duration::from_secs(20 * 60);
/// First-run provisioning: uv download + managed CPython download + wheel
/// install. Minutes on a fast link, so the setup stream carries the same cap.
const SETUP_BUDGET: Duration = Duration::from_secs(20 * 60);
/// `inspect` has no video to encode; anything past this is a wedged scene.
const INSPECT_BUDGET: Duration = Duration::from_secs(120);
/// A scene file is small; a runaway paste must not reach the filesystem.
const MAX_SCRIPT_BYTES: usize = 256 * 1024;

const DEFAULT_RESOLUTION: (u32, u32) = (1920, 1080);
const DEFAULT_FPS: u32 = 60;
const DEFAULT_PRESET: &str = "medium";
const DEFAULT_CRF: u8 = 23;

/// x264 rate-control presets the CLI accepts (restated for arg validation).
pub const PRESETS: [&str; 10] = [
    "ultrafast", "superfast", "veryfast", "faster", "fast", "medium", "slow", "slower", "veryslow",
    "placebo",
];

/// sha256 of the pinned uv release archives — one entry per supported host
/// triple, values straight from the release's `sha256.sum`. A triple without
/// an entry is refused instead of downloaded unverified.
fn uv_digest(triple: &str) -> Option<&'static str> {
    match triple {
        "aarch64-apple-darwin" => {
            Some("9e859ab62a9ad9a37ad8f33bb6982fd1529f1d6cd166355b77eb30fec703a5e5")
        },
        "x86_64-apple-darwin" => {
            Some("3d03adbdd9f943190a6cc21042396d084f5389a2f2fdeea947616ed8f39d90f5")
        },
        "aarch64-unknown-linux-gnu" => {
            Some("0fde2c32458c8679c6abfd391a99a3c313527d777859ac2331aa9882bff0aa9e")
        },
        "x86_64-unknown-linux-gnu" => {
            Some("f5721ccf97321af0b405ca7d615a830a332848e3dfb293bcd93e95c829ab37a9")
        },
        "aarch64-unknown-linux-musl" => {
            Some("f6eab0649a3544e687ef5ecacac27130054fbbb53251f9bc97302bd10cd95fbe")
        },
        "x86_64-unknown-linux-musl" => {
            Some("926d1122d4033fc7ff0d710d65430d98fdb2fad1fd527ee7fb78ad244910a271")
        },
        "x86_64-pc-windows-msvc" => {
            Some("b656d0fee47bfac6d2656743c74131b248aaadcfa7359fa0b0c05b07d8ed576a")
        },
        "aarch64-pc-windows-msvc" => {
            Some("c01879cbb34ff21add63abe9a3ff44ce164eebf630b559b9a0fc3776604a86b9")
        },
        _ => None,
    }
}

/// The host triple whose uv archive this build downloads. `None` on a host
/// without a published archive — provisioning fails with a clear message
/// instead of fetching something unverified.
fn host_triple() -> Option<&'static str> {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        return Some("aarch64-apple-darwin");
    }
    if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        return Some("x86_64-apple-darwin");
    }
    if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        return Some("x86_64-pc-windows-msvc");
    }
    if cfg!(all(target_os = "windows", target_arch = "aarch64")) {
        return Some("aarch64-pc-windows-msvc");
    }
    if cfg!(all(target_os = "linux", target_arch = "aarch64", target_env = "musl")) {
        return Some("aarch64-unknown-linux-musl");
    }
    if cfg!(all(target_os = "linux", target_arch = "x86_64", target_env = "musl")) {
        return Some("x86_64-unknown-linux-musl");
    }
    if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        return Some("aarch64-unknown-linux-gnu");
    }
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return Some("x86_64-unknown-linux-gnu");
    }
    None
}

pub const UNSUPPORTED_MESSAGE: &str =
    "Animasi hanya tersedia di aplikasi desktop — perangkat ini tidak bisa menjalankan runtime render.";

/// The lane runs on desktop hosts only (see the module docs for why this is a
/// runtime gate, not a Cargo feature).
pub fn supported() -> bool {
    !cfg!(any(target_os = "android", target_os = "ios"))
}

// ── layout ──────────────────────────────────────────────────────────────────

fn root() -> PathBuf {
    kawai_paths::data_root().join("manimgx")
}

fn uv_dir() -> PathBuf {
    root().join("uv")
}

fn uv_bin() -> PathBuf {
    let exe = if cfg!(windows) { "uv.exe" } else { "uv" };
    match host_triple() {
        Some(triple) => uv_dir().join(format!("uv-{triple}")).join(exe),
        None => uv_dir().join(exe),
    }
}

fn env_dir() -> PathBuf {
    root().join("env")
}

fn python_install_dir() -> PathBuf {
    root().join("python")
}

fn cache_dir() -> PathBuf {
    root().join("cache")
}

fn work_dir() -> PathBuf {
    root().join("work")
}

fn python_bin() -> PathBuf {
    env_dir().join(if cfg!(windows) {
        "Scripts/python.exe"
    } else {
        "bin/python"
    })
}

fn manimgx_bin() -> PathBuf {
    env_dir().join(if cfg!(windows) {
        "Scripts/manimgx.exe"
    } else {
        "bin/manimgx"
    })
}

fn marker_path() -> PathBuf {
    root().join("installed.json")
}

fn last_error_path() -> PathBuf {
    root().join("last_error.txt")
}

// ── wire types ──────────────────────────────────────────────────────────────

/// Answer of `manimgx_status`. `ready` is a FILE read (the install marker plus
/// the two binaries), never a subprocess probe — the panel calls it on mount.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManimgxStatus {
    pub supported: bool,
    pub ready: bool,
    pub version: Option<String>,
    pub error: Option<String>,
}

pub fn status() -> ManimgxStatus {
    if !supported() {
        return ManimgxStatus::default();
    }
    let installed = marker_version();
    let ready = installed.is_some() && manimgx_bin().exists() && python_bin().exists();
    let error = if ready {
        None
    } else {
        std::fs::read_to_string(last_error_path())
            .ok()
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
    };
    let version = if ready { installed } else { None };
    ManimgxStatus {
        supported: true,
        ready,
        version,
        error,
    }
}

/// One render request. `scene` names the class when the file defines several
/// (the CLI refuses to guess); the rest map onto the render flags.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RenderRequest {
    pub script: String,
    pub scene: Option<String>,
    pub resolution: Option<String>,
    pub fps: Option<u32>,
    pub preset: Option<String>,
    pub crf: Option<u8>,
}

/// Resolved render options — every knob defaulted here so the outcome (and the
/// CLI's summary line) is deterministic even when the caller passed nothing.
#[derive(Debug, Clone)]
struct RenderOptions {
    width: u32,
    height: u32,
    fps: u32,
    preset: String,
    crf: u8,
}

/// What one render produced, in office-store ids.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderOutcome {
    pub file_id: String,
    pub file_name: String,
    pub storyboard_file_id: Option<String>,
    /// The CLI's own summary line (duration/resolution/fps/size/render time).
    pub report: String,
    pub duration_seconds: Option<f64>,
    pub resolution: Option<String>,
    pub fps: Option<u32>,
    /// The scene class actually rendered (learned from `inspect` when the
    /// caller did not name one).
    pub scene: Option<String>,
    /// False only when `inspect` reported layout problems (exit 1). Layout is
    /// a verdict, never a render blocker.
    pub layout_ok: bool,
    /// The `layout:` line, verbatim.
    pub layout: String,
}

/// `manimgx_setup` stream events. Terminal: `ready` / `error`.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SetupEvent {
    #[serde(rename_all = "camelCase")]
    Stage { stage: String, message: String },
    #[serde(rename_all = "camelCase")]
    Progress { received: u64, total: u64 },
    #[serde(rename_all = "camelCase")]
    Log { line: String },
    #[serde(rename_all = "camelCase")]
    Ready { version: String },
    #[serde(rename_all = "camelCase")]
    Error { message: String },
}

/// `manimgx_render` stream events. Terminal: `rendered` / `error`.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum RenderEvent {
    #[serde(rename_all = "camelCase")]
    Stage { stage: String, message: String },
    #[serde(rename_all = "camelCase")]
    Log { line: String },
    #[serde(rename_all = "camelCase")]
    Rendered {
        file_id: String,
        file_name: String,
        storyboard_file_id: Option<String>,
        report: String,
        duration_seconds: Option<f64>,
        resolution: Option<String>,
        fps: Option<u32>,
    },
    #[serde(rename_all = "camelCase")]
    Error { message: String },
}

// ── setup ───────────────────────────────────────────────────────────────────

/// Serialize provisioning. Two concurrent first-renders must not race the same
/// venv into existence; the loser finds `status().ready` and skips.
static SETUP_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub fn setup_stream() -> impl Stream<Item = SetupEvent> {
    worker_stream(
        |tx| async move { setup_worker(tx).await },
        |message| SetupEvent::Error { message },
    )
}

async fn setup_worker(tx: UnboundedSender<SetupEvent>) {
    match run_setup_reported(Some(&tx)).await {
        Ok(version) => {
            let _ = tx.send(SetupEvent::Ready { version });
        },
        Err(message) => {
            let _ = tx.send(SetupEvent::Error { message });
        },
    }
}

async fn run_setup_reported(tx: Option<&UnboundedSender<SetupEvent>>) -> Result<String, String> {
    match run_setup(tx).await {
        Ok(version) => Ok(version),
        Err(message) => {
            // Persist the failure so `status()` can explain a lane that never
            // became ready — a restart does not lose the why.
            let _ = std::fs::create_dir_all(root());
            let _ = std::fs::write(last_error_path(), &message);
            Err(message)
        },
    }
}

async fn run_setup(tx: Option<&UnboundedSender<SetupEvent>>) -> Result<String, String> {
    if !supported() {
        return Err(UNSUPPORTED_MESSAGE.to_string());
    }
    let _guard = SETUP_LOCK.lock().await;
    let current = status();
    if let (true, Some(version)) = (current.ready, current.version) {
        return Ok(version);
    }

    std::fs::create_dir_all(root()).map_err(|e| format!("gagal menyiapkan direktori runtime: {e}"))?;
    let stage = |name: &str, message: &str| {
        emit(
            tx,
            SetupEvent::Stage {
                stage: name.to_string(),
                message: message.to_string(),
            },
        )
    };

    // 1. the pinned uv build
    let uv_current = uv_bin().exists()
        && std::fs::read_to_string(uv_dir().join("version"))
            .map(|text| text.trim() == UV_VERSION)
            .unwrap_or(false);
    if !uv_current {
        stage(
            "uv",
            &format!("Mengunduh runtime uv {UV_VERSION} (sekali saja)…"),
        );
        download_uv(tx).await?;
    }

    // 2. the venv on uv's OWN interpreter — `only-managed` is the literal
    //    "not OS Python" guarantee: uv downloads CPython even when a matching
    //    system one exists, so nothing about the user's machine leaks in.
    if !python_bin().exists() {
        stage(
            "python",
            &format!("Menyiapkan Python {PYTHON_VERSION} terkelola…"),
        );
        if env_dir().exists() {
            // A half-created venv from a failed attempt: uv refuses to
            // overwrite an existing directory, so clear it and start over.
            std::fs::remove_dir_all(env_dir())
                .map_err(|e| format!("gagal membersihkan lingkungan lama: {e}"))?;
        }
        let output = run_uv(&[
            "venv".to_string(),
            "--python".to_string(),
            PYTHON_VERSION.to_string(),
            "--python-preference".to_string(),
            "only-managed".to_string(),
            env_dir().to_string_lossy().into_owned(),
        ])
        .await?;
        for line in output.lines().filter(|l| !l.trim().is_empty()) {
            emit(tx, SetupEvent::Log { line: line.to_string() });
        }
    }

    // 3. the pinned ManimGX wheel (idempotent when already installed)
    stage("install", "Memasang ManimGX…");
    let output = run_uv(&[
        "pip".to_string(),
        "install".to_string(),
        "--python".to_string(),
        python_bin().to_string_lossy().into_owned(),
        format!("manimgx=={MANIMGX_VERSION}"),
    ])
    .await?;
    for line in output.lines().filter(|l| !l.trim().is_empty()) {
        emit(tx, SetupEvent::Log { line: line.to_string() });
    }

    // 4. verify — the CLI answers `manimgx 0.1.1` on stdout
    stage("verify", "Memeriksa hasil pemasangan…");
    let probed = run_capture(&manimgx_bin(), &["--version".to_string()], SETUP_BUDGET, &root()).await?;
    let version = probed.stdout.trim().to_string();
    if probed.status != 0 || version.is_empty() {
        return Err(format!(
            "ManimGX tidak bisa dijalankan setelah pemasangan: {}",
            tail(&probed.stderr)
        ));
    }

    std::fs::write(
        marker_path(),
        json!({ "version": version, "installedAt": now_millis() })
            .to_string(),
    )
    .map_err(|e| format!("gagal menulis penanda pemasangan: {e}"))?;
    let _ = std::fs::remove_file(last_error_path());
    Ok(version)
}

async fn download_uv(tx: Option<&UnboundedSender<SetupEvent>>) -> Result<(), String> {
    let triple = host_triple()
        .ok_or_else(|| "arsitektur perangkat ini tidak didukung untuk runtime animasi".to_string())?;
    let digest = uv_digest(triple)
        .ok_or_else(|| format!("tidak ada arsip uv terverifikasi untuk {triple}"))?;
    let archive = if cfg!(windows) {
        format!("uv-{triple}.zip")
    } else {
        format!("uv-{triple}.tar.gz")
    };
    let url = format!("https://github.com/astral-sh/uv/releases/download/{UV_VERSION}/{archive}");

    let bytes = fetch_sha256(&url, digest, |received, total| {
        emit(
            tx,
            SetupEvent::Progress {
                received,
                total,
            },
        );
    })
    .await?;

    emit(
        tx,
        SetupEvent::Stage {
            stage: "uv".to_string(),
            message: "Mengekstrak runtime…".to_string(),
        },
    );
    let dest = uv_dir();
    if dest.exists() {
        std::fs::remove_dir_all(&dest).map_err(|e| format!("gagal membersihkan runtime lama: {e}"))?;
    }
    tokio::task::spawn_blocking(move || extract_archive(&bytes, &dest))
        .await
        .map_err(|e| format!("ekstraksi runtime gagal: {e}"))??;
    std::fs::write(uv_dir().join("version"), UV_VERSION)
        .map_err(|e| format!("gagal menulis versi runtime: {e}"))?;
    Ok(())
}

/// Stream `url` into memory while hashing it; refuse anything whose sha256
/// does not match `expected` (a pinned runtime is the whole point of pinning).
async fn fetch_sha256(
    url: &str,
    expected: &str,
    on_progress: impl Fn(u64, u64),
) -> Result<Vec<u8>, String> {
    let client = kawai_http_client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(600))
        .build()
        .map_err(|e| format!("klien jaringan tidak siap: {e}"))?;
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("unduhan runtime gagal: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("unduhan runtime gagal: HTTP {}", response.status()));
    }
    let total = response.content_length().unwrap_or(0);
    let mut hasher = Sha256::new();
    let mut bytes = Vec::with_capacity(total.max(16 * 1024 * 1024) as usize);
    let mut stream = response.bytes_stream();
    let mut received: u64 = 0;
    let mut last_emitted: u64 = 0;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("unduhan runtime terputus: {e}"))?;
        hasher.update(&chunk);
        bytes.extend_from_slice(&chunk);
        received += chunk.len() as u64;
        // Progress events are UI sugar — one per 512 KiB, not per chunk.
        if received - last_emitted >= 512 * 1024 {
            last_emitted = received;
            on_progress(received, total);
        }
    }
    on_progress(received, if total == 0 { received } else { total });
    let digest = hex::encode(hasher.finalize());
    if digest != expected {
        return Err(format!(
            "verifikasi runtime gagal: sha256 tidak cocok ({digest} ≠ {expected}) — unduhan dibuang"
        ));
    }
    Ok(bytes)
}

/// Extract the uv archive into `dest`. The release ships a tar.gz with one
/// `uv-<triple>/` top directory everywhere but Windows, which ships a .zip
/// with the same layout.
fn extract_archive(bytes: &[u8], dest: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dest).map_err(|e| format!("gagal membuat direktori runtime: {e}"))?;
    #[cfg(target_os = "windows")]
    {
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
            .map_err(|e| format!("arsip runtime tidak terbaca: {e}"))?;
        for index in 0..archive.len() {
            let mut entry = archive
                .by_index(index)
                .map_err(|e| format!("arsip runtime rusak: {e}"))?;
            // Vanilla API surface (`name()`/`is_dir()`/`Read`) — this branch
            // compiles only on a Windows host, so it stays on the shape that
            // has been stable across zip majors. Traversal entries are
            // skipped, never written.
            let name = entry.name().to_string();
            if name.starts_with('/') || name.contains("..") || name.contains('\\') {
                continue;
            }
            let out = dest.join(&name);
            if entry.is_dir() {
                std::fs::create_dir_all(&out)
                    .map_err(|e| format!("gagal membuat folder arsip: {e}"))?;
            } else {
                if let Some(parent) = out.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| format!("gagal membuat folder arsip: {e}"))?;
                }
                let mut buffer = Vec::new();
                entry
                    .read_to_end(&mut buffer)
                    .map_err(|e| format!("gagal membaca arsip: {e}"))?;
                std::fs::write(&out, &buffer)
                    .map_err(|e| format!("gagal menulis arsip: {e}"))?;
            }
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let decoder = flate2::read::GzDecoder::new(bytes);
        let mut archive = tar::Archive::new(decoder);
        archive
            .unpack(dest)
            .map_err(|e| format!("gagal mengekstrak runtime: {e}"))
    }
}

// ── render ──────────────────────────────────────────────────────────────────

/// The agent-tool path: no stream, no events — the outcome or the error.
pub async fn render(user_id: &str, request: RenderRequest) -> Result<RenderOutcome, String> {
    render_inner(user_id, &request, None).await
}

/// The panel path: a cancellable stream of stage/log events ending in
/// `rendered`. Dropping the stream kills the child renderer.
pub fn render_stream(user_id: String, request: RenderRequest) -> impl Stream<Item = RenderEvent> {
    worker_stream(
        move |tx| async move {
            match render_inner(&user_id, &request, Some(&tx)).await {
                Ok(outcome) => {
                    let _ = tx.send(RenderEvent::Rendered {
                        file_id: outcome.file_id,
                        file_name: outcome.file_name,
                        storyboard_file_id: outcome.storyboard_file_id,
                        report: outcome.report,
                        duration_seconds: outcome.duration_seconds,
                        resolution: outcome.resolution,
                        fps: outcome.fps,
                    });
                },
                Err(message) => {
                    let _ = tx.send(RenderEvent::Error { message });
                },
            }
        },
        |message| RenderEvent::Error { message },
    )
}

async fn render_inner(
    user_id: &str,
    request: &RenderRequest,
    tx: Option<&UnboundedSender<RenderEvent>>,
) -> Result<RenderOutcome, String> {
    if !supported() {
        return Err(UNSUPPORTED_MESSAGE.to_string());
    }
    let options = validate(request)?;

    // The lane's install card is the primary setup path, but a tool call (or a
    // stale panel) can arrive first — self-provision instead of failing.
    if !status().ready {
        emit(
            tx,
            RenderEvent::Stage {
                stage: "setup".to_string(),
                message: "Menyiapkan runtime animasi (sekali saja, bisa beberapa menit)…".to_string(),
            },
        );
        run_setup_reported(None).await?;
    }

    let run_dir = work_dir().join(format!("render-{}", now_millis()));
    std::fs::create_dir_all(&run_dir)
        .map_err(|e| format!("gagal membuat direktori kerja: {e}"))?;
    sweep_stale_run_dirs();
    let result = render_in_dir(user_id, request, &options, &run_dir, tx).await;
    // Scratch is scratch: the artifacts live in the office store now, and a
    // failed run leaves nothing worth keeping (the error carries the stderr).
    let _ = std::fs::remove_dir_all(&run_dir);
    result
}

async fn render_in_dir(
    user_id: &str,
    request: &RenderRequest,
    options: &RenderOptions,
    run_dir: &Path,
    tx: Option<&UnboundedSender<RenderEvent>>,
) -> Result<RenderOutcome, String> {
    let script_path = run_dir.join("scene.py");
    std::fs::write(&script_path, request.script.as_bytes())
        .map_err(|e| format!("gagal menulis scene: {e}"))?;

    // Preflight: no video, seconds. Teaches us the scene class (so the stored
    // file is named after it), gives the layout verdict, and fails fast on a
    // script that cannot compile — minutes before the renderer would.
    emit(
        tx,
        RenderEvent::Stage {
            stage: "render".to_string(),
            message: "Memeriksa scene…".to_string(),
        },
    );
    let mut inspect_args = vec!["inspect".to_string(), script_path.to_string_lossy().into_owned()];
    if let Some(scene) = &request.scene {
        inspect_args.push(scene.clone());
    }
    let inspected =
        run_capture(&manimgx_bin(), &inspect_args, INSPECT_BUDGET, run_dir).await?;
    for line in inspected
        .stdout
        .lines()
        .chain(inspected.stderr.lines())
        .take(60)
    {
        emit(tx, RenderEvent::Log { line: line.to_string() });
    }
    let report = parse_inspect(&inspected.stdout);
    // Exit 1 is a layout verdict (documented CLI contract) — only a run with
    // no summary at all is a failure (syntax/import errors land here).
    if report.scene.is_none() && report.layout.is_none() && inspected.status != 0 {
        return Err(format!("scene tidak bisa diperiksa: {}", tail(&inspected.stderr)));
    }

    let stem = report
        .scene
        .clone()
        .or_else(|| request.scene.clone())
        .unwrap_or_else(|| "animation".to_string());
    let output_path = run_dir.join(format!("{stem}.mp4"));
    emit(
        tx,
        RenderEvent::Stage {
            stage: "render".to_string(),
            message: format!(
                "Merender {stem} ({}x{} @ {} fps)…",
                options.width, options.height, options.fps
            ),
        },
    );
    let mut args = vec![
        "render".to_string(),
        script_path.to_string_lossy().into_owned(),
    ];
    if let Some(scene) = &request.scene {
        args.push(scene.clone());
    }
    args.push("-o".to_string());
    args.push(output_path.to_string_lossy().into_owned());
    args.push("-r".to_string());
    args.push(format!("{}x{}", options.width, options.height));
    args.push("--fps".to_string());
    args.push(options.fps.to_string());
    args.push("--preset".to_string());
    args.push(options.preset.clone());
    args.push("--crf".to_string());
    args.push(options.crf.to_string());
    let rendered =
        run_streaming_child(&manimgx_bin(), &args, RENDER_BUDGET, run_dir, tx).await?;
    if rendered.status != 0 {
        return Err(format!("render gagal: {}", tail(&rendered.stderr)));
    }

    let summary_line = rendered
        .stdout
        .lines()
        .find(|line| parse_summary_line(line).is_some());
    let (duration_seconds, resolution, fps) = summary_line
        .and_then(parse_summary_line)
        .unwrap_or((None, None, None));
    let summary = summary_line.unwrap_or("").trim().to_string();
    let layout = report
        .layout
        .unwrap_or_else(|| "pemeriksaan layout tidak tersedia".to_string());
    let layout_ok = inspected.status != 1;

    let video_bytes = std::fs::read(&output_path)
        .map_err(|e| format!("hasil render tidak ditemukan: {e}"))?;
    let storyboard_bytes = rendered
        .stdout
        .lines()
        .find_map(|line| line.strip_prefix("storyboard: ").map(str::to_string))
        .map(|path| absolutize(run_dir, &path))
        .and_then(|path| std::fs::read(path).ok());

    emit(
        tx,
        RenderEvent::Stage {
            stage: "store".to_string(),
            message: "Menyimpan ke Library…".to_string(),
        },
    );

    // Landing in the office store is what makes the render a PRODUCT artifact
    // (Library/files panel), not a temp path. Two imports, one blocking task.
    let stamp = now_hex();
    let video_name = format!("manimgx-{stamp}-{stem}.mp4");
    let storyboard_name = format!("manimgx-{stamp}-{stem}.storyboard.png");
    let owner = user_id.to_string();
    let (file_id, file_name, storyboard_file_id) =
        tokio::task::spawn_blocking(move || -> Result<(String, String, Option<String>), String> {
            let video = kawai_office::store::import_as(
                &owner,
                &video_name,
                &video_bytes,
                kawai_office::store::ArtifactKind::Video,
                "manimgx",
                None,
            )?;
            let storyboard = storyboard_bytes
                .map(|bytes| {
                    kawai_office::store::import_as(
                        &owner,
                        &storyboard_name,
                        &bytes,
                        kawai_office::store::ArtifactKind::Image,
                        "manimgx",
                        None,
                    )
                })
                .transpose()?;
            Ok((video.id, video_name, storyboard.map(|file| file.id)))
        })
        .await
        .map_err(|e| format!("penyimpanan gagal: {e}"))??;

    Ok(RenderOutcome {
        file_id,
        file_name,
        storyboard_file_id,
        report: summary,
        duration_seconds,
        resolution,
        fps,
        scene: report.scene,
        layout_ok,
        layout,
    })
}

// ── child processes ─────────────────────────────────────────────────────────

struct ChildOutput {
    status: i32,
    stdout: String,
    stderr: String,
}

/// Run a short child to completion with captured pipes (setup steps, inspect).
async fn run_capture(
    bin: &Path,
    args: &[String],
    budget: Duration,
    cwd: &Path,
) -> Result<ChildOutput, String> {
    let mut cmd = child_command(bin, args, cwd);
    let output = tokio::time::timeout(budget, cmd.output())
        .await
        .map_err(|_| format!("{} melebihi batas waktu", bin.display()))?
        .map_err(|e| format!("gagal menjalankan {}: {e}", bin.display()))?;
    Ok(ChildOutput {
        status: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

async fn run_uv(args: &[String]) -> Result<String, String> {
    let output = run_capture(&uv_bin(), args, SETUP_BUDGET, &root()).await?;
    if output.status != 0 {
        let step = args.first().map(String::as_str).unwrap_or("uv");
        return Err(format!("uv {step} gagal: {}", tail(&output.stderr)));
    }
    Ok(output.stdout)
}

/// Every uv invocation runs pinned and isolated: our cache, our interpreter
/// store, no progress bars in captured output, and a work-dir CWD so a stray
/// `pyproject.toml` in the user's CWD can never change behavior.
fn child_command(bin: &Path, args: &[String], cwd: &Path) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(bin);
    cmd.args(args)
        .current_dir(cwd)
        .env("UV_PYTHON_INSTALL_DIR", python_install_dir())
        .env("UV_CACHE_DIR", cache_dir())
        .env("UV_NO_PROGRESS", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // A dropped future (cancel, timeout) must not orphan the child.
        .kill_on_drop(true);
    cmd
}

/// Run the renderer with LIVE log lines forwarded to the stream. Cancellation
/// and the budget both kill the child; the pipe pumps end when it dies.
async fn run_streaming_child(
    bin: &Path,
    args: &[String],
    budget: Duration,
    cwd: &Path,
    tx: Option<&UnboundedSender<RenderEvent>>,
) -> Result<ChildOutput, String> {
    let mut child = child_command(bin, args, cwd)
        .spawn()
        .map_err(|e| format!("gagal menjalankan {}: {e}", bin.display()))?;
    let stdout = child.stdout.take().ok_or("stdout renderer tidak tersedia")?;
    let stderr = child.stderr.take().ok_or("stderr renderer tidak tersedia")?;

    let out_lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let err_lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let pump_out = tokio::spawn(pump_lines(stdout, tx.cloned(), Arc::clone(&out_lines)));
    let pump_err = tokio::spawn(pump_lines(stderr, tx.cloned(), Arc::clone(&err_lines)));

    let cancelled = async {
        match tx {
            Some(sender) => sender.closed().await,
            None => std::future::pending::<()>().await,
        }
    };
    let status = tokio::select! {
        waited = child.wait() => waited
            .map_err(|e| format!("render terputus: {e}"))?,
        _ = cancelled => {
            let _ = child.kill().await;
            return Err("render dibatalkan".to_string());
        },
        _ = tokio::time::sleep(budget) => {
            let _ = child.kill().await;
            return Err(format!(
                "render melebihi batas {} menit",
                budget.as_secs() / 60
            ));
        },
    };
    let _ = pump_out.await;
    let _ = pump_err.await;

    let stdout_text = out_lines.lock().map(|lines| lines.join("\n")).unwrap_or_default();
    let stderr_text = err_lines.lock().map(|lines| lines.join("\n")).unwrap_or_default();
    Ok(ChildOutput {
        status: status.code().unwrap_or(-1),
        stdout: stdout_text,
        stderr: stderr_text,
    })
}

/// Forward one pipe's lines to the stream and keep a copy for the summary
/// parse. Ends when the child exits (pipes close) — including when we kill it.
async fn pump_lines<R: tokio::io::AsyncRead + Unpin>(
    reader: R,
    tx: Option<UnboundedSender<RenderEvent>>,
    sink: Arc<std::sync::Mutex<Vec<String>>>,
) {
    let mut lines = tokio::io::BufReader::new(reader).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if let Ok(mut buffer) = sink.lock() {
            buffer.push(line.clone());
        }
        if let Some(sender) = &tx {
            let _ = sender.send(RenderEvent::Log { line });
        }
    }
}

// ── parsing ─────────────────────────────────────────────────────────────────

struct InspectReport {
    scene: Option<String>,
    layout: Option<String>,
}

/// `scene.py: SquareToCircle, 3.00 s, 3 plays` → `SquareToCircle`;
/// `layout: no problems in 3 samples` → the verdict line.
fn parse_inspect(stdout: &str) -> InspectReport {
    let mut scene = None;
    let mut layout = None;
    for line in stdout.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("layout: ") {
            layout = Some(rest.trim().to_string());
            continue;
        }
        if scene.is_none()
            && !line.starts_with('#')
            && !line.starts_with("storyboard:")
            && !line.starts_with("layout:")
        {
            if let Some((_, after_colon)) = line.split_once(": ") {
                if let Some(name) = after_colon.split(',').next() {
                    let name = name.trim();
                    if valid_identifier(name) {
                        scene = Some(name.to_string());
                    }
                }
            }
        }
    }
    InspectReport { scene, layout }
}

/// `clip.mp4  3.00 s, 320x180 at 10 fps, 0.0 MB (rendered in 0.2 s)`
/// → (3.0, "320x180", 10).
fn parse_summary_line(line: &str) -> Option<(Option<f64>, Option<String>, Option<u32>)> {
    fn tokens(part: &str) -> Vec<&str> {
        part.split_whitespace().collect()
    }
    let parts: Vec<&str> = line.split(", ").collect();
    if parts.len() < 2 {
        return None;
    }
    let duration = tokens(parts[0])
        .windows(2)
        .find(|pair| pair[1] == "s")
        .and_then(|pair| pair[0].parse::<f64>().ok());
    let resolution = tokens(parts[1])
        .windows(2)
        .find(|pair| pair[1] == "at")
        .map(|pair| pair[0])
        .filter(|text| looks_like_resolution(text))
        .map(str::to_string);
    let fps = tokens(parts[1])
        .windows(2)
        .find(|pair| pair[1] == "fps")
        .and_then(|pair| pair[0].parse::<u32>().ok());
    if duration.is_none() && resolution.is_none() {
        return None;
    }
    Some((duration, resolution, fps))
}

fn looks_like_resolution(text: &str) -> bool {
    let Some((width, height)) = text.split_once('x') else {
        return false;
    };
    !width.is_empty() && !height.is_empty() && width.chars().all(|c| c.is_ascii_digit())
        && height.chars().all(|c| c.is_ascii_digit())
}

// ── validation ──────────────────────────────────────────────────────────────

fn validate(request: &RenderRequest) -> Result<RenderOptions, String> {
    if request.script.trim().is_empty() {
        return Err("script scene kosong — tulis dulu kode Manim-nya".to_string());
    }
    if request.script.len() > MAX_SCRIPT_BYTES {
        return Err(format!(
            "script terlalu besar ({} KB, batas {} KB)",
            request.script.len() / 1024,
            MAX_SCRIPT_BYTES / 1024
        ));
    }
    if let Some(scene) = &request.scene {
        if !valid_identifier(scene) {
            return Err(format!(
                "nama scene '{scene}' bukan identifier Python yang valid"
            ));
        }
    }
    let (width, height) = match &request.resolution {
        None => DEFAULT_RESOLUTION,
        Some(text) => parse_resolution(text)?,
    };
    let fps = request.fps.unwrap_or(DEFAULT_FPS);
    if !(1..=120).contains(&fps) {
        return Err(format!("fps harus 1..=120 (dapat {fps})"));
    }
    let preset = request
        .preset
        .clone()
        .unwrap_or_else(|| DEFAULT_PRESET.to_string());
    if !PRESETS.contains(&preset.as_str()) {
        return Err(format!(
            "preset '{}' tidak dikenal (pilihan: {})",
            preset,
            PRESETS.join(", ")
        ));
    }
    let crf = request.crf.unwrap_or(DEFAULT_CRF);
    if crf > 51 {
        return Err(format!("crf harus 0..=51 (dapat {crf})"));
    }
    Ok(RenderOptions {
        width,
        height,
        fps,
        preset,
        crf,
    })
}

fn parse_resolution(text: &str) -> Result<(u32, u32), String> {
    let fail = || {
        format!(
            "resolusi '{text}' tidak valid (format LEBARxTINGGI, mis. 1920x1080)"
        )
    };
    let Some((width, height)) = text.split_once('x') else {
        return Err(fail());
    };
    let (Ok(width), Ok(height)) = (
        width.trim().parse::<u32>(),
        height.trim().parse::<u32>(),
    ) else {
        return Err(fail());
    };
    if !(16..=7680).contains(&width) || !(16..=7680).contains(&height) {
        return Err(format!(
            "resolusi '{text}' di luar batas (16..7680 per sisi)"
        ));
    }
    // x264 needs even dimensions; failing here beats a cryptic encoder error.
    if width % 2 != 0 || height % 2 != 0 {
        return Err(format!(
            "resolusi '{text}': lebar dan tinggi harus genap (encoder x264)"
        ));
    }
    Ok((width, height))
}

fn valid_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {},
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

// ── small helpers ───────────────────────────────────────────────────────────

fn emit<E>(tx: Option<&UnboundedSender<E>>, event: E) {
    if let Some(sender) = tx {
        let _ = sender.send(event);
    }
}

/// Drive a worker task that publishes events into a channel, mapping a task
/// panic onto a terminal error event. Dropping the returned stream aborts the
/// worker — and with it any child process it owns (`kill_on_drop`).
fn worker_stream<E, Fut>(
    worker: impl FnOnce(UnboundedSender<E>) -> Fut,
    on_panic: impl Fn(String) -> E,
) -> impl Stream<Item = E>
where
    E: Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    async_stream::stream! {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<E>();
        struct AbortOnDrop(tokio::task::JoinHandle<()>);
        impl Drop for AbortOnDrop {
            fn drop(&mut self) {
                self.0.abort();
            }
        }
        let mut task = AbortOnDrop(tokio::spawn(worker(tx)));
        loop {
            tokio::select! {
                event = rx.recv() => match event {
                    Some(event) => yield event,
                    None => return,
                },
                joined = &mut task.0 => {
                    while let Ok(event) = rx.try_recv() {
                        yield event;
                    }
                    if let Err(error) = joined {
                        yield on_panic(format!("pekerjaan gagal: {error}"));
                    }
                    return;
                },
            }
        }
    }
}

/// Scratch dirs from a crashed run (the app died mid-render) hold an MP4
/// forever — sweep anything older than six hours. Active runs are minutes.
fn sweep_stale_run_dirs() {
    const STALE: Duration = Duration::from_secs(6 * 3600);
    let Ok(entries) = std::fs::read_dir(work_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let expired = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > STALE);
        if expired {
            let _ = std::fs::remove_dir_all(path);
        }
    }
}

fn absolutize(base: &Path, path: &str) -> PathBuf {
    let path = Path::new(path);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

fn now_millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

fn now_hex() -> String {
    format!("{:x}", now_millis())
}

fn tail(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= 400 {
        return trimmed.to_string();
    }
    let cut = trimmed
        .char_indices()
        .rev()
        .nth(399)
        .map(|(index, _)| index)
        .unwrap_or(0);
    trimmed[cut..].to_string()
}

fn marker_version() -> Option<String> {
    let raw = std::fs::read_to_string(marker_path()).ok()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    value
        .get("version")
        .and_then(|version| version.as_str())
        .map(str::to_string)
}

// ── tests (pure parsing/validation — no network, no runtime) ────────────────

#[cfg(test)]
mod tests {
    use super::*;

    const RENDER_STDOUT: &str = "r1/clip.mp4  3.00 s, 320x180 at 10 fps, 0.0 MB (rendered in 0.2 s)\n\
         storyboard: r1/clip.storyboard.png\n\
         layout: no problems in 3 samples\n";

    #[test]
    fn summary_line_parses_duration_resolution_and_fps() {
        let line = RENDER_STDOUT.lines().next().unwrap();
        let (duration, resolution, fps) = parse_summary_line(line).expect("summary parses");
        assert_eq!(duration, Some(3.0));
        assert_eq!(resolution.as_deref(), Some("320x180"));
        assert_eq!(fps, Some(10));
    }

    #[test]
    fn summary_line_rejects_unrelated_output() {
        assert!(parse_summary_line("storyboard: r1/clip.storyboard.png").is_none());
        assert!(parse_summary_line("layout: no problems in 3 samples").is_none());
    }

    #[test]
    fn inspect_parses_scene_name_and_layout() {
        let report = parse_inspect(RENDER_STDOUT);
        assert_eq!(report.scene.as_deref(), None); // the render summary is not an inspect line
        assert_eq!(report.layout.as_deref(), Some("no problems in 3 samples"));

        let report = parse_inspect(
            "scene.py: SquareToCircle, 3.00 s, 3 plays\nstoryboard: scene.storyboard.png\nlayout: 2 problems in 3 samples\n",
        );
        assert_eq!(report.scene.as_deref(), Some("SquareToCircle"));
        assert_eq!(report.layout.as_deref(), Some("2 problems in 3 samples"));
    }

    #[test]
    fn inspect_scene_name_survives_noise_but_not_paths() {
        let report = parse_inspect(
            "scene.py: TwoScenes, 1.00 s, 1 plays\n#0  0.0–1.0s  scene.py:12  Play(…)\nstoryboard: x.png\nlayout: no problems in 1 samples\n",
        );
        // The `#N` timeline row must not shadow the summary line; the first
        // valid identifier wins.
        assert_eq!(report.scene.as_deref(), Some("TwoScenes"));
    }

    #[test]
    fn resolution_validation_accepts_presets_and_rejects_the_rest() {
        assert_eq!(parse_resolution("1920x1080").unwrap(), (1920, 1080));
        assert!(parse_resolution("1280x720").is_ok());
        assert!(parse_resolution("1080p").is_err());
        assert!(parse_resolution("1920").is_err());
        assert!(parse_resolution("1919x1080").is_err()); // odd width
        assert!(parse_resolution("0x1080").is_err());
        assert!(parse_resolution("99999x1080").is_err());
    }

    #[test]
    fn validation_defaults_match_the_cli() {
        let options = validate(&RenderRequest {
            script: "import manimgx as m\n".to_string(),
            ..Default::default()
        })
        .expect("defaults validate");
        assert_eq!((options.width, options.height), DEFAULT_RESOLUTION);
        assert_eq!(options.fps, DEFAULT_FPS);
        assert_eq!(options.preset, DEFAULT_PRESET);
        assert_eq!(options.crf, DEFAULT_CRF);
    }

    #[test]
    fn validation_rejects_bad_scenes_and_args() {
        assert!(validate(&RenderRequest::default())
            .unwrap_err()
            .contains("kosong"));
        assert!(validate(&RenderRequest {
            script: "x".to_string(),
            scene: Some("1Bad".to_string()),
            ..Default::default()
        })
        .unwrap_err()
        .contains("identifier"));
        assert!(validate(&RenderRequest {
            script: "x".to_string(),
            preset: Some("turbo".to_string()),
            ..Default::default()
        })
        .unwrap_err()
        .contains("preset"));
        assert!(validate(&RenderRequest {
            script: "x".to_string(),
            fps: Some(0),
            ..Default::default()
        })
        .unwrap_err()
        .contains("fps"));
        assert!(validate(&RenderRequest {
            script: "x".to_string(),
            crf: Some(99),
            ..Default::default()
        })
        .unwrap_err()
        .contains("crf"));
    }

    #[test]
    fn uv_digests_cover_every_host_triple_the_archive_map_names() {
        for triple in [
            "aarch64-apple-darwin",
            "x86_64-apple-darwin",
            "aarch64-unknown-linux-gnu",
            "x86_64-unknown-linux-gnu",
            "aarch64-unknown-linux-musl",
            "x86_64-unknown-linux-musl",
            "x86_64-pc-windows-msvc",
            "aarch64-pc-windows-msvc",
        ] {
            let digest = uv_digest(triple).expect("digest pinned");
            assert_eq!(digest.len(), 64, "{triple} digest is sha256 hex");
        }
        assert_eq!(uv_digest("wasm32-unknown-unknown"), None);
    }

    #[test]
    fn status_reports_unsupported_platforms_without_touching_the_filesystem() {
        // Not a real platform check (this host IS supported) — the shape must
        // stay: `supported: false` means ready=false, version=None, error=None.
        if !supported() {
            let status = status();
            assert!(!status.ready);
            assert!(status.version.is_none());
            assert!(status.error.is_none());
        }
    }
}
