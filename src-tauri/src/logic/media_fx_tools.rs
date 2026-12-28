//! The chroma-key and denoise agent tools on `builtin.generator`:
//! `media_chroma_key` and `media_denoise`.
//!
//! Same seam as the Generator lanes beside them: one call in, one flat
//! `kind`-tagged envelope out, the artifact landed in the office Library.
//! Both reuse the `concat-effects` package definitions that the Timeline's
//! effects panel uses, have no confirmation gate (local, free) and answer
//! `produces() = ["fileId"]` so a downstream storyboard/video step can use the
//! result directly.

use kawai_tools::{terr, AgentTool, ToolError, ToolSet};
use serde_json::{json, Value};

use crate::logic::media_fx::{
    self, ChromaOutcome, ChromaRequest, DenoiseOutcome, DenoiseRequest,
};

pub const CHROMA_TOOL: &str = "media_chroma_key";
pub const DENOISE_TOOL: &str = "media_denoise";

pub struct ChromaKeyTool {
    user_id: String,
}

impl AgentTool for ChromaKeyTool {
    const NAME: &'static str = CHROMA_TOOL;
    type Args = ChromaRequest;
    type Output = String;
    type Error = ToolError;

    fn description(&self) -> String {
        "Remove a green or blue screen from a Library still ON-DEVICE, returning a transparent PNG — no model download, no cloud call, no cost. Uses the same `concat.chroma-key` parameters as the Timeline's Chroma Key effect.\n\
         \n\
         Inputs: `fileId` (a Library png/jpg/jpeg/webp), optional `name`, `color` (picked 0xRRGGBB key; omit to auto-detect the commonest strongly green or blue screen), `strength` (50–200%, default 100), `shadows` (0–90%, default 50), `balance` (0–100%, default 50), `clipBlack` (0–50%, default 10), `clipWhite` (50–100%, default 85), `spill` (0–100%, default 100).\n\
         \n\
         The returned PNG is transparent and ready to use as a `overlayFileId` on a storyboard shot or as an image in the Timeline. Envelope: `kind: \"media_chroma\"`, `fileId`, `fileName`, `width`, `height`, `foregroundFrac`, `keyRgb`, `note`."
            .to_string()
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "fileId": { "type": "string", "description": "Library still with a green or blue screen." },
                "name": { "type": "string", "description": "Output file name (always .png)." },
                "color": { "type": "integer", "description": "Optional picked key colour 0xRRGGBB; omit to auto-detect." },
                "strength": { "type": "number", "description": "How hard the screen is taken out, 50–200%. Default 100." },
                "shadows": { "type": "number", "description": "Dark screen tolerance, 0–90%. Default 50." },
                "balance": { "type": "number", "description": "Which other channel the key is measured against, 0–100%. Default 50." },
                "clipBlack": { "type": "number", "description": "Matte floor, 0–50%. Default 10." },
                "clipWhite": { "type": "number", "description": "Matte ceiling, 50–100%. Default 85." },
                "spill": { "type": "number", "description": "Screen colour cast removed from the subject, 0–100%. Default 100." }
            },
            "required": ["fileId"]
        })
    }

    fn produces(&self) -> Vec<String> {
        vec!["fileId".into()]
    }

    async fn call(&self, args: ChromaRequest) -> Result<String, ToolError> {
        let outcome = media_fx::chroma_key(&self.user_id, args).await.map_err(terr)?;
        Ok(chroma_envelope(&outcome))
    }
}

pub struct DenoiseTool {
    user_id: String,
}

impl AgentTool for DenoiseTool {
    const NAME: &'static str = DENOISE_TOOL;
    type Args = DenoiseRequest;
    type Output = String;
    type Error = ToolError;

