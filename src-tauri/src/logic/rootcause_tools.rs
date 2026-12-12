//! The procedural-world lane's agent tool — `media_world_generate`.
//!
//! Same seam as the drafting, modelling, level and mesh lanes beside it: one
//! call in, one flat `kind`-tagged envelope out, the artifact landed in the
//! office Library. Differences worth stating:
//!
//! * **One asset per call.** A world script couples several assets (terrain →
//!   water → cliffs → ecosystem → trees). The call exports ONE named asset —
//!   `asset`, or the last one the script changed — while the envelope still
//!   lists every asset the run touched, so the others are one call away.
//! * **No confirmation gate.** The engine is pure Rust and in-process: no
//!   spend, no device-minutes, no model file to load.
//! * **The lint is the grade.** Terrain relief / sky-view factor / max slope,
//!   wood manifoldness, silhouette IoU and the rest ride the envelope so a
//!   caller can judge a world without opening the file.
//!
//! The tool NAME stays vendor-free (`media_*`): Rootcause is named in the
//! description and nowhere else.

use std::time::Duration;

use kawai_tools::{terr, AgentTool, ToolError, ToolSet};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::logic::rootcause::{self, WorldOutcome, WorldRequest};

/// The world-generation tool contributed to `builtin.generator`.
pub const WORLD_TOOL: &str = "media_world_generate";

/// The tool's own work budget. Erosion, ecosystem scatter and the impostor bake
/// are the slow paths; a 64² tile panel finishes in seconds, so this is a
/// backstop under the scheduler's 60 s step timeout.
pub const TOOL_BUDGET: Duration = Duration::from_secs(60);

/// Arguments mirror `rootcause::WorldRequest` (camelCase on the wire).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WorldArgs {
    pub script: Option<String>,
    pub asset: Option<String>,
    pub format: Option<String>,
    pub name: Option<String>,
}

pub struct WorldGenerateTool {
    user_id: String,
}

impl AgentTool for WorldGenerateTool {
    const NAME: &'static str = WORLD_TOOL;
    type Args = WorldArgs;
    type Output = String;
    type Error = ToolError;

