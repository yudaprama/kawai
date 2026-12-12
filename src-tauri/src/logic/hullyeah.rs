//! Mesh-conditioning lane — the engine behind the `media_mesh_optimize` tool.
//!
//! A model writes a Hullyeah-Pipe script (or hands over a stored mesh); this
//! conditions it — repair, decimate, retopologize, UV-pack, LOD, convex hulls,
//! PBR bake — exports the requested format and lands the bytes in the office
//! Library. It all runs in-process on one blocking task: the engine is pure Rust
//! with no C dependency and no model file, so there is nothing to provision and
//! no cloud call to meter.
//!
//! Three contracts worth stating:
//!
//! * **The filesystem is closed.** The language's `load("mesh.glb")` statement
//!   reads the process filesystem, which an agent-authored script must not do.
//!   The lane refuses any script containing `load(`, and the mesh arrives as
//!   `fileId` instead — parsed here and set as the session's asset before the
//!   script runs.
//! * **The numbers are the product.** A game-ready asset is graded on
//!   watertightness, boundary/non-manifold edges, components, UV coverage, hull
//!   count and mass, so the envelope carries the mesh stats (plus the engine's
//!   own structured summary) beside the file.
//! * **The export is kept even when the mesh is imperfect.** Evaluation is
//!   non-strict by default, so a repair loop costs one call: `ok:false` ships the
//!   file AND names the defects in `issues`.
//!
//! The runtime predicate lives here, not in the tool: [`supported`] is a
//! RUNTIME answer, because a Cargo feature cannot express "not the web build" —
//! `linux-check` compiles `release-desktop,web` and `cargo check --features web`
//! carries the `desktop` default too.

use std::time::Instant;

use hullyeah_core::io::{
    export_glb, export_glb_quantized, export_godot_tscn, export_mujoco_mjcf, export_obj,
    export_stl_binary, export_studio_png, export_urdf, export_usda, export_usdz, export_zebra_png,
};
use hullyeah_lang::Session;
use kawai_office::store::{self, ArtifactKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Returned instead of conditioning when the process carries the web server.
pub const UNSUPPORTED_MESSAGE: &str = "mesh conditioning is not available in this build";

/// A script bigger than this is a runaway generation, not a conditioning pass.
pub const MAX_SCRIPT_BYTES: usize = 64 * 1024;

/// Export formats this lane offers. `glbq` is the same glTF with
/// `KHR_mesh_quantization`; `png` is the engine's 4-view clay studio sheet,
/// `zebra` its Class-A zebra/curvature sheet.
pub const FORMATS: &[&str] = &[
    "glb", "glbq", "obj", "stl", "usda", "usdz", "tscn", "mjcf", "urdf", "png", "zebra",
];

/// Studio / zebra sheet raster size.
pub const SHEET_SIZE: (usize, usize) = (1280, 960);

/// Extensions the engine can read back as an input mesh.
const IMPORT_EXTS: &[&str] = &["glb", "obj", "stl"];

/// The lane's runtime gate: compiled in, and no web server in this process.
pub fn supported() -> bool {
    !cfg!(feature = "web")
}

/// Conditioning request (camelCase on the wire).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MeshRequest {
    /// A complete Hullyeah-Pipe script. Optional when `file_id` is set.
    pub script: Option<String>,
    /// Id of a stored `.glb`/`.obj`/`.stl` to condition.
    pub file_id: Option<String>,
    /// `glb` (default), `glbq`, `obj`, `stl`, `usda`, `usdz`, `tscn`, `mjcf`,
    /// `urdf`, `png` or `zebra`.
    pub format: Option<String>,
    /// Output file name; defaults to `hullyeah-<millis>.<ext>`.
    pub name: Option<String>,
    /// Turn a failed strict contract into a hard error instead of exporting
    /// anyway. Off by default: a mesh that is merely imperfect still ships.
    pub strict: Option<bool>,
}

/// Mesh geometry health.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshHealth {
    pub verts: usize,
    pub tris: usize,
    pub watertight: bool,
    pub components: usize,
    pub boundary_edges: usize,
    pub non_manifold_edges: usize,
    pub zero_area_tris: usize,
    /// Bounding-box size `[x, y, z]` in metres.
    pub size: [f64; 3],
}

/// UV layout, when a `uv_pack`/`quadrify` ran.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UvSummary {
    pub charts: usize,
    pub coverage: f64,
    pub overlapping_charts: usize,
    pub texel_cv: f64,
}

/// Convex collision hulls, when `decompose` ran.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HullSummary {
    pub hulls: usize,
    pub max_verts_per_hull: usize,
    pub concavity_ratio: f64,
    pub total_hull_volume: f64,
}

/// Inertia and tipping stability, when `physics` ran.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhysicsSummary {
    pub mass: f64,
    pub stable: bool,
    pub support_margin: f64,
    pub tip_angle_deg: f64,
    pub com_visual_offset: f64,
}

