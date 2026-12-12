//! Rigging-and-animation lane — the engine behind the `media_rig_animate` tool.
//!
//! A model writes a BoneDry-Pipe script; this rigs, constrains, animates and
//! lints it, then exports the active rig + clip in the requested format and
//! lands the bytes in the office Library. It all runs in-process on one
//! blocking task: the engine is pure Rust with no C dependency, no GPU and no
//! model file, so there is nothing to provision and no cloud call to meter.
//!
//! Three contracts worth stating:
//!
//! * **The engine runs in memory.** [`BoneDryEngine::new_in_memory`] captures
//!   every export as bytes instead of touching the filesystem — the lane never
//!   writes outside the office Library, whatever the script's `out=[...]` says.
//! * **The filesystem is closed to INPUTS too.** `load("mesh.glb")`,
//!   `load_anim`, `load_bvh`, `load_svg` and `policy_rollout`/`policy_blend`
//!   read the process filesystem, which an agent-authored script must not do.
//!   The lane refuses every such statement EXCEPT a literal path naming a
//!   mounted input: the `fileId` mesh arrives as `input.glb` (or `input.svg`
//!   for a 2D scene), so `load("input.glb")` is the one allowed form.
//! * **The lint is the grade.** The engine's 0-token-when-clean report (loop
//!   closure, foot slide, skin collapse, swept collisions, …) rides the
//!   envelope; `ok:false` still saves the file — repair the `script` and call
//!   again.
//!
//! The runtime predicate lives here, not in the tool: [`supported`] is a
//! RUNTIME answer, because a Cargo feature cannot express "not the web build" —
//! `linux-check` compiles `release-desktop,web` and `cargo check --features web`
//! carries the `desktop` default too.

use std::time::Instant;

use bonedry_cli::{BoneDryEngine, EvalOutput};
use bonedry_core::addon::LintSeverity;
use bonedry_core::tx::SceneDomain;
use kawai_office::store::{self, ArtifactKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Returned instead of animating when the process carries the web server.
pub const UNSUPPORTED_MESSAGE: &str = "rigging and animation is not available in this build";

/// A script bigger than this is a runaway generation, not a rig.
pub const MAX_SCRIPT_BYTES: usize = 128 * 1024;

/// Export formats this lane offers. The engine's exporter registry dispatches
/// by file suffix; which ones are valid depends on the scene the SCRIPT built —
/// `.glb` and `.png` are 3D, everything else is 2D-only (checked after eval,
/// when the domain is known).
pub const FORMATS: &[&str] = &[
    "glb",
    "png",
    "telemetry_png",
    "spritesheet_png",
    "svg",
    "anim_svg",
    "bd2d_json",
];

/// The virtual input name the `fileId` mesh is mounted under. A script refers
/// to it verbatim: `load("input.glb")` / `load_svg("input.svg")`.
pub const MOUNTED_GLB: &str = "input.glb";
pub const MOUNTED_SVG: &str = "input.svg";

/// The lane's runtime gate: compiled in, and no web server in this process.
pub fn supported() -> bool {
    !cfg!(feature = "web")
}

/// Animate request (camelCase on the wire).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RigRequest {
    /// A complete BoneDry-Pipe script (3D or 2D).
    pub script: Option<String>,
    /// Id of a stored `.glb` (3D, `load("input.glb")`) or `.svg` (2D,
    /// `load_svg("input.svg")`) to rig.
    pub file_id: Option<String>,
    /// `glb` (default), `png`, `telemetry_png`, `spritesheet_png`, `svg`,
    /// `anim_svg` or `bd2d_json`.
    pub format: Option<String>,
    /// Output file name; defaults to `bonedry-<millis>.<ext>`.
    pub name: Option<String>,
    /// Fail on lint errors (and warnings) instead of exporting anyway. Off by
    /// default: an imperfect clip still ships with its `issues` listed.
    pub strict: Option<bool>,
}

/// One artifact the script exported besides the primary one.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtraFile {
    pub file_id: String,
    pub file_name: String,
}

