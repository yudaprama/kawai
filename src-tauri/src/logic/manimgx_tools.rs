//! The animation lane's agent tool — `media_animation_render`.
//!
//! One tool, one call: render a Manim scene to an MP4 and land it (plus its
//! storyboard) in the office Library. Same seam as the four Civitai lanes in
//! `civitai_tools`, with two differences worth stating:
//!
//! * The spend is LOCAL. No Buzz, no gateway tokens — the confirmation gate
//!   exists because a render takes minutes of device time and writes into the
//!   user's Library, not because money moves.
//! * The runtime is self-provisioning. A first call can download `uv` +
//!   managed CPython + the ManimGX wheel (`logic::manimgx::run_setup`), so the
//!   confirmation prompt says so — and the toolset is only advertised once the
//!   runtime is ready (the Generator panel's setup card is the install path),
//!   per the "never advertise a tool that can only fail" rule.
//!
//! Tool NAMES stay vendor-free (`media_*`): the capability is "animate a
//! scene"; ManimGX is named in the description and the confirmation prompt
//! only. The result envelope is FLAT with the lane's `kind` discriminator.

use std::time::Duration;

use kawai_agent_contract::ConfirmationPrompt;
use kawai_tools::{terr, AgentTool, ToolError, ToolSet};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::logic::manimgx::{self, RenderOutcome, RenderRequest};

/// The animation tool — the only tool this lane contributes to
/// `builtin.generator`.
pub const ANIMATION_TOOL: &str = "media_animation_render";

/// The tool's own work budget. A render can legitimately take minutes (see
/// [`manimgx::RENDER_BUDGET`]); a plan step that dispatches this tool MUST
/// declare `timeout_ms` above it, and the tool description says so.
pub const TOOL_BUDGET: Duration = manimgx::RENDER_BUDGET;

/// Arguments mirror `manimgx::RenderRequest` (camelCase on the wire): the
/// whole scene source plus optional knobs.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RenderArgs {
    pub script: String,
    pub scene: Option<String>,
    pub resolution: Option<String>,
    pub fps: Option<u32>,
    pub preset: Option<String>,
    pub crf: Option<u8>,
}

pub struct RenderAnimationTool {
    user_id: String,
}

impl RenderAnimationTool {
    fn request(args: RenderArgs) -> RenderRequest {
        RenderRequest {
            script: args.script,
            scene: args.scene,
            resolution: args.resolution,
            fps: args.fps,
            preset: args.preset,
            crf: args.crf,
        }
    }
}

impl AgentTool for RenderAnimationTool {
    const NAME: &'static str = ANIMATION_TOOL;
    type Args = RenderArgs;
    type Output = String;
    type Error = ToolError;

    fn description(&self) -> String {
        format!(
            "Render a Manim scene (Python source, Manim Community API — import it as \
             `import manimgx as m`, so classes are `m.Scene`, `m.Text`, `m.MathTex`, …) into an \
             MP4 video with the local ManimGX engine, on this device — no cloud call, no cost. \
             Pass the FULL scene file as `script`; define exactly one Scene class, or name it \
             with `scene`. Optional: `resolution` (\"WIDTHxHEIGHT\", default 1920x1080, even \
             numbers), `fps` (1-120, default 60), `preset` (x264 speed: {presets}), `crf` \
             (0-51 quality, default 23). The scene is inspected before it renders: `issues` \
             lists every layout problem with its `file:line` — text overlapping, content past \
             an edge — so fix the script and call the tool again; the video is still saved. \
             The video and its storyboard sheet(s) are saved to the Library and returned as \
             file ids. A render takes MINUTES and the runtime is installed on this device on \
             first use — a plan step dispatching this tool must set timeout_ms above {} minutes.",
            TOOL_BUDGET.as_secs() / 60,
            presets = manimgx::PRESETS.join(" / "),
        )
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "script": {
                    "type": "string",
                    "description": "The complete Manim scene file (Python, Manim Community API): imports + one Scene subclass with construct()."
                },
                "scene": {
                    "type": "string",
                    "description": "The Scene class name to render; required only when the file defines several."
                },
                "resolution": {
                    "type": "string",
                    "description": "WIDTHxHEIGHT, e.g. 1280x720. Default 1920x1080. Width/height must be even."
                },
                "fps": { "type": "integer", "description": "Frames per second, 1-120. Default 60." },
                "preset": {
                    "type": "string",
                    "description": "x264 speed preset. Default medium.",
                    "enum": manimgx::PRESETS.iter().copied().collect::<Vec<_>>()
                },
                "crf": { "type": "integer", "description": "x264 quality, 0 (best) - 51 (smallest). Default 23." }
            },
            "required": ["script"]
        })
    }

    fn requires_confirmation(&self) -> bool {
        true
    }

    fn produces(&self) -> Vec<String> {
        vec!["files".into()]
    }

    async fn call(&self, args: RenderArgs) -> Result<String, ToolError> {
        let outcome = manimgx::render(&self.user_id, Self::request(args))
            .await
            .map_err(terr)?;
        Ok(envelope(&outcome))
    }
}

