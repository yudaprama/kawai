//! The mesh-conditioning lane's agent tool — `media_mesh_optimize`.
//!
//! Same seam as the drafting and modelling lanes beside it: one call in, one
//! flat `kind`-tagged envelope out, the artifact landed in the office Library.
//! Differences worth stating:
//!
//! * **`fileId` is the input mesh.** A stored `.glb`/`.obj`/`.stl` (a Tripo /
//!   Meshy / Rodin / photogrammetry scan) is parsed and becomes the session's
//!   asset, so the script edits it. `load("...")` is refused by the lane.
//! * **No confirmation gate.** The engine is pure Rust and in-process: no spend,
//!   no device-minutes, no model file to load.
//! * **The stats are the grade.** Watertightness, boundary/non-manifold edges,
//!   components, UV coverage, hull count and mass ride the envelope so a caller
//!   can judge a game-ready asset without opening the file.
//!
//! The tool NAME stays vendor-free (`media_*`): Hullyeah is named in the
//! description and nowhere else.

use std::time::Duration;

use kawai_tools::{terr, AgentTool, ToolError, ToolSet};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::logic::hullyeah::{self, MeshOutcome, MeshRequest};

/// The mesh-conditioning tool contributed to `builtin.generator`.
pub const MESH_TOOL: &str = "media_mesh_optimize";

/// The tool's own work budget. Voxel remesh and PBR bakes are the slow paths and
/// still finish in seconds on a conditioned asset, so this is a backstop under
/// the scheduler's 60 s step timeout.
pub const TOOL_BUDGET: Duration = Duration::from_secs(60);

/// Arguments mirror `hullyeah::MeshRequest` (camelCase on the wire).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MeshArgs {
    pub script: Option<String>,
    pub file_id: Option<String>,
    pub format: Option<String>,
    pub name: Option<String>,
    pub strict: Option<bool>,
}

pub struct MeshOptimizeTool {
    user_id: String,
}

impl AgentTool for MeshOptimizeTool {
    const NAME: &'static str = MESH_TOOL;
    type Args = MeshArgs;
    type Output = String;
    type Error = ToolError;

