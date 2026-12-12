//! The vector-drafting lane's agent tool — `media_vector_draw`.
//!
//! Same seam as the modelling and stills lanes beside it: one call in, one flat
//! `kind`-tagged envelope out, the artifact landed in the office Library.
//! Differences worth stating:
//!
//! * **No confirmation gate.** The engine is pure Rust and in-process: no
//!   spend, no device-minutes, no model file to load. A drawing is
//!   milliseconds; the gate would be pure friction.
//! * **`fileId` is the base document, not a script import.** A stored
//!   `.svg`/`.ai`/`.png` becomes the document the script edits, so the script
//!   never names a path. The engine's own `load("file.ai")` is unreachable from
//!   this lane (see `clipen.rs`).
//! * **`forma` is a bridge to the 3D lane.** It exports an `extrude2d(...)`
//!   profile script that `media_3d_model` consumes, which is how a sketch
//!   becomes a solid without the model hand-writing the extrusion.
//!
//! The tool NAME stays vendor-free (`media_*`): Clipen is named in the
//! description and nowhere else.

use std::time::Duration;

use kawai_tools::{terr, AgentTool, ToolError, ToolSet};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::logic::clipen::{self, DrawOutcome, DrawRequest};

/// The vector-drafting tool contributed to `builtin.generator`.
pub const DRAW_TOOL: &str = "media_vector_draw";

/// The tool's own work budget. The engine is in-process and bounded (the
/// script cap in `clipen.rs`), so this is a backstop under the scheduler's
/// 60 s step timeout, stated so a caller does not have to guess.
pub const TOOL_BUDGET: Duration = Duration::from_secs(60);

/// Arguments mirror `clipen::DrawRequest` (camelCase on the wire).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DrawArgs {
    pub script: Option<String>,
    pub file_id: Option<String>,
    pub format: Option<String>,
    pub name: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub strict: Option<bool>,
    pub depth_mm: Option<f64>,
}

pub struct VectorDrawTool {
    user_id: String,
}

impl AgentTool for VectorDrawTool {
    const NAME: &'static str = DRAW_TOOL;
    type Args = DrawArgs;
    type Output = String;
    type Error = ToolError;

