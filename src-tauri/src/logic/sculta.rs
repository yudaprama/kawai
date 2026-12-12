//! Sculta solid-modeling lane — the engine behind the `media_3d_model` agent tool.
//!
//! A model writes a Sculta-Pipe script; this evaluates it into a scene, lints
//! the result, exports every part in the requested CAD/interchange format and
//! lands the bytes in the office Library. It all runs in-process on one
//! blocking task: the kernel is pure Rust with no C dependency and no model
//! file, so there is nothing to provision and no cloud call to meter.
//!
//! Three contracts worth stating:
//!
//! * **Filesystem imports are off.** `Scene::new()` ships with
//!   `allow_fs_import = true`, which lets a script `load()` any path the
//!   process can read — an agent-authored script must not. The lane clears it,
//!   so a script builds from its own statements plus, optionally, one mesh this
//!   tool injected from the office store.
//! * **A `fileId` arrives as a scene PART, not as a script import.** The stored
//!   `.glb`/`.obj`/`.stl` is parsed here and inserted as a part named
//!   [`IMPORTED_PART`] before the script runs, so the script references it by
//!   name (`bracket = imported | cut(cyl(0.01, 0.02))`) and never touches the
//!   filesystem. `fileId` with no script is still a valid conversion.
//! * **The export is kept even when the geometry is not.** The scene is
//!   evaluated non-strict, so a repair loop costs one call: `ok:false` ships
//!   the file AND names the defects in `issues`.
//!
//! The runtime predicate lives here, not in the tool: [`supported`] is a
//! RUNTIME answer, because a Cargo feature cannot express "not the web build" —
//! `linux-check` compiles `release-desktop,web` and `cargo check --features web`
//! carries the `desktop` default too.

use std::time::Instant;

use kawai_office::store::{self, ArtifactKind};
use sculta_core::import::import_mesh_bytes_with_opts;
use sculta_core::{LintOptions, LintProfile, MeshInvariants, Scene, Unit};
use sculta_lang::{eval_script_typed, Dialect};
use serde::{Deserialize, Serialize};

/// Returned instead of modeling when the process carries the web server.
pub const UNSUPPORTED_MESSAGE: &str = "solid modeling is not available in this build";

/// A script bigger than this is a runaway generation, not a part.
pub const MAX_SCRIPT_BYTES: usize = 64 * 1024;

/// The scene part a stored model is injected as when `fileId` is set.
pub const IMPORTED_PART: &str = "imported";

/// Export formats this lane offers. `blend` is deliberately absent — it shells
/// out to a local Blender bridge, which an app must not depend on. `png`/`svg`
/// belong to the stills lane (`media_3d_render`).
pub const FORMATS: &[&str] = &["glb", "obj", "stl", "3mf", "step"];

/// Extensions the engine can read back (`sculta_core::import`). A `fileId` of
/// any other type is refused with this list.
const IMPORT_EXTS: &[&str] = &["glb", "obj", "stl"];

/// The lane's runtime gate: compiled in, and no web server in this process.
pub fn supported() -> bool {
    !cfg!(feature = "web")
}

/// Modeling request (camelCase on the wire).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelRequest {
    /// A complete Sculta-Pipe script. Optional when `file_id` is set.
    pub script: Option<String>,
    /// Id of a stored `.glb`/`.obj`/`.stl` to inject as the `imported` part.
    pub file_id: Option<String>,
    /// `glb` (default), `obj`, `stl`, `3mf` or `step`.
    pub format: Option<String>,
    /// Output file name; defaults to `sculta-<millis>.<format>`.
    pub name: Option<String>,
    /// Model unit (`m`, `cm`, `mm`, `um`, `in`, `ft`). Omitted = the engine's
    /// own default (metres), so a script that declares `units("mm")` keeps
    /// meaning what the language says it means.
    pub unit: Option<String>,
    /// Craftsmanship lint preset: `general` (default), `mechanical`, `print`.
    pub lint_profile: Option<String>,
}

/// One exported part's geometry facts.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartSummary {
    pub name: String,
    pub faces: usize,
    pub tris: usize,
    pub verts: usize,
    pub volume: f64,
    pub surface_area: f64,
    pub watertight: bool,
    pub components: usize,
    pub non_manifold_edges: usize,
    pub boundary_edges: usize,
    pub degenerate_faces: usize,
    pub size: [f64; 3],
}

/// Everything the tool needs to build its flat envelope.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelOutcome {
    pub file_id: String,
    pub file_name: String,
    pub format: String,
    pub unit: String,
    pub bytes: usize,
    /// True only when the geometry holds up: the eval succeeded and every
    /// exported part is a closed manifold with no degenerate faces.
    pub ok: bool,
    pub parts: Vec<PartSummary>,
    /// Hard defects and advisory warnings, worst first. Empty when `ok`.
    pub issues: Vec<String>,
    pub lints: Vec<String>,
    /// The engine's own delta summary for the eval that ran (empty for a pure
    /// import + convert call).
    pub text: String,
    pub elapsed_ms: f64,
    /// The script that actually ran, so a caller edits THIS instead of
    /// regenerating from nothing.
    pub script: String,
    /// Original name of the injected stored model, when `fileId` was used.
    pub imported: Option<String>,
    pub note: Option<String>,
}

