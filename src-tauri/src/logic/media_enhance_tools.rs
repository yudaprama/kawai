//! The still-image enhance lane's agent tool — `media_enhance`.
//!
//! Same seam as the local media lanes beside it: one call in, one flat
//! `kind`-tagged envelope out, the artifact landed in the office Library.
//! Differences worth stating:
//!
//! * **No confirmation gate.** Restoration runs in-process on the local CPU:
//!   no spend, no device-minutes, no cloud call. The gate would be friction.
//! * **Enlarge is bounded at 2K.** The description says so, so the model asks
//!   for Auto on big pictures instead of guessing past the limit.
//! * **Desktop-first.** The MNN seam is linked only where the `vision-ai`
//!   feature is, and [`crate::logic::media_enhance::supported`] answers at
//!   runtime (never `#[cfg]` alone) because `release-android` inherits
//!   `release-desktop` and `linux-check` compiles the web module beside it.

use kawai_tools::{terr, AgentTool, ToolError, ToolSet};
use serde_json::{json, Value};

use crate::logic::media_enhance::{self, EnhanceOutcome, EnhanceRequest};

/// The enhance tool contributed to `builtin.generator`.
pub const ENHANCE_TOOL: &str = "media_enhance";

pub struct MediaEnhanceTool {
    user_id: String,
}

impl AgentTool for MediaEnhanceTool {
    const NAME: &'static str = ENHANCE_TOOL;
    type Args = EnhanceRequest;
    type Output = String;
    type Error = ToolError;

    fn description(&self) -> String {
        "Restore and enlarge a still image on this device with the local Real-ESRGAN engine \
         (in-process MNN; no ONNX Runtime, no cloud call, no cost) — noise, blocking and \
         softness gone, the picture up to four times the size.\n\
         \n\
         Inputs:\n\
         • `fileId` — Library id of a stored still (`png/jpg/jpeg/webp`). Other kinds are \
           refused.\n\
         • `scale` — how much larger to make it, in hundredths: `2` = twice, `4` = the model's \
           own maximum. `0` or omitted is Auto: twice, or as much as the 2K ceiling \
           (`2560x1440`) leaves — nothing ever comes out past 2K, and a picture already past \
           it is restored at its own size.\n\
         • `strength` — how much of the restoration survives, `0..=1` (default `0.8`): lower \
           keeps more of the original's grain, higher goes cleaner (skin can turn to wax \
           past `0.9`).\n\
         • `name` — output file name (always stored as `.png`; default `<source>-enhanced.png`).\n\
         \n\
         The frame is restored tile by tile (256-px tiles with a 16-px margin, so the seams \
         do not show) and delivered at the exact asked size. Output is a flat envelope with \
         `fileId` (the stored PNG), its size and geometry (source and output), the `scale` \
         and `strength` actually applied, the `tiles` count (each is one model run — big \
         pictures take a while) and `note`. The model must be installed in the model store \
         (`realesr-general-x4v3.mnn`); a missing model is an error naming the file, never a \
         download."
            .to_string()
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "fileId": {
                    "type": "string",
                    "description": "Library id of a stored still image (png/jpg/jpeg/webp)."
                },
                "scale": {
                    "type": "number",
                    "description": "Enlargement asked, in hundredths (2 = twice, 4 = maximum). 0 or absent = Auto: twice, or as much as the 2560x1440 ceiling leaves."
                },
                "strength": {
                    "type": "number",
                    "description": "How much of the restoration survives, 0..1. Default 0.8."
                },
                "name": {
                    "type": "string",
                    "description": "Output file name; always stored as .png. Default <source>-enhanced.png."
                }
            },
            "required": ["fileId"]
        })
    }

    fn produces(&self) -> Vec<String> {
        vec!["fileId".into()]
    }

    async fn call(&self, args: EnhanceRequest) -> Result<String, ToolError> {
        let outcome = media_enhance::enhance(&self.user_id, args).await.map_err(terr)?;
        Ok(envelope(&outcome))
    }
}

/// The flat, `kind`-tagged envelope the view registries read.
fn envelope(outcome: &EnhanceOutcome) -> String {
    let mut body = serde_json::to_value(outcome).unwrap_or_else(|_| json!({}));
    if let Some(map) = body.as_object_mut() {
        map.insert("kind".into(), json!("media_enhance"));
        map.insert("lane".into(), json!("vision"));
        map.insert("engine".into(), json!("mnn"));
    }
    body.to_string()
}

/// The generator toolset's enhance slice, or `None` where the lane cannot run.
/// Never advertise a tool that can only fail.
pub fn toolset(user_id: &str) -> Option<ToolSet> {
    if !media_enhance::supported() {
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
    set.add_tool(MediaEnhanceTool {
        user_id: user_id.to_string(),
    });
    set
}

pub fn is_tool(name: &str) -> bool {
    name == ENHANCE_TOOL
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome() -> EnhanceOutcome {
        EnhanceOutcome {
            file_id: "doc_e1".to_string(),
            file_name: "potret-enhanced.png".to_string(),
            size_bytes: 24_576,
            width: 1000,
            height: 1312,
            source_width: 500,
            source_height: 656,
            scale: 2.0,
            strength: 0.8,
            tiles: 6,
            elapsed_ms: 2_512,
            note: Some("Dipulihkan 500×656 → 1000×1312.".to_string()),
        }
    }

    #[test]
    fn enhance_tool_surface_is_flat_kind_tagged_and_ungated() {
        let tool = MediaEnhanceTool {
            user_id: "test-user".to_string(),
        };
        assert_eq!(<MediaEnhanceTool as AgentTool>::NAME, ENHANCE_TOOL);
        // Local CPU inference, no spend: a gate would be friction.
        assert!(!tool.requires_confirmation());
        assert_eq!(tool.produces(), vec!["fileId".to_string()]);
        let description = tool.description();
        assert!(description.contains("fileId"), "{description}");
        assert!(description.contains("png/jpg/jpeg/webp"), "{description}");
        assert!(description.contains("2560x1440"), "{description}");
        assert!(description.contains("realesr-general-x4v3.mnn"), "{description}");
        let params = tool.parameters();
        assert!(params["properties"]["fileId"].is_object());
        assert!(params["properties"]["scale"].is_object());
        assert!(params["properties"]["strength"].is_object());
        assert!(params["properties"]["name"].is_object());
        assert_eq!(params["required"][0], "fileId");
    }

    #[test]
    fn envelope_is_flat_kind_tagged_and_carries_the_outcome() {
        let body: Value = serde_json::from_str(&envelope(&outcome())).expect("valid json");
        assert_eq!(body["kind"], "media_enhance");
        assert_eq!(body["lane"], "vision");
        assert_eq!(body["engine"], "mnn");
        assert_eq!(body["fileId"], "doc_e1");
        assert_eq!(body["width"], 1000);
        assert_eq!(body["sourceWidth"], 500);
        assert_eq!(body["scale"], 2.0);
        assert_eq!(body["strength"], 0.8);
        assert_eq!(body["tiles"], 6);
        // No wrapper: the envelope's fields are the outcome's own.
        assert!(body.get("outcome").is_none());
    }

    /// The gate never fails open, and the catalog slice always builds (the
    /// seeder runs with no identity and must not lose the row).
    #[test]
    fn the_enhance_slice_is_runtime_gated_but_always_catalogued() {
        assert_eq!(toolset("u").is_some(), media_enhance::supported());
        let catalog = catalog_toolset();
        assert!(catalog.has_tool(ENHANCE_TOOL));
        assert!(is_tool(ENHANCE_TOOL));
        assert!(!is_tool("media_cutout"));
    }
}
