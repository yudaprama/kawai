//! The solid-modeling lane's agent tool — `media_3d_model`.
//!
//! Same seam as the stills lane beside it: one call in, one flat `kind`-tagged
//! envelope out, the artifact landed in the office Library. Differences worth
//! stating:
//!
//! * **No confirmation gate.** The kernel is pure Rust and in-process: no
//!   spend, no device-minutes, no model file to load. A simple part is
//!   sub-second; the gate would be pure friction.
//! * **`fileId` is an input, not a script import.** A `.glb` the Generator just
//!   produced becomes the scene part `imported`, so a model can cut a socket
//!   into it without ever naming a path (`{script: "b = imported | cut(...)"}`).
//!   The engine's own `load()` is disabled in this lane (see `sculta.rs`).
//! * **The export is scene-wide.** Every non-`_` named part is exported in one
//!   file, so a multi-part assembly needs no flag. `_helper` parts stay local
//!   to the script by the language's own rule.
//!
//! The tool NAME stays vendor-free (`media_*`): Sculta is named in the
//! description and nowhere else.

use std::time::Duration;

use kawai_tools::{terr, AgentTool, ToolError, ToolSet};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::logic::sculta::{self, ModelOutcome, ModelRequest};

/// The solid-modeling tool contributed to `builtin.generator`.
pub const MODEL_TOOL: &str = "media_3d_model";

/// The tool's own work budget. The kernel is in-process and bounded (200k
/// faces/part, 4096 statements), so this is a backstop under the scheduler's
/// 60 s step timeout, stated so a caller does not have to guess.
pub const TOOL_BUDGET: Duration = Duration::from_secs(60);

/// Arguments mirror `sculta::ModelRequest` (camelCase on the wire).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelArgs {
    pub script: Option<String>,
    pub file_id: Option<String>,
    pub format: Option<String>,
    pub name: Option<String>,
    pub unit: Option<String>,
    pub lint_profile: Option<String>,
}

pub struct Model3dTool {
    user_id: String,
}

impl AgentTool for Model3dTool {
    const NAME: &'static str = MODEL_TOOL;
    type Args = ModelArgs;
    type Output = String;
    type Error = ToolError;

