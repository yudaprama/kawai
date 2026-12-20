//! The title lane's agent tool — `media_title`.
//!
//! Same seam as the Generator lanes beside it: one call in, one flat
//! `kind`-tagged envelope out, the artifact landed in the office Library.
//! Differences worth stating:
//!
//! * **No confirmation gate and no model.** Shaping and rasterising are pure
//!   Rust on the local CPU: no spend, no cloud call, no network at all. The
//!   gate would be friction.
//! * **Every style field is optional.** The description teaches the flat
//!   camelCase style (fractions of frame height), the model fills in the
//!   house look for anything it leaves unset, and `content` is the only
//!   required field.
//! * **Desktop-first.** The engine is linked only where the `title` feature
//!   is, and [`crate::logic::media_title::supported`] answers at runtime
//!   (never `#[cfg]` alone) because a build can carry the feature and `web`
//!   at once.

use kawai_tools::{terr, AgentTool, ToolError, ToolSet};
use serde_json::{json, Value};

use crate::logic::media_title::{self, TitleOutcome, TitleOpRequest};

/// The title tool contributed to `builtin.generator`.
pub const TITLE_TOOL: &str = "media_title";

pub struct MediaTitleTool {
    user_id: String,
}

impl AgentTool for MediaTitleTool {
    const NAME: &'static str = TITLE_TOOL;
    type Args = TitleOpRequest;
    type Output = String;
    type Error = ToolError;

    fn description(&self) -> String {
        "Paint words into a picture, on this device with the local title engine (pure-Rust \
         shaping and rasterising; no model, no network, no cost) — the words come back as a \
         transparent PNG in the Library, ready to sit over footage or stand alone.\n\
         \n\
         Inputs:\n\
         • `content` — the words. Newlines break lines; wrapping is automatic where a line is \
           too long.\n\
         • `name` — output file name (default the first line, always stored as `.png`).\n\
         • `width`/`height` — the frame in pixels (default 1280×720).\n\
         \n\
         Style — every field optional, sizes are FRACTIONS OF FRAME HEIGHT so a title looks \
         the same at 720p and 4K:\n\
         • `fontFamily` — a font family's name; anything the machine or the bundled set lacks \
           falls back by script. Omit it for the house face.\n\
         • `fontSize` (default 0.1), `fontWeight` (100..=900, default 700), `italic`, \
           `underline`, `strikethrough`.\n\
         • `color` — `#rrggbb` or `#rrggbbaa` (default white).\n\
         • `align` — `left`, `center` (default) or `right`.\n\
         • `strokeWidth` + `strokeColor` — an outline around the letters.\n\
         • `shadow` (default on) — a soft drop shadow behind the words.\n\
         • `background` — a plate behind the block, `#rrggbb[aa]`; `backgroundRadius`, \
           `backgroundPaddingX`, `backgroundPaddingY` size its corners and air (fractions).\n\
         • `lineHeight` (default 1.2, multiples of the em), `letterSpacing` (fraction of the \
           em).\n\
         \n\
         Output is a flat envelope with `fileId` (the stored PNG), the canvas geometry \
         (`width`/`height`, `overscan` — how far ink grew past the frame, if it did), the \
         text block's own box (`blockWidth`/`blockHeight`) and `note`."
            .to_string()
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "content": {
                    "type": "string",
                    "description": "The words to paint. Newlines break lines."
                },
                "name": {
                    "type": "string",
                    "description": "Output file name; always stored as .png. Default the first line."
                },
                "width": {
                    "type": "number",
                    "description": "Frame width in pixels. Default 1280."
                },
                "height": {
                    "type": "number",
                    "description": "Frame height in pixels. Default 720."
                },
                "fontFamily": {
                    "type": "string",
                    "description": "Font family name. Default the bundled house face."
                },
                "fontSize": {
                    "type": "number",
                    "description": "Em size as a fraction of frame height. Default 0.1."
                },
                "fontWeight": {
                    "type": "number",
                    "description": "CSS-scale weight, 100..=900. Default 700."
                },
                "italic": { "type": "boolean" },
                "underline": { "type": "boolean" },
                "strikethrough": { "type": "boolean" },
                "color": {
                    "type": "string",
                    "description": "#rrggbb or #rrggbbaa. Default white."
                },
                "align": {
                    "type": "string",
                    "description": "left, center (default) or right."
                },
                "strokeWidth": {
                    "type": "number",
                    "description": "Outline thickness as a fraction of frame height; 0 for none."
                },
                "strokeColor": {
                    "type": "string",
                    "description": "Outline colour, #rrggbb[aa]."
                },
                "shadow": {
                    "type": "boolean",
                    "description": "Soft drop shadow behind the words. Default on."
                },
                "background": {
                    "type": "string",
                    "description": "Plate behind the block, #rrggbb[aa]; empty for none."
                },
                "backgroundRadius": {
                    "type": "number",
                    "description": "Plate corner radius as a fraction of frame height."
                },
                "backgroundPaddingX": {
                    "type": "number",
                    "description": "Plate side air as a fraction of frame height."
                },
                "backgroundPaddingY": {
                    "type": "number",
                    "description": "Plate vertical air as a fraction of frame height."
                },
                "lineHeight": {
                    "type": "number",
                    "description": "Baseline pitch in multiples of the em. Default 1.2."
                },
                "letterSpacing": {
                    "type": "number",
                    "description": "Tracking as a fraction of the em."
                }
            },
            "required": ["content"]
        })
    }

    fn produces(&self) -> Vec<String> {
        vec!["fileId".into()]
    }

    async fn call(&self, args: TitleOpRequest) -> Result<String, ToolError> {
        let outcome = media_title::title(&self.user_id, args).await.map_err(terr)?;
        Ok(envelope(&outcome))
    }
}

