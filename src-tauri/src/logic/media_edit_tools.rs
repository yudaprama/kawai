//! The video-editing lane's agent tool — `media_edit`.
//!
//! Same seam as the local media lanes beside it: one call in, one flat
//! `kind`-tagged envelope out, the artifact landed in the office Library.
//! Differences worth stating:
//!
//! * **No confirmation gate.** Rendering runs in-process on the local CPU: no
//!   spend, no device-minutes, no cloud call. The gate would be pure friction.
//! * **Durations come from the files.** A still must state `seconds`; a video's
//!   trim range is clamped into its probed duration, so a wrong number is a
//!   message naming the clip, not a truncated render.
//! * **Desktop-first.** The FFmpeg seam is linked only where the `media-edit`
//!   feature is, and [`crate::logic::media_edit::supported`] answers at runtime
//!   (never `#[cfg]` alone) because `release-android` inherits
//!   `release-desktop` and `linux-check` compiles the web module beside it.

use kawai_tools::{terr, AgentTool, ToolError, ToolSet};
use serde_json::{json, Value};

use crate::logic::media_edit::{self, EditOutcome, EditRequest};

/// The video-editing tool contributed to `builtin.generator`.
pub const EDIT_TOOL: &str = "media_edit";

pub struct MediaEditTool {
    user_id: String,
}

impl AgentTool for MediaEditTool {
    const NAME: &'static str = EDIT_TOOL;
    type Args = EditRequest;
    type Output = String;
    type Error = ToolError;

