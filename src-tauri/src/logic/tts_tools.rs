//! The speech-synthesis agent tool — `speech_synthesize`.
//!
//! Turns text into a WAV that lands in the office Library (so the user can
//! play, download or attach it) with the SAME on-device Supertonic engine the
//! Workbench's "Listen" control uses (`logic::tts`). No cloud call, no keys,
//! no spend: the only cost is a few seconds of device CPU.
//!
//! Reachability: this tool is deliberately absent from the planner tool
//! catalog (`catalog-seed` skips the TTS/MNN link on purpose), so the planner
//! learns about it through the always-visible core-tool schemas in
//! `supervisor::plan_core_tools`. Without that entry the tool would exist in
//! the registry and never be planned — the silently-dead-tool failure.
//!
//! Not on iOS/web at RUNTIME: `release-android` aliases `release-desktop`, so a
//! feature flag cannot express the platform rule. [`toolset`] answers `None`
//! wherever [`crate::logic::tts::available`] is false.

use kawai_tools::{terr, AgentTool, ToolError, ToolSet};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::logic::tts;

/// Registration + model-facing name.
pub const SPEECH_TOOL: &str = "speech_synthesize";

/// Arguments (camelCase on the wire, per the repo's tool convention).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SpeechArgs {
    /// The text to read out. Markdown is read literally — callers pass prose.
    pub text: String,
    /// Voice id `M1`–`M5` / `F1`–`F5`; default `M1`.
    pub voice: Option<String>,
    /// Playback speed as a real multiplier: 2.0 = twice as fast, 0.5 = half
    /// speed, 1.0 = normal. Converted to the engine's `length_scale` (which
    /// runs the other way) inside [`SpeechSynthesizeTool::call`].
    pub speed: Option<f32>,
}

pub struct SpeechSynthesizeTool {
    user_id: String,
}

impl AgentTool for SpeechSynthesizeTool {
    const NAME: &'static str = SPEECH_TOOL;
    type Args = SpeechArgs;
    type Output = String;
    type Error = ToolError;

    fn description(&self) -> String {
        format!(
            "Read text out loud: synthesize a WAV audio file with the local neural TTS engine \
             (language auto-detected, no cloud call, no cost) and save it to the Library. \
             Returns the file id so the caller can play or link it. Voices: {} ({} male, {} \
             female); `speed` is a playback multiplier (2.0 is twice as fast). Use it when \
             the user asks for audio, a voice note, or a spoken version of a text; the audio is \
             capped at {} characters — longer input is cut at the last complete sentence.",
            tts::VOICES.join(", "),
            "M1–M5",
            "F1–F5",
            tts::MAX_TEXT_CHARS,
        )
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "text": {
                    "type": "string",
                    "description": "The text to read out loud. Plain prose reads best — strip markdown syntax, tables and code blocks first."
                },
                "voice": {
                    "type": "string",
                    "description": "Voice id. Default M1.",
                    "enum": tts::VOICES.iter().copied().collect::<Vec<_>>()
                },
                "speed": {
                    "type": "number",
                    "description": "Playback speed multiplier: 2.0 is twice as fast, 0.5 is half speed. Default 1.0."
                }
            },
            "required": ["text"]
        })
    }

    fn produces(&self) -> Vec<String> {
        vec!["file".into()]
    }

    async fn call(&self, args: SpeechArgs) -> Result<String, ToolError> {
        if !tts::available() {
            return Err(terr("speech synthesis is not available on this device"));
        }
        let voice = tts::normalize_voice(args.voice.as_deref());
        let (text, truncated) = tts::truncate_for_speech(args.text.trim());
        if text.trim().is_empty() {
            return Err(terr("nothing to read: `text` is empty"));
        }

        let voice_id = voice.clone().unwrap_or_else(|| "M1".to_string());
        let length_scale = length_scale_for(args.speed);
        let (samples, sample_rate) = tts::synthesize(&text, voice.as_deref(), length_scale)
            .await
            .map_err(|e| terr(e.to_string()))?;
        let wav = tts::pcm_to_wav(&samples, sample_rate);
        let seconds = samples.len() as f64 / sample_rate.max(1) as f64;

        let slug = slugify(&text);
        let file_name = format!("speech-{slug}.wav");
        let file = kawai_office::store::import_as(
            &self.user_id,
            &file_name,
            &wav,
            kawai_office::store::ArtifactKind::Audio,
            SPEECH_TOOL,
            None,
        )
        .map_err(terr)?;

        Ok(envelope(&Envelope {
            file_id: file.id,
            file_name: file.original_name,
            voice: voice_id,
            language: supertonic::detect_lang(&text).to_string(),
            sample_rate,
            seconds,
            characters: text.chars().count(),
            truncated,
        }))
    }
}

/// Everything the envelope reports, kept in one struct so the test can prove
/// the shape without running the engine.
struct Envelope {
    file_id: String,
    file_name: String,
    voice: String,
    language: String,
    sample_rate: u32,
    seconds: f64,
    characters: usize,
    truncated: bool,
}

/// The flat, `kind`-tagged envelope both view registries read (`speech_audio`).
fn envelope(e: &Envelope) -> String {
    let mut body = json!({
        "kind": "speech_audio",
        "fileId": e.file_id,
        "fileName": e.file_name,
        "voice": e.voice,
        "language": e.language,
        "sampleRate": e.sample_rate,
        "durationSeconds": (e.seconds * 10.0).round() / 10.0,
        "characters": e.characters,
        "note": if e.truncated {
            "Saved to the Library. The text was longer than the speech limit, so only the beginning was read."
        } else {
            "Saved to the Library."
        },
    });
    if let Value::Object(map) = &mut body {
        if e.truncated {
            map.insert("truncated".into(), Value::Bool(true));
        }
    }
    body.to_string()
}