/// Everything the tool needs to build its flat envelope.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RigOutcome {
    pub file_id: String,
    pub file_name: String,
    pub format: String,
    pub bytes: usize,
    /// True when the engine's lint report is clean.
    pub ok: bool,
    /// The scene domain the script built: `3d` or `2d`.
    pub domain: String,
    pub links: usize,
    pub joints: usize,
    pub loops: usize,
    /// Exact assembled mass in kilograms (from the engine's inertia pass).
    pub total_mass_kg: f64,
    pub clip_name: Option<String>,
    pub clip_frames: Option<usize>,
    /// Worst closed-loop constraint residual across the clip.
    pub max_loop_residual_m: Option<f64>,
    /// `refine_skin()` outcomes (omitted from the envelope when the script
    /// never called it).
    pub skin_refine: Vec<Value>,
    /// The engine's lint issues (`severity`/`code`/`message`/`links`).
    pub lint: Vec<Value>,
    /// Other artifacts the script exported (a script-level `export(out=[...])`
    /// is captured too), already landed in the Library.
    pub extra_files: Vec<ExtraFile>,
    /// Hard defects (lint severity `error`, or the engine's own errors when it
    /// still produced an export). Empty when `ok`.
    pub issues: Vec<String>,
    pub elapsed_ms: f64,
    /// The script that actually ran, so a caller edits THIS instead of
    /// regenerating from nothing.
    pub script: String,
    /// Original name of the mounted input mesh, when `fileId` was used.
    pub imported: Option<String>,
    pub note: Option<String>,
}

struct Prepared {
    script: String,
    file_id: Option<String>,
    format: String,
    output_name: Option<String>,
    strict: bool,
}

/// Rig + animate, and land the export in the office Library.
pub async fn animate(user_id: &str, request: RigRequest) -> Result<RigOutcome, String> {
    if !supported() {
        return Err(UNSUPPORTED_MESSAGE.to_string());
    }
    let prepared = prepare(&request)?;
    let owner = user_id.to_string();
    // Rig, solve, simulate, lint and export are all blocking; one blocking task
    // keeps a tokio worker free for the whole call.
    tokio::task::spawn_blocking(move || run(&owner, prepared))
        .await
        .map_err(|e| format!("rigging failed: {e}"))?
}

fn prepare(request: &RigRequest) -> Result<Prepared, String> {
    let script = request.script.clone().unwrap_or_default();
    if script.len() > MAX_SCRIPT_BYTES {
        return Err(format!(
            "script is {} bytes, over the {MAX_SCRIPT_BYTES}-byte limit",
            script.len()
        ));
    }
    let script = script.trim().to_string();
    if script.is_empty() {
        return Err("provide a `script`".to_string());
    }

    let format = request
        .format
        .as_deref()
        .map(|f| f.trim().trim_start_matches('.').to_lowercase())
        .unwrap_or_else(|| "glb".to_string());
    if !FORMATS.contains(&format.as_str()) {
        return Err(format!(
            "unsupported format '{format}' (use {})",
            FORMATS.join(", ")
        ));
    }

    let output_name = request
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    Ok(Prepared {
        script,
        file_id: request
            .file_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        format,
        output_name,
        strict: request.strict.unwrap_or(false),
    })
}

/// The file suffix an export target needs for a lane format.
fn out_suffix(format: &str) -> &'static str {
    match format {
        "glb" => ".glb",
        "png" => ".png",
        "telemetry_png" => ".telemetry.png",
        "spritesheet_png" => ".spritesheet.png",
        "svg" => ".svg",
        "anim_svg" => ".anim.svg",
        "bd2d_json" => ".bd2d.json",
        _ => ".glb",
    }
}

/// The stored (Library) extension for a lane format. The suffixed engine
/// formats (`telemetry.png`, `anim.svg`, `spritesheet.png`) store under their
/// container extension.
fn output_ext(format: &str) -> &'static str {
    match format {
        "bd2d_json" => "json",
        "telemetry_png" | "spritesheet_png" => "png",
        "anim_svg" => "svg",
        "glb" => "glb",
        "png" => "png",
        "svg" => "svg",
        _ => "glb",
    }
}

/// Statements that read the process filesystem. `load_svg` accepts an inline
/// `<svg` string; the rest accept ONLY a mounted input name.
const FS_STATEMENTS: &[&str] = &[
    "load",
    "load_anim",
    "load_bvh",
    "load_svg",
    "policy_rollout",
    "policy_blend",
];

