//! Procedural-world lane — the engine behind the `media_world_generate` tool.
//!
//! A model writes a Rootcause-Pipe script; this evaluates it into a scene of
//! terrain / flora / geology / atmosphere assets and exports the chosen asset in
//! the requested format, landing the bytes in the office Library. It all runs
//! in-process on one blocking task: the engine is pure Rust with no C dependency
//! and no model file, so there is nothing to provision and no cloud call to
//! meter.
//!
//! Two contracts worth stating:
//!
//! * **The filesystem is closed.** `import_heightmap("path")` and
//!   `guide_blueprint(front="path")` read the process filesystem, which an
//!   agent-authored script must not do. The lane refuses both; terrain comes
//!   from the procedural statements (`uplift_ridge`, `alpine_massif`,
//!   `world_tile`, `biome_world`, …) instead.
//! * **One asset per call.** A world script usually builds several coupled
//!   assets (terrain → water → ecosystem → trees). The call exports ONE named
//!   asset (default: the last one the script changed); the envelope still lists
//!   every asset the run touched so a caller can export the others next.
//!
//! The runtime predicate lives here, not in the tool: [`supported`] is a
//! RUNTIME answer, because a Cargo feature cannot express "not the web build" —
//! `linux-check` compiles `release-desktop,web` and `cargo check --features web`
//! carries the `desktop` default too.

use std::time::Instant;

use kawai_office::store::{self, ArtifactKind};
use rootcause_export::{EvalReport, RootcauseSession};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Returned instead of generating when the process carries the web server.
pub const UNSUPPORTED_MESSAGE: &str = "world generation is not available in this build";

/// A script bigger than this is a runaway generation, not a world.
pub const MAX_SCRIPT_BYTES: usize = 128 * 1024;

/// Export formats this lane offers. Every one lands as `.glb` or `.png` (the
/// terrain's raw heightfield / sky shaders are CLI-only: they are not viewable
/// artifacts in this app).
pub const FORMATS: &[&str] = &[
    "glb",
    "jolteon_glb",
    "wind_glb",
    "lod1_glb",
    "lod2_glb",
    "lod3_glb",
    "lookdev6_png",
    "quad_png",
    "terrain_diag_png",
    "instances_rcsi",
];

/// The lane's runtime gate: compiled in, and no web server in this process.
pub fn supported() -> bool {
    !cfg!(feature = "web")
}

/// World request (camelCase on the wire).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WorldRequest {
    /// A complete Rootcause-Pipe script.
    pub script: Option<String>,
    /// Asset name to export. Default: the last asset the script changed.
    pub asset: Option<String>,
    /// `glb` (default), `jolteon_glb`, `wind_glb`, `lod1_glb`..`lod3_glb`,
    /// `lookdev6_png`, `quad_png`, `terrain_diag_png` or `instances_rcsi`.
    pub format: Option<String>,
    /// Output file name; defaults to `rootcause-<millis>-<asset>.<ext>`.
    pub name: Option<String>,
}

/// The export target's terrain metrics, when it has a heightfield.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TerrainSummary {
    pub relief_m: Option<f32>,
    pub mean_svf: Option<f32>,
    pub max_slope_deg: Option<f32>,
}

/// Everything the tool needs to build its flat envelope.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldOutcome {
    pub file_id: String,
    pub file_name: String,
    pub format: String,
    pub bytes: usize,
    /// True when the target asset carries no lint ERROR. Warnings never fail it.
    pub ok: bool,
    /// The exported asset's name (the scene key).
    pub asset: String,
    pub species: String,
    pub seed: u64,
    /// The engine's coordinate target (`canonical`/`three_js`/`godot_4`/…).
    pub target: String,
    pub total_assets: usize,
    /// Every asset this run changed, as the engine's own summaries.
    pub assets: Vec<Value>,
    pub vertices: usize,
    pub triangles: usize,
    pub skin_joints: usize,
    pub terrain: Option<TerrainSummary>,
    /// The target asset's lint findings (`code`/`severity`/`message`).
    pub lint: Vec<Value>,
    /// The engine's `inspect("summary")` detail: bbox, wood manifold, LOD
    /// ratios, silhouette IoU and the rest, so a caller reads it without a
    /// second round trip.
    pub stats: Value,
    /// Hard defects (lint severity `error`). Empty when `ok`.
    pub issues: Vec<String>,
    pub elapsed_ms: f64,
    /// The script that actually ran, so a caller edits THIS instead of
    /// regenerating from nothing.
    pub script: String,
    pub note: Option<String>,
}

struct Prepared {
    script: String,
    asset: Option<String>,
    format: String,
    output_name: Option<String>,
}

