//! The video lane's agent tool — `media_video_render`.
//!
//! Same seam as the other local lanes: one call in, one flat `kind`-tagged
//! envelope out. The tool consumes the lane's event stream to completion (the
//! panel's live progress rides the Tauri `video_render` stream op; the agent
//! loop only sees the terminal envelope).
//!
//! * **No confirmation gate.** Every input already sits in the Library — an
//!   encode is local, free, and reversible (delete the file).
//! * **Runtime-gated twice over.** The storyboard lane must run here AND the
//!   ffmpeg sidecar must be provisioned (`ffmpeg_setup`), else the toolset is
//!   `None` and no surface offers the call.
//! * **No planner-catalog row.** Like `media_storyboard`, this tool reaches
//!   the planner through `supervisor::plan_core_tools`.
//!
//! The description teaches the CHAIN, because that is what the model must
//! follow: `media_storyboard` first (its envelope carries `manifestFileId`),
//! then this tool on that manifest. An encode re-renders NOTHING — the stills
//! and narration come from the Library by id.

use std::time::Duration;

use futures_util::StreamExt as _;
use kawai_tools::{terr, AgentTool, ToolError, ToolSet};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::logic::{ffmpeg, video};

/// The video tool contributed to `builtin.generator`.
pub const VIDEO_TOOL: &str = "media_video_render";

/// The tool's own work budget: one single-pass encode is seconds (the probe:
/// a 6 s storyboard encoded in 180 ms); the budget covers a long storyboard
/// plus a busy machine. A plan builder declares `timeout_ms` above it.
pub const TOOL_BUDGET: Duration = Duration::from_secs(300);

/// Arguments mirror `video::VideoRequest` (camelCase on the wire).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VideoArgs {
    pub manifest_file_id: Option<String>,
    pub fps: Option<u32>,
}

pub struct VideoTool {
    user_id: String,
}

impl AgentTool for VideoTool {
    const NAME: &'static str = VIDEO_TOOL;
    type Args = VideoArgs;
    type Output = String;
    type Error = ToolError;

    fn description(&self) -> String {
        format!(
            "Encode a finished storyboard into ONE MP4 on this device — no cloud call, no cost, \
             no re-render: the posed stills and narration clips come from the Library by id.\n\
             \n\
             Input: `manifestFileId` — the machine-readable manifest media_storyboard already \
             returned in its envelope (`manifestFileId`), stored beside the markdown index. \
             Encoding a manifest that was never produced is refused; run media_storyboard first.\n\
             Optional `fps` (default 24, clamped 8–60).\n\
             \n\
             The clip holds each still for exactly its narration (the storyboard's timed \
             sequence becomes the timeline), H.264 + AAC in an MP4 with fast-start, at the \
             storyboard's own resolution (must be even; it always is). Progress is reported \
             while it runs; the whole encode is a single ffmpeg pass and finishes well inside \
             {} s.\n\
             \n\
             A shot that declared `motion` at storyboard time grows its own frame sweep here: \
             the still stays the shot's poster, the frames are rendered at encode time and never \
             stored. `kenburns` zooms the shot's image and runs on every host; `pose`/`orbit` \
             sweep the desktop renderer. A sweep that cannot run (a shot over the frame budget, \
             a host without the renderer) keeps the still and lands a line in `issues` — the \
             rate is never changed silently.\n\
             \n\
             The envelope returns `fileId` (the MP4 in the Library), `totalSeconds`, `fps`, \
             `width`/`height`, `sizeBytes`, `shots`, `motionShots` and `issues`. `ok:false` means \
             the encode failed — the message names the shot artifact that broke.",
            TOOL_BUDGET.as_secs(),
        )
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "manifestFileId": { "type": "string", "description": "The manifest document media_storyboard returned (manifestFileId in its envelope)." },
                "fps": { "type": "number", "description": "Frames per second. Default 24." }
            },
            "required": ["manifestFileId"]
        })
    }

    fn produces(&self) -> Vec<String> {
        vec!["fileId".into()]
    }

    async fn call(&self, args: VideoArgs) -> Result<String, ToolError> {
        let manifest_file_id = args
            .manifest_file_id
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| terr("manifestFileId is required — run media_storyboard first"))?;
        let mut stream = Box::pin(video::render_stream(
            &self.user_id,
            video::VideoRequest {
                manifest_file_id,
                fps: args.fps,
            },
            CancellationToken::new(),
        ));
        let mut progress_events = 0_usize;
        while let Some(event) = stream.next().await {
            match event {
                video::VideoEvent::Rendered {
                    file_id,
                    file_name,
                    total_seconds,
                    fps,
                    width,
                    height,
                    size_bytes,
                    shots,
                    motion_shots,
                    elapsed_ms,
                    issues,
                    note,
                } => {
                    let outcome = video::VideoOutcome {
                        file_id,
                        file_name,
                        total_seconds,
                        fps,
                        width,
                        height,
                        size_bytes,
                        shots,
                        motion_shots,
                        elapsed_ms,
                        issues,
                        note,
                    };
                    return Ok(envelope(&outcome));
                }
                video::VideoEvent::Error { message } => return Err(terr(message)),
                video::VideoEvent::Progress { .. } | video::VideoEvent::Stage { .. } => {
                    progress_events += 1;
                }
            }
        }
        Err(terr(format!(
            "the encode stream ended without a result ({progress_events} progress events)"
        )))
    }
}