/// Extract the first double-quoted string literal that follows `needle` (a
/// statement name immediately followed by `(`), within the call's opening
/// segment. Returns `None` when there is none.
fn first_literal_after(script: &str, needle: &str) -> Option<String> {
    let start = script.find(needle)? + needle.len();
    let window = &script[start..(start + 512).min(script.len())];
    let open = window.find('"')?;
    let rest = &window[open + 1..];
    let close = rest.find('"')?;
    Some(rest[..close].to_string())
}

/// The lane's input gate: every filesystem-reading statement must name a
/// mounted input (or be an inline `<svg`). `policy_rollout`/`policy_blend`
/// can never pass — no policy file is ever mounted.
fn audit_script_fs_access(script: &str, mounted: &[&str]) -> Result<(), String> {
    for name in FS_STATEMENTS {
        let needle = format!("{name}(");
        let mut from = 0;
        while let Some(at) = script[from..].find(&needle) {
            let at = from + at;
            // Not part of a longer identifier (e.g. `load_svg` vs `load_x`).
            let boundary_ok = at == 0
                || !script[..at]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
            if boundary_ok {
                let literal = first_literal_after(script, &needle);
                let allowed = match &literal {
                    Some(l) if name == &"load_svg" && l.trim_start().starts_with("<svg") => true,
                    Some(l) => mounted.contains(&l.as_str()),
                    // `load()` with no argument reads the CLI's stdin slot —
                    // equally a filesystem read. Same refusal.
                    None => false,
                };
                if !allowed {
                    let example = if name == &"load_svg" {
                        "load_svg(\"input.svg\") for a 2D scene, or inline the SVG string"
                    } else {
                        "load(\"input.glb\")"
                    };
                    return Err(format!(
                        "`{needle}...)` is DISABLED in this lane (an agent script must not read \
                         the filesystem) — the only readable file is the mounted `fileId`: {example}"
                    ));
                }
            }
            from = at + needle.len();
        }
    }
    Ok(())
}