/// Generate a world asset and land the export in the office Library.
pub async fn generate(user_id: &str, request: WorldRequest) -> Result<WorldOutcome, String> {
    if !supported() {
        return Err(UNSUPPORTED_MESSAGE.to_string());
    }
    let prepared = prepare(&request)?;
    let owner = user_id.to_string();
    // Evaluate, render and export are all blocking; one blocking task keeps a
    // tokio worker free for the whole call.
    tokio::task::spawn_blocking(move || run(&owner, prepared))
        .await
        .map_err(|e| format!("world generation failed: {e}"))?
}

fn prepare(request: &WorldRequest) -> Result<Prepared, String> {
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
    // Two statements read the process filesystem; an agent-authored script must
    // not. Terrain comes from the procedural statements instead.
    if script.contains("import_heightmap(") {
        return Err(
            "`import_heightmap(...)` is DISABLED in this lane (an agent script must not read \
             the filesystem) — build the terrain procedurally with `uplift_ridge`, \
             `alpine_massif`, `world_tile`, `desert_dunes` or `biome_world`"
                .to_string(),
        );
    }
    if script.contains("front=") || script.contains("top=") {
        return Err(
            "`guide_blueprint(front=…, top=…)` is DISABLED in this lane (it reads SVG paths \
             from the filesystem) — use `guide_blueprint(demo=true)` instead"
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

    let asset = request
        .asset
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let output_name = request
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    Ok(Prepared {
        script,
        asset,
        format,
        output_name,
    })
}

fn run(user_id: &str, prepared: Prepared) -> Result<WorldOutcome, String> {
    let started = Instant::now();

    let mut session = RootcauseSession::new();
    let report: EvalReport = session
        .eval_script(&prepared.script)
        .map_err(|e| e.to_string())?;

    // Which asset this call exports: the caller's choice, else the last one the
    // script changed (the pipeline's final product), else the last in the scene.
    let asset = match &prepared.asset {
        Some(name) => name.clone(),
        None => report
            .changed
            .last()
            .map(|a| a.name.clone())
            .or_else(|| session.asset_names().last().cloned())
            .ok_or_else(|| {
                "the script produced no asset — start a binding with a generator such as \
                 `biome_world(\"temperate\")` or `tree(species=\"scots_pine\")`"
                    .to_string()
            })?,
    };

    let bytes = session.export_asset_bytes(&asset, &prepared.format, None)?;
    if bytes.is_empty() {
        return Err(format!(
            "the engine exported 0 bytes for '{asset}' as {} — that format may need a different \
             asset kind (a terrain exports as `terrain_diag_png`; a flora asset as `glb`)",
            prepared.format
        ));
    }

    let ext = output_ext(&prepared.format);
    let output_name = match &prepared.output_name {
        Some(name) => {
            let stem = name.rsplit_once('.').map_or(name.as_str(), |(stem, _)| stem);
            format!("{stem}.{ext}")
        }
        None => format!(
            "rootcause-{}-{}.{ext}",
            millis(),
            sanitize(&asset)
        ),
    };

    let summary = report
        .changed
        .iter()
        .find(|a| a.name == asset)
        .or_else(|| report.changed.last());
    let lint: Vec<Value> = summary
        .map(|s| {
            s.lint
                .iter()
                .filter_map(|l| serde_json::to_value(l).ok())
                .collect()
        })
        .unwrap_or_default();
    let issues: Vec<String> = lint
        .iter()
        .filter(|v| v["severity"].as_str() == Some("error"))
        .map(|v| {
            format!(
                "{}: {}",
                v["code"].as_str().unwrap_or("lint"),
                v["message"].as_str().unwrap_or("(no message)")
            )
        })
        .collect();

    let stats = session
        .inspect(Some(&asset), "summary")
        .unwrap_or(Value::Null);
    let assets: Vec<Value> = report
        .changed
        .iter()
        .filter_map(|a| serde_json::to_value(a).ok())
        .collect();

    let terrain = summary.and_then(|s| {
        let any = s.terrain_relief_m.is_some()
            || s.terrain_mean_svf.is_some()
            || s.terrain_max_slope_deg.is_some();
        any.then(|| TerrainSummary {
            relief_m: s.terrain_relief_m,
            mean_svf: s.terrain_mean_svf,
            max_slope_deg: s.terrain_max_slope_deg,
        })
    });

    let kind = ArtifactKind::for_ext(ext);
    let file = store::import_as(
        user_id,
        &output_name,
        &bytes,
        kind,
        "rootcause",
        None,
    )?;

    let ok = issues.is_empty();
    let note = if ok {
        format!(
            "Aset dunia tersimpan di Library — sisipkan dengan kawai-file://{}.",
            file.id
        )
    } else {
        format!(
            "File tetap tersimpan di Library, tapi lint menandai {} masalah — baca `issues`, \
             perbaiki `script` di bawah, lalu panggil ulang.",
            issues.len()
        )
    };

    Ok(WorldOutcome {
        file_id: file.id,
        file_name: file.original_name,
        format: prepared.format,
        bytes: bytes.len(),
        ok,
        asset,
        species: summary.map(|s| s.species.clone()).unwrap_or_default(),
        seed: report.seed,
        target: serde_json::to_value(&report.target)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| format!("{:?}", report.target)),
        total_assets: report.total_assets,
        assets,
        vertices: summary.map(|s| s.vertices).unwrap_or(0),
        triangles: summary.map(|s| s.triangles).unwrap_or(0),
        skin_joints: summary.map(|s| s.skin_joints).unwrap_or(0),
        terrain,
        lint,
        stats,
        issues,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
        script: prepared.script,
        note: Some(note),
    })
}

/// The stored extension for a lane format.
fn output_ext(format: &str) -> &'static str {
    match format {
        "instances_rcsi" => "rcsi",
        "lookdev6_png" | "quad_png" | "terrain_diag_png" => "png",
        _ => "glb",
    }
}

