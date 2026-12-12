//! The 3D stills lane — [Jolteon](https://github.com/wrong-nebula/jolteon), a
//! pure-Rust CPU headless renderer, in-process.
//!
//! Why this exists: the Generator's 3D lane (`civitai_tools`, Civitai polyGen)
//! lands a `.glb` in the Library and stops there — the user has a mesh and no
//! way to look at it. This closes the loop: a stored model becomes a lit,
//! framed PNG still (`media_3d_render` → here → office store), and the same
//! lane renders a hand-authored `.jolt` scene when the user wants full control.
//!
//! Design notes that are NOT obvious from the call sites:
//!
//! * **In-process, never a sidecar.** A phone forbids executing a binary from
//!   a writable directory (targetSdk 29+), so a `jolteon` subprocess would be
//!   a desktop-only shortcut that rots the moment mobile ships. The crate is
//!   zero-external-dependency, so linking it is genuinely cheap (+1.4 MB
//!   stripped, measured on aarch64).
//! * **The engine is blocking.** `render_scene_with_cache` has no cancel hook,
//!   so the whole parse→render→PNG call runs on `spawn_blocking`. A still is
//!   sub-second on desktop (measured: 97-270 ms at 1280×720); the animation
//!   lane (frames, cancellation) is a separate phase — see the tool comment.
//! * **`strict` never discards the image.** `eval_to_png_auto(code, false, …)`
//!   writes the PNG even when the oracle fails, and reports the failures as
//!   `issues` — the same repair loop `manimgx::inspect` gives the animation
//!   lane. A scene the model framed badly is still a usable still; a discarded
//!   frame teaches it nothing.
//! * **One still, four angles.** A stored model also gets a 4-view contact
//!   sheet (`Session::export_contact_sheet` — front/side/top/three-quarter at
//!   quarter-size tiles) stored beside it. One angle cannot prove a mesh, and
//!   the sheet is four renders of the scene that was already built.
//! * **No confirmation gate.** Unlike the animation lane (minutes of device
//!   time) and the Civitai lanes (Buzz), this is a local sub-second render with
//!   no spend. Gating it would tax every call for nothing.

use std::path::{Path, PathBuf};
use std::time::Duration;

use jolteon_dsl::Session;
use kawai_office::store::{self, ArtifactKind, OfficeFile};
use serde::Deserialize;

use crate::logic::glb_pose;

/// Default frame size. Jolteon's own default is 512×512 — a thumbnail.
pub const DEFAULT_RESOLUTION: (u32, u32) = (1280, 720);

/// Answered when the lane is compiled into a process that must not offer it
/// (the web server). Runtime gate, not `#[cfg]` — a build can carry `desktop`
/// AND `web` at once (`cargo check --features web`, linux-check's
/// `release-desktop,web`), and there the module compiles while the lane must
/// answer no.
pub const UNSUPPORTED_MESSAGE: &str = "3D rendering is not available in this build";

/// Upper bound on a model-authored scene. A `.jolt` file is a few hundred
/// bytes; anything past this is a paste accident, and the renderer would pay
/// for it in parse time and memory.
pub const MAX_SCRIPT_BYTES: usize = 64 * 1024;

/// Meshes Jolteon's loaders actually read AND the office store accepts. `.fbx`
/// is deliberately absent: the Generator's 3D lane stores one, but no loader
/// exists here — the `.glb` twin is the input, and the error says so.
const MESH_EXTENSIONS: [&str; 4] = ["glb", "gltf", "obj", "stl"];

/// Scratch directories older than this are swept on the next render. A render
/// cleans up after itself; this is the backstop for a process killed mid-run.
const STALE_RUN_DIR: Duration = Duration::from_secs(6 * 3600);