    fn description(&self) -> String {
        format!(
            "Generate a procedural nature/world asset with the local Rootcause engine, on this \
             device — pure Rust, no cloud call, no cost. One Rootcause-Pipe script builds terrain \
             (analytical erosion, hydrology, cliffs), flora (115 species), geology, ecosystems and \
             atmosphere, then exports ONE asset as `.glb` (default), `jolteon_glb` (path-tracer \
             input), `wind_glb` (animated), `lod1_glb`..`lod3_glb`, `lookdev6_png` (6-view \
             critic sheet), `quad_png`, `terrain_diag_png` or `instances_rcsi` (packed GPU \
             instance stream).\n\
             \n\
             Options: `asset` (which scene asset to export — default: the LAST one the script \
             changed), `format`, `name`. `import_heightmap(\"...\")` and \
             `guide_blueprint(front=…, top=…)` are DISABLED in this lane (an agent script must not \
             read the filesystem) — build terrain procedurally and use \
             `guide_blueprint(demo=true)`.\n\
             \n\
             Rootcause-Pipe (metres, right-handed Z-up; +X East, +Y North, +Z Up):\n\
             directives: units(\"m\") · seed(42) · target(\"threejs\"|\"godot4\"|\"unity\"|\"unreal5\"|\
             \"canonical\")\n\
             terrain: t = uplift_ridge(size=64, cell_m=5.0, peak_m=150.0, azimuth=28.0) · \
             alpine_massif(...) · world_tile(...) · desert_dunes(\"barchan\", size=, cell_m=)\n\
             erode: | erode_analytical(time_myr=0.85, stages=16) | hydraulic_erode(...) | \
             soil_creep(years=280.0) | detail_zero_drift(amp_m=1.2)\n\
             coupled (reference the terrain by BINDING NAME): water = \
             water_network(terrain=\"t\", river_thresh=0.032, lake_height_m=7.5) · cliffs = \
             extract_cliffs(terrain=\"t\", lithology=\"limestone\", min_slope=35.0, moss=0.45) · \
             forest = ecosystem(terrain=\"t\", biome=\"temperate\", years=65, cliffs=\"cliffs\")\n\
             whole world: biome_world(\"temperate\"|\"boreal\"|\"tundra\"|\"desert\"|\"mediterranean\"|\
             \"rainforest\"|\"savanna\"|\"alpine\"|\"mangrove\"|…, size=, seed=) — terrain + water + \
             cliffs + ecology + weather in one stage\n\
             flora: tree(species=\"scots_pine\", age=0.85, height=13.5) | auto_rig(beam=\"habel\", \
             preload=\"sag_free\", buckling_margin=4.0) | wind(mode=\"pivot_painter_2\", \
             gust_mps=12.0) | lods(1.0, 0.5, 0.25) | impostor(views=64, cell_px=96, \
             proxy=\"tangram6\")\n\
             understory(\"fern\"|\"alpine_shrub\"|\"tussock_grass\") · \
             rock(\"granite\"|\"sandstone\"|\"limestone\"|\"basalt\"|\"slate\", size=) | strata(...) | \
             fractures(...) | moss(...)\n\
             tree species: scots_pine, european_beech, silver_birch, coastal_redwood, live_oak, \
             norway_spruce, european_larch, japanese_maple, weeping_willow, american_elm, banana\n\
             \n\
             A binding is `name = generator(args) | step | step`. Seeds are deterministic: the \
             same script always rebuilds the same world. `ok:false` still saves the file — read \
             `issues`, repair the `script` below, and call again; never regenerate from scratch. A \
             world tile finishes well inside {} s.\n\
             \n\
             The envelope returns `asset` (the exported scene key), `seed`, `target`, `terrain` \
             {{reliefM, meanSvf, maxSlopeDeg}}, `stats` (bbox, manifoldness, LOD ratios), `lint` and \
             `assets` (every asset the run touched), so a caller can grade the world without \
             opening the file.",
            TOOL_BUDGET.as_secs(),
        )
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "script": {
                    "type": "string",
                    "description": "A complete Rootcause-Pipe program (see the tool description)."
                },
                "asset": {
                    "type": "string",
                    "description": "Which scene asset to export (a binding name such as \"forest\"). Default: the last asset the script changed."
                },
                "format": {
                    "type": "string",
                    "enum": ["glb", "jolteon_glb", "wind_glb", "lod1_glb", "lod2_glb", "lod3_glb", "lookdev6_png", "quad_png", "terrain_diag_png", "instances_rcsi"],
                    "description": "Export format. Default glb; lookdev6_png is a 6-view critic sheet, instances_rcsi a packed GPU instance stream."
                },
                "name": {
                    "type": "string",
                    "description": "Output file name; the extension is always the chosen format. Default rootcause-<timestamp>-<asset>."
                }
            },
            "required": ["script"]
        })
    }

    fn produces(&self) -> Vec<String> {
        vec!["fileId".into()]
    }

    async fn call(&self, args: WorldArgs) -> Result<String, ToolError> {
        let outcome = rootcause::generate(
            &self.user_id,
            WorldRequest {
                script: args.script,
                asset: args.asset,
                format: args.format,
                name: args.name,
            },
        )
        .await
        .map_err(terr)?;
        Ok(envelope(&outcome))
    }
}

/// The flat, `kind`-tagged envelope the view registries read (`media_world`).
fn envelope(outcome: &WorldOutcome) -> String {
    // The note is built ONCE in `rootcause::run` (the RPC returns the same
    // outcome), so the tool never re-words it.
    let note = outcome.note.clone();
    json!({
        "kind": "media_world",
        "lane": "world",
        "engine": "Rootcause",
        "fileId": outcome.file_id,
        "fileName": outcome.file_name,
        "format": outcome.format,
        "bytes": outcome.bytes,
        "ok": outcome.ok,
        "asset": outcome.asset,
        "species": outcome.species,
        "seed": outcome.seed,
        "target": outcome.target,
        "totalAssets": outcome.total_assets,
        "assets": outcome.assets,
        "vertices": outcome.vertices,
        "triangles": outcome.triangles,
        "skinJoints": outcome.skin_joints,
        "terrain": outcome.terrain,
        "lint": outcome.lint,
        "stats": outcome.stats,
        "issues": outcome.issues,
        "elapsedMs": outcome.elapsed_ms,
        "script": outcome.script,
        "note": note,
    })
    .to_string()
}

/// The generator toolset's world slice, or `None` where the lane cannot run.
/// Never advertise a tool that can only fail.
pub fn toolset(user_id: &str) -> Option<ToolSet> {
    if !rootcause::supported() {
        return None;
    }
    Some(single_tool_toolset(user_id))
}

/// The catalog slice — stub identity, always built, exactly like the other
/// local-lane slices: the catalog is global curation, so only the runtime gate
/// above decides dispatch.
pub fn catalog_toolset() -> ToolSet {
    single_tool_toolset("catalog-check")
}

fn single_tool_toolset(user_id: &str) -> ToolSet {
    let mut set = ToolSet::default();
    set.add_tool(WorldGenerateTool {
        user_id: user_id.to_string(),
    });
    set
}

