//! The storyboard lane's agent tool — `media_storyboard`.
//!
//! Same seam as the other local lanes: one call in, one flat `kind`-tagged
//! envelope out, every artifact landed in the office Library. What makes this
//! lane different: it COMPOSES two other lanes per shot — a posed Jolteon
//! still (exactly the `media_3d_render` semantics, including `at` on a rigged
//! `.glb`) and a Supertonic narration clip whose duration is the shot's
//! screen time.
//!
//! * **No confirmation gate.** Every underlying lane is local and free; a
//!   storyboard is a bounded batch of them.
//! * **Runtime-gated twice over.** The renderer lane and on-device speech
//!   must BOTH answer yes (`jolteon::supported() && tts::available()`);
//!   the toolset is `None` anywhere either cannot run.
//! * **No planner-catalog row.** Like `speech_synthesize`, this tool reaches
//!   the planner through `supervisor::plan_core_tools` (the catalog-seed
//!   build deliberately skips the TTS/MNN link).

use std::time::Duration;

use kawai_tools::{terr, AgentTool, ToolError, ToolSet};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::logic::storyboard::{self, StoryboardOutcome, StoryboardRequest};

/// The storyboard tool contributed to `builtin.generator`.
pub const STORY_TOOL: &str = "media_storyboard";

/// The tool's own work budget: up to [`storyboard::MAX_SHOTS`] cold renders
/// plus synthesis passes. Well under nothing in particular — the description
/// states it so a plan builder declares `timeout_ms` above it.
pub const TOOL_BUDGET: Duration = Duration::from_secs(180);

/// Arguments mirror `storyboard::StoryboardRequest` (camelCase on the wire).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StoryboardArgs {
    pub shots: Vec<ShotArgs>,
    pub name: Option<String>,
    pub resolution: Option<String>,
    pub voice: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ShotArgs {
    pub name: Option<String>,
    pub narration: String,
    pub file_id: Option<String>,
    pub script: Option<String>,
    pub at: Option<f64>,
    pub azimuth: Option<f32>,
    pub elevation: Option<f32>,
}

pub struct StoryboardTool {
    user_id: String,
}

impl AgentTool for StoryboardTool {
    const NAME: &'static str = STORY_TOOL;
    type Args = StoryboardArgs;
    type Output = String;
    type Error = ToolError;

