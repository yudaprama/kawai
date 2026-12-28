//! The storyboard lane's agent tool — `media_storyboard`.
//!
//! One call in, one flat `kind`-tagged envelope out, every artifact landed in
//! the office Library. Each shot combines a frame and a Supertonic narration
//! clip whose duration determines the screen time. `imageFileId` reuses an
//! existing Library image and works on Android; desktop-only sources (`fileId`
//! or `script`) render a posed Jolteon still.
//!
//! * **No confirmation gate.** Every underlying lane is local and free.
//! * **Runtime-gated by speech.** The toolset is available wherever local TTS
//!   runs; render-source shots report a clear desktop-only error otherwise.
//! * **No planner-catalog row.** Like `speech_synthesize`, this tool reaches
//!   the planner through `supervisor::plan_core_tools`.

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
    /// An existing Library image used as the frame verbatim — the source that
    /// also works where no desktop renderer exists (Android).
    pub image_file_id: Option<String>,
    pub at: Option<f64>,
    pub azimuth: Option<f32>,
    pub elevation: Option<f32>,
    /// Alpha-over this Library PNG (e.g. a `media_title` result) on every
    /// frame of the shot.
    pub overlay_file_id: Option<String>,
    /// Make the frame MOVE for the shot's whole screen time through the shared
    /// frame-source registry.
    pub motion: Option<MotionArgs>,
}

/// A moving shot: `"kenburns"`/`"zoom"`, `"pan"`, `"rotate"`, `"transform"`
/// work on any Library image or video; `"video"` sweeps a stored clip;
/// `"pose"`/`"orbit"` sweep a stored mesh on desktop.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MotionArgs {
    pub kind: String,
    /// Start of the sweep (meaning depends on `kind`).
    pub from: Option<f64>,
    /// End of the sweep (meaning depends on `kind`).
    pub to: Option<f64>,
    pub pan_x: Option<f64>,
    pub pan_y: Option<f64>,
    pub rotate_deg: Option<f64>,
    pub opacity: Option<f64>,
    pub transform: Option<storyboard::MotionTransform>,
    pub overlay_file_id: Option<String>,
}

