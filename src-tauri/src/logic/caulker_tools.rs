//! The level-architecture lane's agent tool — `media_level_design`.
//!
//! Same seam as the drafting and modelling lanes beside it: one call in, one
//! flat `kind`-tagged envelope out, the artifact landed in the office Library.
//! Differences worth stating:
//!
//! * **The verdict is the product.** A greybox that leaks into the void, has
//!   two navmesh islands or strands the spawn from the goal is worthless, so the
//!   envelope carries the numbers a level designer grades (leak, walkable area,
//!   islands, min headroom, FGD errors, reach/sight assertions) beside the file.
//! * **No confirmation gate.** The kernel is pure Rust and in-process: no spend,
//!   no device-minutes, no model file to load.
//! * **`fileId` is a `.map` base level.** A stored Valve 220 map becomes the
//!   session's starting geometry, so "add a flank route to my arena" is one call.
//!
//! The tool NAME stays vendor-free (`media_*`): Caulker is named in the
//! description and nowhere else.

use std::time::Duration;

use kawai_tools::{terr, AgentTool, ToolError, ToolSet};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::logic::caulker::{self, LevelOutcome, LevelRequest};

/// The level-architecture tool contributed to `builtin.generator`.
pub const LEVEL_TOOL: &str = "media_level_design";

/// The tool's own work budget. The kernel is in-process; the voxel leak
/// flood-fill and navmesh are the slow part and still finish in seconds, so this
/// is a backstop under the scheduler's 60 s step timeout.
pub const TOOL_BUDGET: Duration = Duration::from_secs(60);

/// Arguments mirror `caulker::LevelRequest` (camelCase on the wire).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LevelArgs {
    pub script: Option<String>,
    pub file_id: Option<String>,
    pub format: Option<String>,
    pub name: Option<String>,
    pub strict: Option<bool>,
    pub cutaway: Option<bool>,
}

pub struct LevelDesignTool {
    user_id: String,
}

impl AgentTool for LevelDesignTool {
    const NAME: &'static str = LEVEL_TOOL;
    type Args = LevelArgs;
    type Output = String;
    type Error = ToolError;