    fn description(&self) -> String {
        format!(
            "Compose a narrated 3D STORYBOARD on this device: an ordered shot list where every \
             shot is one rendered still plus one spoken narration clip — no cloud call, no cost. \
             The narration's duration IS the shot's screen time, so the envelope reads back as a \
             timed sequence ready for a video pass.\n\
             \n\
             `shots` ({}–{} of them), each with:\n\
             • `narration` — the spoken line (any language; ≤{} chars per shot, longer is cut). \
             Required: a shot without narration is a still, not a story beat.\n\
             • One render source, exactly like media_3d_render: `fileId` (a stored model; for a \
             RIGGED .glb from media_rig_animate pass `at` — seconds into its clip — so the \
             character is posed mid-motion, `posedAt` confirms the bake) OR `script` (a full \
             Jolteon-Pipe scene; its camera IS the shot). Optional `azimuth`/`elevation` (orbit \
             degrees, default 22/18).\n\
             • `name` — a short shot label.\n\
             Shared: `name` (story title), `resolution` (\"WIDTHxHEIGHT\", default 1280x720), \
             `voice` (Supertonic M1–F5, default M1).\n\
             \n\
             Keep it a STORYBOARD: {}–{} shots of one sentence each judge the story fastest; \
             a full run finishes well inside {} s (each shot is a cold render plus synthesis).\n\
             \n\
             The envelope returns `shots[]` (`imageFileId`/`audioFileId`/`seconds`/`narration` \
             each — play the audio inline from the card), `totalSeconds`, `fileId` (a markdown \
             index document in the Library), `manifestFileId` (the machine-readable manifest — \
             hand THAT to media_video_render to encode the whole story into one MP4) and \
             `issues[]` naming any shot that failed with its \
             repair — failed shots are skipped, never fatal, so fix and re-run those only. \
             `ok:false` with an empty `shots[]` means every shot failed.",
            1,
            storyboard::MAX_SHOTS,
            storyboard::MAX_SHOT_CHARS,
            3,
            storyboard::MAX_SHOTS,
            TOOL_BUDGET.as_secs(),
        )
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "shots": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "name": { "type": "string", "description": "Short shot label; defaults to shot-N." },
                            "narration": { "type": "string", "description": "The spoken line for this shot (≤600 chars)." },
                            "fileId": { "type": "string", "description": "Stored model to render (.glb/.gltf/.obj/.stl); a rigged .glb + `at` renders a mid-clip pose." },
                            "script": { "type": "string", "description": "A full Jolteon-Pipe scene. Mutually exclusive with fileId." },
                            "at": { "type": "number", "description": "Seconds into the rig's animation to pose at (fileId + .glb only)." },
                            "azimuth": { "type": "number", "description": "Orbit angle degrees (default 22)." },
                            "elevation": { "type": "number", "description": "Camera elevation degrees (default 18)." }
                        },
                        "required": ["narration"]
                    },
                    "description": "Ordered shot list (1–8)."
                },
                "name": { "type": "string", "description": "Story title naming the artifacts and the index document." },
                "resolution": { "type": "string", "description": "WIDTHxHEIGHT for every still. Default 1280x720." },
                "voice": { "type": "string", "description": "Supertonic voice M1-F5 for every narration clip. Default M1." }
            },
            "required": ["shots"]
        })
    }

    fn produces(&self) -> Vec<String> {
        vec!["fileId".into()]
    }

    async fn call(&self, args: StoryboardArgs) -> Result<String, ToolError> {
        if args.shots.len() > storyboard::MAX_SHOTS {
            // Refuse, never truncate: a silent cap would drop the story's
            // ending without telling the caller why.
            return Err(terr(format!(
                "{} shots is past the cap of {} — split the story and run it twice",
                args.shots.len(),
                storyboard::MAX_SHOTS
            )));
        }
        let outcome = storyboard::storyboard(
            &self.user_id,
            StoryboardRequest {
                shots: args
                    .shots
                    .into_iter()
                    .map(|s| storyboard::ShotRequest {
                        name: s.name,
                        narration: s.narration,
                        file_id: s.file_id,
                        script: s.script,
                        at: s.at,
                        azimuth: s.azimuth,
                        elevation: s.elevation,
                    })
                    .collect(),
                name: args.name,
                resolution: args.resolution,
                voice: args.voice,
            },
        )
        .await
        .map_err(terr)?;
        Ok(envelope(&outcome))
    }
}

/// The flat, `kind`-tagged envelope the view registries read (`media_storyboard`).
fn envelope(outcome: &StoryboardOutcome) -> String {
    json!({
        "kind": "media_storyboard",
        "lane": "story",
        "fileId": outcome.file_id,
        "fileName": outcome.file_name,
        "manifestFileId": outcome.manifest_file_id,
        "manifestFileName": outcome.manifest_file_name,
        "shots": outcome.shots,
        "totalSeconds": outcome.total_seconds,
        "issues": outcome.issues,
        "ok": outcome.ok,
        "elapsedMs": outcome.elapsed_ms,
        "note": outcome.note,
    })
    .to_string()
}

/// The generator toolset's storyboard slice, or `None` where the lane cannot
/// run (no renderer, no on-device speech, or a web-bearing process). Never
/// advertise a tool that can only fail.
pub fn toolset(user_id: &str) -> Option<ToolSet> {
    if !storyboard::supported() {
        return None;
    }
    let mut set = ToolSet::default();
    set.add_tool(StoryboardTool {
        user_id: user_id.to_string(),
    });
    Some(set)
}

