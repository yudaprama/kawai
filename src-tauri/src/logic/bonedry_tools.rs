//! The rigging-and-animation lane's agent tool — `media_rig_animate`.
//!
//! Same seam as the other local lanes: one call in, one flat `kind`-tagged
//! envelope out, the artifact landed in the office Library. Differences worth
//! stating:
//!
//! * **`fileId` is the mount.** A stored `.glb` becomes `input.glb` inside the
//!   engine's virtual filesystem, so `load("input.glb") | rig_from_parts(...)`
//!   rigs an existing mesh. Every OTHER filesystem-reading statement is
//!   refused by the lane.
//! * **No confirmation gate.** The engine is pure Rust, in-process, no GPU:
//!   no spend, no device-minutes, no model file to load.
//! * **The lint is the grade.** Loop closure, foot slide, skin collapse and
//!   swept collisions ride the envelope; the envelope also carries the exact
//!   assembled mass, joint count and closed-loop residual.
//!
//! The tool NAME stays vendor-free (`media_*`): BoneDry is named in the
//! description and nowhere else.

use std::time::Duration;

use kawai_tools::{terr, AgentTool, ToolError, ToolSet};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::logic::bonedry::{self, RigOutcome, RigRequest};

/// The rigging-and-animation tool contributed to `builtin.generator`.
pub const RIG_TOOL: &str = "media_rig_animate";

/// The tool's own work budget. Solve/simulate are milliseconds-scale; the
/// XPBD cloth sim is the slow path and still finishes in seconds, so this is a
/// backstop under the scheduler's 60 s step timeout.
pub const TOOL_BUDGET: Duration = Duration::from_secs(60);

/// Arguments mirror `bonedry::RigRequest` (camelCase on the wire).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RigArgs {
    pub script: Option<String>,
    pub file_id: Option<String>,
    pub format: Option<String>,
    pub name: Option<String>,
    pub strict: Option<bool>,
}

pub struct RigAnimateTool {
    user_id: String,
}

impl AgentTool for RigAnimateTool {
    const NAME: &'static str = RIG_TOOL;
    type Args = RigArgs;
    type Output = String;
    type Error = ToolError;