    fn description(&self) -> String {
        "Edit video on this device with the local FFmpeg engine (in-process) — trim, join and \
         re-encode Library clips into ONE H.264 MP4, with optional audio overlays (speed, \
         pitch, gain, fades; several mixed per clip). No cloud call, no cost.\n\
         \n\
         Inputs:\n\
         • `clips` — an ordered list, each from the Library:\n\
           – a still image (`png/jpg/jpeg/gif/webp/svg`): needs `seconds` (how long it holds); \
             `trimStart`/`trimEnd` are refused (video only).\n\
           – a video (`mp4/webm/mov/m4v`): `trimStart` (default 0) and `trimEnd` (default the \
             end) pick the source range, clamped into the real duration; `seconds` optionally \
             shortens it further (clamped to what the range has).\n\
           – `audios` optionally mixes zero or more audio overlays over this clip's span. \
             Each overlay is `{fileId, trimStart?, trimEnd?, at?, speed?, preservePitch?, \
             volume?, fadeIn?, fadeOut?}`: a stored audio file (or a video with sound), \
             trimmed in source seconds, starting `at` seconds into the clip (default 0), \
             playing at `speed` source-seconds per timeline-second (0.0625–16, default 1), \
             with linear `volume` (default 1, 0 silent) and `fadeIn`/`fadeOut` seconds. \
             `preservePitch` defaults true; false is the tape effect (pitch follows speed). \
             Its timeline length is (trimEnd − trimStart) / speed clamped to the rest of the \
             clip; fades cannot exceed it. Several overlays mix together.\n\
         • `name` — output file name (always stored as `.mp4`; default `media-edit-<timestamp>`).\n\
         • `resolution` — `WIDTHxHEIGHT` (default `1280x720`; both sides even, max 8192).\n\
         • `fps` — output frame rate (default 24, 1–240).\n\
         • `buses` — optional sound layers over the MIXED sum (not per clip): each is \
           `{start?, duration?, chain, strength?, fadeIn?, fadeOut?}`, an FFmpeg audio filter \
           `chain` (e.g. `acompressor`, `volume=2`) that hears only what plays inside its span \
           (start default 0, duration default the rest of the timeline, both clamped) and, by \
           `strength` (0..1, default 1), replaces the untreated mix there — a compressor/limiter \
           over the sum sounds different from one on each clip. Fades ramp it in/out. Several \
           layer. A bus needs audio overlays to hear; with none it is inert.\n\
         • `audioOnly` — when true, mix only the audio (overlays + buses) to a WAV and skip the \
           video encode: a soundtrack audition. Needs at least one audio overlay.\n\
         \n\
         Output is a flat envelope with `fileId` (the stored MP4, or the WAV when `audioOnly`), \
         its size, geometry, measured duration and clip/audio-overlay/bus counts, plus \
         `audioOnly`. Every clip is re-encoded to the one output \
         geometry, so mixed sources compose cleanly; still images are scaled to fill the frame."
            .to_string()
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "clips": {
                    "type": "array",
                    "minItems": 1,
                    "description": "Clips in timeline order.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "fileId": { "type": "string", "description": "Library id of a stored image or video." },
                            "seconds": { "type": "number", "description": "Timeline length. Required for a still; optional for video (clamped to the trim range)." },
                            "trimStart": { "type": "number", "description": "Video only: source second where the clip starts. Default 0." },
                            "trimEnd": { "type": "number", "description": "Video only: source second where the clip ends. Default the duration." },
                            "audios": {
                                "type": "array",
                                "description": "Optional audio overlays mixed over this clip. Several mix together.",
                                "items": {
                                    "type": "object",
                                    "properties": {
                                        "fileId": { "type": "string", "description": "Library id of a stored audio file (or a video with sound)." },
                                        "trimStart": { "type": "number", "description": "Source second where the overlay starts. Default 0." },
                                        "trimEnd": { "type": "number", "description": "Source second where the overlay ends. Default the source duration." },
                                        "at": { "type": "number", "description": "Seconds into this clip where the overlay starts. Default 0." },
                                        "speed": { "type": "number", "description": "Playback rate in source seconds per timeline second, 0.0625-16. Default 1." },
                                        "preservePitch": { "type": "boolean", "description": "Keep pitch while changing speed. Default true; false is the tape effect." },
                                        "volume": { "type": "number", "description": "Linear gain, 1.0 unity and 0 silent. Default 1." },
                                        "fadeIn": { "type": "number", "description": "Fade-in seconds from the overlay's start. Default 0." },
                                        "fadeOut": { "type": "number", "description": "Fade-out seconds into the overlay's end. Default 0." }
                                    },
                                    "required": ["fileId"]
                                }
                            }
                        },
                        "required": ["fileId"]
                    }
                },
                "name": { "type": "string", "description": "Output file name; always stored as .mp4. Default media-edit-<timestamp>." },
                "resolution": { "type": "string", "description": "WIDTHxHEIGHT, both even, max 8192. Default 1280x720." },
                "fps": { "type": "integer", "description": "Output frame rate, 1-240. Default 24." },
                "buses": {
                    "type": "array",
                    "description": "Optional sound layers over the mixed sum (not per clip). Several layer.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "start": { "type": "number", "description": "Timeline second where the span starts. Default 0." },
                            "duration": { "type": "number", "description": "How long the span runs. Default the rest of the timeline." },
                            "chain": { "type": "string", "description": "FFmpeg audio filter chain run over the mix, e.g. acompressor or volume=2. Required." },
                            "strength": { "type": "number", "description": "How much of the treated sound replaces the untreated, 0..1. Default 1." },
                            "fadeIn": { "type": "number", "description": "Fade-in seconds from the span's start. Default 0." },
                            "fadeOut": { "type": "number", "description": "Fade-out seconds into the span's end. Default 0." }
                        },
                        "required": ["chain"]
                    }
                },
                "audioOnly": { "type": "boolean", "description": "Mix only the audio (overlays + buses) to a WAV and skip the video encode — a soundtrack audition. Needs at least one audio overlay. Default false." }
            },
            "required": ["clips"]
        })
    }

    fn produces(&self) -> Vec<String> {
        vec!["fileId".into()]
    }

    async fn call(&self, args: EditRequest) -> Result<String, ToolError> {
        let outcome = media_edit::edit(&self.user_id, args).await.map_err(terr)?;
        Ok(envelope(&outcome))
    }
}

/// The flat, `kind`-tagged envelope the view registries read.
fn envelope(outcome: &EditOutcome) -> String {
    let mut body = serde_json::to_value(outcome).unwrap_or_else(|_| json!({}));
    if let Some(map) = body.as_object_mut() {
        map.insert("kind".into(), json!("media_edit"));
        map.insert("lane".into(), json!("video"));
        map.insert("engine".into(), json!("media-codec"));
    }
    body.to_string()
}