/// One render request. `script` and `fileId` are mutually exclusive sources;
/// the rest are framing/placement knobs for the `fileId` path (a `script`
/// carries its own `camera`/`render` statements).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StillRequest {
    /// Full Jolteon-Pipe source (see `jolteon_dsl::spec_text`).
    pub script: Option<String>,
    /// A stored mesh (`.glb`/`.gltf`/`.obj`/`.stl`) in the office Library.
    pub file_id: Option<String>,
    /// Output name; defaults to the model's stem, else `jolteon-<millis>`.
    pub name: Option<String>,
    /// `WIDTHxHEIGHT`. Ignored by a `script` that carries its own `render()`.
    pub resolution: Option<String>,
    /// Orbit angle for the generated `fileId` camera, degrees.
    pub azimuth: Option<f32>,
    /// Camera elevation for the generated `fileId` camera, degrees.
    pub elevation: Option<f32>,
    /// Contact sheet: `"4view"` / `"turn6"` / `"off"`. Defaults to `"4view"`
    /// for a stored model (a mesh is what benefits from every side) and
    /// `"off"` for an authored script (its camera IS the shot).
    pub sheet: Option<String>,
    /// Pose a rigged `.glb` (a BoneDry rig+clip export) at this many seconds
    /// into its animation before rendering: the skin, the clip channels and
    /// the facial morph weights are sampled and baked into the imported
    /// vertices. `None` renders the bind pose. Only the `fileId` path honours
    /// it, and only for `.glb` sources.
    pub at: Option<f64>,
}

/// One stored contact sheet — every angle of the same scene in one PNG.
#[derive(Debug, Clone)]
pub struct Sheet {
    /// `"4view"` (front/left/top/three-quarter) or `"turn6"` (turntable).
    pub kind: String,
    pub file_id: String,
    pub file_name: String,
}

/// What the tool envelope and the smoke read.
#[derive(Debug, Clone)]
pub struct StillOutcome {
    pub file_id: String,
    pub file_name: String,
    /// Where the scene came from: `"script"` or `"file:<fileId>"`.
    pub source: String,
    pub width: u32,
    pub height: u32,
    pub elapsed_ms: u64,
    /// The oracle's verdict (`strict_pass`). False still produces a file.
    pub ok: bool,
    /// The renderer's ~95-token summary (camera, exposure, objects, lights).
    pub report: String,
    /// The oracle's numbered failures — the repair signal.
    pub issues: Vec<String>,
    /// The exact script that ran, so a generated scene can be edited and
    /// re-rendered instead of regenerated.
    pub script: String,
    /// Stored contact sheets. Empty when none was requested or the export
    /// failed; a sheet failure never costs the still.
    pub sheets: Vec<Sheet>,
    /// Why the requested contact sheet is missing, when it failed.
    pub sheet_error: Option<String>,
    /// The time the rigged model was posed at, when a bake actually happened.
    /// `None` = bind pose (no `at` requested, or the glb carries no skin and
    /// no animation to pose).
    pub posed_at: Option<f64>,
}

/// The lane's runtime gate: compiled in, and no web server in this process.
pub fn supported() -> bool {
    !cfg!(feature = "web")
}

/// Render one still and land it in the office Library.
pub async fn render_still(user_id: &str, request: StillRequest) -> Result<StillOutcome, String> {
    if !supported() {
        return Err(UNSUPPORTED_MESSAGE.to_string());
    }
    let prepared = prepare(user_id, &request)?;

    let run_dir = root().join(run_dir_name());
    std::fs::create_dir_all(&run_dir)
        .map_err(|e| format!("gagal membuat direktori kerja: {e}"))?;
    sweep_stale_run_dirs();
    let outcome = render_in_dir(user_id, prepared, &run_dir).await;
    // Scratch is scratch: the PNG lives in the office store, and a failed
    // render carries its reason in the error, not in a leftover file.
    let _ = std::fs::remove_dir_all(&run_dir);
    outcome
}

/// A validated request. A `script` runs verbatim; a stored model gets the
/// generated import scene, optionally after a pose-bake (`at` seconds into
/// the rig's clip — see `glb_pose`).
enum SceneSource {
    Script(String),
    Model {
        path: PathBuf,
        width: u32,
        height: u32,
        azimuth: f32,
        elevation: f32,
        pose_at: Option<f64>,
    },
}