struct Prepared {
    script: String,
    file_id: Option<String>,
    format: String,
    output_name: String,
    unit: Option<Unit>,
    lint_profile: LintProfile,
}

/// Model a solid and land the export in the office Library.
pub async fn model(user_id: &str, request: ModelRequest) -> Result<ModelOutcome, String> {
    if !supported() {
        return Err(UNSUPPORTED_MESSAGE.to_string());
    }
    let prepared = prepare(&request)?;
    let owner = user_id.to_string();
    // Parse, evaluate, lint, export and store are all blocking; one blocking
    // task keeps a tokio worker free for the whole call.
    tokio::task::spawn_blocking(move || run(&owner, prepared))
        .await
        .map_err(|e| format!("solid modeling failed: {e}"))?
}

fn prepare(request: &ModelRequest) -> Result<Prepared, String> {
    let script = request.script.clone().unwrap_or_default();
    if script.len() > MAX_SCRIPT_BYTES {
        return Err(format!(
            "script is {} bytes, over the {MAX_SCRIPT_BYTES}-byte limit",
            script.len()
        ));
    }
    let script = script.trim().to_string();
    let file_id = request
        .file_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if script.is_empty() && file_id.is_none() {
        return Err("provide a `script`, a `fileId`, or both".to_string());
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

    let unit = match request.unit.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => Some(Unit::parse(raw)?),
        None => None,
    };
    let lint_profile = match request
        .lint_profile
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => LintProfile::parse(raw)?,
        None => LintProfile::General,
    };

    let output_name = match request.name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => {
            let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
            format!("{stem}.{format}")
        }
        None => format!("sculta-{}.{format}", millis()),
    };

    Ok(Prepared {
        script,
        file_id,
        format,
        output_name,
        unit,
        lint_profile,
    })
}