    fn description(&self) -> String {
        format!(
            "Block out a sealed 3D game level with the local Caulker kernel, on this device — pure \
             Rust, no cloud call, no cost. It builds CSG brush geometry, then VERIFIES it (void \
             leak, navmesh reachability, sightlines, flank routes, cover ratio, FGD entities) and \
             exports `.map` (default, Valve 220 for TrenchBroom / ericw-tools / func_godot), \
             `.glb`, `.tscn` (Godot 4), `.usda` (OpenUSD), `.svg` (floorplan + navmesh + A* paths) \
             or `.png` (4-view studio sheet).\n\
             \n\
             Inputs:\n\
             • `script` — a complete Caulker-Pipe program (cheat sheet below).\n\
             • `fileId` — a stored `.map` used as the base level. The script then edits it. Only \
             `.map` round-trips; the engine's own `glb`/`usda`/`tscn` exports are not importable.\n\
             \n\
             Options: `format`, `name`, `strict` (fail on FGD/gameplay-assertion errors instead of \
             exporting anyway — off by default), `cutaway` (cut the ceiling off the `png` sheet so \
             the interior is visible — on by default).\n\
             \n\
             Caulker-Pipe (Z-up, metres; 1 m = 32 u in `.map`):\n\
             nav(capsule_r=0.38, capsule_h=1.8, max_step=0.32, eye_h=1.6, voxel=0.25)\n\
             rooms: r = room(w, d, h, wall=0.4, at=(x,y), z0=0, mat=concrete)\n\
             b = attach(target, north|south|east|west|top|bottom, w=, d=, h=4.5, wall=0.4, door_w=2.4, \
             door_h=3.0, arch_segs=0, offset=0, z_offset=0)\n\
             carve: | carve_door(side, w=, h=, offset=0, sill=0) | carve_arch(side, w=, h=, segs=6) \
             | carve_shaft(top|bottom, w=, d=, at=(x,y))\n\
             detail: | cover(sx, sy, sz, at=(x,y,z), mat=steel) | platform(...) | box(sx, sy, sz, \
             at=, mat=, tag=cover) | stairs(at=(x,y,z), dir=north|south|east|west, w=2.0, rise=, \
             run=, max_step=0.25) | ramp(...)\n\
             mirror(axis=x|y|rot180, suffix=\"_m\") — reflects the half-map, swaps team 1<->2\n\
             entities (FGD-validated under strict): spawn(\"p1\", at=(x,y,z), team=1, angle=0) \
             goal(\"flag\", at=) sniper(\"s1\", at=) light(\"l1\", at=, light=300) entity(\"cls\", \
             \"name\", at=, ...) trigger(\"t1\", sx, sy, sz, at=, target=\"d1\") door(\"d1\", ...) \
             brush_entity(\"func_detail\", \"name\", sx, sy, sz, at=)\n\
             assertions: assert leaks == 0 · assert reachable(\"p1\", \"flag\") · assert \
             sightline(\"s1\", \"p1\") == blocked|clear · assert flank_routes(\"p1\", \"flag\") >= 2 \
             · assert cover_ratio(\"p1\", \"s1\") >= 0.4 · assert min_throat(\"p1\", \"flag\") >= 2.0\n\
             \n\
             SEAL THE SHELL. A room needs floor, ceiling and all four walls; a doorway is a \
             `carve_door` on a sealed wall, never a missing wall. A level that leaks reports \
             `ok:false` with the escape point, and its navmesh numbers are meaningless — fix the \
             leak first. `ok:false` still saves the file: read `issues`, repair the `script` below, \
             and call again; never regenerate from scratch. A blockout finishes well inside {} s.\n\
             \n\
             The envelope returns `leak` {{leaked, escapePathPoints}}, `nav` {{islands, \
             walkableAreaM2, minHeadroom, nodes}}, `fgdErrors`, and every declared `reach`/`sight` \
             assertion's result, so a caller can grade the level without opening the file.",
            TOOL_BUDGET.as_secs(),
        )
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "script": {
                    "type": "string",
                    "description": "A complete Caulker-Pipe program (see the tool description). Optional when `fileId` is set."
                },
                "fileId": {
                    "type": "string",
                    "description": "Id of a stored .map to use as the base level. Optional; with no script this converts the format."
                },
                "format": {
                    "type": "string",
                    "enum": ["map", "glb", "tscn", "usda", "svg", "png"],
                    "description": "Export format. Default map (Valve 220, for TrenchBroom/ericw-tools/func_godot); svg is a floorplan with the navmesh and A* paths."
                },
                "name": {
                    "type": "string",
                    "description": "Output file name; the extension is always the chosen format. Default caulker-<timestamp>."
                },
                "strict": {
                    "type": "boolean",
                    "description": "Fail on FGD or gameplay-assertion errors instead of exporting anyway. Default false."
                },
                "cutaway": {
                    "type": "boolean",
                    "description": "Cut the ceiling off the png studio sheet so the interior is visible. Default true."
                }
            }
        })
    }

    fn produces(&self) -> Vec<String> {
        vec!["fileId".into()]
    }

    async fn call(&self, args: LevelArgs) -> Result<String, ToolError> {
        let outcome = caulker::build(
            &self.user_id,
            LevelRequest {
                script: args.script,
                file_id: args.file_id,
                format: args.format,
                name: args.name,
                strict: args.strict,
                cutaway: args.cutaway,
            },
        )
        .await
        .map_err(terr)?;
        Ok(envelope(&outcome))
    }
}

/// The flat, `kind`-tagged envelope the view registries read (`media_level`).
fn envelope(outcome: &LevelOutcome) -> String {
    // The note is built ONCE in `caulker::run` (the RPC returns the same
    // outcome), so the tool never re-words it.
    let note = outcome.note.clone();
    json!({
        "kind": "media_level",
        "lane": "level",
        "engine": "Caulker",
        "fileId": outcome.file_id,
        "fileName": outcome.file_name,
        "format": outcome.format,
        "bytes": outcome.bytes,
        "imported": outcome.imported,
        "ok": outcome.ok,
        "brushes": outcome.brushes,
        "invalidBrushes": outcome.invalid_brushes,
        "volumeM3": outcome.volume_m3,
        "rooms": outcome.rooms,
        "leak": outcome.leak,
        "nav": outcome.nav,
        "fgdErrors": outcome.fgd_errors,
        "reach": outcome.reach,
        "sight": outcome.sight,
        "text": outcome.text,
        "issues": outcome.issues,
        "elapsedMs": outcome.elapsed_ms,
        "script": outcome.script,
        "note": note,
    })
    .to_string()
}

/// The generator toolset's level slice, or `None` where the lane cannot run.
/// Never advertise a tool that can only fail.
pub fn toolset(user_id: &str) -> Option<ToolSet> {
    if !caulker::supported() {
        return None;
    }
    Some(single_tool_toolset(user_id))
}