/// A validated request: the scene to run, the stored-file name to derive an
/// output name from, and the elapsed-time clock's origin.
struct Prepared {
    scene: SceneSource,
    source: String,
    output_name: String,
    /// `None` = no sheet, else the `export_contact_sheet` kind.
    sheet: Option<&'static str>,
}

fn prepare(user_id: &str, request: &StillRequest) -> Result<Prepared, String> {
    let script = request.script.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let file_id = request.file_id.as_deref().map(str::trim).filter(|s| !s.is_empty());

    match (script, file_id) {
        (Some(_), Some(_)) => Err(
            "pass either `script` (Jolteon-Pipe source) or `fileId` (a stored 3D model), not both"
                .to_string(),
        ),
        (Some(script), None) => {
            if script.len() > MAX_SCRIPT_BYTES {
                return Err(format!(
                    "script is {} bytes — the limit is {MAX_SCRIPT_BYTES}",
                    script.len()
                ));
            }
            if request.at.is_some() {
                return Err(
                    "`at` poses a stored rigged .glb (fileId) — a `script` render has nothing to pose"
                        .to_string(),
                );
            }
            Ok(Prepared {
                scene: SceneSource::Script(script.to_string()),
                source: "script".to_string(),
                output_name: output_name(request.name.as_deref(), None),
                sheet: parse_sheet(request.sheet.as_deref(), false)?,
            })
        }
        (None, Some(file_id)) => {
            let (path, info) = store::resolve(user_id, file_id)
                .map_err(|e| format!("model file {file_id}: {e}"))?;
            let ext = Path::new(&info.original_name)
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
                .unwrap_or_default();
            if !MESH_EXTENSIONS.contains(&ext.as_str()) {
                return Err(format!(
                    "{file_id} is a .{ext} file — Jolteon reads {}; pass the stored .glb twin \
                     (the 3D lane keeps one beside an .fbx)",
                    MESH_EXTENSIONS.join(" / ")
                ));
            }
            if request.at.is_some() && ext != "glb" {
                return Err(format!(
                    "`at` poses a rigged .glb — {file_id} is a .{ext}; pass the .glb twin"
                ));
            }
            let (width, height) = parse_resolution(request.resolution.as_deref())?;
            Ok(Prepared {
                scene: SceneSource::Model {
                    path,
                    width,
                    height,
                    azimuth: request.azimuth.unwrap_or(22.0),
                    elevation: request.elevation.unwrap_or(18.0),
                    pose_at: request.at,
                },
                source: format!("file:{file_id}"),
                output_name: output_name(
                    request.name.as_deref(),
                    Path::new(&info.original_name)
                        .file_stem()
                        .and_then(|s| s.to_str()),
                ),
                sheet: parse_sheet(request.sheet.as_deref(), true)?,
            })
        }
        (None, None) => Err(
            "pass `script` (Jolteon-Pipe source) or `fileId` (a stored 3D model) — nothing to render"
                .to_string(),
        ),
    }
}

