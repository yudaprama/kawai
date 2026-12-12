//! The 3D stills lane's agent tool — `media_3d_render`.
//!
//! Same seam as the four Civitai lanes and the ManimGX animation tool: one
//! call in, one flat `kind`-tagged envelope out, the artifact landed in the
//! office Library. Two differences worth stating:
//!
//! * **No confirmation gate.** The Civitai lanes spend Buzz, the animation lane
//!   takes minutes of device time; a still is a sub-second local render with no
//!   spend (measured 97-270 ms at 720p on an M1 Pro). Gating it would tax every
//!   call for nothing.
//! * **`fileId` is first-class.** The point of the lane is closing the
//!   Generator's 3D loop: `media_model3d_fetch` stores a `.glb`, this renders
//!   it. Writing Jolteon-Pipe by hand stays available (`script`) but is not the
//!   path a model should take to show a mesh it just made.
//!
//! Tool NAMES stay vendor-free (`media_*`): Jolteon is named in the description
//! and nowhere else.

use std::time::Duration;

use kawai_tools::{terr, AgentTool, ToolError, ToolSet};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::logic::jolteon::{self, StillOutcome, StillRequest};

/// The stills tool — the second lane this module contributes to
/// `builtin.generator` (the first being the Civitai 3D fetch).
pub const STILL_TOOL: &str = "media_3d_render";

/// The tool's own work budget. A still is sub-second at 720p and a couple of
/// seconds cold on an imported building; this is a backstop well under the
/// scheduler's 60 s step timeout, stated so a caller does not have to guess.
pub const TOOL_BUDGET: Duration = Duration::from_secs(30);

/// Arguments mirror `jolteon::StillRequest` (camelCase on the wire).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RenderArgs {
    pub file_id: Option<String>,
    pub script: Option<String>,
    pub name: Option<String>,
    pub resolution: Option<String>,
    pub azimuth: Option<f32>,
    pub elevation: Option<f32>,
    pub sheet: Option<String>,
    pub at: Option<f64>,
}

pub struct Render3dStillTool {
    user_id: String,
}

impl AgentTool for Render3dStillTool {
    const NAME: &'static str = STILL_TOOL;
    type Args = RenderArgs;
    type Output = String;
    type Error = ToolError;