    fn description(&self) -> String {
        format!(
            "Build or convert a real 3D solid with the local Sculta kernel, on this device — \
             pure Rust, no cloud call, no cost. Output is a manufacturing-grade mesh \
             (watertight, manifold), exported as `.glb`, `.obj`, `.stl`, `.3mf` or `.step`.\n\
             \n\
             Inputs:\n\
             • `script` — a complete Sculta-Pipe program (grammar below).\n\
             • `fileId` — a stored `.glb`/`.obj`/`.stl` (e.g. the `.glb` that \
             media_model3d_fetch saved). It is parsed and injected as the scene part named \
             `imported`, so the script references it by name: `imported | cut(cyl(0.01, 0.2))`. \
             File access from inside the script is DISABLED — never write `load(\"...\")`, use \
             `fileId`.\n\
             • both — modify an imported model. `fileId` alone is a format conversion.\n\
             \n\
             Options: `format` (`glb` default, `obj`, `stl`, `3mf`, `step`), `name`, `unit` \
             (`m` default, `cm`, `mm`, `um`, `in`, `ft`), `lintProfile` (`general` default, \
             `mechanical` for mating/bearing fits, `print` for FDM/DfM rules).\n\
             \n\
             EVERY named part is exported in one file (a multi-part assembly needs no flag); a \
             name starting with `_` stays a local helper and is not exported. The result comes \
             back with `fileId`/`fileName`, per-part `parts` geometry facts (faces, volume, \
             bbox size, watertight, components, non-manifold edges), `issues` (hard defects), \
             `lints` (craftsmanship warnings) and the `script` that ran. `ok:false` STILL saves \
             the file — fix what `issues` names and call again with the corrected `script`; \
             never regenerate from scratch, edit the `script` you got back.\n\
             \n\
             Sculta-Pipe (Z-up, watertight, default m; scalars persist):\n\
             name = expr | op (multi-line |; `_tmp` local; del(\"name\"); def f(a=1)=expr; \
             [e for i in range(n)] (a mesh list pipes as its union; add/cut/union([..])); math \
             +-*/ sqrt sin cos tan atan2 abs pi)\n\
             Prims (at=(x,y,z)|[...], z0=Z, rot=(rx,ry,rz)): box(sx,sy,sz) cyl(r,h,segs=32,axis=z) \
             cone(r0,r1,h,segs=32) sphere(r,segs=32,rings=) torus(R,r,segs=32,rings=) pipe(ro,ri,h) \
             revolve([(r,z),...],segs=32) extrude2d([(x,y),...],z0,z1,holes=) \
             loft([(z,[(x,y),...]),...],t=0) sheet([[(x,y,z),...],...],t=0.02,closed=false) \
             gear(z,m=,h=,bore=) arc_tube(center=,rx=,rz=,start=-90,end=90,r=) \
             tube([(x,y,z),...],r=) thread(r0,r1,pitch,turns) text3d(\"T\",height=,depth=)\n\
             Ops (| or op(m,...); add/cut take at=): add(b,at=) cut(b,at=) intersect(b) \
             mirror(x|y|z) array(n,step) radial(n,r=,axis=z) shell(t,open_top=true) \
             subsurf(levels=1) bevel(edges,w,segs=1) [vertical|top_rim|bottom_rim|outer_rim|sharp|\
             seam|between(a,b)|all] extrude(faces,d) inset(faces,amt,depth=) [top|bottom|sides|all] \
             move(x,y,z) rot(rx,ry,rz) scale(sx,sy,sz) align(x|y|z,min|center|max,val) on(base) \
             align_z0(z) mat(name,color=(r,g,b),metallic=,roughness=) smooth(angle=35) flat() \
             group(\"parent/child\") units(\"mm\") clearance(a,b) section(part,z) features(part)\n\
             Also available (inspect topics: deform, curves, uv, remesh, scene): solidify(t) \
             deform(\"bend\"|\"twist\"|\"taper\",axis=,angle=,factor=) bezier([...]) nurbs([...]) \
             sweep(profile2d,path3d) unwrap(angle=45) decimate(ratio=) remesh(voxel_size=) \
             bisect(normal=,offset=)\n\
             \n\
             Built-in constants are metres: a 40 mm bracket is box(0.04, ...), or start the \
             script with units(\"mm\") and write box(40, ...).\n\
             \n\
             A model finishes well inside {} s; a plan step needs no custom timeout_ms.",
            TOOL_BUDGET.as_secs(),
        )
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "script": {
                    "type": "string",
                    "description": "A complete Sculta-Pipe program (see the tool description). Optional when `fileId` is set."
                },
                "fileId": {
                    "type": "string",
                    "description": "Id of a stored .glb/.obj/.stl to inject as the scene part `imported`. Optional; with no script this converts the format."
                },
                "format": {
                    "type": "string",
                    "enum": ["glb", "obj", "stl", "3mf", "step"],
                    "description": "Export format. Default glb (viewable in-app); step and 3mf are CAD/print interchange."
                },
                "name": {
                    "type": "string",
                    "description": "Output file name; the extension is always the chosen format. Default sculta-<timestamp>."
                },
                "unit": {
                    "type": "string",
                    "enum": ["m", "cm", "mm", "um", "in", "ft"],
                    "description": "Model unit declared on the export. Default is the engine's metre; a script's own units(\"...\") statement wins."
                },
                "lintProfile": {
                    "type": "string",
                    "enum": ["general", "mechanical", "print"],
                    "description": "Craftsmanship lint preset. general (default), mechanical (mating/bearing fits), print (FDM/DFM rules)."
                }
            }
        })
    }

    fn produces(&self) -> Vec<String> {
        vec!["fileId".into()]
    }

    async fn call(&self, args: ModelArgs) -> Result<String, ToolError> {
        let outcome = sculta::model(
            &self.user_id,
            ModelRequest {
                script: args.script,
                file_id: args.file_id,
                format: args.format,
                name: args.name,
                unit: args.unit,
                lint_profile: args.lint_profile,
            },
        )
        .await
        .map_err(terr)?;
        Ok(envelope(&outcome))
    }
}

/// The flat, `kind`-tagged envelope both view registries read
/// (`media_3d_model` in `tool-renderers/media-3d-model.tsx`).
fn envelope(outcome: &ModelOutcome) -> String {
    let note = if outcome.ok {
        format!(
            "Model tersimpan di Library — sisipkan ke dokumen dengan kawai-file://{}.",
            outcome.file_id
        )
    } else {
        format!(
            "File tetap tersimpan di Library, tapi geometrinya belum solid ({} masalah) — \
             perbaiki `issues` pada script di bawah, lalu panggil ulang.",
            outcome.issues.len()
        )
    };
    json!({
        "kind": "media_3d_model",
        "lane": "3d",
        "engine": "Sculta",
        "fileId": outcome.file_id,
        "fileName": outcome.file_name,
        "format": outcome.format,
        "unit": outcome.unit,
        "bytes": outcome.bytes,
        "imported": outcome.imported,
        "ok": outcome.ok,
        "parts": outcome.parts,
        "issues": outcome.issues,
        "lints": outcome.lints,
        "text": outcome.text,
        "elapsedMs": outcome.elapsed_ms,
        "script": outcome.script,
        "note": note,
    })
    .to_string()
}