    fn description(&self) -> String {
        format!(
            "Draw a precise 2D vector graphic with the local Clipen engine, on this device — pure \
             Rust, no cloud call, no cost. Output is exact NURBS/conic/Bézier geometry exported as \
             `.svg` (default), `.ai` (native Illustrator), `.pdf`, `.dxf` (CAD R2000), `.png` \
             (software-rasterized) or `.forma` (an extrusion profile for media_3d_model).\n\
             \n\
             Inputs:\n\
             • `script` — a complete Clipen-Pipe program (cheat sheet below).\n\
             • `fileId` — a stored `.svg`/`.ai`/`.png` used as the base document (a PNG is traced \
             to Beziers first). The script then edits it. `load(\"...\")` is DISABLED in this lane \n\
             (an agent script must not read the filesystem); use `fileId`.\n\
             • both — redraw an imported document. `fileId` alone is a format conversion.\n\
             \n\
             Options: `format`, `name`, `width`/`height` (raster size for `png`; the missing \
             dimension follows the artboard at a 2048-px long edge), `strict` (turn lint findings \
             into a hard error — off by default), `depthMm` (extrusion depth for `forma`, 1 mm \
             default).\n\
             \n\
             Clipen-Pipe (illustrator coords: Y DOWN, origin top-left; `coords(\"cad\")` + \
             `origin(\"center\")` for Y-up CAD):\n\
             setup: artboard(w=, h=, units=\"px|mm|pt|in\", bleed=, bg=) swatch(\"name\", \"#hex\") \
             (use \"$name\") units(\"mm\")\n\
             prims: line polyline curve_cp curve_through sketch conic rect(w,h,at=(x,y)) rect_center \
             squircle poly poly_edge star circle(r|d) circle_3pt arc arc_3pt arc_cont ellipse spiral \
             gear text(\"T\", size=, outlines=true) text_on_path dim_linear dim_radial\n\
             pathfinder: union diff minus_back intersect xor merge crop outline_edges \
             fillet(all|corner, r, shape=\"circular|g1|g2|g3|inverted\") chamfer blend offset inset \
             trim extend join separate rebuild smooth simplify\n\
             repeats/warps: array_grid(cols=,rows=,dx=,dy=) array_dir array_circular(radial_step=) \
             symmetry(x=|y=) warp(type=\"arc|bulge|wave|twist|inflate|...\", bend=) repeat_grid \
             transform_each(dx=,dy=,rot=,scale=)\n\
             appearance: fill(\"#hex\"|freeform((x,y,\"#hex\"),...)|linear(...)|radial(...)) add_fill \
             stroke(\"#hex\"|grad, width=, arrow_end=\"stealth|triangle|open|diamond|circle|bar\", \
             dash=[..]) add_stroke blend_mode mask clip hatch\n\
             Drawing: `name = expr | op(...)` per line; a trailing `;` is optional; \
             `query(...)`/`measure(...)` lines come back in the envelope's `text`.\n\
             \n\
             `forma` exports only CLOSED contours (the bridge extrudes them); a drawing with no \
             closed shape comes back `ok:false` with an `issues` line. `ok:false` still saves the \
             file — fix what `issues` names and call again with the corrected `script`, never \
             regenerate from scratch.\n\
             \n\
             A drawing finishes well inside {} s; a plan step needs no custom timeout_ms.",
            TOOL_BUDGET.as_secs(),
        )
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "script": {
                    "type": "string",
                    "description": "A complete Clipen-Pipe program (see the tool description). Optional when `fileId` is set."
                },
                "fileId": {
                    "type": "string",
                    "description": "Id of a stored .svg/.ai/.png to use as the base document. Optional; with no script this converts the format."
                },
                "format": {
                    "type": "string",
                    "enum": ["svg", "ai", "pdf", "dxf", "png", "forma"],
                    "description": "Export format. Default svg (viewable in-app); ai is native Illustrator, dxf is CAD, forma is an extrusion profile for media_3d_model."
                },
                "name": {
                    "type": "string",
                    "description": "Output file name; the extension is always the chosen format. Default clipen-<timestamp>."
                },
                "width": {
                    "type": "integer",
                    "description": "Raster width for the png export. Omitted = derived from the artboard aspect."
                },
                "height": {
                    "type": "integer",
                    "description": "Raster height for the png export. Omitted = derived from the artboard aspect."
                },
                "strict": {
                    "type": "boolean",
                    "description": "Fail on lint findings instead of exporting anyway. Default false."
                },
                "depthMm": {
                    "type": "number",
                    "description": "Extrusion depth in millimetres for the forma bridge. Default 1."
                }
            }
        })
    }

    fn produces(&self) -> Vec<String> {
        vec!["fileId".into()]
    }

    async fn call(&self, args: DrawArgs) -> Result<String, ToolError> {
        let outcome = clipen::draw(
            &self.user_id,
            DrawRequest {
                script: args.script,
                file_id: args.file_id,
                format: args.format,
                name: args.name,
                width: args.width,
                height: args.height,
                strict: args.strict,
                depth_mm: args.depth_mm,
            },
        )
        .await
        .map_err(terr)?;
        Ok(envelope(&outcome))
    }
}

/// The flat, `kind`-tagged envelope the view registries read.
fn envelope(outcome: &DrawOutcome) -> String {
    // The note is built ONCE in `clipen::run` (the RPC returns the same
    // outcome), so the tool never re-words it.
    let note = outcome.note.clone();
    json!({
        "kind": "media_vector",
        "lane": "2d",
        "engine": "Clipen",
        "fileId": outcome.file_id,
        "fileName": outcome.file_name,
        "format": outcome.format,
        "bytes": outcome.bytes,
        "imported": outcome.imported,
        "ok": outcome.ok,
        "shapes": outcome.shapes,
        "artboard": outcome.artboard,
        "raster": outcome.raster.map(|[w, h]| format!("{w}x{h}")),
        "text": outcome.text,
        "issues": outcome.issues,
        "elapsedMs": outcome.elapsed_ms,
        "script": outcome.script,
        "note": note,
    })
    .to_string()
}

/// The generator toolset's drafting slice, or `None` where the lane cannot run.
/// Never advertise a tool that can only fail.
pub fn toolset(user_id: &str) -> Option<ToolSet> {
    if !clipen::supported() {
        return None;
    }
    Some(single_tool_toolset(user_id))
}