/// The flat, `kind`-tagged envelope the chat inspector and the step view read
/// (`media_animation` in both view registries).
fn envelope(outcome: &RenderOutcome) -> String {
    let note = if outcome.layout_ok {
        "Video + storyboard tersimpan di Library.".to_string()
    } else {
        format!(
            "Video + storyboard tersimpan di Library, tapi ada {} masalah layout — perbaiki \
             `issues` (bawaannya berisi file:line dan objeknya) lalu render ulang.",
            outcome.issues.len()
        )
    };
    let mut body = json!({
        "kind": "media_animation",
        "lane": "animation",
        "engine": "ManimGX",
        "fileId": outcome.file_id,
        "fileName": outcome.file_name,
        "storyboardFileId": outcome.storyboard_file_id,
        "storyboardFileIds": outcome.storyboard_file_ids,
        "report": outcome.report,
        "durationSeconds": outcome.duration_seconds,
        "resolution": outcome.resolution,
        "fps": outcome.fps,
        "scene": outcome.scene,
        "layoutOk": outcome.layout_ok,
        "layout": outcome.layout,
        "issues": outcome.issues,
        "note": note,
    });
    if let serde_json::Value::Object(map) = &mut body {
        if outcome.layout_ok {
            map.remove("layoutWarning");
        }
        if !outcome.layout_ok {
            map.insert(
                "layoutWarning".to_string(),
                Value::String("Storyboard menunjukkan masalah layout — periksa sebelum dipakai.".to_string()),
            );
        }
    }
    body.to_string()
}

/// The generator toolset's animation slice, or `None` when the tool cannot
/// possibly succeed here: not a desktop host, or the runtime is not installed
/// yet (never advertise a tool that can only fail — the panel's setup card is
/// the install path).
pub fn toolset(user_id: &str) -> Option<ToolSet> {
    if !manimgx::supported() || !manimgx::status().ready {
        return None;
    }
    Some(single_tool_toolset(user_id))
}

/// The catalog slice — stub identity, always built. The catalog is global
/// curation (descriptions and schemas say nothing about who is calling), so
/// per-device install state must not gate the BUILD the way [`toolset`] does;
/// the runtime gate stays the only dispatch surface (same split as the Civitai
/// bearer).
pub fn catalog_toolset() -> ToolSet {
    single_tool_toolset("catalog-check")
}

fn single_tool_toolset(user_id: &str) -> ToolSet {
    let mut set = ToolSet::default();
    set.add_tool(RenderAnimationTool {
        user_id: user_id.to_string(),
    });
    set
}

pub fn is_tool(name: &str) -> bool {
    name == ANIMATION_TOOL
}