/// Everything the tool needs to build its flat envelope.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshOutcome {
    pub file_id: String,
    pub file_name: String,
    pub format: String,
    pub bytes: usize,
    /// True when the engine's verdict passes: no errors, and no failed strict
    /// contract.
    pub ok: bool,
    pub health: MeshHealth,
    pub uv: Option<UvSummary>,
    pub hulls: Option<HullSummary>,
    pub physics: Option<PhysicsSummary>,
    pub lods: usize,
    /// The engine's structured summary (parsed from its JSON), so a caller reads
    /// bbox/genus/parts without re-deriving them.
    pub stats: Value,
    /// The engine's own human-readable delta summary for the eval that ran
    /// (empty for a pure import + convert call).
    pub text: String,
    /// Hard defects. Empty when `ok`.
    pub issues: Vec<String>,
    pub elapsed_ms: f64,
    /// The script that actually ran, so a caller edits THIS instead of
    /// regenerating from nothing.
    pub script: String,
    /// Original name of the input mesh, when `fileId` was used.
    pub imported: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug)]
struct Prepared {
    script: String,
    file_id: Option<String>,
    format: String,
    output_name: String,
    strict: bool,
}

/// Condition a mesh and land the export in the office Library.
pub async fn condition(user_id: &str, request: MeshRequest) -> Result<MeshOutcome, String> {
    if !supported() {
        return Err(UNSUPPORTED_MESSAGE.to_string());
    }
    let prepared = prepare(&request)?;
    let owner = user_id.to_string();
    // Parse, evaluate, bake, export and store are all blocking; one blocking
    // task keeps a tokio worker free for the whole call.
    tokio::task::spawn_blocking(move || run(&owner, prepared))
        .await
        .map_err(|e| format!("mesh conditioning failed: {e}"))?
}

fn prepare(request: &MeshRequest) -> Result<Prepared, String> {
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
    // The language's `load("path")` statement reads the process filesystem; an
    // agent-authored script must not. The mesh arrives as `fileId`.
    if script.contains("load(") {
        return Err(
            "`load(\"...\")` is DISABLED in this lane (an agent script must not read the \
             filesystem) — pass the mesh as `fileId` instead"
                .to_string(),
        );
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

    let ext = output_ext(&format);
    let output_name = match request.name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => {
            let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
            format!("{stem}.{ext}")
        }
        None => format!("hullyeah-{}-{format}.{ext}", millis()),
    };

    Ok(Prepared {
        script,
        file_id,
        format,
        output_name,
        strict: request.strict.unwrap_or(false),
    })
}

/// The stored extension for a lane format. `glbq`, `png` and `zebra` share
/// their container's extension.
fn output_ext(format: &str) -> &'static str {
    match format {
        "glb" | "glbq" => "glb",
        "obj" => "obj",
        "stl" => "stl",
        "usda" => "usda",
        "usdz" => "usdz",
        "tscn" => "tscn",
        "mjcf" => "mjcf",
        "urdf" => "urdf",
        _ => "png",
    }
}