/// The flat, `kind`-tagged envelope the view registries read.
fn envelope(outcome: &TitleOutcome) -> String {
    let mut body = serde_json::to_value(outcome).unwrap_or_else(|_| json!({}));
    if let Some(map) = body.as_object_mut() {
        map.insert("kind".into(), json!("media_title"));
        map.insert("lane".into(), json!("text"));
        map.insert("engine".into(), json!("concat-text"));
    }
    body.to_string()
}

/// The generator toolset's title slice, or `None` where the lane cannot run.
/// Never advertise a tool that can only fail.
pub fn toolset(user_id: &str) -> Option<ToolSet> {
    if !media_title::supported() {
        return None;
    }
    Some(single_tool_toolset(user_id))
}

/// The catalog slice — stub identity, always built, exactly like the other
/// local lanes: the catalog is global curation, so only the runtime gate above
/// decides dispatch.
pub fn catalog_toolset() -> ToolSet {
    single_tool_toolset("catalog-check")
}

fn single_tool_toolset(user_id: &str) -> ToolSet {
    let mut set = ToolSet::default();
    set.add_tool(MediaTitleTool {
        user_id: user_id.to_string(),
    });
    set
}

pub fn is_tool(name: &str) -> bool {
    name == TITLE_TOOL
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome() -> TitleOutcome {
        TitleOutcome {
            file_id: "doc_t1".to_string(),
            file_name: "Judul Besar.png".to_string(),
            size_bytes: 24_576,
            width: 1280,
            height: 720,
            overscan: 1.0,
            block_width: 640,
            block_height: 96,
            elapsed_ms: 31,
            note: Some("Judul \u{201c}Judul Besar\u{201d} tersimpan di Library.".to_string()),
        }
    }

    #[test]
    fn title_tool_surface_is_flat_kind_tagged_and_ungated() {
        let tool = MediaTitleTool {
            user_id: "test-user".to_string(),
        };
        assert_eq!(<MediaTitleTool as AgentTool>::NAME, TITLE_TOOL);
        // Local CPU rasterising, no spend: a gate would be friction.
        assert!(!tool.requires_confirmation());
        assert_eq!(tool.produces(), vec!["fileId".to_string()]);
        let description = tool.description();
        assert!(description.contains("content"), "{description}");
        assert!(description.contains("FRACTIONS OF FRAME HEIGHT"), "{description}");
        assert!(description.contains("fontFamily"), "{description}");
        assert!(description.contains("overscan"), "{description}");
        let params = tool.parameters();
        assert!(params["properties"]["content"].is_object());
        assert!(params["properties"]["fontSize"].is_object());
        assert_eq!(params["required"][0], "content");
    }

    #[test]
    fn envelope_is_flat_kind_tagged_and_carries_the_outcome() {
        let body: Value = serde_json::from_str(&envelope(&outcome())).expect("valid json");
        assert_eq!(body["kind"], "media_title");
        assert_eq!(body["lane"], "text");
        assert_eq!(body["engine"], "concat-text");
        assert_eq!(body["fileId"], "doc_t1");
        assert_eq!(body["width"], 1280);
        assert_eq!(body["overscan"], 1.0);
        assert_eq!(body["blockWidth"], 640);
        // No wrapper: the envelope's fields are the outcome's own.
        assert!(body.get("outcome").is_none());
    }

    /// The gate never fails open, and the catalog slice always builds (the
    /// seeder runs with no identity and must not lose the row).
    #[test]
    fn the_title_slice_is_runtime_gated_but_always_catalogued() {
        assert_eq!(toolset("u").is_some(), media_title::supported());
        let catalog = catalog_toolset();
        assert!(catalog.has_tool(TITLE_TOOL));
        assert!(is_tool(TITLE_TOOL));
        assert!(!is_tool("media_cutout"));
    }
}