/// The generator toolset's modeling slice, or `None` where the lane cannot
/// run. Never advertise a tool that can only fail.
pub fn toolset(user_id: &str) -> Option<ToolSet> {
    if !sculta::supported() {
        return None;
    }
    Some(single_tool_toolset(user_id))
}

/// The catalog slice — stub identity, always built, exactly like the Civitai,
/// ManimGX and stills slices: the catalog is global curation, so only the
/// runtime gate above decides dispatch.
pub fn catalog_toolset() -> ToolSet {
    single_tool_toolset("catalog-check")
}

fn single_tool_toolset(user_id: &str) -> ToolSet {
    let mut set = ToolSet::default();
    set.add_tool(Model3dTool {
        user_id: user_id.to_string(),
    });
    set
}

pub fn is_tool(name: &str) -> bool {
    name == MODEL_TOOL
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::sculta::PartSummary;

    fn outcome(ok: bool) -> ModelOutcome {
        ModelOutcome {
            file_id: "doc_m1".to_string(),
            file_name: "bracket.step".to_string(),
            format: "step".to_string(),
            unit: "mm".to_string(),
            bytes: 51_200,
            ok,
            parts: vec![PartSummary {
                name: "bracket".to_string(),
                faces: 6,
                tris: 12,
                verts: 8,
                volume: 1.2e-5,
                surface_area: 8.8e-3,
                watertight: ok,
                components: 1,
                non_manifold_edges: 0,
                boundary_edges: if ok { 0 } else { 4 },
                degenerate_faces: 0,
                size: [0.04, 0.02, 0.01],
            }],
            issues: if ok {
                Vec::new()
            } else {
                vec!["part 'bracket' is not watertight (4 boundary edge(s))".to_string()]
            },
            lints: vec!["WARN [wall-thin] bracket: wall 0.4mm under print minimum".to_string()],
            text: "bracket WT ok NM 0 g 0".to_string(),
            elapsed_ms: 18.0,
            script: "bracket = box(40, 20, 10)".to_string(),
            imported: None,
            note: None,
        }
    }

    #[test]
    fn model_tool_surface_is_flat_kind_tagged_and_ungated() {
        let tool = Model3dTool {
            user_id: "test-user".to_string(),
        };
        assert_eq!(<Model3dTool as AgentTool>::NAME, MODEL_TOOL);
        // In-process, no spend, no device-minutes: a gate would be friction.
        assert!(!tool.requires_confirmation());
        assert_eq!(tool.produces(), vec!["fileId".to_string()]);
        let description = tool.description();
        assert!(description.contains("fileId"), "{description}");
        assert!(description.contains("Sculta-Pipe"), "{description}");
        // The DSL cheat sheet must survive: a model with no `fileId` needs it.
        assert!(description.contains("extrude2d"), "{description}");
        assert!(description.contains("bevel(edges"), "{description}");
        assert!(description.contains("`imported`"), "{description}");
        assert!(description.contains("DISABLED"), "{description}");
        let params = tool.parameters();
        assert_eq!(
            params["properties"]["format"]["enum"].as_array().map(Vec::len),
            Some(5)
        );
    }

    #[test]
    fn envelope_is_flat_kind_tagged_and_carries_the_repair_signal() {
        let body: Value = serde_json::from_str(&envelope(&outcome(false))).expect("valid json");
        assert_eq!(body["kind"], "media_3d_model");
        assert_eq!(body["lane"], "3d");
        assert_eq!(body["engine"], "Sculta");
        assert_eq!(body["fileId"], "doc_m1");
        assert_eq!(body["format"], "step");
        assert_eq!(body["unit"], "mm");
        assert_eq!(body["ok"], false);
        assert_eq!(body["parts"][0]["name"], "bracket");
        assert_eq!(body["parts"][0]["watertight"], false);
        assert!(body["issues"][0].as_str().unwrap().contains("watertight"));
        assert!(body["lints"][0].as_str().unwrap().contains("wall-thin"));
        assert!(body["note"].as_str().unwrap().contains("Library"));

        let body: Value = serde_json::from_str(&envelope(&outcome(true))).expect("valid json");
        assert_eq!(body["ok"], true);
        assert_eq!(body["issues"].as_array().map(Vec::len), Some(0));
        assert!(body["note"].as_str().unwrap().contains("kawai-file://doc_m1"));
    }

    /// The gate never fails open, and the catalog slice always builds (the
    /// seeder runs with no identity and must not lose the row).
    #[test]
    fn the_modeling_slice_is_runtime_gated_but_always_catalogued() {
        assert_eq!(toolset("u").is_some(), sculta::supported());
        let catalog = catalog_toolset();
        assert!(catalog.has_tool(MODEL_TOOL));
    }
}