    fn description(&self) -> String {
        format!(
            "Render a 3D scene to a PNG still with the local Jolteon renderer, on this device — \
             no cloud call, no cost, well under a second at 720p.\n\
             \n\
             Two inputs, exactly one of:\n\
             • `fileId` — a stored 3D model (`.glb`/`.gltf`/`.obj`/`.stl`, e.g. the `.glb` that \
             media_model3d_fetch saved, or a rigged one from media_rig_animate). The tool imports \
             it, lights it with the studio 3-point environment, auto-frames it, and also stores a \
             4-view contact sheet (front, side, top, three-quarter) so the mesh is verifiable from \
             every side in one artifact. Optional: `resolution` (\"WIDTHxHEIGHT\", default \
             1280x720), `azimuth`/`elevation` (orbit degrees, default 22/18), `sheet` (\"4view\" | \
             \"turn6\" | \"off\"), `name`. For a RIGGED `.glb` (a media_rig_animate export with a \
             clip), pass `at` — seconds into the animation — to pose the character mid-motion \
             (walk cycle, facial morphs like jaw_open/blink all sampled); without it a rigged \
             model renders in its bind pose. `posedAt` in the envelope confirms the bake \
             happened; a static mesh ignores `at`. \n\
             • `script` — a complete Jolteon-Pipe scene, when you want to place, light or frame it \
             yourself (grammar below). Its camera IS the shot, so no contact sheet unless you ask \
             for one.\n\
             \n\
             The image is saved to the Library and returned with `fileId`/`fileName`, `sheets` \
             (stored contact sheets, same shape), plus `report` (camera, exposure, object fills, \
             light shares) and `issues` (the render oracle's numbered failures). `ok:false` still \
             saves the PNG — fix what `issues` names and render again. The scene that actually ran \
             comes back as `script`, so edit THAT instead of regenerating from nothing.\n\
             \n\
             Jolteon-Pipe v0.1 (Z-up, metres). `+` sums lights/environments, `|` pipes object \
             modifiers:\n\
             Sources: import(\"path.glb\", as=\"hero\") | box(sx,sy,sz, z0=) | sphere(r, z0=) | \
             cyl(r,h, z0=) | torus(R,r, z0=) | plane(size) | studio_cyclorama(size=20, \
             color=(r,g,b), rough=)\n\
             Object pipe: | mat(\"name\", base=(r,g,b), metallic=, rough=, aniso=, ior=, trans=, \
             dispersion=, coat=, coat_rough=, fuzz=, irid=, emission=) | move(x,y,z) | \
             rot(rx,ry,rz) | scale(s) | place(x=,y=,z=) | ground(z=) | hero(true) | \
             shadow_catcher(true) | camera_visible(true)\n\
             Lighting: env(\"studio_soft\"|\"studio_3point\"|\"product_dark_rim\"|\"arch_overcast\"|\
             \"clear_day_sky\"|\"golden_hour_sky\"|\"sky\", ev=0, rot=0, sun_el=42, sun_az=35) + \
             area_light(\"key\", size=(2.5,1.5), ev=4.2 | power= | lumens=, temp=5600) | \
             aim(target, az=38, el=42, dist=5) + sun_light(\"sun\", az=35, el=42, lux=40000) + \
             point_light(\"fill\", pos=(x,y,z), power=100, temp=6500) + clear_lights()\n\
             Camera: camera(fov=40, lens=, fstop=, focus=, shift=(sx,sy), pos=(x,y,z), \
             target=(x,y,z)) | frame(hero, fill=0.72, az=32, el=22)\n\
             Render: render(engine=\"realtime\"|\"fast\"|\"pt\", res=(1280,720), spp=16, taa=1, \
             fxaa=true, rt_scale=1.0, sharpen=0.35, \
             tone=\"agx\"|\"agx_punchy\"|\"pbr_neutral\"|\"aces\"|\"standard\", \
             denoise=\"atrous\"|\"fast\"|\"off\", ev=0, auto_ev=false, bloom=0.03, ssr=true, \
             ssilvb=true, strict=false)\n\
             Use engine=\"fast\" (or \"realtime\"): \"pt\" path tracing takes seconds per frame on \
             CPU and fails the still-frame noise oracle at low spp.\n\
             \n\
             When the oracle fails, fix the CAUSE the flag names:\n\
             • clip>0, or `clear` too tight → pull the camera back, widen `fov`, or frame with \
             fill=0.70.\n\
             • hero_vis<100% → the report names the occluder; change `az` / `el`.\n\
             • `black` high or Y_p50 low → raise env(ev=), add a key/rim area_light, or \
             auto_ev=true.\n\
             • `blown` high → lower a light's ev/power, or switch tone=\"agx\".\n\
             • NOISE_OK / low conv → you are on engine=\"pt\": switch to \"fast\" or raise `spp`.\n\
             \n\
             A still finishes in under {} s (a sheet adds the same render again per tile); a plan \
             step needs no custom timeout_ms.",
            TOOL_BUDGET.as_secs(),
        )
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "fileId": {
                    "type": "string",
                    "description": "Id of a stored 3D model (.glb/.gltf/.obj/.stl) to import and frame. Mutually exclusive with `script`."
                },
                "script": {
                    "type": "string",
                    "description": "A complete Jolteon-Pipe scene (see the tool description). Mutually exclusive with `fileId`."
                },
                "name": {
                    "type": "string",
                    "description": "Output file name; defaults to the model's name, else jolteon-<timestamp>. Always stored as .png."
                },
                "resolution": {
                    "type": "string",
                    "description": "WIDTHxHEIGHT, e.g. 1920x1080. Default 1280x720, each side 64..4096. Ignored when `script` carries its own render()."
                },
                "azimuth": {
                    "type": "number",
                    "description": "Orbit angle in degrees for the generated camera (fileId path). Default 22."
                },
                "elevation": {
                    "type": "number",
                    "description": "Camera elevation in degrees for the generated camera (fileId path). Default 18."
                },
                "sheet": {
                    "type": "string",
                    "enum": ["4view", "turn6", "off"],
                    "description": "Contact sheet to store beside the still: \"4view\" (front/side/top/three-quarter), \"turn6\" (turntable). Default \"4view\" for `fileId`, \"off\" for `script`."
                },
                "at": {
                    "type": "number",
                    "description": "Seconds into the rig's animation to pose the model at before rendering (fileId + .glb only). A rigged .glb (e.g. a BoneDry rig+clip export) renders its bind pose without this."
                }
            }
        })
    }

    fn produces(&self) -> Vec<String> {
        vec!["fileId".into()]
    }

    async fn call(&self, args: RenderArgs) -> Result<String, ToolError> {
        let outcome = jolteon::render_still(
            &self.user_id,
            StillRequest {
                script: args.script,
                file_id: args.file_id,
                name: args.name,
                resolution: args.resolution,
                azimuth: args.azimuth,
                elevation: args.elevation,
                sheet: args.sheet,
                at: args.at,
            },
        )
        .await
        .map_err(terr)?;
        Ok(envelope(&outcome))
    }
}