fn run(user_id: &str, prepared: Prepared) -> Result<RigOutcome, String> {
    let started = Instant::now();

    let mut engine = BoneDryEngine::new_in_memory();
    let imported = match &prepared.file_id {
        Some(file_id) => {
            let (file, bytes) = store::read_file(user_id, file_id)?;
            let ext = file.ext.to_lowercase();
            let mount = match ext.as_str() {
                "glb" => MOUNTED_GLB,
                "svg" => MOUNTED_SVG,
                other => {
                    return Err(format!(
                        "cannot rig '{}' (.{other}) — the rig lane mounts {}",
                        file.original_name,
                        [".glb (3D)", ".svg (2D)"].join(" and ")
                    ))
                }
            };
            engine.mount_file(mount, bytes);
            Some(file.original_name)
        }
        None => None,
    };

    audit_script_fs_access(&prepared.script, &[MOUNTED_GLB, MOUNTED_SVG])?;

    let eval: EvalOutput = engine
        .eval_script(&prepared.script, prepared.strict, &[], None)
        .map_err(|e| format!("BoneDry refused the script: {e}"))?;

    let domain = match engine.store.current.active_domain {
        SceneDomain::D3 => "3d",
        SceneDomain::D2 => "2d",
    };
    // The format's validity depends on the scene the script built.
    let three_d = domain == "3d";
    if three_d && !matches!(prepared.format.as_str(), "glb" | "png") {
        return Err(format!(
            "'{}' is a 2D-only export but this script built a 3D rig — export `glb` or `png`, or \
             enter 2D with assembly_2d()/biped_2d()/car_2d()",
            prepared.format
        ));
    }

    // The requested export rides the engine's own `out` path (active rig +
    // active clip), captured in memory.
    let out_path = format!("bonedry-out{}", out_suffix(&prepared.format));
    let stem = match &prepared.output_name {
        Some(name) => name
            .rsplit_once('.')
            .map_or(name.as_str(), |(stem, _)| stem)
            .to_string(),
        None => format!("bonedry-{}", millis()),
    };
    let primary_store_name = format!("{stem}.{}", output_ext(&prepared.format));

    engine
        .export_paths(&[std::path::PathBuf::from(&out_path)], None)
        .map_err(|e| format!("export {}: {e}", prepared.format))?;

    // Collect everything the run captured: the primary + any script-level
    // exports. Each lands in the Library.
    let captured = engine.take_captured_outputs();
    if captured.is_empty() {
        return Err(
            "the script produced no rig to export — bind a rig with `rig_from_parts(...)`, \
             `biped_rig(...)`, `biped_2d()`, `load(\"input.glb\") | rig_from_parts(root=...)` and \
             finish with `| animate(...)`"
                .to_string(),
        );
    }
    let primary = captured
        .iter()
        .find(|a| a.path.display().to_string() == out_path)
        .or_else(|| captured.first())
        .expect("captured is non-empty");
    if primary.bytes.is_empty() {
        return Err(format!(
            "the engine exported 0 bytes for {} — that format may need a clip \
             (`| animate(name=..., duration=, fps=)`) or a different asset kind",
            prepared.format
        ));
    }

    let kind = ArtifactKind::for_ext(output_ext(&prepared.format));
    let file = store::import_as(
        user_id,
        &primary_store_name,
        &primary.bytes,
        kind,
        "bonedry",
        None,
    )?;

    let mut extra_files = Vec::new();
    for art in &captured {
        if art.path == primary.path {
            continue;
        }
        let Some(ext) = store::allowed_ext(&art.path.display().to_string()) else {
            continue;
        };
        let name = format!(
            "{stem}-{}.{ext}",
            art.path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("extra")
        );
        let Ok(fid) = store::import_as(
            user_id,
            &name,
            &art.bytes,
            ArtifactKind::for_ext(&ext),
            "bonedry",
            None,
        ) else {
            continue;
        };
        extra_files.push(ExtraFile {
            file_id: fid.id,
            file_name: name,
        });
    }

    let lint: Vec<Value> = eval
        .lint
        .iter()
        .flat_map(|rep| rep.issues.iter())
        .filter_map(|i| serde_json::to_value(i).ok())
        .collect();
    let issues: Vec<String> = eval
        .lint
        .iter()
        .flat_map(|rep| rep.issues.iter())
        .filter(|i| i.severity == LintSeverity::Error)
        .map(|i| format!("{}: {}", i.code, i.message))
        .collect();

    let ok = issues.is_empty();
    let note = if ok {
        format!(
            "Rig/animasi tersimpan di Library — sisipkan dengan kawai-file://{}.",
            file.id
        )
    } else {
        format!(
            "File tetap tersimpan di Library, tapi lint menandai {} masalah — baca `issues`, \
             perbaiki `script` di bawah, lalu panggil ulang.",
            issues.len()
        )
    };

    Ok(RigOutcome {
        file_id: file.id,
        file_name: file.original_name,
        format: prepared.format,
        bytes: primary.bytes.len(),
        ok,
        domain: domain.to_string(),
        links: eval.links,
        joints: eval.joints,
        loops: eval.loops,
        total_mass_kg: eval.total_mass_kg,
        clip_name: eval.clip_name,
        clip_frames: eval.clip_frames,
        max_loop_residual_m: eval.max_loop_residual_m,
        skin_refine: eval
            .skin_refine
            .iter()
            .filter_map(|s| serde_json::to_value(s).ok())
            .collect(),
        lint,
        extra_files,
        issues,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
        script: prepared.script,
        imported,
        note: Some(note),
    })
}

fn millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A gearbox: three parts, two hinge joints, a gear couple, one spin clip.
    const GEARBOX: &str = r#"
units("m")
rig = part_gear("drive_gear", teeth=24, module=4.0, thickness=12.0, at=(0,0,0.048))
  | part_gear("pinion_gear", teeth=12, module=4.0, thickness=12.0, at=(0.09,0,0.048))
  | part_box("base", size=(0.2,0.12,0.02), at=(0.045,0,0.01))
  | rig_from_parts(root="base", name="gearbox", density=7850)
  | joint("j_drive", parent="base", child="drive_gear", type="hinge", anchor=(0,0,0.048), axis=(0,0,1))
  | joint("j_pinion", parent="base", child="pinion_gear", type="hinge", anchor=(0.09,0,0.048), axis=(0,0,1))
  | gear_couple("mesh", master="j_drive", slave="j_pinion", ratio=-2.0)
clip = rig | animate(name="spin", duration=2.0, fps=30, loop=true)
  | actuate("j_drive", from=0, to=360, continuous=true)
  | lint(swept_collision=true)