fn run(user_id: &str, prepared: Prepared) -> Result<MeshOutcome, String> {
    let started = Instant::now();

    let mut session = Session::new();
    let imported = match &prepared.file_id {
        Some(file_id) => {
            let (file, bytes) = store::read_file(user_id, file_id)?;
            let ext = file.ext.to_lowercase();
            if !IMPORT_EXTS.contains(&ext.as_str()) {
                return Err(format!(
                    "cannot open '{}' (.{ext}) — the conditioner reads {}",
                    file.original_name,
                    IMPORT_EXTS
                        .iter()
                        .map(|e| format!(".{e}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            session
                .load_bytes(&file.original_name, &ext, &bytes)
                .map_err(|e| format!("import '{}': {e}", file.original_name))?;
            Some(file.original_name)
        }
        None => None,
    };

    let outcome = if prepared.script.is_empty() {
        None
    } else {
        Some(session.eval(&prepared.script, prepared.strict))
    };
    if session.asset.mesh.tris.is_empty() {
        return Err(
            "the result has no triangles — provide a `fileId`, or start the script with a \
             generator such as scan_fixture(\"statue\")"
                .to_string(),
        );
    }

    let asset = &session.asset;
    let stats = asset.mesh.stats();
    let bytes: Vec<u8> = match prepared.format.as_str() {
        "glb" => export_glb(asset, asset.hull_report.is_some()),
        "glbq" => export_glb_quantized(asset, asset.hull_report.is_some()),
        "obj" => export_obj(asset).into_bytes(),
        "stl" => export_stl_binary(&asset.mesh),
        "usda" => export_usda(asset, 1.0).into_bytes(),
        "usdz" => export_usdz(asset, 1.0),
        "tscn" => export_godot_tscn(asset).into_bytes(),
        "mjcf" => export_mujoco_mjcf(asset).into_bytes(),
        "urdf" => {
            let prefix = prepared
                .output_name
                .rsplit_once('.')
                .map_or(prepared.output_name.as_str(), |(stem, _)| stem);
            export_urdf(asset, prefix).into_bytes()
        }
        "zebra" => export_zebra_png(asset, SHEET_SIZE.0, SHEET_SIZE.1),
        _ => export_studio_png(asset, SHEET_SIZE.0, SHEET_SIZE.1),
    };

    let (ok, issues) = match &outcome {
        Some(o) => {
            let mut issues = o.errors.clone();
            if o.contract_failed && !issues.iter().any(|i| i.contains("contract")) {
                issues.push(
                    "a strict contract failed (see the engine summary) — relax the assertion or \
                     fix the mesh"
                        .to_string(),
                );
            }
            (o.ok && o.errors.is_empty(), issues)
        }
        None => (true, Vec::new()),
    };

    let bb = stats.bbox.size();
    let health = MeshHealth {
        verts: stats.verts,
        tris: stats.tris,
        watertight: stats.watertight,
        components: stats.components,
        boundary_edges: stats.boundary_edges,
        non_manifold_edges: stats.non_manifold_edges,
        zero_area_tris: stats.zero_area_tris,
        size: [bb.x, bb.y, bb.z],
    };
    let uv = asset.uv_report.as_ref().map(|u| UvSummary {
        charts: u.charts,
        coverage: u.coverage,
        overlapping_charts: u.overlapping_charts,
        texel_cv: u.texel_cv,
    });
    let hulls = asset.hull_report.as_ref().map(|h| HullSummary {
        hulls: h.hulls.len(),
        max_verts_per_hull: h.max_verts_per_hull,
        concavity_ratio: h.concavity_ratio,
        total_hull_volume: h.total_hull_volume,
    });
    let physics = asset.physics_report.as_ref().map(|p| PhysicsSummary {
        mass: p.total.mass,
        stable: p.stable,
        support_margin: p.support_margin,
        tip_angle_deg: p.tip_angle_deg,
        com_visual_offset: p.com_visual_offset,
    });
    let stats_json = outcome
        .as_ref()
        .and_then(|o| serde_json::from_str::<Value>(&o.json).ok())
        .unwrap_or_else(|| Value::Object(Default::default()));

    let kind = ArtifactKind::for_ext(output_ext(&prepared.format));
    let file = store::import_as(
        user_id,
        &prepared.output_name,
        &bytes,
        kind,
        "hullyeah",
        None,
    )?;

    let note = if ok {
        format!(
            "Mesh tersimpan di Library — sisipkan dengan kawai-file://{}.",
            file.id
        )
    } else {
        format!(
            "File tetap tersimpan di Library, tapi ada {} masalah — baca `issues`, perbaiki \
             `script` di bawah, lalu panggil ulang.",
            issues.len()
        )
    };

    Ok(MeshOutcome {
        file_id: file.id,
        file_name: file.original_name,
        format: prepared.format,
        bytes: bytes.len(),
        ok,
        health,
        uv,
        hulls,
        physics,
        lods: asset.lods.len(),
        stats: stats_json,
        text: outcome.map(|o| o.summary).unwrap_or_default(),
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

    const CONDITION: &str = r#"
scan_fixture("chair", subdiv=2, noise=0.002)
| weld(eps=1e-4)
| repair_non_manifold()
| keep_largest(1)
| fix_normals()
| reorient(up="y")
| normalize(height=1.0, center=true, ground=true)
| decimate(tris=800)
| uv_pack(angle=45, margin=0.01)
"#;

    fn request(script: &str) -> MeshRequest {
        MeshRequest {
            script: Some(script.to_string()),
            ..Default::default()
        }
    }

    #[test]
    fn prepare_defaults_to_glb_and_refuses_an_empty_request() {
        assert!(prepare(&MeshRequest::default()).is_err());
        let p = prepare(&request("scan_fixture(\"rock\")")).unwrap();
        assert_eq!(p.format, "glb");
        assert!(p.output_name.ends_with(".glb"));
        assert!(!p.strict);
    }

    #[test]
    fn prepare_maps_formats_to_their_container_extension() {
        let mut req = request("scan_fixture(\"rock\")");
        req.format = Some(".GLBQ".into());
        req.name = Some("chair.glb".into());
        let p = prepare(&req).unwrap();
        assert_eq!(p.format, "glbq");
        assert_eq!(p.output_name, "chair.glb");
        assert_eq!(output_ext("zebra"), "png");
        assert_eq!(output_ext("glbq"), "glb");
        assert!(prepare(&MeshRequest {
            format: Some("fbx".into()),
            ..request("scan_fixture(\"rock\")")
        })
        .is_err());
    }

    #[test]
    fn the_scripts_load_statement_is_refused_outright() {
        let err = prepare(&request("load(\"/etc/passwd\") | fix_normals()"))
            .expect_err("a filesystem load must be refused");
        assert!(err.contains("DISABLED"), "{err}");
    }

    #[test]
    fn the_engine_conditions_a_real_mesh() {
        let mut session = Session::new();
        let outcome = session.eval(CONDITION, false);
        assert!(outcome.errors.is_empty(), "errors={:?}", outcome.errors);
        assert!(!session.asset.mesh.tris.is_empty());
        let stats = session.asset.mesh.stats();
        assert_eq!(stats.components, 1, "the fixture conditions to one component");
        assert!(stats.tris <= 900, "decimate must land near the target: {}", stats.tris);
        assert!(session.asset.uv_report.is_some(), "uv_pack must report a layout");
    }
}