/// The flat, `kind`-tagged envelope both view registries read
/// (`media_3d` in `tool-renderers/media-3d.tsx`).
fn envelope(outcome: &StillOutcome) -> String {
    let note = if outcome.ok {
        match outcome.sheets.first() {
            Some(sheet) => format!(
                "Gambar dan contact sheet {} tersimpan di Library — sisipkan dengan \
                 kawai-file://{} (sheet: kawai-file://{}).",
                sheet.kind, outcome.file_id, sheet.file_id
            ),
            None => format!(
                "Gambar tersimpan di Library — sisipkan ke dokumen dengan kawai-file://{}.",
                outcome.file_id
            ),
        }
    } else {
        format!(
            "Gambar tetap tersimpan di Library, tapi oracle menandai {} masalah — perbaiki `issues` \
             pada script di bawah, lalu render ulang.",
            outcome.issues.len()
        )
    };
    json!({
        "kind": "media_3d",
        "lane": "3d",
        "engine": "Jolteon",
        "fileId": outcome.file_id,
        "fileName": outcome.file_name,
        "source": outcome.source,
        "width": outcome.width,
        "height": outcome.height,
        "resolution": format!("{}x{}", outcome.width, outcome.height),
        "elapsedMs": outcome.elapsed_ms,
        "ok": outcome.ok,
        "report": outcome.report,
        "issues": outcome.issues,
        "script": outcome.script,
        "sheets": outcome
            .sheets
            .iter()
            .map(|sheet| {
                json!({
                    "kind": sheet.kind,
                    "fileId": sheet.file_id,
                    "fileName": sheet.file_name,
                })
            })
            .collect::<Vec<_>>(),
        "sheetError": outcome.sheet_error,
        "posedAt": outcome.posed_at,
        "note": note,
    })
    .to_string()
}

/// The generator toolset's stills slice, or `None` where the lane cannot run.
/// Never advertise a tool that can only fail.
pub fn toolset(user_id: &str) -> Option<ToolSet> {
    if !jolteon::supported() {
        return None;
    }
    Some(single_tool_toolset(user_id))
}

/// The catalog slice — stub identity, always built, exactly like the Civitai
/// and ManimGX slices: the catalog is global curation, so only the runtime gate
/// above decides dispatch.
pub fn catalog_toolset() -> ToolSet {
    single_tool_toolset("catalog-check")
}

fn single_tool_toolset(user_id: &str) -> ToolSet {
    let mut set = ToolSet::default();
    set.add_tool(Render3dStillTool {
        user_id: user_id.to_string(),
    });
    set
}