pub fn is_tool(name: &str) -> bool {
    name == WORLD_TOOL
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::rootcause::TerrainSummary;

    fn outcome(ok: bool) -> WorldOutcome {
        WorldOutcome {
            file_id: "doc_w1".to_string(),
            file_name: "alpine.glb".to_string(),
            format: "glb".to_string(),
            bytes: 1_204_224,
            ok,
            asset: "forest".to_string(),
            species: "temperate".to_string(),
            seed: 42,
            target: "threejs".to_string(),
            total_assets: 4,
            assets: vec![json!({ "name": "alpine" }), json!({ "name": "forest" })],
            vertices: 88_401,
            triangles: 121_004,
            skin_joints: 0,
            terrain: Some(TerrainSummary {
                relief_m: Some(148.5),
                mean_svf: Some(0.72),
                max_slope_deg: Some(41.0),
            }),
            lint: if ok {
                Vec::new()
            } else {
                vec![json!({
                    "code": "eco.density",
                    "severity": "error",
                    "asset": "forest",
                    "message": "instance count 0 for a 64 m tile with a temperate biome"
                })]
            },
            stats: json!({ "bbox": { "size": [320.0, 320.0, 148.5] } }),
            issues: if ok {
                Vec::new()
            } else {
                vec!["eco.density: instance count 0 for a 64 m tile".to_string()]
            },
            elapsed_ms: 812.0,
            script: "alpine = uplift_ridge(size=64)".to_string(),
            note: Some(if ok {
                "Aset dunia tersimpan di Library — kawai-file://doc_w1.".to_string()
            } else {
                "File tetap tersimpan, tapi lint menandai 1 masalah.".to_string()
            }),
        }
    }

    #[test]
    fn world_tool_surface_is_flat_kind_tagged_and_ungated() {
        let tool = WorldGenerateTool {
            user_id: "test-user".to_string(),
        };
        assert_eq!(<WorldGenerateTool as AgentTool>::NAME, WORLD_TOOL);
        // In-process, no spend, no device-minutes: a gate would be friction.
        assert!(!tool.requires_confirmation());
        assert_eq!(tool.produces(), vec!["fileId".to_string()]);
        let description = tool.description();
        assert!(description.contains("Rootcause-Pipe"), "{description}");
        // The DSL cheat sheet must survive: a model with no fileId needs it.
        assert!(description.contains("uplift_ridge("), "{description}");
        assert!(description.contains("biome_world("), "{description}");
        assert!(description.contains("water_network("), "{description}");
        assert!(description.contains("ecosystem("), "{description}");
        assert!(description.contains("scots_pine"), "{description}");
        // The filesystem-reading statements are named as disabled.
        assert!(description.contains("import_heightmap"), "{description}");
        assert!(description.contains("DISABLED"), "{description}");
        let params = tool.parameters();
        assert_eq!(
            params["properties"]["format"]["enum"]
                .as_array()
                .map(Vec::len),
            Some(10)
        );
        assert_eq!(
            params["required"].as_array().map(Vec::len),
            Some(1),
            "a world tool with no script can only fail"
        );
    }

    #[test]
    fn envelope_is_flat_kind_tagged_and_carries_the_world() {
        let body: Value = serde_json::from_str(&envelope(&outcome(true))).expect("valid json");
        assert_eq!(body["kind"], "media_world");
        assert_eq!(body["lane"], "world");
        assert_eq!(body["engine"], "Rootcause");
        assert_eq!(body["fileId"], "doc_w1");
        assert_eq!(body["ok"], true);
        // One asset per call, the whole scene still listed.
        assert_eq!(body["asset"], "forest");
        assert_eq!(body["totalAssets"], 4);
        assert_eq!(body["assets"].as_array().map(Vec::len), Some(2));
        assert_eq!(body["seed"], 42);
        assert_eq!(body["terrain"]["reliefM"], 148.5);
        assert_eq!(body["terrain"]["maxSlopeDeg"], 41.0);
        assert!(body["note"].as_str().unwrap().contains("kawai-file://doc_w1"));

        let body: Value = serde_json::from_str(&envelope(&outcome(false))).expect("valid json");
        assert_eq!(body["ok"], false);
        assert_eq!(body["lint"][0]["code"], "eco.density");
        assert!(body["issues"][0].as_str().unwrap().contains("eco.density"));
    }

    /// The gate never fails open, and the catalog slice always builds (the
    /// seeder runs with no identity and must not lose the row).
    #[test]
    fn the_world_slice_is_runtime_gated_but_always_catalogued() {
        assert_eq!(toolset("u").is_some(), rootcause::supported());
        let catalog = catalog_toolset();
        assert!(catalog.has_tool(WORLD_TOOL));
    }
}