/// Map the tool's playback multiplier onto the engine's `length_scale`, which
/// runs the other way (higher = slower). Clamped so a wild value cannot ask
/// the engine for a 10-minute read of one word, or for zero-length audio.
fn length_scale_for(speed: Option<f32>) -> Option<f32> {
    let speed = speed?;
    if !speed.is_finite() || speed <= 0.0 {
        return None;
    }
    Some((1.0 / speed.clamp(0.25, 4.0)).clamp(0.25, 4.0))
}

/// A short, filename-safe stem from the spoken text.
fn slugify(text: &str) -> String {
    let mut out = String::with_capacity(32);
    for word in text.split_whitespace().take(8) {
        if !out.is_empty() {
            out.push('-');
        }
        for ch in word.chars() {
            if ch.is_alphanumeric() {
                out.extend(ch.to_lowercase());
            }
        }
    }
    let trimmed: String = out.trim_matches('-').chars().take(48).collect();
    if trimmed.is_empty() {
        "audio".to_string()
    } else {
        trimmed
    }
}

/// The office agent's speech slice, or `None` where synthesis cannot run
/// (mobile, web, dev builds without the feature).
pub fn toolset(user_id: &str) -> Option<ToolSet> {
    if !tts::available() {
        return None;
    }
    let mut set = ToolSet::default();
    set.add_tool(SpeechSynthesizeTool {
        user_id: user_id.to_string(),
    });
    Some(set)
}

pub fn is_tool(name: &str) -> bool {
    name == SPEECH_TOOL
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_surface_is_flat_kind_tagged_and_free() {
        let tool = SpeechSynthesizeTool {
            user_id: "test-user".to_string(),
        };
        assert_eq!(<SpeechSynthesizeTool as AgentTool>::NAME, SPEECH_TOOL);
        // Local + free + seconds-long: no money moves, so no approval gate.
        assert!(!tool.requires_confirmation());
        assert_eq!(tool.produces(), vec!["file".to_string()]);
        let description = tool.description();
        assert!(description.contains("WAV"), "{description}");
        assert!(description.contains("Library"), "{description}");
        // The tool tells the model the same cap the engine enforces.
        assert!(description.contains(&tts::MAX_TEXT_CHARS.to_string()), "{description}");

        let schema = tool.parameters();
        assert_eq!(schema["required"], json!(["text"]));
        let voices = schema["properties"]["voice"]["enum"].as_array().expect("voice enum");
        assert_eq!(voices.len(), tts::VOICES.len());
    }

    #[test]
    fn envelope_is_flat_kind_tagged_and_reports_truncation() {
        let body: Value = serde_json::from_str(&envelope(&Envelope {
            file_id: "f1".into(),
            file_name: "speech-halo-dunia.wav".into(),
            voice: "F2".into(),
            language: "ind".into(),
            sample_rate: 24_000,
            seconds: 1.234,
            characters: 12,
            truncated: false,
        }))
        .expect("valid json");
        assert_eq!(body["kind"], "speech_audio");
        assert_eq!(body["fileId"], "f1");
        assert_eq!(body["voice"], "F2");
        assert_eq!(body["durationSeconds"], 1.2);
        assert!(body.get("truncated").is_none());

        let cut: Value = serde_json::from_str(&envelope(&Envelope {
            file_id: "f2".into(),
            file_name: "speech-long.wav".into(),
            voice: "M1".into(),
            language: "eng".into(),
            sample_rate: 24_000,
            seconds: 60.0,
            characters: tts::MAX_TEXT_CHARS,
            truncated: true,
        }))
        .expect("valid json");
        assert_eq!(cut["truncated"], true);
    }

    #[test]
    fn slug_is_filename_safe_and_bounded() {
        assert_eq!(slugify("Halo, dunia!"), "halo-dunia");
        assert_eq!(slugify("   "), "audio");
        assert_eq!(slugify("../../../etc/passwd"), "etcpasswd");
        assert!(slugify(&"kata ".repeat(50)).len() <= 48);
    }

    /// `speed` is a real multiplier (higher = faster), so it must map to a
    /// SMALLER engine length scale — the engine's own axis runs backwards.
    #[test]
    fn speed_is_a_forward_multiplier() {
        assert_eq!(length_scale_for(None), None);
        assert_eq!(length_scale_for(Some(1.0)), Some(1.0));
        assert_eq!(length_scale_for(Some(2.0)), Some(0.5));
        assert_eq!(length_scale_for(Some(0.5)), Some(2.0));
        // Wild / nonsense values clamp instead of reaching the engine.
        assert_eq!(length_scale_for(Some(0.0)), None);
        assert_eq!(length_scale_for(Some(-1.0)), None);
        assert_eq!(length_scale_for(Some(f32::NAN)), None);
        assert_eq!(length_scale_for(Some(1e9)), Some(0.25));
        assert_eq!(length_scale_for(Some(0.001)), Some(4.0));
    }

    /// The toolset gate never fails open in the wrong direction: it exists
    /// exactly when the engine does.
    #[test]
    fn toolset_follows_engine_availability() {
        assert_eq!(toolset("test-user").is_some(), tts::available());
        assert!(is_tool(SPEECH_TOOL));
        assert!(!is_tool("media_animation_render"));
    }
}