async fn render_in_dir(
    user_id: &str,
    prepared: Prepared,
    run_dir: &Path,
) -> Result<StillOutcome, String> {
    let png_path = run_dir.join("scene.png");
    let posed_path = run_dir.join("posed.glb");
    let owner = user_id.to_string();
    let output_name = prepared.output_name.clone();
    let sheet_kind = prepared.sheet;
    let started = std::time::Instant::now();

    // Every step here is blocking (pose-bake, parse, render, PNG write, store
    // import), so it runs on one blocking task — an `.await` between the bake
    // and the render would only park a tokio worker for nothing.
    let rendered = tokio::task::spawn_blocking(move || -> Result<Stored, String> {
        let (script, posed_at) = match prepared.scene {
            SceneSource::Script(script) => (script, None),
            SceneSource::Model { path, width, height, azimuth, elevation, pose_at } => {
                // `at` bakes the rig's clip into the vertices before import;
                // a glb without skin and animation keeps the original file —
                // its bind pose IS its only pose, and `posed_at` stays None
                // so the caller can tell the difference.
                let (import_path, posed_at) = match pose_at {
                    None => (path, None),
                    Some(at) => {
                        let bytes =
                            std::fs::read(&path).map_err(|e| format!("gagal membaca model: {e}"))?;
                        match glb_pose::bake(&bytes, at, None)? {
                            None => (path, None),
                            Some(bake) => {
                                std::fs::write(&posed_path, &bake.glb)
                                    .map_err(|e| format!("gagal menulis posed.glb: {e}"))?;
                                (posed_path, Some(bake.seconds))
                            }
                        }
                    }
                };
                (import_script(&import_path, width, height, azimuth, elevation)?, posed_at)
            }
        };
        let mut session = Session::new();
        let eval = session.eval_to_png_auto(&script, false, &png_path)?;
        if !eval.rendered {
            // A DSL/loader error: the PNG was never written, so there is
            // nothing to save. The summary is the parser's message.
            return Err(eval.summary);
        }
        let bytes = std::fs::read(&png_path).map_err(|e| format!("gagal membaca render: {e}"))?;
        let file = store::import_as(
            &owner,
            &output_name,
            &bytes,
            ArtifactKind::Image,
            "jolteon",
            None,
        )?;
        // The still is the deliverable; a contact sheet is a bonus. Its
        // failure is reported, never propagated — losing the image the user
        // asked for because the sheet could not render would be the worse
        // trade.
        let (sheets, sheet_error) = match sheet_kind {
            None => (Vec::new(), None),
            Some(kind) => match session.export_contact_sheet(kind) {
                Ok(sheet_bytes) => {
                    let name = sheet_name(&output_name, kind);
                    match store::import_as(
                        &owner,
                        &name,
                        &sheet_bytes,
                        ArtifactKind::Image,
                        "jolteon",
                        None,
                    ) {
                        Ok(sheet) => (
                            vec![Sheet {
                                kind: kind.to_string(),
                                file_id: sheet.id,
                                file_name: sheet.original_name,
                            }],
                            None,
                        ),
                        Err(e) => (Vec::new(), Some(format!("contact sheet {kind}: {e}"))),
                    }
                }
                Err(e) => (Vec::new(), Some(format!("contact sheet {kind}: {e}"))),
            },
        };
        Ok(Stored {
            file,
            script,
            summary: eval.summary,
            ok: eval.ok,
            width: session.config.width,
            height: session.config.height,
            sheets,
            sheet_error,
            posed_at,
        })
    })
    .await
    .map_err(|e| format!("render gagal: {e}"))??;

    let (report, issues) = split_summary(&rendered.summary);
    Ok(StillOutcome {
        file_id: rendered.file.id.clone(),
        file_name: rendered.file.original_name.clone(),
        source: prepared.source,
        width: rendered.width,
        height: rendered.height,
        elapsed_ms: started.elapsed().as_millis() as u64,
        ok: rendered.ok,
        report,
        issues,
        script: rendered.script,
        sheets: rendered.sheets,
        sheet_error: rendered.sheet_error,
        posed_at: rendered.posed_at,
    })
}

struct Stored {
    file: OfficeFile,
    /// The script that actually ran (authored, or the generated import —
    /// against `posed.glb` when a bake happened).
    script: String,
    summary: String,
    ok: bool,
    width: u32,
    height: u32,
    sheets: Vec<Sheet>,
    sheet_error: Option<String>,
    posed_at: Option<f64>,
}

/// The generated scene for a stored mesh: load it, light it with the studio
/// 3-point environment, auto-frame it. No staged backdrop and no aimed lights
/// — the mesh's scale is unknown (a 0.3 m trinket and a 40 m building both
/// arrive here), and `frame()` is the one framing primitive that reads the
/// hero's actual bounds.
fn import_script(
    path: &Path,
    width: u32,
    height: u32,
    azimuth: f32,
    elevation: f32,
) -> Result<String, String> {
    let path = path.to_string_lossy().replace('\\', "/");
    if path.contains('"') {
        return Err("the stored model's path contains a quote; rename the file".to_string());
    }
    Ok(format!(
        "import(\"{path}\", as=\"hero\")\n\
         env(\"studio_3point\", ev=0.0, rot=25)\n\
         cam = camera(fov=40) | frame(hero, fill=0.78, az={azimuth}, el={elevation})\n\
         render(engine=\"fast\", res=({width}, {height}), tone=\"agx\", bloom=0.03, strict=false)\n"
    ))
}