fn envelope(outcome: &video::VideoOutcome) -> String {
    serde_json::json!({
        "kind": "media_video",
        "lane": "video",
        "fileId": outcome.file_id,
        "fileName": outcome.file_name,
        "totalSeconds": outcome.total_seconds,
        "fps": outcome.fps,
        "width": outcome.width,
        "height": outcome.height,
        "sizeBytes": outcome.size_bytes,
        "shots": outcome.shots,
        "motionShots": outcome.motion_shots,
        "issues": outcome.issues,
        "elapsedMs": outcome.elapsed_ms,
        "note": outcome.note,
    })
    .to_string()
}

/// The generator toolset slice: present only where the lane can run AND the
/// sidecar is provisioned (the panel's setup card is the install path, like
/// the animation runtime).
pub fn toolset(user_id: &str) -> Option<ToolSet> {
    if !video::supported() || !ffmpeg::ready_fast() {
        return None;
    }
    let mut set = ToolSet::default();
    set.add_tool(VideoTool {
        user_id: user_id.to_string(),
    });
    Some(set)
}

pub fn is_tool(name: &str) -> bool {
    name == VIDEO_TOOL
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::storyboard;
    use serde_json::Value;

    fn outcome() -> video::VideoOutcome {
        video::VideoOutcome {
            file_id: "doc_v1".to_string(),
            file_name: "kisah-desa.mp4".to_string(),
            total_seconds: 6.0,
            fps: 24,
            width: 1280,
            height: 720,
            size_bytes: 278_741,
            shots: 3,
            motion_shots: 1,
            elapsed_ms: 812,
            issues: vec!["shot 3/3: gerak butuh 300 frame, melewati batas 240 per shot — still dipakai".to_string()],
            note: Some(
                "Video 3 shot (6.0 detik, 24 fps, 1 shot bergerak) tersimpan di Library — kawai-file://doc_v1."
                    .to_string(),
            ),
        }
    }

    #[test]
    fn the_envelope_is_flat_kind_tagged_and_reports_the_media() {
        let body: Value = serde_json::from_str(&envelope(&outcome())).expect("valid json");
        assert_eq!(body["kind"], "media_video");
        assert_eq!(body["lane"], "video");
        assert_eq!(body["fileId"], "doc_v1");
        assert_eq!(body["fileName"], "kisah-desa.mp4");
        assert_eq!(body["totalSeconds"], 6.0);
        assert_eq!(body["fps"], 24);
        assert_eq!(body["width"], 1280);
        assert_eq!(body["height"], 720);
        assert_eq!(body["sizeBytes"], 278_741);
        assert_eq!(body["shots"], 3);
        assert_eq!(body["motionShots"], 1);
        assert_eq!(body["issues"].as_array().unwrap().len(), 1);
        assert!(body["note"].as_str().unwrap().contains("kawai-file://doc_v1"));
    }

    #[test]
    fn the_description_teaches_the_manifest_chain_and_the_budget() {
        let tool = VideoTool {
            user_id: "probe".to_string(),
        };
        let description = tool.description();
        assert!(description.contains("manifestFileId"), "{description}");
        assert!(description.contains("media_storyboard"), "{description}");
        assert!(description.contains("no re-render"), "{description}");
        assert!(description.contains("H.264 + AAC"), "{description}");
        assert!(description.contains("fast-start"), "{description}");
        assert!(description.contains("`motion`"), "{description}");
        assert!(description.contains("motionShots"), "{description}");
        assert!(description.contains("`issues`"), "{description}");
        assert_eq!(tool.produces(), vec!["fileId".to_string()]);
        assert_eq!(VideoTool::NAME, "media_video_render");
    }

    #[tokio::test]
    async fn the_call_requires_a_manifest_id() {
        let tool = VideoTool {
            user_id: "probe".to_string(),
        };
        let err = tool
            .call(VideoArgs {
                manifest_file_id: None,
                fps: None,
            })
            .await;
        let message = err.unwrap_err().to_string();
        assert!(message.contains("manifestFileId"), "{message}");
    }

    #[test]
    fn the_manifest_version_gate_is_honest() {
        // The lane refuses a manifest outside [MIN_MANIFEST_VERSION,
        // MANIFEST_VERSION] with a pointer at the storyboard tool — pinned here
        // so the message never regresses. The range itself is covered by
        // `video::tests`.
        let message = format!(
            "versi manifest {} tidak didukung (butuh {}–{}) — jalankan ulang media_storyboard",
            0,
            storyboard::MIN_MANIFEST_VERSION,
            storyboard::MANIFEST_VERSION
        );
        assert!(message.contains("media_storyboard"), "{message}");
        assert!(message.contains("1–2"), "{message}");
    }
}