    fn description(&self) -> String {
        format!(
            "Rig, constrain, animate, simulate and lint a 3D or 2D mechanical assembly, character \
             or ragdoll with the local BoneDry engine, on this device — pure Rust, no cloud call, \
             no cost. Closed-loop kinematics, hinge/slider/ball joints, gear couples, pistons, \
             tendons, walk cycles, wind sway, secondary chains, XPBD cloth and swept-collision \
             linting, then exports `.glb` (default) or an 8-frame contact-sheet `png` for a 3D \
             scene, or `svg`, `anim_svg`, `spritesheet_png`, `telemetry_png`, `bd2d_json` for a \
             2D one.\n\
             \n\
             Inputs:\n\
             • `script` — a complete BoneDry-Pipe program (cheat sheet below).\n\
             • `fileId` — a stored `.glb` (rig a 3D mesh) or `.svg` (start a 2D scene), mounted \
             as `input.glb` / `input.svg`. This is the ONLY readable file: `load(\"...\")` with \
             any other path is DISABLED in this lane (an agent script must not read the \
             filesystem), and `policy_rollout`/`policy_blend` are likewise disabled (no RL \
             policy file is mounted).\n\
             \n\
             Options: `format`, `name`, `strict` (fail on lint errors instead of exporting \
             anyway — off by default).\n\
             \n\
             BoneDry-Pipe (3D: metres, Z-up; 2D: metres, Y-up; degrees; one pipeline per \
             binding):\n\
             rig (3D): rig = part_box(\"name\", size=(sx,sy,sz), at=(x,y,z)) | part_gear(\"g\", \
             teeth=24, module=4.0, thickness=12.0) | part_cyl(...) | part_capsule(...) | \
             part_biped(...) | rig_from_parts(root=\"base\", name=\"assembly\", density=7850)\n\
             joints: | joint(\"j1\", parent=\"base\", child=\"arm\", type=\"hinge\"|\"slider\"|\
             \"ball\"|\"fixed\", anchor=(x,y,z), axis=(0,0,1)) | loop_connect(\"loop\", a=\"l1\", \
             b=\"l2\", at=(x,y,z)) | gear_couple(\"m\", master=\"j1\", slave=\"j2\", ratio=-2.0) | \
             piston(...) | tendon(...) | contact_exclude(...)\n\
             organic: biped_rig(...) | tree_rig(...) | skeleton() | bone(...) | \
             bind_skin(mesh=..., res=48, mode=\"cor\") | bake_twist_bones() | refine_skin()\n\
             animate: clip = rig | animate(name=\"spin\", duration=2.0, fps=30, loop=true) | \
             actuate(\"j1\", from=0, to=360, continuous=true) | walk_cycle(...) | wind_sway(...) | \
             secondary_chain(...) | ik_track(...) | explode(...) | turntable(...) | \
             avoid_collisions(margin=0.004, swept=true) | smooth(halflife=...) | \
             lint(swept_collision=true)\n\
             facial (applies to the active clip; exports as glTF `blink`/`jaw_open`/`smile` \
             morph targets — TEXT-driven grapheme→viseme at a fixed cps, NOT aligned to an \
             audio track): lip_sync(\"Dialog...\", at=0.05, cps=12) | blink_cycle(interval=2.6, \
             duration=0.18) — COMPOSE them with a body motion (`idle_breathe`, `walk_cycle`, \
             `actuate`): facial statements alone leave the clip inactive (no `clipName` in the \
             envelope)\n\
             2D: enter with assembly_2d() / load_svg(\"input.svg\") / biped_2d() / car_2d() / \
             ragdoll_2d() / plant_2d(); same joint/loop/animate statements (2D XPBD), plus \
             cloth_cape(...) | cloth_sim(wind=..., substeps=8, collide_body=true)\n\
             export: export(rig, clip, out=[\"preview.png\", \"rig.glb\"]) (optional — the tool's \
             `format` exports the active rig+clip anyway)\n\
             \n\
             A binding is `name = statement(args) | step | step`. The pipeline's LAST animate \
             becomes the active clip the tool exports. `ok:false` still saves the file — read \
             `issues`, repair the `script` below, and call again; never regenerate from scratch. \
             A rig + clip finishes well inside {} s.\n\
             \n\
             The envelope returns `links`, `joints`, `loops`, `totalMassKg` (exact, from density), \
             `clipName`/`clipFrames`/`maxLoopResidualM`, `skinRefine` outcomes and the engine's \
             `lint` issues, so a caller can grade the motion without opening the file.",
            TOOL_BUDGET.as_secs(),
        )
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "script": {
                    "type": "string",
                    "description": "A complete BoneDry-Pipe program (see the tool description)."
                },
                "fileId": {
                    "type": "string",
                    "description": "Id of a stored .glb (3D) or .svg (2D) to rig, mounted as input.glb / input.svg. The only readable file."
                },
                "format": {
                    "type": "string",
                    "enum": ["glb", "png", "telemetry_png", "spritesheet_png", "svg", "anim_svg", "bd2d_json"],
                    "description": "Export format. Default glb; png is an 8-frame contact sheet (3D); the rest are 2D-only and error on a 3D scene."
                },
                "name": {
                    "type": "string",
                    "description": "Output file name; the extension is always the chosen format. Default bonedry-<timestamp>."
                },
                "strict": {
                    "type": "boolean",
                    "description": "Fail on lint errors (and warnings) instead of exporting anyway. Default false."
                }
            },
            "required": ["script"]
        })
    }

    fn produces(&self) -> Vec<String> {
        vec!["fileId".into()]
    }

    async fn call(&self, args: RigArgs) -> Result<String, ToolError> {
        let outcome = bonedry::animate(
            &self.user_id,
            RigRequest {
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

/// The flat, `kind`-tagged envelope the view registries read (`media_rig`).
fn envelope(outcome: &RigOutcome) -> String {
    // The note is built ONCE in `bonedry::run` (the RPC returns the same
    // outcome), so the tool never re-words it.
    let note = outcome.note.clone();
    json!({
        "kind": "media_rig",
        "lane": "rig",
        "engine": "BoneDry",
        "fileId": outcome.file_id,
        "fileName": outcome.file_name,
        "format": outcome.format,
        "bytes": outcome.bytes,
        "imported": outcome.imported,
        "ok": outcome.ok,
        "domain": outcome.domain,
        "links": outcome.links,
        "joints": outcome.joints,
        "loops": outcome.loops,
        "totalMassKg": outcome.total_mass_kg,
        "clipName": outcome.clip_name,
        "clipFrames": outcome.clip_frames,
        "maxLoopResidualM": outcome.max_loop_residual_m,
        "skinRefine": outcome.skin_refine,
        "lint": outcome.lint,
        "extraFiles": outcome.extra_files,
        "issues": outcome.issues,
        "elapsedMs": outcome.elapsed_ms,
        "script": outcome.script,
        "note": note,
    })
    .to_string()
}

/// The generator toolset's rig slice, or `None` where the lane cannot run.
/// Never advertise a tool that can only fail.
pub fn toolset(user_id: &str) -> Option<ToolSet> {
    if !bonedry::supported() {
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
    set.add_tool(RigAnimateTool {
        user_id: user_id.to_string(),
    });
    set
}

pub fn is_tool(name: &str) -> bool {
    name == RIG_TOOL
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::bonedry::ExtraFile;

    fn outcome(ok: bool) -> RigOutcome {
        RigOutcome {
            file_id: "doc_r1".to_string(),
            file_name: "gearbox.glb".to_string(),
            format: "glb".to_string(),
            bytes: 48_128,
            ok,
            domain: "3d".to_string(),
            links: 3,
            joints: 2,
            loops: 1,
            total_mass_kg: 4.211,
            clip_name: Some("spin".to_string()),
            clip_frames: Some(61),
            max_loop_residual_m: Some(2.4e-9),
            skin_refine: Vec::new(),
            lint: if ok {
                Vec::new()
            } else {
                vec![json!({
                    "severity": "error",
                    "code": "LOOP_CLOSURE",
                    "message": "closed loop `mesh` ends 0.012 m open",
                    "links": ["drive_gear", "pinion_gear"]
                })]
            },
            extra_files: vec![ExtraFile {
                file_id: "doc_r2".to_string(),
                file_name: "gearbox-preview.png".to_string(),
            }],
            issues: if ok {
                Vec::new()
            } else {
                vec!["LOOP_CLOSURE: closed loop `mesh` ends 0.012 m open".to_string()]
            },
            elapsed_ms: 42.0,
            script: "rig = part_box(...) | rig_from_parts(...)".to_string(),
            imported: None,
            note: Some(if ok {
                "Rig/animasi tersimpan di Library — kawai-file://doc_r1.".to_string()
            } else {
                "File tetap tersimpan, tapi lint menandai 1 masalah.".to_string()
            }),
        }
    }

    #[test]
    fn rig_tool_surface_is_flat_kind_tagged_and_ungated() {
        let tool = RigAnimateTool {
            user_id: "test-user".to_string(),
        };
        assert_eq!(<RigAnimateTool as AgentTool>::NAME, RIG_TOOL);
        // In-process, no spend, no device-minutes: a gate would be friction.
        assert!(!tool.requires_confirmation());
        assert_eq!(tool.produces(), vec!["fileId".to_string()]);
        let description = tool.description();
        assert!(description.contains("BoneDry-Pipe"), "{description}");
        // The DSL cheat sheet must survive: a model with no `fileId` needs it.
        assert!(description.contains("part_box("), "{description}");
        assert!(description.contains("rig_from_parts("), "{description}");
        assert!(description.contains("gear_couple("), "{description}");
        assert!(description.contains("actuate("), "{description}");
        assert!(description.contains("animate(name="), "{description}");
        assert!(description.contains("lip_sync("), "{description}");
        assert!(description.contains("blink_cycle("), "{description}");
        assert!(description.contains("assembly_2d()"), "{description}");
        // The filesystem-reading statements are named as disabled.
        assert!(description.contains("DISABLED"), "{description}");
        assert!(description.contains("policy_rollout"), "{description}");
        let params = tool.parameters();
        assert_eq!(
            params["properties"]["format"]["enum"]
                .as_array()
                .map(Vec::len),
            Some(7)
        );
        assert_eq!(
            params["required"].as_array().map(Vec::len),
            Some(1),
            "a rig tool with no script can only fail"
        );
    }

    #[test]
    fn envelope_is_flat_kind_tagged_and_carries_the_kinematics() {
        let body: Value = serde_json::from_str(&envelope(&outcome(true))).expect("valid json");
        assert_eq!(body["kind"], "media_rig");
        assert_eq!(body["lane"], "rig");
        assert_eq!(body["engine"], "BoneDry");
        assert_eq!(body["fileId"], "doc_r1");
        assert_eq!(body["ok"], true);
        assert_eq!(body["domain"], "3d");
        assert_eq!(body["links"], 3);
        assert_eq!(body["joints"], 2);
        assert_eq!(body["loops"], 1);
        assert_eq!(body["totalMassKg"], 4.211);
        assert_eq!(body["clipName"], "spin");
        assert_eq!(body["clipFrames"], 61);
        assert_eq!(body["extraFiles"][0]["fileId"], "doc_r2");
        assert!(body["note"].as_str().unwrap().contains("kawai-file://doc_r1"));

        let body: Value = serde_json::from_str(&envelope(&outcome(false))).expect("valid json");
        assert_eq!(body["ok"], false);
        assert_eq!(body["lint"][0]["code"], "LOOP_CLOSURE");
        assert!(body["issues"][0].as_str().unwrap().contains("LOOP_CLOSURE"));
    }

    /// The gate never fails open, and the catalog slice always builds (the
    /// seeder runs with no identity and must not lose the row).
    #[test]
    fn the_rig_slice_is_runtime_gated_but_always_catalogued() {
        assert_eq!(toolset("u").is_some(), bonedry::supported());
        let catalog = catalog_toolset();
        assert!(catalog.has_tool(RIG_TOOL));
    }
}