/// The pre-run prompt. Local, minutes-long, and the first call may install the
/// runtime — all three belong in the ask, because all three are what the user
/// is agreeing to wait for.
pub fn confirmation(name: &str, args: &Value) -> Option<ConfirmationPrompt> {
    if name != ANIMATION_TOOL {
        return None;
    }
    let args: RenderArgs = serde_json::from_value(args.clone()).ok()?;
    let scene = args.scene.as_deref().unwrap_or("scene utama");
    let resolution = args.resolution.as_deref().unwrap_or("1920x1080");
    let fps = args.fps.unwrap_or(60);
    Some(ConfirmationPrompt {
        prompt: format!(
            "Render animasi ManimGX untuk {scene} ({resolution} @ {fps} fps)? Proses berjalan \
             lokal di perangkat ini — tanpa biaya — dan bisa memakan beberapa menit; \
             pemakaian pertama memasang runtime dulu."
        ),
        accept_text: "Ya, render animasi.".to_string(),
        decline_text: "Batal, jangan render.".to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tool surface must stay exactly one tool: flat kind-tagged output,
    /// confirmation-gated, `files` producer, and the budget warning in the
    /// description (a plan step that forgets `timeout_ms` dies at 60 s).
    #[test]
    fn animation_tool_surface_is_flat_kind_tagged_and_gated() {
        let tool = RenderAnimationTool {
            user_id: "test-user".to_string(),
        };
        assert_eq!(<RenderAnimationTool as AgentTool>::NAME, ANIMATION_TOOL);
        assert!(tool.requires_confirmation());
        assert_eq!(tool.produces(), vec!["files".to_string()]);
        let description = tool.description();
        assert!(description.contains("timeout_ms"), "{description}");
        assert!(description.to_lowercase().contains("minutes"));

        let outcome = RenderOutcome {
            file_id: "f1".to_string(),
            file_name: "SquareToCircle.mp4".to_string(),
            storyboard_file_id: Some("f2".to_string()),
            storyboard_file_ids: vec!["f2".to_string(), "f3".to_string()],
            report: "clip.mp4  3.00 s, 640x360 at 15 fps".to_string(),
            duration_seconds: Some(3.0),
            resolution: Some("640x360".to_string()),
            fps: Some(15),
            scene: Some("SquareToCircle".to_string()),
            layout_ok: false,
            layout: "2 problems in 3 samples".to_string(),
            issues: vec![
                "[1] t=0.5–1.5s (scene.py:9)  t1 (...): 17.51 past the left edge".to_string(),
            ],
        };
        let body: Value = serde_json::from_str(&envelope(&outcome)).expect("valid json");
        assert_eq!(body["kind"], "media_animation");
        assert_eq!(body["lane"], "animation");
        assert_eq!(body["engine"], "ManimGX");
        assert_eq!(body["fileId"], "f1");
        assert_eq!(body["storyboardFileId"], "f2");
        assert_eq!(body["storyboardFileIds"][0], "f2");
        assert_eq!(body["storyboardFileIds"][1], "f3");
        assert_eq!(body["layoutOk"], false);
        assert!(body["layoutWarning"].as_str().is_some());
        // The self-healing loop reads these: the numbered file:line problems.
        assert_eq!(
            body["issues"][0],
            "[1] t=0.5–1.5s (scene.py:9)  t1 (...): 17.51 past the left edge"
        );

        let mut clean = outcome.clone();
        clean.layout_ok = true;
        clean.issues.clear();
        let body: Value = serde_json::from_str(&envelope(&clean)).expect("valid json");
        assert_eq!(body["layoutOk"], true);
        assert!(body.get("layoutWarning").is_none());
        assert_eq!(body["issues"].as_array().map(Vec::len), Some(0));
        assert!(body["note"].as_str().unwrap().contains("Library"));
    }

    /// The toolset gate never fails open: no runtime, no tool.
    #[test]
    fn toolset_is_gated_on_an_installed_runtime() {
        if manimgx::supported() {
            let installed = manimgx::status().ready;
            assert_eq!(toolset("test-user").is_some(), installed);
        } else {
            assert!(toolset("test-user").is_none());
        }
        // The catalog slice builds regardless (stub identity).
        assert_eq!(
            catalog_toolset().get_tool_definitions().len(),
            1,
            "exactly the animation tool"
        );
    }

    /// The confirmation quotes what the user is agreeing to wait for.
    #[test]
    fn confirmation_quotes_scene_resolution_and_local_cost() {
        let prompt = confirmation(
            ANIMATION_TOOL,
            &json!({ "script": "x", "scene": "SquareToCircle", "resolution": "1280x720", "fps": 30 }),
        )
        .expect("the tool is confirmation-gated");
        assert!(prompt.prompt.contains("SquareToCircle"));
        assert!(prompt.prompt.contains("1280x720"));
        assert!(prompt.prompt.contains("30 fps"));
        assert!(prompt.prompt.to_lowercase().contains("tanpa biaya"));
        assert!(confirmation("media_video_fetch", &json!({})).is_none());
    }

    /// `is_tool` is the resolver the Generator definition consults.
    #[test]
    fn is_tool_resolves_the_animation_name_only() {
        assert!(is_tool(ANIMATION_TOOL));
        assert!(!is_tool("media_generate_image"));
        assert!(!is_tool(""));
    }
}