/// A filesystem-safe fragment of an asset name.
fn sanitize(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "asset".to_string()
    } else {
        trimmed.to_string()
    }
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

    const WORLD: &str = r#"
units("m")
seed(42)
target("threejs")
ridge = uplift_ridge(size=64, cell_m=5.0, peak_m=120.0, azimuth=28.0)
  | erode_analytical(time_myr=0.8, stages=12)
  | detail_zero_drift(amp_m=1.0)
pine = tree(species="scots_pine", age=0.8, height=13.0)
  | auto_rig(beam="habel", preload="sag_free", buckling_margin=4.0)
  | wind(mode="pivot_painter_2", gust_mps=12.0)
"#;

    fn request(script: &str) -> WorldRequest {
        WorldRequest {
            script: Some(script.to_string()),
            ..Default::default()
        }
    }

    #[test]
    fn prepare_defaults_to_glb_and_refuses_an_empty_script() {
        assert!(prepare(&WorldRequest::default()).is_err());
        let p = prepare(&request("seed(1)")).unwrap();
        assert_eq!(p.format, "glb");
        assert!(p.asset.is_none());
    }

    #[test]
    fn prepare_maps_formats_to_their_container_extension() {
        assert_eq!(output_ext("instances_rcsi"), "rcsi");
        assert_eq!(output_ext("lookdev6_png"), "png");
        assert_eq!(output_ext("jolteon_glb"), "glb");
        assert!(prepare(&WorldRequest {
            format: Some("height_r16".into()),
            ..request("seed(1)")
        })
        .is_err());
    }

    #[test]
    fn filesystem_reading_statements_are_refused_outright() {
        let err = prepare(&request("t = import_heightmap(\"/etc/passwd\")")).unwrap_err_for_test();
        assert!(err.contains("DISABLED"), "{err}");
        let err = prepare(&request(
            "t = tree(species=\"scots_pine\") | guide_blueprint(front=\"a.svg\")",
        ))
        .unwrap_err_for_test();
        assert!(err.contains("DISABLED"), "{err}");
    }

    #[test]
    fn the_engine_builds_a_terrain_and_a_tree() {
        let mut session = RootcauseSession::new();
        let report = session.eval_script(WORLD).expect("engine evaluates the world");
        assert_eq!(report.seed, 42);
        let names: Vec<&str> = report.changed.iter().map(|a| a.name.as_str()).collect();
        assert!(names.contains(&"ridge"), "names={names:?}");
        assert!(names.contains(&"pine"), "names={names:?}");
        let pine = report
            .changed
            .iter()
            .find(|a| a.name == "pine")
            .expect("the tree is an asset");
        assert!(pine.triangles > 0, "a tree has triangles");
        assert!(pine.skin_joints > 0, "auto_rig gives the tree a skin");
        // The tree exports a real GLB.
        let glb = session
            .export_asset_bytes("pine", "glb", None)
            .expect("tree exports glb");
        assert_eq!(&glb[0..4], b"glTF", "GLB magic");
    }

    #[test]
    fn sanitize_keeps_names_filesystem_safe() {
        assert_eq!(sanitize("Scots Pine / 01"), "scots-pine-01");
        assert_eq!(sanitize("***"), "asset");
    }

    // `prepare` returns `Result<Prepared, String>`; `expect_err` needs `Debug`
    // on the Ok side, which `Prepared` has. This helper keeps the assertions
    // readable.
    trait UnwrapErrForTest {
        fn unwrap_err_for_test(self) -> String;
    }
    impl UnwrapErrForTest for Result<Prepared, String> {
        fn unwrap_err_for_test(self) -> String {
            match self {
                Ok(_) => panic!("expected an error"),
                Err(e) => e,
            }
        }
    }
}
