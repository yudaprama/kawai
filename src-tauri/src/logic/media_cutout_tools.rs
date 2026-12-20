//! The still-image cutout lane's agent tool — `media_cutout`.
//!
//! Same seam as the local media lanes beside it: one call in, one flat
//! `kind`-tagged envelope out, the artifact landed in the office Library.
//! Differences worth stating:
//!
//! * **No confirmation gate.** Segmentation runs in-process on the local CPU:
//!   no spend, no device-minutes, no cloud call. The gate would be friction.
//! * **The subject is a person.** The pinned model is MediaPipe selfie
//!   segmentation — selfie/portrait framing. The description says so, so the
//!   model reaches for another lane for objects instead of guessing.
//! * **Desktop-first.** The MNN seam is linked only where the `vision-ai`
//!   feature is, and [`crate::logic::media_cutout::supported`] answers at
//!   runtime (never `#[cfg]` alone) because `release-android` inherits
//!   `release-desktop` and `linux-check` compiles the web module beside it.

use kawai_tools::{terr, AgentTool, ToolError, ToolSet};
use serde_json::{json, Value};

use crate::logic::media_cutout::{self, CutoutOutcome, CutoutRequest};

/// The cutout tool contributed to `builtin.generator`.
pub const CUTOUT_TOOL: &str = "media_cutout";

pub struct MediaCutoutTool {
    user_id: String,
}

impl AgentTool for MediaCutoutTool {
    const NAME: &'static str = CUTOUT_TOOL;
    type Args = CutoutRequest;
    type Output = String;
    type Error = ToolError;

    fn description(&self) -> String {
        "Remove the background from a still image on this device with the on-device MNN \
         segmentation model (in-process; no ONNX Runtime, no cloud call, no cost) — a Library \
         still becomes a transparent PNG whose subject is the most prominent PERSON.\n\
         \n\
         Inputs:\n\
         • `fileId` — Library id of a stored still (`png/jpg/jpeg/webp`). Other kinds are \
           refused.\n\
         • `name` — output file name (always stored as `.png`; default `<source>-cutout.png`).\n\
         \n\
         The model targets selfie/portrait framing: reach for it when the picture's subject \
         is a person, not for objects. The output's alpha is the model's foreground \
         probability times the source's own alpha, so soft edges (hair) survive and a source \
         that already had transparency keeps it. The segmentation model must be installed in \
         the model store (`selfie-segmentation.mnn`); a missing model is an error naming the \
         file, never a download.\n\
         \n\
         Output is a flat envelope with `fileId` (the stored transparent PNG), its size, \
         geometry (`width`/`height` match the source), `foregroundFrac` (the subject's share \
         at the half-alpha cut — near 0 or near 1 means the picture had no clear person), \
         `elapsedMs` and `note`."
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
                "name": {
                    "type": "string",
                    "description": "Output file name; always stored as .png. Default <source>-cutout.png."
                }
            },
            "required": ["fileId"]
        })
    }

    fn produces(&self) -> Vec<String> {
        vec!["fileId".into()]
    }

    async fn call(&self, args: CutoutRequest) -> Result<String, ToolError> {
        let outcome = media_cutout::cutout(&self.user_id, args).await.map_err(terr)?;
        Ok(envelope(&outcome))
    }
}

/// The flat, `kind`-tagged envelope the view registries read.
fn envelope(outcome: &CutoutOutcome) -> String {
    let mut body = serde_json::to_value(outcome).unwrap_or_else(|_| json!({}));
    if let Some(map) = body.as_object_mut() {
        map.insert("kind".into(), json!("media_cutout"));
        map.insert("lane".into(), json!("vision"));
        map.insert("engine".into(), json!("mnn"));
    }
    body.to_string()
}

/// The generator toolset's cutout slice, or `None` where the lane cannot run.
/// Never advertise a tool that can only fail.
pub fn toolset(user_id: &str) -> Option<ToolSet> {
    if !media_cutout::supported() {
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
    set.add_tool(MediaCutoutTool {
        user_id: user_id.to_string(),
    });
    set
}

pub fn is_tool(name: &str) -> bool {
    name == CUTOUT_TOOL
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome() -> CutoutOutcome {
        CutoutOutcome {
            file_id: "doc_c1".to_string(),
            file_name: "potret-cutout.png".to_string(),
            size_bytes: 24_576,
            width: 500,
            height: 656,
            foreground_frac: 0.594,
            elapsed_ms: 41,
            note: Some("Latar dihapus (500×656, 59% subjek) tersimpan di Library.".to_string()),
        }
    }

    #[test]
    fn cutout_tool_surface_is_flat_kind_tagged_and_ungated() {
        let tool = MediaCutoutTool {
            user_id: "test-user".to_string(),
        };
        assert_eq!(<MediaCutoutTool as AgentTool>::NAME, CUTOUT_TOOL);
        // Local CPU inference, no spend: a gate would be friction.
        assert!(!tool.requires_confirmation());
        assert_eq!(tool.produces(), vec!["fileId".to_string()]);
        let description = tool.description();
        assert!(description.contains("fileId"), "{description}");
        assert!(description.contains("png/jpg/jpeg/webp"), "{description}");
        assert!(description.contains("PERSON"), "{description}");
        assert!(description.contains("selfie-segmentation.mnn"), "{description}");
        assert!(description.contains("foregroundFrac"), "{description}");
        let params = tool.parameters();
        assert!(params["properties"]["fileId"].is_object());
        assert!(params["properties"]["name"].is_object());
        assert_eq!(params["required"][0], "fileId");
    }

    #[test]
    fn envelope_is_flat_kind_tagged_and_carries_the_outcome() {
        let body: Value = serde_json::from_str(&envelope(&outcome())).expect("valid json");
        assert_eq!(body["kind"], "media_cutout");
        assert_eq!(body["lane"], "vision");
        assert_eq!(body["engine"], "mnn");
        assert_eq!(body["fileId"], "doc_c1");
        assert_eq!(body["fileName"], "potret-cutout.png");
        assert_eq!(body["width"], 500);
        assert_eq!(body["height"], 656);
        assert_eq!(body["foregroundFrac"], 0.594);
        // No wrapper: the envelope's fields are the outcome's own.
        assert!(body.get("outcome").is_none());
    }

    /// The gate never fails open, and the catalog slice always builds (the
    /// seeder runs with no identity and must not lose the row).
    #[test]
    fn the_cutout_slice_is_runtime_gated_but_always_catalogued() {
        assert_eq!(toolset("u").is_some(), media_cutout::supported());
        let catalog = catalog_toolset();
        assert!(catalog.has_tool(CUTOUT_TOOL));
        assert!(is_tool(CUTOUT_TOOL));
        assert!(!is_tool("media_edit"));
    }
}