    fn description(&self) -> String {
        format!(
            "Condition a raw 3D mesh into a game-engine-ready asset with the local Hullyeah \
             engine, on this device — pure Rust, no cloud call, no cost. It repairs, welds, \
             decimates, retopologizes, UV-packs, LODs, decomposes convex collision hulls and \
             bakes PBR maps, then exports `.glb` (default), `.glbq` (KHR_mesh_quantization), \
             `.obj`, `.stl`, `.usda`, `.usdz`, `.tscn` (Godot), `.mjcf` (MuJoCo), `.urdf`, `png` \
             (4-view clay sheet) or `zebra` (Class-A zebra/curvature sheet).\n\
             \n\
             Inputs:\n\
             • `fileId` — a stored `.glb`/`.obj`/`.stl` to condition (a Tripo/Meshy/Rodin or scan \
             mesh). This is the ONLY way to input a mesh: `load(\"...\")` is DISABLED in this lane \
             (an agent script must not read the filesystem).\n\
             • `script` — a Hullyeah-Pipe program (cheat sheet below) that transforms the input. \
             With no `script` the call is a format conversion; with no `fileId` start from \
             `scan_fixture(...)`.\n\
             \n\
             Options: `format`, `name`, `strict` (fail on a strict `assert` instead of exporting \
             anyway — off by default).\n\
             \n\
             Hullyeah-Pipe (Z-up metres; Y-up auto-converted on `.glb`/`.tscn`):\n\
             source: scan_fixture(\"statue\"|\"arch\"|\"chair\"|\"rock\"|\"crate\", subdiv=, noise=, \
             holes=, floaters=, flip=, scale=)\n\
             repair: | weld(eps=1e-4) | repair_non_manifold() | keep_largest(1) | \
             prune_small(min_ratio=0.01) | fix_normals() | fill_holes(max_edges=64) | rotate(x=,y=,z=) \
             | reorient(up=\"y\") | align_principal(up=\"z\") | flatten_base(tol=0.02) | \
             simplify_planar(angle=2.0) | normalize(height=1.8, center=true, ground=true)\n\
             form: | fair(iters=3, tau=0.0025, restore=0.35, crease=60) | stabilize(strength=1.0) \
             | audit(gap_tol=0.004, crease=45) | remesh(tris=800, iters=3) | subdivide(levels=1, \
             compensate=true) | local_remesh(select=\"auto\", rings=1) | voxel_remesh(res=64, \
             smooth=2, project=true) | decimate(tris=1000) | quadrify(angle=30, retopo=false, \
             all_quads=false) | lod(0.5, 0.25) | uv_pack(angle=45, margin=0.01) | bake_maps(res=256, \
             samples=16, ao=\"sdf\")\n\
             collision/physics: | decompose(max_hulls=8, concavity=0.08, max_verts=32) | \
             physics(density=, mass=)\n\
             asserts (append with `|`): assert watertight · grounded · stable · components == 1 · \
             tris <= N · val_irr <= R · sl_1k == 0 · zf_pct == 0 · quad_ratio >= R · hulls <= K · \
             concavity <= R · uv_coverage >= R · texel_cv <= R · mass <= M · support_margin >= S\n\
             \n\
             A pipeline is `source | step | step | …` on one line (newlines fine). Typical finish: \
             `weld | repair_non_manifold | fix_normals | reorient(up=\"y\") | decimate | uv_pack`. \
             `ok:false` still saves the file: read `issues`, repair the `script` below, and call \
             again; never regenerate from scratch. A conditioning pass finishes well inside {} s.\n\
             \n\
             The envelope returns `health` {{verts, tris, watertight, components, boundaryEdges, \
             nonManifoldEdges, zeroAreaTris, size}}, plus `uv`, `hulls`, `physics` when those steps \
             ran, so a caller can grade the result directly.",
            TOOL_BUDGET.as_secs(),
        )
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "script": {
                    "type": "string",
                    "description": "A Hullyeah-Pipe program (see the tool description). Optional when `fileId` is set; with neither, start from scan_fixture(...)."
                },
                "fileId": {
                    "type": "string",
                    "description": "Id of a stored .glb/.obj/.stl to condition. The only mesh input — load(\"...\") is disabled."
                },
                "format": {
                    "type": "string",
                    "enum": ["glb", "glbq", "obj", "stl", "usda", "usdz", "tscn", "mjcf", "urdf", "png", "zebra"],
                    "description": "Export format. Default glb; glbq adds KHR_mesh_quantization, zebra is a Class-A curvature sheet."
                },
                "name": {
                    "type": "string",
                    "description": "Output file name; the extension is always the chosen format. Default hullyeah-<timestamp>-<format>."
                },
                "strict": {
                    "type": "boolean",
                    "description": "Fail on a failed strict assert instead of exporting anyway. Default false."
                }
            }
        })
    }

    fn produces(&self) -> Vec<String> {
        vec!["fileId".into()]
    }

    async fn call(&self, args: MeshArgs) -> Result<String, ToolError> {
        let outcome = hullyeah::condition(
            &self.user_id,
            MeshRequest {
                script: args.script,
                file_id: args.file_id,
                format: args.format,
                name: args.name,
                strict: args.strict,
            },
        )
        .await
        .map_err(terr)?;
        Ok(envelope(&outcome))
    }
}

/// The flat, `kind`-tagged envelope the view registries read (`media_mesh`).
fn envelope(outcome: &MeshOutcome) -> String {
    // The note is built ONCE in `hullyeah::run` (the RPC returns the same
    // outcome), so the tool never re-words it.
    let note = outcome.note.clone();
    json!({
        "kind": "media_mesh",
        "lane": "mesh",
        "engine": "Hullyeah",
        "fileId": outcome.file_id,
        "fileName": outcome.file_name,
        "format": outcome.format,
        "bytes": outcome.bytes,
        "imported": outcome.imported,
        "ok": outcome.ok,
        "health": outcome.health,
        "uv": outcome.uv,
        "hulls": outcome.hulls,
        "physics": outcome.physics,
        "lods": outcome.lods,
        "stats": outcome.stats,
        "text": outcome.text,
        "issues": outcome.issues,
        "elapsedMs": outcome.elapsed_ms,
        "script": outcome.script,
        "note": note,
    })
    .to_string()
}