pub fn is_tool(name: &str) -> bool {
    name == STILL_TOOL
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::jolteon::Sheet;

    #[test]
    fn still_tool_surface_is_flat_kind_tagged_and_ungated() {
        let tool = Render3dStillTool {
            user_id: "test-user".to_string(),
        };
        assert_eq!(<Render3dStillTool as AgentTool>::NAME, STILL_TOOL);
        // Local, sub-second, no spend: the animation lane's gate would be pure
        // friction here.
        assert!(!tool.requires_confirmation());
        assert_eq!(tool.produces(), vec!["fileId".to_string()]);
        let description = tool.description();
        assert!(description.contains("fileId"), "{description}");
        assert!(description.contains("Jolteon-Pipe"), "{description}");
        // The DSL cheat sheet must survive: a model with no `fileId` needs it.
        assert!(description.contains("studio_3point"), "{description}");
        assert!(description.contains("frame(hero"), "{description}");
        // The strict-FAIL repair rules are the point of the description: an
        // `ok:false` frame is only useful if the model knows what to change.
        for rule in ["clip>0", "hero_vis", "auto_ev", "blown", "NOISE_OK"] {
            assert!(description.contains(rule), "missing repair rule {rule}");
        }
        // Vocabulary an agent needs to light and frame a scene itself.
        for term in ["point_light", "shadow_catcher", "agx_punchy", "denoise", "ssilvb"] {
            assert!(description.contains(term), "missing DSL term {term}");
        }
    }

    #[test]
    fn envelope_is_flat_kind_tagged_and_carries_the_repair_signal() {
        let outcome = StillOutcome {
            file_id: "doc_p1".to_string(),
            file_name: "exeter_library.png".to_string(),
            source: "file:doc_g1".to_string(),
            width: 1280,
            height: 720,
            elapsed_ms: 412,
            ok: false,
            report: "FAIL [903.0ms cpu:pt 16spp] 1280x720 strict=FAIL".to_string(),
            issues: vec!["NOISE_OK: unconverged frame (noise_p95=0.176 > 0.100)".to_string()],
            script: "import(\"/tmp/exeter_library.glb\", as=\"hero\")".to_string(),
            sheets: Vec::new(),
            sheet_error: None,
            posed_at: None,
        };
        let body: Value = serde_json::from_str(&envelope(&outcome)).expect("valid json");
        assert_eq!(body["kind"], "media_3d");
        assert_eq!(body["lane"], "3d");
        assert_eq!(body["engine"], "Jolteon");
        assert_eq!(body["fileId"], "doc_p1");
        assert_eq!(body["source"], "file:doc_g1");
        assert_eq!(body["resolution"], "1280x720");
        assert_eq!(body["ok"], false);
        assert_eq!(body["issues"][0], "NOISE_OK: unconverged frame (noise_p95=0.176 > 0.100)");
        assert_eq!(body["sheets"].as_array().map(Vec::len), Some(0));
        assert!(body["sheetError"].is_null());
        assert!(body["posedAt"].is_null(), "no bake, no posedAt");
        assert!(body["note"].as_str().unwrap().contains("Library"));
        assert!(body["script"].as_str().unwrap().contains("import("));

        let mut clean = outcome.clone();
        clean.ok = true;
        clean.issues.clear();
        let body: Value = serde_json::from_str(&envelope(&clean)).expect("valid json");
        assert_eq!(body["ok"], true);
        assert_eq!(body["issues"].as_array().map(Vec::len), Some(0));
        assert!(body["note"].as_str().unwrap().contains("kawai-file://doc_p1"));
    }

    /// A stored model also lands its contact sheet, and the envelope carries
    /// it as a sibling artifact — that is the "verify the mesh from every
    /// side" path. A sheet failure is reported, never fatal.
    #[test]
    fn the_envelope_carries_the_contact_sheet_beside_the_still() {
        let outcome = StillOutcome {
            file_id: "doc_p1".to_string(),
            file_name: "exeter_library.png".to_string(),
            source: "file:doc_g1".to_string(),
            width: 1280,
            height: 720,
            elapsed_ms: 512,
            ok: true,
            report: "OK [512.0ms cpu:fast] 1280x720 strict=PASS".to_string(),
            issues: Vec::new(),
            script: "import(\"/tmp/exeter_library.glb\", as=\"hero\")".to_string(),
            sheets: vec![Sheet {
                kind: "4view".to_string(),
                file_id: "doc_p2".to_string(),
                file_name: "exeter_library-4view.png".to_string(),
            }],
            sheet_error: None,
            posed_at: Some(1.5),
        };
        let body: Value = serde_json::from_str(&envelope(&outcome)).expect("valid json");
        assert_eq!(body["sheets"][0]["kind"], "4view");
        assert_eq!(body["sheets"][0]["fileId"], "doc_p2");
        assert_eq!(body["sheets"][0]["fileName"], "exeter_library-4view.png");
        assert_eq!(body["posedAt"], 1.5, "a bake reports its sampled time");
        assert!(body["note"].as_str().unwrap().contains("kawai-file://doc_p2"));

        let mut broken = outcome.clone();
        broken.sheets.clear();
        broken.sheet_error = Some("contact sheet 4view: encode failed".to_string());
        let body: Value = serde_json::from_str(&envelope(&broken)).expect("valid json");
        assert_eq!(body["sheetError"], "contact sheet 4view: encode failed");
        assert_eq!(body["fileId"], "doc_p1", "the still survives a sheet failure");
    }

    /// The gate never fails open, and the catalog slice always builds (the
    /// seeder runs with no identity and must not lose the row).
    #[test]
    fn the_stills_slice_is_runtime_gated_but_always_catalogued() {
        assert_eq!(toolset("u").is_some(), jolteon::supported());
        let catalog = catalog_toolset();
        assert!(catalog.has_tool(STILL_TOOL));
    }
}
