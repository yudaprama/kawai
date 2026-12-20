//! The captions lane's agent tool — `media_caption`.
//!
//! Same seam as the local media lanes beside it: one call in, one flat
//! `kind`-tagged envelope out, the subtitle artifact landed in the office
//! Library. Differences worth stating:
//!
//! * **No confirmation gate.** Transcription runs in-process on the local
//!   CPU through LiteRT-LM Omni: no spend, no cloud call. The gate would be
//!   pure friction.
//! * **The model must be on disk first.** The tool refuses with the model's
//!   filename when the bundle is missing — the streaming op is the path that
//!   downloads it (915 MB), so a tool call never starts a surprise fetch.
//! * **Desktop-first.** [`crate::logic::media_caption::supported`] answers at
//!   runtime (never `#[cfg]` alone) because `release-android` inherits
//!   `release-desktop` and `linux-check` compiles the web module beside it.

use serde_json::{json, Value};
use kawai_tools::{terr, AgentTool, ToolError, ToolSet};

use crate::logic::media_caption::{self, CaptionRequest, CaptionsEnvelope};

/// The captions tool contributed to `builtin.generator`.
pub const CAPTION_TOOL: &str = "media_caption";

pub struct MediaCaptionTool {
    user_id: String,
}

impl AgentTool for MediaCaptionTool {
    const NAME: &'static str = CAPTION_TOOL;
    type Args = CaptionRequest;
    type Output = String;
    type Error = ToolError;

    fn description(&self) -> String {
        format!(
            "Transcribe speech in a Library audio/video file on this device — the local \
             LiteRT-LM Omni engine (qwen3-asr, Indonesian among its languages) captions it \
             in-process. No cloud call, no cost.\n\
             \n\
             Inputs:\n\
             • `fileId` — Library id of a stored audio ({audio}) or video ({video}) file. Its \
               sound track is decoded to 16 kHz mono and transcribed whole.\n\
             • `language` — optional BCP-47 hint, e.g. `id`; the default lets the model decide.\n\
             • `name` — output base name (default `<source>-captions`); stored as `.srt` \
               (and `.vtt` when `vtt` is true).\n\
             • `vtt` — also export a WebVTT copy (default false).\n\
             \n\
             Output is a flat envelope: `text` (the whole transcript), `segments` \
             (`{{start, end, text}}` in seconds), `durationSecs`, `srtFileId` (the stored \
             subtitle document), and `timingsEstimated` — the engine's sliding windows return \
             plain text, so segment times are allocated proportionally across the clip.\n\
             \n\
             Requires the model bundle `{model}` on disk (~/.kawai/models/) — the panel's \
             caption flow downloads it first; without it this tool refuses.",
            audio = media_caption::AUDIO_EXTS.join("/"),
            video = media_caption::VIDEO_EXTS.join("/"),
            model = media_caption::MODEL_FILENAME,
        )
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "fileId": { "type": "string", "description": "Library id of a stored audio or video file." },
                "language": { "type": "string", "description": "BCP-47 language hint, e.g. id. Default: the model decides." },
                "name": { "type": "string", "description": "Output base name; stored as .srt (and .vtt when vtt is true). Default <source>-captions." },
                "srt": { "type": "boolean", "description": "Export the SRT document. Default true." },
                "vtt": { "type": "boolean", "description": "Also export a WebVTT copy. Default false." }
            },
            "required": ["fileId"]
        })
    }

    fn produces(&self) -> Vec<String> {
        vec!["fileId".into()]
    }

    async fn call(&self, args: CaptionRequest) -> Result<String, ToolError> {
        let outcome = media_caption::caption(&self.user_id, args).await.map_err(terr)?;
        Ok(envelope(&outcome))
    }
}

/// The flat, `kind`-tagged envelope the view registries read.
fn envelope(outcome: &CaptionsEnvelope) -> String {
    let mut body = serde_json::to_value(outcome).unwrap_or_else(|_| json!({}));
    if let Some(map) = body.as_object_mut() {
        map.insert("kind".into(), json!("media_captions"));
        map.insert("engine".into(), json!("litert-omni"));
    }
    body.to_string()
}

/// The generator toolset's captions slice, or `None` where the lane cannot
/// run. Never advertise a tool that can only fail.
pub fn toolset(user_id: &str) -> Option<ToolSet> {
    if !media_caption::supported() {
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
    set.add_tool(MediaCaptionTool {
        user_id: user_id.to_string(),
    });
    set
}

pub fn is_tool(name: &str) -> bool {
    name == CAPTION_TOOL
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolset_follows_the_runtime_predicate() {
        assert_eq!(toolset("u").is_some(), media_caption::supported());
        assert!(catalog_toolset().has_tool(CAPTION_TOOL));
    }

    #[test]
    fn envelope_is_flat_and_kind_tagged() {
        let outcome = CaptionsEnvelope {
            text: "halo".into(),
            segments: Vec::new(),
            duration_secs: 1.0,
            language: Some("id".into()),
            srt_file_id: Some("f1".into()),
            vtt_file_id: None,
            timings_estimated: true,
            elapsed_ms: 5,
            note: None,
        };
        let parsed: Value = serde_json::from_str(&envelope(&outcome)).unwrap();
        assert_eq!(parsed["kind"], "media_captions");
        assert_eq!(parsed["engine"], "litert-omni");
        assert!(parsed.get("text").is_some());
        assert!(parsed.get("segments").is_some());
        assert!(parsed.get("srtFileId").is_some());
    }
}