/// The generator toolset's mesh slice, or `None` where the lane cannot run.
/// Never advertise a tool that can only fail.
pub fn toolset(user_id: &str) -> Option<ToolSet> {
    if !hullyeah::supported() {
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
    set.add_tool(MeshOptimizeTool {
        user_id: user_id.to_string(),
    });
    set
}

pub fn is_tool(name: &str) -> bool {
    name == MESH_TOOL
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::hullyeah::MeshHealth;

    fn outcome(ok: bool) -> MeshOutcome {
        MeshOutcome {
            file_id: "doc_m1".to_string(),
            file_name: "chair.glb".to_string(),
            format: "glb".to_string(),
            bytes: 92_160,
            ok,
            health: MeshHealth {
                verts: 421,
                tris: 800,
                watertight: ok,
                components: 1,
                boundary_edges: if ok { 0 } else { 24 },
                non_manifold_edges: 0,
                zero_area_tris: 0,
                size: [0.52, 0.9, 0.55],
            },
            uv: None,
            hulls: None,
            physics: None,
            lods: 0,
            stats: json!({ "asset": "chair", "genus": 0 }),
            text: "tris 1200 -> 800".to_string(),
            issues: if ok {
                Vec::new()
            } else {
                vec!["assert watertight failed: 24 boundary edges".to_string()]
            },
            elapsed_ms: 128.0,
            script: "weld | decimate(tris=800)".to_string(),
            imported: None,
            note: Some(if ok {
                "Mesh tersimpan di Library — kawai-file://doc_m1.".to_string()
            } else {
                "File tetap tersimpan, tapi ada 1 masalah.".to_string()
            }),
        }
    }

    #[test]
    fn mesh_tool_surface_is_flat_kind_tagged_and_ungated() {
        let tool = MeshOptimizeTool {
            user_id: "test-user".to_string(),
        };
        assert_eq!(<MeshOptimizeTool as AgentTool>::NAME, MESH_TOOL);
        // In-process, no spend, no device-minutes: a gate would be friction.
        assert!(!tool.requires_confirmation());
        assert_eq!(tool.produces(), vec!["fileId".to_string()]);
        let description = tool.description();
        assert!(description.contains("fileId"), "{description}");
        assert!(description.contains("Hullyeah-Pipe"), "{description}");
        // The DSL cheat sheet must survive: a model with no `fileId` needs it.
        assert!(description.contains("scan_fixture"), "{description}");
        assert!(description.contains("decimate("), "{description}");
        assert!(description.contains("uv_pack"), "{description}");
        assert!(description.contains("DISABLED"), "{description}");
        let params = tool.parameters();
        assert_eq!(
            params["properties"]["format"]["enum"].as_array().map(Vec::len),
            Some(11)
        );
    }

    #[test]
    fn envelope_is_flat_kind_tagged_and_carries_the_health() {
        let body: Value = serde_json::from_str(&envelope(&outcome(true))).expect("valid json");
        assert_eq!(body["kind"], "media_mesh");
        assert_eq!(body["lane"], "mesh");
        assert_eq!(body["engine"], "Hullyeah");
        assert_eq!(body["fileId"], "doc_m1");
        assert_eq!(body["ok"], true);
        assert_eq!(body["health"]["tris"], 800);
        assert_eq!(body["health"]["watertight"], true);
        assert_eq!(body["health"]["size"][1], 0.9);
        assert!(body["note"].as_str().unwrap().contains("kawai-file://doc_m1"));

        let body: Value = serde_json::from_str(&envelope(&outcome(false))).expect("valid json");
        assert_eq!(body["ok"], false);
        assert_eq!(body["health"]["boundaryEdges"], 24);
        assert!(body["issues"][0].as_str().unwrap().contains("watertight"));
    }

    /// The gate never fails open, and the catalog slice always builds (the
    /// seeder runs with no identity and must not lose the row).
    #[test]
    fn the_mesh_slice_is_runtime_gated_but_always_catalogued() {
        assert_eq!(toolset("u").is_some(), hullyeah::supported());
        let catalog = catalog_toolset();
        assert!(catalog.has_tool(MESH_TOOL));
    }
}