pub fn is_tool(name: &str) -> bool {
    name == STORY_TOOL
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::storyboard::ShotOutcome;

    fn outcome() -> StoryboardOutcome {
        StoryboardOutcome {
            file_id: "doc_s0".to_string(),
            file_name: "desa-storyboard.md".to_string(),
            manifest_file_id: "doc_s5".to_string(),
            manifest_file_name: "desa-storyboard-manifest.json".to_string(),
            shots: vec![
                ShotOutcome {
                    name: "pembuka".to_string(),
                    narration: "Selamat pagi, warga desa.".to_string(),
                    truncated: false,
                    seconds: 2.4,
                    posed_at: Some(0.5),
                    width: 1280,
                    height: 720,
                    image_file_id: "doc_s1".to_string(),
                    image_file_name: "desa-01-pembuka.png".to_string(),
                    audio_file_id: "doc_s2".to_string(),
                    audio_file_name: "desa-01-pembuka.wav".to_string(),
                },
                ShotOutcome {
                    name: "tutup".to_string(),
                    narration: "Terima kasih sudah menonton.".to_string(),
                    truncated: true,
                    seconds: 1.9,
                    posed_at: None,
                    width: 1280,
                    height: 720,
                    image_file_id: "doc_s3".to_string(),
                    image_file_name: "desa-02-tutup.png".to_string(),
                    audio_file_id: "doc_s4".to_string(),
                    audio_file_name: "desa-02-tutup.wav".to_string(),
                },
            ],
            total_seconds: 4.3,
            issues: vec!["shot-03: narration is empty".to_string()],
            ok: true,
            elapsed_ms: 4123,
            note: Some(
                "Storyboard 2 adegan (4.3 detik) tersimpan di Library — dokumen rangkuman: kawai-file://doc_s0."
                    .to_string(),
            ),
        }
    }

    #[test]
    fn storyboard_envelope_is_flat_kind_tagged_and_carries_the_shots() {
        let body: Value = serde_json::from_str(&envelope(&outcome())).expect("valid json");
        assert_eq!(body["kind"], "media_storyboard");
        assert_eq!(body["lane"], "story");
        assert_eq!(body["fileId"], "doc_s0");
        assert_eq!(body["manifestFileId"], "doc_s5", "video_render consumes this");
        assert_eq!(body["totalSeconds"], 4.3);
        assert_eq!(body["ok"], true);
        assert_eq!(body["shots"].as_array().map(Vec::len), Some(2));
        let shot = &body["shots"][0];
        assert_eq!(shot["name"], "pembuka");
        assert_eq!(shot["imageFileId"], "doc_s1");
        assert_eq!(shot["audioFileId"], "doc_s2");
        assert_eq!(shot["seconds"], 2.4);
        assert_eq!(shot["posedAt"], 0.5, "the bake time rides the shot");
        assert_eq!(body["shots"][1]["truncated"], true, "cut narration is visible");
        assert_eq!(body["issues"][0], "shot-03: narration is empty");
        assert!(body["note"].as_str().unwrap().contains("kawai-file://doc_s0"));
    }

    /// The gate is the AND of both underlying lanes: never fails open where
    /// either the renderer or speech cannot run.
    #[test]
    fn the_storyboard_slice_is_runtime_gated_on_both_lanes() {
        let expected = crate::logic::jolteon::supported() && crate::logic::tts::available();
        assert_eq!(toolset("u").is_some(), expected);
        assert_eq!(storyboard::supported(), expected);
    }

    #[test]
    fn the_shot_cap_and_char_cap_are_honest_in_the_description() {
        let tool = StoryboardTool {
            user_id: "test-user".to_string(),
        };
        let description = tool.description();
        assert!(
            description.contains(&storyboard::MAX_SHOTS.to_string()),
            "{description}"
        );
        assert!(
            description.contains(&storyboard::MAX_SHOT_CHARS.to_string()),
            "{description}"
        );
        let params = tool.parameters();
        assert_eq!(
            params["required"].as_array().map(Vec::len),
            Some(1),
            "no shots is only an error at call time"
        );
    }

    #[test]
    fn slugs_are_path_safe_and_never_empty() {
        use crate::logic::storyboard::slug;
        assert_eq!(slug("Desa Bahagia!"), "desa-bahagia");
        assert_eq!(slug("   "), "story");
        assert_eq!(slug("чай/pot === 2"), "pot-2");
    }
}