"#;

    fn request(script: &str) -> RigRequest {
        RigRequest {
            script: Some(script.to_string()),
            ..Default::default()
        }
    }

    #[test]
    fn prepare_defaults_to_glb_and_refuses_an_empty_script() {
        assert!(prepare(&RigRequest::default()).is_err());
        let p = prepare(&request("r = part_box(\"b\", 1, 1, 1)")).unwrap();
        assert_eq!(p.format, "glb");
        assert!(!p.strict);
    }

    #[test]
    fn prepare_maps_formats_to_their_suffixes_and_stored_extensions() {
        assert_eq!(out_suffix("telemetry_png"), ".telemetry.png");
        assert_eq!(out_suffix("anim_svg"), ".anim.svg");
        assert_eq!(output_ext("bd2d_json"), "json");
        assert_eq!(output_ext("spritesheet_png"), "png");
        assert!(prepare(&RigRequest {
            format: Some("mjcf".into()),
            ..request("r = part_box(\"b\", 1, 1, 1)")
        })
        .is_err());
    }

    #[test]
    fn the_input_gate_allows_only_mounted_names() {
        // The mounted mesh is readable by its exact mount name.
        audit_script_fs_access("r = load(\"input.glb\") | rig_from_parts(root=\"base\")", &[MOUNTED_GLB])
            .expect("the mounted input is readable");
        audit_script_fs_access("p = load_svg(\"<svg xmlns='...'>…</svg>\")", &[MOUNTED_SVG])
            .expect("inline SVG is allowed");
        // Anything else is refused — absolute paths, relative paths, no literal.
        for bad in [
            "m = load(\"/etc/passwd\")",
            "m = load(\"mesh.glb\")",
            "m = load()",
            "c = load_anim(\"walk.glb\")",
            "p = load_svg(\"art.svg\")",
            "x = policy_rollout(\"p.bdpol.json\", duration=2.0)",
            "x = policy_blend(\"p.bdpol.json\", duration=4.0)",
        ] {
            let err = audit_script_fs_access(bad, &[MOUNTED_GLB, MOUNTED_SVG])
                .expect_err(&format!("{bad} must be refused"));
            assert!(err.contains("DISABLED"), "{err}");
        }
    }

    #[test]
    fn the_engine_rigs_a_gearbox_and_exports_glb() {
        let mut engine = BoneDryEngine::new_in_memory();
        let eval = engine
            .eval_script(GEARBOX, false, &[std::path::PathBuf::from("bonedry-out.glb")], None)
            .expect("engine rigs the gearbox");
        assert_eq!(eval.joints, 2, "two hinge joints");
        assert!(eval.total_mass_kg > 0.0, "exact mass from density");
        assert_eq!(eval.clip_name.as_deref(), Some("spin"));
        // 2.0 s at 30 fps samples both endpoints.
        assert_eq!(eval.clip_frames, Some(61));
        let captured = engine.take_captured_outputs();
        assert!(!captured.is_empty(), "the export is captured");
        let glb = &captured[0];
        assert_eq!(glb.path.extension().and_then(|e| e.to_str()), Some("glb"));
        assert_eq!(&glb.bytes[0..4], b"glTF", "GLB magic");
    }

    #[test]
    fn the_engine_lints_a_broken_clip_into_issues_not_a_file_error() {
        // A two-part chain with one hinge and an animation: lint runs on the
        // clip; the export still happens (non-strict), whatever it reports.
        let script = r#"
units("m")
rig = part_box("a", size=(0.2,0.05,0.05), at=(0,0,0))
  | part_box("b", size=(0.2,0.05,0.05), at=(0.3,0,0))
  | rig_from_parts(root="a", name="chain", density=1000)
  | joint("j_elbow", parent="a", child="b", type="hinge", anchor=(0.2,0,0), axis=(0,1,0))
clip = rig | animate(name="swing", duration=1.0, fps=24, loop=true)
  | actuate("j_elbow", from=0, to=45)
"#;
        let mut engine = BoneDryEngine::new_in_memory();
        let eval = engine
            .eval_script(script, false, &[std::path::PathBuf::from("bonedry-out.glb")], None)
            .expect("non-strict eval keeps going");
        let _ = eval;
        // Whatever the lint says, the export is captured — a repair loop never
        // loses the file.
        assert!(!engine.take_captured_outputs().is_empty());
    }
}