fn run(user_id: &str, prepared: Prepared) -> Result<ModelOutcome, String> {
    let started = Instant::now();
    let mut scene = Scene::new();
    // The one filesystem gate this lane must close: an agent-authored script
    // gets geometry from its own statements, never from a path.
    scene.allow_fs_import = false;
    if let Some(unit) = prepared.unit {
        scene.set_unit(unit);
    }

    let imported = match &prepared.file_id {
        Some(file_id) => {
            let (file, bytes) = store::read_file(user_id, file_id)?;
            let ext = file.ext.to_lowercase();
            if !IMPORT_EXTS.contains(&ext.as_str()) {
                return Err(format!(
                    "cannot import '{}' (.{ext}) — the modeling engine reads {}",
                    file.original_name,
                    IMPORT_EXTS
                        .iter()
                        .map(|e| format!(".{e}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            let mesh = import_mesh_bytes_with_opts(&bytes, &ext, None)
                .map_err(|e| format!("import '{}': {e}", file.original_name))?;
            scene
                .set_part(IMPORTED_PART, mesh)
                .map_err(|e| format!("import '{}': {e}", file.original_name))?;
            Some(file.original_name)
        }
        None => None,
    };

    let observation = if prepared.script.is_empty() {
        None
    } else {
        Some(
            eval_script_typed(&mut scene, Dialect::Pipe, &prepared.script)
                .map_err(|e| e.to_string())?,
        )
    };

    let names = scene.part_names();
    if names.is_empty() {
        return Err("the script produced no geometry — define at least one part".to_string());
    }

    // Export before linting: a caller who has to repair still gets the artifact
    // from this call, and the export is what a malformed scene fails on.
    let bytes = scene
        .export_scene_bytes(&prepared.format)
        .map_err(|e| format!("export .{}: {e}", prepared.format))?;

    let lint = scene.lint(LintOptions::for_profile(prepared.lint_profile));

    let mut issues: Vec<String> = Vec::new();
    let mut parts: Vec<PartSummary> = Vec::with_capacity(names.len());
    let mut geom_ok = true;
    for name in &names {
        let inv: &MeshInvariants = scene
            .get_invariants(name)
            .map_err(|e| format!("part '{name}': {e}"))?;
        let defects = part_defects(name, inv);
        if !defects.is_empty() {
            geom_ok = false;
            issues.extend(defects);
        }
        parts.push(PartSummary {
            name: name.clone(),
            faces: inv.faces,
            tris: inv.tris,
            verts: inv.verts,
            volume: inv.volume,
            surface_area: inv.surface_area,
            watertight: inv.watertight,
            components: inv.components,
            non_manifold_edges: inv.non_manifold_edges,
            boundary_edges: inv.boundary_edges,
            degenerate_faces: inv.degenerate_faces,
            size: inv.size,
        });
    }

    let eval_ok = observation.as_ref().is_none_or(|o| o.ok);
    if let Some(obs) = &observation {
        issues.extend(obs.warnings.iter().cloned());
    }
    let lints: Vec<String> = lint
        .findings
        .iter()
        .map(|f| {
            format!(
                "{} [{}] {}: {}",
                f.severity.as_str(),
                f.code,
                f.part,
                f.message
            )
        })
        .collect();

    let ok = eval_ok && geom_ok;
    let text = observation.as_ref().map(|o| o.text.clone()).unwrap_or_default();

    let kind = match prepared.format.as_str() {
        // `ArtifactKind::for_ext` maps glb/obj/stl to Model3d and step/3mf to
        // Document; `import_as` debug-asserts that the two agree.
        "step" | "3mf" => ArtifactKind::Document,
        _ => ArtifactKind::Model3d,
    };
    let file = store::import_as(
        user_id,
        &prepared.output_name,
        &bytes,
        kind,
        "sculta",
        None,
    )?;

    let note = if ok {
        None
    } else {
        Some(
            "The file was saved anyway — fix what `issues` names and call again with the \
             corrected `script`."
                .to_string(),
        )
    };

    Ok(ModelOutcome {
        file_id: file.id,
        file_name: file.original_name,
        format: prepared.format,
        unit: scene.unit.symbol().to_string(),
        bytes: bytes.len(),
        ok,
        parts,
        issues,
        lints,
        text,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
        script: prepared.script,
        imported,
        note,
    })
}

/// The defects that make a part unusable as a solid, in the order a reader
/// should fix them. Advisory lint findings are NOT here — those are `lints`.
fn part_defects(name: &str, inv: &MeshInvariants) -> Vec<String> {
    let mut out = Vec::new();
    if !inv.watertight {
        out.push(format!(
            "part '{name}' is not watertight ({} boundary edge(s)) — the shell has a hole",
            inv.boundary_edges
        ));
    }
    if inv.non_manifold_edges > 0 {
        out.push(format!(
            "part '{name}' has {} non-manifold edge(s)",
            inv.non_manifold_edges
        ));
    }
    if inv.degenerate_faces > 0 {
        out.push(format!(
            "part '{name}' has {} degenerate face(s)",
            inv.degenerate_faces
        ));
    }
    if inv.nan_verts > 0 {
        out.push(format!("part '{name}' has {} non-finite vertex/vertices", inv.nan_verts));
    }
    if inv.faces == 0 {
        out.push(format!("part '{name}' has no faces"));
    }
    out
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

    fn request(script: &str) -> ModelRequest {
        ModelRequest {
            script: Some(script.to_string()),
            ..Default::default()
        }
    }

    #[test]
    fn prepare_defaults_to_glb_and_refuses_an_empty_request() {
        assert!(prepare(&ModelRequest::default()).is_err());
        let p = prepare(&request("b = box(1,1,1)")).unwrap();
        assert_eq!(p.format, "glb");
        assert!(p.output_name.ends_with(".glb"));
        assert!(p.unit.is_none());
    }

    #[test]
    fn prepare_takes_a_format_name_and_unit() {
        let mut req = request("b = box(1,1,1)");
        req.format = Some(".STEP".into());
        req.unit = Some("mm".into());
        req.name = Some("Bracket.stl".into());
        let p = prepare(&req).unwrap();
        assert_eq!(p.format, "step");
        assert_eq!(p.output_name, "Bracket.step");
        assert_eq!(p.unit.unwrap().symbol(), "mm");
        assert!(prepare(&ModelRequest {
            format: Some("blend".into()),
            ..request("b = box(1,1,1)")
        })
        .is_err());
    }

    #[test]
    fn a_filesystem_import_is_refused() {
        let mut scene = Scene::new();
        scene.allow_fs_import = false;
        let err = eval_script_typed(
            &mut scene,
            Dialect::Pipe,
            "b = load(\"/etc/passwd\")",
        )
        .unwrap_err()
        .to_string();
        assert!(err.to_lowercase().contains("import"), "err={err}");
    }

    #[test]
    fn a_watertight_box_reports_ok() {
        let mut scene = Scene::new();
        let obs = eval_script_typed(&mut scene, Dialect::Pipe, "b = box(1,2,3)").unwrap();
        assert!(obs.ok);
        let inv = scene.get_invariants("b").unwrap();
        assert!(inv.watertight);
        assert!(part_defects("b", inv).is_empty());
    }

    #[test]
    fn an_open_mesh_reports_its_hole() {
        // A single triangle has three boundary edges: no shell, no volume.
        let obj = b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
        let mesh = sculta_core::import::import_mesh_bytes_with_opts(obj, "obj", None).unwrap();
        let mut scene = Scene::new();
        scene.set_part("open", mesh).unwrap();
        let inv = scene.get_invariants("open").unwrap();
        assert!(!inv.watertight, "an open surface must not be watertight");
        assert_eq!(inv.boundary_edges, 3);
        assert!(!part_defects("open", inv).is_empty());
    }
}