impl From<MotionArgs> for storyboard::MotionRequest {
    fn from(args: MotionArgs) -> Self {
        Self {
            kind: args.kind,
            from: args.from,
            to: args.to,
            pan_x: args.pan_x,
            pan_y: args.pan_y,
            rotate_deg: args.rotate_deg,
            opacity: args.opacity,
            transform: args.transform,
            overlay_file_id: args.overlay_file_id,
        }
    }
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
            "Compose a narrated STORYBOARD on this device: each shot combines one image and a spoken narration clip — no cloud call, no cost. The narration duration IS its screen time.\n\
             \n\
             `shots` ({}–{}), each requires `narration` (any language; ≤{} chars) and exactly one frame source: `imageFileId` (a Library PNG/JPEG/WebP — works on Android and never renders), or desktop-only `fileId` (stored model; rigged .glb plus `at` poses a clip), or desktop-only `script` (Jolteon-Pipe). `azimuth`/`elevation` apply only to a rendered model.\n\
             \n\
             Add `motion` to make a shot MOVE for its whole line through one frame-source registry: on ANY `imageFileId` (including Clipen/Jolteon/media_title results, Android) `kenburns`/`zoom` (zoom factors 1.0–4.0, default 1.0→1.2), `pan` (-1..=1), `rotate` (degrees), or `transform` (explicit `zoomFrom/zoomTo/panXFrom/panXTo/panYFrom/panYTo/rotateFrom/rotateTo/opacity`); `{{\"kind\":\"video\",\"from\":0,\"to\":3}}` samples a stored video clip; on a desktop `fileId` mesh `{{\"kind\":\"pose\",\"from\":0,\"to\":2.5}}` samples a rigged .glb in seconds and `{{\"kind\":\"orbit\",\"from\":22,\"to\":382}}` sweeps the camera in degrees (default one full turn). `overlayFileId` alpha-overs a transparent Library PNG (e.g. media_title) on every frame. The request is validated HERE (a bad range fails the shot, not a later encode); media_video_render renders the frames — the still here stays the shot's poster.\n\
             \n\
             Shared: `name` (story title), `resolution` (rendered shots only, \"WIDTHxHEIGHT\", default 1280x720), `voice` (Supertonic M1–F5). A video requires all source frames to have identical even dimensions; it refuses a mismatch rather than stretching composition.\n\
             \n\
             Keep it a STORYBOARD: {}–{} short shots. The envelope returns `shots[]` (`imageFileId`/`audioFileId`/`seconds`/`narration`), `totalSeconds`, `fileId` (markdown index), and `manifestFileId` — hand the manifest to media_video_render. Failed shots are listed in `issues[]` and skipped, so repair and re-run only those.",
            1,
            storyboard::MAX_SHOTS,
            storyboard::MAX_SHOT_CHARS,
            3,
            storyboard::MAX_SHOTS,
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
                            "imageFileId": { "type": "string", "description": "Existing Library PNG/JPEG/WebP used verbatim as the shot frame; works on Android. Mutually exclusive with fileId and script." },
                            "fileId": { "type": "string", "description": "Desktop only: stored model to render (.glb/.gltf/.obj/.stl); a rigged .glb + `at` renders a mid-clip pose." },
                            "script": { "type": "string", "description": "Desktop only: a full Jolteon-Pipe scene. Mutually exclusive with imageFileId and fileId." },
                            "at": { "type": "number", "description": "Seconds into the rig's animation to pose at (desktop fileId + .glb only)." },
                            "azimuth": { "type": "number", "description": "Desktop model-render orbit angle degrees (default 22)." },
                            "elevation": { "type": "number", "description": "Desktop model-render camera elevation degrees (default 18)." },
                            "overlayFileId": { "type": "string", "description": "Transparent Library PNG alpha-overed on every frame of the shot (e.g. a media_title result)." },
                            "motion": {
                                "type": "object",
                                "description": "Make the frame move for the shot's whole narration through the shared frame-source registry.",
                                "properties": {
                                    "kind": { "type": "string", "enum": ["kenburns", "zoom", "pan", "rotate", "transform", "video", "pose", "orbit"], "description": "kenburns/zoom/pan/rotate/transform on any Library image or video; video samples a stored clip; pose/orbit sweep a desktop 3D mesh." },
                                    "from": { "type": "number", "description": "Start of the sweep (zoom factor, pan fraction, degrees or source seconds depending on kind)." },
                                    "to": { "type": "number", "description": "End of the sweep (zoom factor, pan fraction, degrees or source seconds depending on kind)." },
                                    "panX": { "type": "number", "description": "Optional constant horizontal pan in -1..=1." },
                                    "panY": { "type": "number", "description": "Optional constant vertical pan in -1..=1." },
                                    "rotateDeg": { "type": "number", "description": "Optional constant rotation in degrees." },
                                    "opacity": { "type": "number", "description": "Frame opacity in 0..=1." },
                                    "transform": { "type": "object", "description": "Explicit per-knob interpolation: zoomFrom/zoomTo, panXFrom/panXTo, panYFrom/panYTo, rotateFrom/rotateTo, opacity." }
                                },
                                "required": ["kind"]
                            }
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
                        image_file_id: s.image_file_id,
                        at: s.at,
                        azimuth: s.azimuth,
                        elevation: s.elevation,
                        overlay_file_id: s.overlay_file_id,
                        motion: s.motion.map(Into::into),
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

/// The generator toolset's storyboard slice, or `None` where on-device speech
/// cannot run. Image-backed shots work there; per-shot desktop render sources
/// explain their unavailable renderer instead of hiding the whole lane.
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
                    motion: Some(storyboard::ShotMotion {
                        kind: "orbit".to_string(),
                        from: 22.0,
                        to: 382.0,
                        file_id: "doc_glb".to_string(),
                        azimuth: 22.0,
                        elevation: 18.0,
                        ..Default::default()
                    }),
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
                    motion: None,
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
        assert_eq!(shot["motion"]["kind"], "orbit", "the resolved motion rides the manifest");
        assert_eq!(shot["motion"]["from"], 22.0);
        assert_eq!(shot["motion"]["to"], 382.0);
        assert_eq!(body["shots"][1]["truncated"], true, "cut narration is visible");
        assert!(
            body["shots"][1].get("motion").is_none(),
            "a still shot carries no motion key"
        );
        assert_eq!(body["issues"][0], "shot-03: narration is empty");
        assert!(body["note"].as_str().unwrap().contains("kawai-file://doc_s0"));
    }

    /// Image-backed storyboard composition requires speech; the renderer is a
    /// per-shot desktop-only requirement.
    #[test]
    fn the_storyboard_slice_is_runtime_gated_on_speech() {
        let expected = crate::logic::tts::available();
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
        assert_eq!(params["properties"]["shots"]["items"]["properties"]["imageFileId"]["type"], "string");
        assert!(description.contains("imageFileId"), "{description}");
        assert!(description.contains("`motion`"), "{description}");
    }

    #[test]
    fn image_file_id_deserializes_into_a_shot() {
        let args: StoryboardArgs = serde_json::from_value(json!({
            "shots": [{ "narration": "gambar", "imageFileId": "doc_img" }]
        }))
        .expect("valid image-backed args");
        assert_eq!(args.shots[0].image_file_id.as_deref(), Some("doc_img"));
        assert!(args.shots[0].file_id.is_none());
        assert!(args.shots[0].script.is_none());
     }

    #[test]
    fn a_motion_request_deserializes_and_lowers_into_the_lane() {
        let args: StoryboardArgs = serde_json::from_value(json!({
            "shots": [{
                "narration": "berputar",
                "fileId": "doc_glb",
                "motion": { "kind": "orbit", "from": 22, "to": 382 }
            }]
        }))
        .expect("valid motion args");
        let motion = args.shots[0].motion.clone().expect("motion parsed");
        assert_eq!(motion.kind, "orbit");
        assert_eq!(motion.from, Some(22.0));
        let lowered: storyboard::MotionRequest = motion.into();
        assert_eq!(lowered.to, Some(382.0));
        // The schema teaches all three kinds and requires the discriminator.
        let tool = StoryboardTool {
            user_id: "probe".to_string(),
        };
        let params = tool.parameters();
        let motion_schema = &params["properties"]["shots"]["items"]["properties"]["motion"];
        assert_eq!(motion_schema["required"][0], "kind");
        assert_eq!(motion_schema["properties"]["kind"]["enum"][0], "kenburns");
        let enum_kinds: Vec<&str> = motion_schema["properties"]["kind"]["enum"]
            .as_array()
            .expect("enum")
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        assert_eq!(
            enum_kinds,
            ["kenburns", "zoom", "pan", "rotate", "transform", "video", "pose", "orbit"]
        );
    }

    #[test]
    fn a_kenburns_request_lowers_into_the_lane_with_zoom_defaults() {
        let args: StoryboardArgs = serde_json::from_value(json!({
            "shots": [{
                "narration": "perlahan mendekat",
                "imageFileId": "doc_img",
                "motion": { "kind": "kenburns" }
            }]
        }))
        .expect("valid kenburns args");
        assert_eq!(args.shots[0].image_file_id.as_deref(), Some("doc_img"));
        let lowered: storyboard::MotionRequest =
            args.shots[0].motion.clone().expect("motion parsed").into();
        assert_eq!(lowered.kind, "kenburns");
        assert_eq!(lowered.from, None, "the lane supplies the zoom defaults");
        assert_eq!(lowered.to, None);
    }

    #[test]
    fn slugs_are_path_safe_and_never_empty() {
        use crate::logic::storyboard::slug;
        assert_eq!(slug("Desa Bahagia!"), "desa-bahagia");
        assert_eq!(slug("   "), "story");
        assert_eq!(slug("чай/pot === 2"), "pot-2");
    }
}