/// `WIDTHxHEIGHT` with a sane bound. Jolteon's default is 512×512, which is a
/// thumbnail, not a still — the lane's default is 720p.
fn parse_resolution(spec: Option<&str>) -> Result<(u32, u32), String> {
    let (default_w, default_h) = DEFAULT_RESOLUTION;
    let Some(spec) = spec.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok((default_w, default_h));
    };
    let (w, h) = spec
        .split_once(['x', 'X'])
        .ok_or_else(|| format!("resolution must be WIDTHxHEIGHT (got {spec})"))?;
    let parse = |value: &str, label: &str| -> Result<u32, String> {
        value
            .trim()
            .parse::<u32>()
            .map_err(|_| format!("resolution {label} is not a number (got {spec})"))
    };
    let width = parse(w, "width")?;
    let height = parse(h, "height")?;
    if !(64..=4096).contains(&width) || !(64..=4096).contains(&height) {
        return Err(format!(
            "resolution {spec} is out of range — each side must be 64..4096"
        ));
    }
    Ok((width, height))
}

/// Contact-sheet kind. A stored model defaults to `4view` — one glance proves
/// the mesh from the front, the side, the top and three-quarter; an authored
/// script defaults to off, because its camera is the shot the author chose.
fn parse_sheet(spec: Option<&str>, from_model: bool) -> Result<Option<&'static str>, String> {
    let spec = spec.map(str::trim).filter(|s| !s.is_empty());
    match spec.map(str::to_ascii_lowercase).as_deref() {
        Some("4view") => Ok(Some("4view")),
        Some("turn6") => Ok(Some("turn6")),
        Some("off" | "none") => Ok(None),
        Some(other) => Err(format!(
            "sheet must be \"4view\", \"turn6\" or \"off\" (got {other})"
        )),
        None if from_model => Ok(Some("4view")),
        None => Ok(None),
    }
}

/// Output file name: the caller's choice, else the model's stem, else a
/// timestamp. Always `.png`, always bounded and path-safe.
fn output_name(explicit: Option<&str>, from_model: Option<&str>) -> String {
    let base = explicit
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| from_model.map(str::to_string))
        .unwrap_or_else(|| format!("jolteon-{}", now_millis()));
    let stem = Path::new(&base)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("jolteon");
    let safe = store::sanitize_component(stem);
    format!("{safe}.png")
}

/// The sheet sits beside the still it belongs to: `exeter_library-4view.png`.
/// The store keys the on-disk name by file id, so a collision with an existing
/// document is impossible anyway.
fn sheet_name(still: &str, kind: &str) -> String {
    let stem = still.strip_suffix(".png").unwrap_or(still);
    format!("{stem}-{kind}.png")
}

/// `format_summary` appends a `strict_failures:` block when the oracle fails.
/// Split it out: the card shows the verdict and the report separately, and the
/// model reads `issues` as the numbered repair list.
fn split_summary(summary: &str) -> (String, Vec<String>) {
    const MARKER: &str = "strict_failures:";
    let Some(at) = summary.find(MARKER) else {
        return (summary.trim().to_string(), Vec::new());
    };
    let report = summary[..at].trim_end().to_string();
    let issues = summary[at + MARKER.len()..]
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| line.trim_start_matches("- ").to_string())
        .collect();
    (report, issues)
}

fn root() -> PathBuf {
    kawai_paths::data_root().join("jolteon")
}

fn sweep_stale_run_dirs() {
    let Ok(entries) = std::fs::read_dir(root()) else {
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
            .is_some_and(|age| age > STALE_RUN_DIR);
        if expired {
            let _ = std::fs::remove_dir_all(path);
        }
    }
}

