//! The voice-isolation lane's agent tool — `media_isolate`.
//!
//! Same seam as the local media lanes beside it: one call in, one flat
//! `kind`-tagged envelope out, both stems landed in the office Library.
//! Differences worth stating:
//!
//! * **No confirmation gate.** Separation runs in-process on the local CPU:
//!   no spend, no device-minutes, no cloud call. The gate would be friction.
//! * **Two artifacts out.** `produces()` names both stems — the tool's
//!   envelope carries `vocalsFileId` and `accompanimentFileId`.
//! * **Desktop-first, double-gated.** The MNN seam rides `vision-ai` and the
//!   audio decode rides the media-edit FFmpeg seam, so the lane needs BOTH
//!   features and [`crate::logic::media_isolate::supported`] answers at
//!   runtime (never `#[cfg]` alone) because `release-android` inherits
//!   `release-desktop` and `linux-check` compiles the web module beside it.

use kawai_tools::{terr, AgentTool, ToolError, ToolSet};
use serde_json::{json, Value};

use crate::logic::media_isolate::{self, IsolateOutcome, IsolateRequest};

/// The isolation tool contributed to `builtin.generator`.
pub const ISOLATE_TOOL: &str = "media_isolate";

pub struct MediaIsolateTool {
    user_id: String,
}

impl AgentTool for MediaIsolateTool {
    const NAME: &'static str = ISOLATE_TOOL;
    type Args = IsolateRequest;
    type Output = String;
    type Error = ToolError;

    fn description(&self) -> String {
        "Split the voice apart from the music in a Library audio clip, on this device with the \
         local Spleeter engine (in-process MNN; no ONNX Runtime, no cloud call, no cost) — two \
         WAVs, the singing and everything else, that add back up to the song.\n\
         \n\
         Inputs:\n\
         • `fileId` — Library id of a stored audio clip (or a video with sound).\n\
         • `name` — the stems' base name: the vocals land as `<name>-vocals.wav`, the rest as \
           `<name>-accompaniment.wav` (default the source stem).\n\
         \n\
         The network hears up to 11 kHz of a 44.1 kHz mix; everything above it stays with the \
         accompaniment rather than being lost from both stems, and the two outputs sum back to \
         the input sample for sample. Clips longer than 10 minutes are refused — trim first.\n\
         \n\
         Output is a flat envelope with `vocalsFileId` and `accompanimentFileId` (the stored \
         WAVs), `durationSecs`, `sampleRate`, the `blocks` of model work and `note`. Both \
         models must be installed in the model store (`spleeter-2stems-vocals.mnn` + \
         `spleeter-2stems-accompaniment.mnn`); a missing model is an error naming the files, \
         never a download."
            .to_string()
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "fileId": {
                    "type": "string",
                    "description": "Library id of a stored audio clip (or a video with sound)."
                },
                "name": {
                    "type": "string",
                    "description": "The stems' base name: <name>-vocals.wav and <name>-accompaniment.wav. Default the source stem."
                }
            },
            "required": ["fileId"]
        })
    }

    fn produces(&self) -> Vec<String> {
        vec!["vocalsFileId".into(), "accompanimentFileId".into()]
    }

    async fn call(&self, args: IsolateRequest) -> Result<String, ToolError> {
        let outcome = media_isolate::isolate(&self.user_id, args).await.map_err(terr)?;
        Ok(envelope(&outcome))
    }
}

/// The flat, `kind`-tagged envelope the view registries read.
fn envelope(outcome: &IsolateOutcome) -> String {
    let mut body = serde_json::to_value(outcome).unwrap_or_else(|_| json!({}));
    if let Some(map) = body.as_object_mut() {
        map.insert("kind".into(), json!("media_isolate"));
        map.insert("lane".into(), json!("vision"));
        map.insert("engine".into(), json!("mnn"));
    }
    body.to_string()
}

/// The generator toolset's isolation slice, or `None` where the lane cannot
/// run. Never advertise a tool that can only fail.
pub fn toolset(user_id: &str) -> Option<ToolSet> {
    if !media_isolate::supported() {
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
    set.add_tool(MediaIsolateTool {
        user_id: user_id.to_string(),
    });
    set
}

pub fn is_tool(name: &str) -> bool {
    name == ISOLATE_TOOL
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome() -> IsolateOutcome {
        IsolateOutcome {
            vocals_file_id: "doc_i1".to_string(),
            vocals_file_name: "lagu-vocals.wav".to_string(),
            accompaniment_file_id: "doc_i2".to_string(),
            accompaniment_file_name: "lagu-accompaniment.wav".to_string(),
            duration_secs: 184.2,
            sample_rate: 44_100,
            blocks: 17,
            elapsed_ms: 4_120,
            note: Some("Vokal dan akompanimen terpisah (184.2 detik).".to_string()),
        }
    }

    #[test]
    fn isolate_tool_surface_is_flat_kind_tagged_and_ungated() {
        let tool = MediaIsolateTool {
            user_id: "test-user".to_string(),
        };
        assert_eq!(<MediaIsolateTool as AgentTool>::NAME, ISOLATE_TOOL);
        // Local CPU inference, no spend: a gate would be friction.
        assert!(!tool.requires_confirmation());
        assert_eq!(
            tool.produces(),
            vec!["vocalsFileId".to_string(), "accompanimentFileId".to_string()]
        );
        let description = tool.description();
        assert!(description.contains("fileId"), "{description}");
        assert!(description.contains("vocalsFileId"), "{description}");
        assert!(description.contains("accompanimentFileId"), "{description}");
        assert!(description.contains("10 minutes"), "{description}");
        assert!(description.contains("spleeter-2stems-vocals.mnn"), "{description}");
        let params = tool.parameters();
        assert!(params["properties"]["fileId"].is_object());
        assert!(params["properties"]["name"].is_object());
        assert_eq!(params["required"][0], "fileId");
    }

    #[test]
    fn envelope_is_flat_kind_tagged_and_carries_the_outcome() {
        let body: Value = serde_json::from_str(&envelope(&outcome())).expect("valid json");
        assert_eq!(body["kind"], "media_isolate");
        assert_eq!(body["lane"], "vision");
        assert_eq!(body["engine"], "mnn");
        assert_eq!(body["vocalsFileId"], "doc_i1");
        assert_eq!(body["accompanimentFileId"], "doc_i2");
        assert_eq!(body["durationSecs"], 184.2);
        assert_eq!(body["sampleRate"], 44_100);
        assert_eq!(body["blocks"], 17);
        // No wrapper: the envelope's fields are the outcome's own.
        assert!(body.get("outcome").is_none());
    }

    /// The gate never fails open, and the catalog slice always builds (the
    /// seeder runs with no identity and must not lose the row).
    #[test]
    fn the_isolation_slice_is_runtime_gated_but_always_catalogued() {
        assert_eq!(toolset("u").is_some(), media_isolate::supported());
        let catalog = catalog_toolset();
        assert!(catalog.has_tool(ISOLATE_TOOL));
        assert!(is_tool(ISOLATE_TOOL));
        assert!(!is_tool("media_enhance"));
    }
}