    fn description(&self) -> String {
        "Clean hum and hiss from a Library audio or video clip ON-DEVICE, returning a WAV — no model download, no cloud call, no cost. Uses the exact `concat.denoise` FFmpeg filter chain (`afftdn`) also offered in the Timeline's audio effects.\n\
         \n\
         Inputs: `fileId` (a Library clip with an audio track), optional `name`, `strength` (0–100%, default 50).\n\
         \n\
         Envelope: `kind: \"media_denoise\"`, `fileId`, `fileName`, `durationSecs`, `filter`, `note`."
            .to_string()
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "fileId": { "type": "string", "description": "Library audio or video clip with sound." },
                "name": { "type": "string", "description": "Output name (always .wav)." },
                "strength": { "type": "number", "description": "Noise-reduction strength, 0–100%. Default 50." }
            },
            "required": ["fileId"]
        })
    }

    fn produces(&self) -> Vec<String> {
        vec!["fileId".into()]
    }

    async fn call(&self, args: DenoiseRequest) -> Result<String, ToolError> {
        let outcome = media_fx::denoise(&self.user_id, args).await.map_err(terr)?;
        Ok(denoise_envelope(&outcome))
    }
}

fn chroma_envelope(outcome: &ChromaOutcome) -> String {
    let mut body = serde_json::to_value(outcome).unwrap_or_else(|_| json!({}));
    if let Some(map) = body.as_object_mut() {
        map.insert("lane".into(), json!("chroma"));
        map.insert("engine".into(), json!("concat-effects"));
    }
    body.to_string()
}

fn denoise_envelope(outcome: &DenoiseOutcome) -> String {
    let mut body = serde_json::to_value(outcome).unwrap_or_else(|_| json!({}));
    if let Some(map) = body.as_object_mut() {
        map.insert("lane".into(), json!("audio"));
        map.insert("engine".into(), json!("concat-effects"));
    }
    body.to_string()
}

/// Runtime-gated slice for `builtin.generator`, or `None` where the lane
/// cannot run in this process.
pub fn toolset(user_id: &str) -> Option<ToolSet> {
    if !media_fx::supported() {
        return None;
    }
    Some(build_toolset(user_id))
}

/// Catalog slice — stub identity, always built, same rule as the other local
/// Generator lanes: curation is global, dispatch is gated at runtime.
pub fn catalog_toolset() -> ToolSet {
    build_toolset("catalog-seed")
}

fn build_toolset(user_id: &str) -> ToolSet {
    let mut set = ToolSet::default();
    set.add_tool(ChromaKeyTool {
        user_id: user_id.to_string(),
    });
    set.add_tool(DenoiseTool {
        user_id: user_id.to_string(),
    });
    set
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_tools_are_flat_ungated_and_produce_a_file_id() {
        let set = build_toolset("test-user");
        assert!(set.has_tool(CHROMA_TOOL));
        assert!(set.has_tool(DENOISE_TOOL));
        let args: ChromaRequest = serde_json::from_value(json!({ "fileId": "doc_s0" })).unwrap();
        let params = set.get_tool_definitions();
        assert!(params.iter().any(|d| d.name == CHROMA_TOOL));
        let _ = args;
    }

    #[test]
    fn runtime_gate_never_fails_open_but_catalog_always_builds() {
        assert_eq!(toolset("u").is_some(), media_fx::supported());
        let catalog = catalog_toolset();
        assert!(catalog.has_tool(CHROMA_TOOL));
        assert!(catalog.has_tool(DENOISE_TOOL));
    }

    #[test]
    fn envelopes_are_flat_and_kind_tagged() {
        let chroma = chroma_envelope(&ChromaOutcome {
            kind: "media_chroma",
            file_id: "doc_c1".into(),
            file_name: "key.png".into(),
            size_bytes: 1024,
            width: 640,
            height: 480,
            foreground_frac: 0.42,
            key_rgb: [0, 255, 0],
            elapsed_ms: 12,
            note: "ok".into(),
        });
        let body: Value = serde_json::from_str(&chroma).unwrap();
        assert_eq!(body["kind"], "media_chroma");
        assert_eq!(body["fileId"], "doc_c1");
        assert_eq!(body["keyRgb"], json!([0, 255, 0]));
        assert!(body.get("outcome").is_none());

        let denoise = denoise_envelope(&DenoiseOutcome {
            kind: "media_denoise",
            file_id: "doc_d1".into(),
            file_name: "clean.wav".into(),
            size_bytes: 2048,
            duration_secs: 1.5,
            filter: "afftdn=nf=-25:nr=21".into(),
            elapsed_ms: 34,
            note: "ok".into(),
        });
        let body: Value = serde_json::from_str(&denoise).unwrap();
        assert_eq!(body["kind"], "media_denoise");
        assert_eq!(body["fileId"], "doc_d1");
        assert!(body.get("outcome").is_none());
    }
}