/// The catalog slice — stub identity, always built, exactly like the Civitai
/// and other local-lane slices: the catalog is global curation, so only the
/// runtime gate above decides dispatch.
pub fn catalog_toolset() -> ToolSet {
    single_tool_toolset("catalog-check")
}

fn single_tool_toolset(user_id: &str) -> ToolSet {
    let mut set = ToolSet::default();
    set.add_tool(LevelDesignTool {
        user_id: user_id.to_string(),
    });
    set
}

pub fn is_tool(name: &str) -> bool {
    name == LEVEL_TOOL
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::caulker::{LeakSummary, NavSummary};

    fn outcome(ok: bool) -> LevelOutcome {
        LevelOutcome {
            file_id: "doc_l1".to_string(),
            file_name: "arena.map".to_string(),
            format: "map".to_string(),
            bytes: 24_576,
            ok,
            brushes: 42,
            invalid_brushes: Vec::new(),
            volume_m3: 810.0,
            rooms: vec!["atrium".to_string(), "hall".to_string()],
            leak: LeakSummary {
                leaked: !ok,
                entity_in_solid: None,
                leaked_entity: if ok {
                    None
                } else {
                    Some("flag".to_string())
                },
                escape_path_points: if ok { 0 } else { 12 },
                voxel_size: 0.25,
            },
            nav: NavSummary {
                islands: 1,
                walkable_area_m2: 168.5,
                min_headroom: 2.06,
                nodes: 2_400,
                voxel_xy: 0.25,
            },
            fgd_errors: Vec::new(),
            reach: Vec::new(),
            sight: Vec::new(),
            text: "brushes 42 (+42)".to_string(),
            issues: if ok {
                Vec::new()
            } else {
                vec!["the level LEAKS to the void at 'flag'".to_string()]
            },
            elapsed_ms: 34.0,
            script: "atrium = room(12, 10, 4.5)".to_string(),
            imported: None,
            note: Some(if ok {
                "Level tersimpan di Library — kawai-file://doc_l1.".to_string()
            } else {
                "File tetap tersimpan, tapi level belum lolos verifikasi.".to_string()
            }),
        }
    }

    #[test]
    fn level_tool_surface_is_flat_kind_tagged_and_ungated() {
        let tool = LevelDesignTool {
            user_id: "test-user".to_string(),
        };
        assert_eq!(<LevelDesignTool as AgentTool>::NAME, LEVEL_TOOL);
        // In-process, no spend, no device-minutes: a gate would be friction.
        assert!(!tool.requires_confirmation());
        assert_eq!(tool.produces(), vec!["fileId".to_string()]);
        let description = tool.description();
        assert!(description.contains("fileId"), "{description}");
        assert!(description.contains("Caulker-Pipe"), "{description}");
        // The DSL cheat sheet must survive: a model with no `fileId` needs it.
        assert!(description.contains("room("), "{description}");
        assert!(description.contains("carve_door"), "{description}");
        assert!(description.contains("assert reachable"), "{description}");
        assert!(description.contains("SEAL THE SHELL"), "{description}");
        let params = tool.parameters();
        assert_eq!(
            params["properties"]["format"]["enum"].as_array().map(Vec::len),
            Some(6)
        );
    }

    #[test]
    fn envelope_is_flat_kind_tagged_and_carries_the_verdict() {
        let body: Value = serde_json::from_str(&envelope(&outcome(true))).expect("valid json");
        assert_eq!(body["kind"], "media_level");
        assert_eq!(body["lane"], "level");
        assert_eq!(body["engine"], "Caulker");
        assert_eq!(body["fileId"], "doc_l1");
        assert_eq!(body["ok"], true);
        assert_eq!(body["leak"]["leaked"], false);
        assert_eq!(body["nav"]["islands"], 1);
        assert_eq!(body["nav"]["walkableAreaM2"], 168.5);
        assert!(body["note"].as_str().unwrap().contains("kawai-file://doc_l1"));

        let body: Value = serde_json::from_str(&envelope(&outcome(false))).expect("valid json");
        assert_eq!(body["ok"], false);
        assert_eq!(body["leak"]["leaked"], true);
        assert_eq!(body["leak"]["escapePathPoints"], 12);
        assert!(body["issues"][0].as_str().unwrap().contains("LEAK"));
    }

    /// The gate never fails open, and the catalog slice always builds (the
    /// seeder runs with no identity and must not lose the row).
    #[test]
    fn the_level_slice_is_runtime_gated_but_always_catalogued() {
        assert_eq!(toolset("u").is_some(), caulker::supported());
        let catalog = catalog_toolset();
        assert!(catalog.has_tool(LEVEL_TOOL));
    }
}