/// The catalog slice — stub identity, always built, exactly like the Civitai,
/// ManimGX, stills and modelling slices: the catalog is global curation, so only
/// the runtime gate above decides dispatch.
pub fn catalog_toolset() -> ToolSet {
    single_tool_toolset("catalog-check")
}

fn single_tool_toolset(user_id: &str) -> ToolSet {
    let mut set = ToolSet::default();
    set.add_tool(VectorDrawTool {
        user_id: user_id.to_string(),
    });
    set
}

pub fn is_tool(name: &str) -> bool {
    name == DRAW_TOOL
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::clipen::ArtboardSummary;

    fn outcome(ok: bool, format: &str) -> DrawOutcome {
        DrawOutcome {
            file_id: "doc_v1".to_string(),
            file_name: format!("logo.{format}"),
            format: format.to_string(),
            bytes: 8_192,
            ok,
            shapes: 3,
            artboard: ArtboardSummary {
                width: 240.0,
                height: 160.0,
                units: "mm".to_string(),
            },
            raster: None,
            text: "SI 0.12 OPEN_FILL 0".to_string(),
            issues: if ok {
                Vec::new()
            } else {
                vec!["no closed contour to extrude".to_string()]
            },
            elapsed_ms: 7.0,
            script: "r = rect(140, 90)".to_string(),
            imported: None,
            note: Some(if !ok {
                "File tetap tersimpan di Library, tapi ada 1 masalah.".to_string()
            } else if format == "forma" {
                "Profil ekstrusi tersimpan — kirim ke media_3d_model (kawai-file://doc_v1)."
                    .to_string()
            } else {
                "Gambar tersimpan di Library — kawai-file://doc_v1.".to_string()
            }),
        }
    }

    #[test]
    fn draw_tool_surface_is_flat_kind_tagged_and_ungated() {
        let tool = VectorDrawTool {
            user_id: "test-user".to_string(),
        };
        assert_eq!(<VectorDrawTool as AgentTool>::NAME, DRAW_TOOL);
        // In-process, no spend, no device-minutes: a gate would be friction.
        assert!(!tool.requires_confirmation());
        assert_eq!(tool.produces(), vec!["fileId".to_string()]);
        let description = tool.description();
        assert!(description.contains("fileId"), "{description}");
        assert!(description.contains("Clipen-Pipe"), "{description}");
        // The DSL cheat sheet must survive: a model with no `fileId` needs it.
        assert!(description.contains("artboard("), "{description}");
        assert!(description.contains("fillet("), "{description}");
        assert!(description.contains("DISABLED"), "{description}");
        assert!(description.contains("extrude2d") || description.contains("forma"), "{description}");
        let params = tool.parameters();
        assert_eq!(
            params["properties"]["format"]["enum"].as_array().map(Vec::len),
            Some(6)
        );
    }

    #[test]
    fn envelope_is_flat_kind_tagged_and_carries_the_bridge_note() {
        let body: Value = serde_json::from_str(&envelope(&outcome(true, "forma"))).expect("valid json");
        assert_eq!(body["kind"], "media_vector");
        assert_eq!(body["lane"], "2d");
        assert_eq!(body["engine"], "Clipen");
        assert_eq!(body["fileId"], "doc_v1");
        assert_eq!(body["shapes"], 3);
        assert_eq!(body["artboard"]["units"], "mm");
        assert_eq!(body["ok"], true);
        assert!(body["note"].as_str().unwrap().contains("media_3d_model"));

        let body: Value = serde_json::from_str(&envelope(&outcome(false, "forma"))).expect("valid json");
        assert_eq!(body["ok"], false);
        assert!(body["issues"][0].as_str().unwrap().contains("closed"));

        let body: Value = serde_json::from_str(&envelope(&outcome(true, "svg"))).expect("valid json");
        assert!(body["note"].as_str().unwrap().contains("kawai-file://doc_v1"));
        assert!(body["raster"].is_null());
    }

    /// The gate never fails open, and the catalog slice always builds (the
    /// seeder runs with no identity and must not lose the row).
    #[test]
    fn the_drafting_slice_is_runtime_gated_but_always_catalogued() {
        assert_eq!(toolset("u").is_some(), clipen::supported());
        let catalog = catalog_toolset();
        assert!(catalog.has_tool(DRAW_TOOL));
    }
}