/// The generator toolset's editing slice, or `None` where the lane cannot run.
/// Never advertise a tool that can only fail.
pub fn toolset(user_id: &str) -> Option<ToolSet> {
    if !media_edit::supported() {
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
    set.add_tool(MediaEditTool {
        user_id: user_id.to_string(),
    });
    set
}

pub fn is_tool(name: &str) -> bool {
    name == EDIT_TOOL
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome() -> EditOutcome {
        EditOutcome {
            file_id: "vid_1".to_string(),
            file_name: "cut.mp4".to_string(),
            size_bytes: 24_576,
            width: 1280,
            height: 720,
            fps: 24,
            duration_secs: 3.5,
            clips: 2,
            audio_clips: 1,
            audio_buses: 1,
            audio_only: false,
            resolution: "1280x720".to_string(),
            elapsed_ms: 512,
            note: Some("Video 2 klip tersimpan di Library.".to_string()),
        }
    }

    #[test]
    fn edit_tool_surface_is_flat_kind_tagged_and_ungated() {
        let tool = MediaEditTool {
            user_id: "test-user".to_string(),
        };
        assert_eq!(<MediaEditTool as AgentTool>::NAME, EDIT_TOOL);
        // Local CPU render, no spend: a gate would be friction.
        assert!(!tool.requires_confirmation());
        assert_eq!(tool.produces(), vec!["fileId".to_string()]);
        let description = tool.description();
        assert!(description.contains("clips"), "{description}");
        assert!(description.contains("trimStart"), "{description}");
        assert!(description.contains("audios"), "{description}");
        assert!(description.contains("preservePitch"), "{description}");
        assert!(description.contains("fadeIn"), "{description}");
        assert!(description.contains("seconds"), "{description}");
        let params = tool.parameters();
        let clip = &params["properties"]["clips"]["items"]["properties"];
        assert!(clip["fileId"].is_object());
        let audio = &clip["audios"]["items"]["properties"];
        assert!(audio["fileId"].is_object());
        assert!(audio["speed"].is_object());
        assert!(audio["preservePitch"].is_object());
        assert!(audio["volume"].is_object());
        assert!(audio["fadeIn"].is_object());
        assert!(audio["fadeOut"].is_object());
        assert!(clip.get("audioFileId").is_none());
        assert_eq!(params["required"][0], "clips");

        // Sound layers and the audio-only preview are on the surface.
        assert!(description.contains("buses"), "{description}");
        assert!(description.contains("audioOnly"), "{description}");
        let bus = &params["properties"]["buses"]["items"]["properties"];
        assert!(bus["chain"].is_object());
        assert!(bus["strength"].is_object());
        assert_eq!(
            params["properties"]["buses"]["items"]["required"][0],
            "chain"
        );
        assert!(params["properties"]["audioOnly"].is_object());
    }

    #[test]
    fn envelope_is_flat_kind_tagged_and_carries_the_outcome() {
        let body: Value = serde_json::from_str(&envelope(&outcome())).expect("valid json");
        assert_eq!(body["kind"], "media_edit");
        assert_eq!(body["lane"], "video");
        assert_eq!(body["engine"], "media-codec");
        assert_eq!(body["fileId"], "vid_1");
        assert_eq!(body["durationSecs"], 3.5);
        assert_eq!(body["clips"], 2);
        assert_eq!(body["audioClips"], 1);
        assert_eq!(body["audioBuses"], 1);
        assert_eq!(body["audioOnly"], false);
        assert_eq!(body["resolution"], "1280x720");
        // No wrapper: the envelope's fields are the outcome's own.
        assert!(body.get("outcome").is_none());
    }

    /// The gate never fails open, and the catalog slice always builds (the
    /// seeder runs with no identity and must not lose the row).
    #[test]
    fn the_editing_slice_is_runtime_gated_but_always_catalogued() {
        assert_eq!(toolset("u").is_some(), media_edit::supported());
        let catalog = catalog_toolset();
        assert!(catalog.has_tool(EDIT_TOOL));
        assert!(is_tool(EDIT_TOOL));
        assert!(!is_tool("media_video_render"));
    }
}