fn now_millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// Scratch directory name. The atomic suffix keeps two renders that start in
/// the same millisecond out of each other's `scene.png` — a collision would
/// hand one call the other's image.
fn run_dir_name() -> String {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    format!(
        "render-{}-{}",
        now_millis(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolution_parsing_is_bounded_and_explains_itself() {
        assert_eq!(parse_resolution(None).unwrap(), DEFAULT_RESOLUTION);
        assert_eq!(parse_resolution(Some("1920x1080")).unwrap(), (1920, 1080));
        assert_eq!(parse_resolution(Some(" 640 X 480 ")).unwrap(), (640, 480));
        assert!(parse_resolution(Some("1920")).unwrap_err().contains("WIDTHxHEIGHT"));
        assert!(parse_resolution(Some("widex720")).unwrap_err().contains("width"));
        assert!(parse_resolution(Some("8192x4320")).unwrap_err().contains("64..4096"));
    }

    #[test]
    fn output_names_are_sanitised_and_always_png() {
        assert_eq!(output_name(Some("Quarterly Report"), None), "Quarterly_Report.png");
        assert_eq!(output_name(None, Some("civitai-hunyuan3d-2f3e4d-1")), "civitai-hunyuan3d-2f3e4d-1.png");
        assert_eq!(output_name(Some("hero.jpg"), None), "hero.png");
        let generated = output_name(None, None);
        assert!(generated.starts_with("jolteon-") && generated.ends_with(".png"), "{generated}");
    }

    /// The sheet defaults are the lane's policy: a stored model is verified
    /// from every side, an authored scene keeps the camera its author chose.
    #[test]
    fn sheet_defaults_to_a_model_view_and_off_for_authored_scenes() {
        assert_eq!(parse_sheet(None, true).unwrap(), Some("4view"));
        assert_eq!(parse_sheet(None, false).unwrap(), None);
        assert_eq!(parse_sheet(Some("turn6"), true).unwrap(), Some("turn6"));
        assert_eq!(parse_sheet(Some(" OFF "), true).unwrap(), None);
        assert!(parse_sheet(Some("6view"), true).is_err());
        assert_eq!(sheet_name("exeter_library.png", "4view"), "exeter_library-4view.png");
        assert_eq!(sheet_name("hero", "turn6"), "hero-turn6.png");
    }

    /// The generated import scene must stay parseable by the DSL: the path is
    /// quoted, everything after it is literal DSL, and the framing knobs land
    /// in `frame()`.
    #[test]
    fn the_import_scene_is_a_complete_script() {
        let script = import_script(Path::new("/tmp/a b/model.glb"), 1280, 720, 22.0, 18.0).unwrap();
        assert!(script.contains("import(\"/tmp/a b/model.glb\", as=\"hero\")"), "{script}");
        assert!(script.contains("frame(hero, fill=0.78, az=22, el=18)"), "{script}");
        assert!(script.contains("render(engine=\"fast\", res=(1280, 720)"), "{script}");
        assert!(import_script(Path::new("/tmp/a\"b.glb"), 1280, 720, 0.0, 0.0).is_err());
    }

    /// The real summary block (`format_summary`), captured from a failing
    /// `pt` run — the split is what feeds the card and the repair loop.
    #[test]
    fn strict_failures_split_off_the_report() {
        let summary = "FAIL [4348.2ms cpu:pt 16spp] 1280x720 hash=fbba0e7f5614701a strict=FAIL\n\
                       cam: pos=(2.60,-6.93,3.11) fov=40 clear=3.11m clip=0 nan=0\n\
                       photo: Y_p05=0.26 p50=0.39 p95=0.53 | black=0.0% blown=0.0% stdev=0.10 | noise_p95=0.340 (5.6% conv)\n\
                       strict_failures:\n  - NOISE_OK: unconverged frame (noise_p95=0.340 > 0.100)\n";
        let (report, issues) = split_summary(summary);
        assert!(report.ends_with("(5.6% conv)"), "{report}");
        assert_eq!(issues, vec!["NOISE_OK: unconverged frame (noise_p95=0.340 > 0.100)"]);
        // A passing render has no block at all.
        let (report, issues) = split_summary("OK [241.0ms cpu:fast] 1280x720 strict=PASS\n");
        assert!(report.contains("strict=PASS"));
        assert!(issues.is_empty());
    }
}
