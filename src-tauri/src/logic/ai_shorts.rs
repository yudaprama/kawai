//! Versioned editable project contract for the AI Shorts Studio.
//!
//! Project assets are opaque office-library ids; paths never cross this API.

use futures_util::{Stream, StreamExt};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::logic::storyboard::{
    self, MotionRequest, ShotRequest, StoryboardRequest, MAX_SHOTS, MAX_SHOT_CHARS,
};
use crate::logic::video;
use kawai_office::store::{self, ArtifactKind};

pub const PROJECT_VERSION: u32 = 1;
pub const MIN_SHOT_SECONDS: f64 = 0.5;
pub const MAX_SHOT_SECONDS: f64 = 60.0;
pub const MAX_TOTAL_FRAMES: u64 = 86_400;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioProject {
    pub version: u32,
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub voice: String,
    pub shots: Vec<StudioShot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioShot {
    pub name: String,
    pub narration: String,
    /// Planned budget only: the storyboard lane currently uses synthesized WAV duration.
    pub duration_seconds: f64,
    pub image_file_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion: Option<MotionRequest>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectFile {
    pub file_id: String,
    pub file_name: String,
    pub project: StudioProject,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuiltProject {
    pub storyboard: StoryboardRequest,
    /// Encoder rate to use once storyboard returns a manifest file id.
    pub fps: u32,
    /// Shot-plan estimate; final duration follows synthesized narration audio.
    pub planned_total_seconds: f64,
    /// Conservative ceiling computed from planned duration and fps.
    pub planned_total_frames: u64,
}

/// `ai_shorts_project_render` stream events: storyboard stage → video lane
/// events forwarded verbatim → terminal `rendered` / `error`. Same shape as
/// `video::VideoEvent` plus the storyboard artifact ids the studio links.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum RenderEvent {
    #[serde(rename_all = "camelCase")]
    Stage { stage: String, message: String },
    #[serde(rename_all = "camelCase")]
    Storyboard {
        file_id: String,
        file_name: String,
        manifest_file_id: String,
        shots: usize,
        total_seconds: f64,
        issues: Vec<String>,
    },
    #[serde(rename_all = "camelCase")]
    Progress {
        percent: f64,
        frame: u64,
        total_frames: u64,
    },
    #[serde(rename_all = "camelCase")]
    Rendered {
        file_id: String,
        file_name: String,
        storyboard_file_id: String,
        storyboard_file_name: String,
        manifest_file_id: String,
        total_seconds: f64,
        fps: u32,
        width: u32,
        height: u32,
        size_bytes: u64,
        shots: usize,
        motion_shots: usize,
        elapsed_ms: u64,
        issues: Vec<String>,
        note: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Error { message: String },
}

/// Compose one project into a video: validate → `storyboard` (narration,
/// stills, motion) → `video::render_stream` (in-process encode) → MP4 in the
/// Library. Cancellation is the caller's token; dropping the stream aborts the
/// inner video worker (which cancels the encode and sweeps its scratch).
pub fn render_stream(
    user_id: &str,
    project: StudioProject,
    token: CancellationToken,
) -> impl Stream<Item = RenderEvent> {
    let user_id = user_id.to_string();
    async_stream::stream! {
        if !video::supported() {
            yield RenderEvent::Error {
                message: crate::logic::storyboard::UNSUPPORTED_MESSAGE.to_string(),
            };
            return;
        }
        let built = match build(&user_id, &project) {
            Ok(built) => built,
            Err(message) => {
                yield RenderEvent::Error { message };
                return;
            }
        };
        let shot_count = built.storyboard.shots.len();
        yield RenderEvent::Stage {
            stage: "storyboard".to_string(),
            message: format!("menyusun storyboard dan narasi untuk {shot_count} shot"),
        };
        let storyboard_result = tokio::select! {
            result = storyboard::storyboard(&user_id, built.storyboard) => Some(result),
            _ = token.cancelled() => None,
        };
        let Some(storyboard_result) = storyboard_result else {
            return;
        };
        let outcome = match storyboard_result {
            Ok(outcome) => outcome,
            Err(message) => {
                yield RenderEvent::Error { message };
                return;
            }
        };
        yield RenderEvent::Storyboard {
            file_id: outcome.file_id.clone(),
            file_name: outcome.file_name.clone(),
            manifest_file_id: outcome.manifest_file_id.clone(),
            shots: outcome.shots.len(),
            total_seconds: outcome.total_seconds,
            issues: outcome.issues.clone(),
        };
        let request = video::VideoRequest {
            manifest_file_id: outcome.manifest_file_id.clone(),
            fps: Some(built.fps),
        };
        let inner = video::render_stream(&user_id, request, token.clone());
        futures_util::pin_mut!(inner);
        while let Some(event) = inner.next().await {
            match event {
                video::VideoEvent::Stage { stage, message } => {
                    yield RenderEvent::Stage { stage, message };
                }
                video::VideoEvent::Progress { percent, frame, total_frames } => {
                    yield RenderEvent::Progress { percent, frame, total_frames };
                }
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
                    issues: encode_issues,
                    note,
                } => {
                    let mut issues = outcome.issues.clone();
                    issues.extend(encode_issues);
                    yield RenderEvent::Rendered {
                        file_id,
                        file_name,
                        storyboard_file_id: outcome.file_id.clone(),
                        storyboard_file_name: outcome.file_name.clone(),
                        manifest_file_id: outcome.manifest_file_id.clone(),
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
                }
                video::VideoEvent::Error { message } => {
                    yield RenderEvent::Error { message };
                }
            }
        }
    }
}

/// Validate project rules and confirm that each asset is an owned image.
pub fn validate(user_id: &str, project: &StudioProject) -> Result<(f64, u64), String> {
    if project.version != PROJECT_VERSION {
        return Err(format!(
            "unsupported AI Shorts project version {}; supported version is {PROJECT_VERSION}",
            project.version
        ));
    }
    if project.title.trim().is_empty() {
        return Err("project title is required".into());
    }
    if project.title.chars().count() > 120 {
        return Err("project title must be 120 characters or fewer".into());
    }
    if project.width == 0
        || project.height == 0
        || project.width % 2 != 0
        || project.height % 2 != 0
    {
        return Err(
            "resolution must use positive even width and height (required by the video encoder)"
                .into(),
        );
    }
    if project.width > 8192 || project.height > 8192 {
        return Err("resolution cannot exceed 8192 pixels on either side".into());
    }
    if !(8..=60).contains(&project.fps) {
        return Err("fps must be between 8 and 60".into());
    }
    let voice = project.voice.trim();
    if !matches!(
        voice,
        "M1" | "M2" | "M3" | "M4" | "M5" | "F1" | "F2" | "F3" | "F4" | "F5"
    ) {
        return Err("voice must be one of M1–M5 or F1–F5".into());
    }
    if project.shots.is_empty() || project.shots.len() > MAX_SHOTS {
        return Err(format!(
            "project needs 1–{MAX_SHOTS} shots; found {}",
            project.shots.len()
        ));
    }

    let mut total_seconds = 0.0_f64;
    for (index, shot) in project.shots.iter().enumerate() {
        let label = format!("shot {}", index + 1);
        if shot.name.trim().is_empty() {
            return Err(format!("{label}: name is required"));
        }
        if shot.narration.trim().is_empty() {
            return Err(format!("{label}: narration is required"));
        }
        if shot.narration.trim().chars().count() > MAX_SHOT_CHARS {
            return Err(format!("{label}: narration exceeds {MAX_SHOT_CHARS} characters; shorten it before rendering"));
        }
        if !shot.duration_seconds.is_finite()
            || !(MIN_SHOT_SECONDS..=MAX_SHOT_SECONDS).contains(&shot.duration_seconds)
        {
            return Err(format!("{label}: duration must be between {MIN_SHOT_SECONDS} and {MAX_SHOT_SECONDS} seconds"));
        }
        let (_, file) = store::resolve(user_id, &shot.image_file_id)
            .map_err(|e| format!("{label}: image reference is unavailable: {e}"))?;
        if file.ext != "png" && file.ext != "jpg" && file.ext != "jpeg" && file.ext != "webp" {
            return Err(format!(
                "{label}: {} is not a supported still image",
                file.original_name
            ));
        }
        if let Some(overlay_id) = shot
            .motion
            .as_ref()
            .and_then(|motion| motion.overlay_file_id.as_deref())
        {
            let (_, overlay) = store::resolve(user_id, overlay_id)
                .map_err(|e| format!("{label}: overlay reference is unavailable: {e}"))?;
            if !matches!(overlay.ext.as_str(), "png" | "jpg" | "jpeg" | "webp") {
                return Err(format!(
                    "{label}: {} is not a supported overlay image",
                    overlay.original_name
                ));
            }
        }
        total_seconds += shot.duration_seconds;
        if !total_seconds.is_finite() {
            return Err("planned total duration is too large".into());
        }
    }
    let total_frames_f = (total_seconds * f64::from(project.fps)).ceil();
    if total_frames_f > MAX_TOTAL_FRAMES as f64 {
        return Err(format!("planned video exceeds the {MAX_TOTAL_FRAMES}-frame limit; reduce shot durations or fps"));
    }
    Ok((total_seconds, total_frames_f as u64))
}

/// One deterministic translator used by every caller that turns project state
/// into the existing storyboard and video lane contracts. Planned durations
/// validate a budget only; current storyboard output timing follows generated WAVs.
pub fn build(user_id: &str, project: &StudioProject) -> Result<BuiltProject, String> {
    let (planned_total_seconds, planned_total_frames) = validate(user_id, project)?;
    let storyboard = storyboard_request(project);
    Ok(BuiltProject {
        storyboard,
        fps: project.fps,
        planned_total_seconds,
        planned_total_frames,
    })
}

fn storyboard_request(project: &StudioProject) -> StoryboardRequest {
    StoryboardRequest {
        shots: project
            .shots
            .iter()
            .map(|shot| ShotRequest {
                name: Some(shot.name.trim().to_string()),
                narration: shot.narration.trim().to_string(),
                image_file_id: Some(shot.image_file_id.clone()),
                motion: shot.motion.clone(),
                ..ShotRequest::default()
            })
            .collect(),
        name: Some(project.title.trim().to_string()),
        resolution: Some(format!("{}x{}", project.width, project.height)),
        voice: Some(project.voice.trim().to_string()),
    }
}

pub fn save(
    user_id: &str,
    project: StudioProject,
    file_id: Option<&str>,
) -> Result<ProjectFile, String> {
    validate(user_id, &project)?;
    let bytes = serde_json::to_vec(&project).map_err(|e| format!("serialize project: {e}"))?;
    let file = match file_id {
        Some(id) => {
            let (_, existing) = store::resolve(user_id, id)?;
            if existing.ext != "json" || existing.manifest.source_tool != "ai_shorts_project" {
                return Err("file id is not a saved AI Shorts project".into());
            }
            store::overwrite_file(user_id, id, &bytes, None)?;
            store::resolve(user_id, id)?.1
        }
        None => store::import_as(
            user_id,
            &format!(
                "{}.ai-shorts.json",
                store::sanitize_component(project.title.trim())
            ),
            &bytes,
            ArtifactKind::Document,
            "ai_shorts_project",
            None,
        )?,
    };
    Ok(ProjectFile {
        file_id: file.id,
        file_name: file.original_name,
        project,
    })
}

pub fn load(user_id: &str, file_id: &str) -> Result<ProjectFile, String> {
    let (path, file) = store::resolve(user_id, file_id)?;
    if file.ext != "json" || file.manifest.source_tool != "ai_shorts_project" {
        return Err("file id is not a saved AI Shorts project".into());
    }
    let bytes = std::fs::read(path).map_err(|e| format!("read project: {e}"))?;
    let project: StudioProject =
        serde_json::from_slice(&bytes).map_err(|e| format!("invalid saved project JSON: {e}"))?;
    validate(user_id, &project)?;
    Ok(ProjectFile {
        file_id: file.id,
        file_name: file.original_name,
        project,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versioned_project_round_trips_and_maps_deterministically() {
        let project = StudioProject {
            version: PROJECT_VERSION,
            title: "Vertical launch".into(),
            width: 360,
            height: 640,
            fps: 30,
            voice: "F2".into(),
            shots: vec![StudioShot {
                name: "Opening".into(),
                narration: "A new day begins.".into(),
                duration_seconds: 2.25,
                image_file_id: "owned-image".into(),
                motion: None,
            }],
        };
        let json = serde_json::to_string(&project).unwrap();
        let restored: StudioProject = serde_json::from_str(&json).unwrap();
        assert_eq!(serde_json::to_string(&restored).unwrap(), json);
        assert_eq!(restored.version, PROJECT_VERSION);
        assert_eq!(restored.width, 360);
        assert_eq!(restored.height, 640);

        let first = storyboard_request(&restored);
        let second = storyboard_request(&restored);
        assert_eq!(
            serde_json::to_string(&first).unwrap(),
            serde_json::to_string(&second).unwrap()
        );
        assert_eq!(first.resolution.as_deref(), Some("360x640"));
        assert_eq!(first.name.as_deref(), Some("Vertical launch"));
        assert_eq!(first.shots[0].image_file_id.as_deref(), Some("owned-image"));
        assert_eq!(first.shots[0].narration, "A new day begins.");
    }

    #[test]
    fn render_events_serialize_as_tagged_camel_case() {
        let events = vec![
            RenderEvent::Stage {
                stage: "storyboard".into(),
                message: "menyusun storyboard".into(),
            },
            RenderEvent::Storyboard {
                file_id: "doc_1".into(),
                file_name: "index.md".into(),
                manifest_file_id: "doc_2".into(),
                shots: 2,
                total_seconds: 4.5,
                issues: vec![],
            },
            RenderEvent::Progress {
                percent: 0.5,
                frame: 24,
                total_frames: 48,
            },
            RenderEvent::Rendered {
                file_id: "vid_1".into(),
                file_name: "launch.mp4".into(),
                storyboard_file_id: "doc_1".into(),
                storyboard_file_name: "index.md".into(),
                manifest_file_id: "doc_2".into(),
                total_seconds: 4.5,
                fps: 30,
                width: 720,
                height: 1280,
                size_bytes: 1024,
                shots: 2,
                motion_shots: 1,
                elapsed_ms: 900,
                issues: vec!["shot 2: gerak gagal".into()],
                note: None,
            },
            RenderEvent::Error {
                message: "gagal".into(),
            },
        ];
        let json: Vec<serde_json::Value> = events
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .collect();
        assert_eq!(json[0]["type"], "stage");
        assert_eq!(json[0]["stage"], "storyboard");
        assert_eq!(json[1]["type"], "storyboard");
        assert_eq!(json[1]["manifestFileId"], "doc_2");
        assert_eq!(json[2]["type"], "progress");
        assert_eq!(json[2]["totalFrames"], 48);
        assert_eq!(json[3]["type"], "rendered");
        assert_eq!(json[3]["storyboardFileId"], "doc_1");
        assert_eq!(json[3]["storyboardFileName"], "index.md");
        assert_eq!(json[3]["motionShots"], 1);
        assert_eq!(json[3]["sizeBytes"], 1024);
        assert_eq!(json[4]["type"], "error");
        assert_eq!(json[4]["message"], "gagal");
    }

    #[test]
    fn invalid_scalar_contracts_are_actionable() {
        let mut project = StudioProject {
            version: PROJECT_VERSION,
            title: "Bad project".into(),
            width: 360,
            height: 640,
            fps: 24,
            voice: "M1".into(),
            shots: vec![StudioShot {
                name: "Only".into(),
                narration: "hello".into(),
                duration_seconds: 1.0,
                image_file_id: "opaque-id".into(),
                motion: None,
            }],
        };
        project.fps = 7;
        let error = validate("user", &project).unwrap_err();
        assert!(error.contains("fps must be between 8 and 60"));
        project.fps = 24;
        project.shots[0].duration_seconds = f64::NAN;
        assert!(validate("user", &project)
            .unwrap_err()
            .contains("duration must be between"));
        assert!(build("user", &project).is_err());
    }

    #[test]
    fn library_assets_build_and_project_round_trips() {
        let user_id = format!("ai-shorts-test-{}", std::process::id());
        let image = store::import_as(
            &user_id,
            "shot.png",
            b"test image bytes",
            ArtifactKind::Image,
            "ai_shorts_test",
            None,
        )
        .unwrap();
        let project = StudioProject {
            version: PROJECT_VERSION,
            title: "Test project".into(),
            width: 360,
            height: 640,
            fps: 30,
            voice: "F2".into(),
            shots: vec![StudioShot {
                name: "Opening".into(),
                narration: "Hello there.".into(),
                duration_seconds: 2.25,
                image_file_id: image.id.clone(),
                motion: None,
            }],
        };

        let built = build(&user_id, &project).unwrap();
        assert_eq!(built.storyboard.resolution.as_deref(), Some("360x640"));
        assert_eq!(
            built.storyboard.shots[0].image_file_id.as_deref(),
            Some(image.id.as_str())
        );
        assert_eq!(built.planned_total_frames, 68);

        let saved = save(&user_id, project.clone(), None).unwrap();
        assert_eq!(
            load(&user_id, &saved.file_id).unwrap().project.title,
            project.title
        );
        let mut updated = project;
        updated.title = "Updated project".into();
        save(&user_id, updated.clone(), Some(&saved.file_id)).unwrap();
        assert_eq!(
            load(&user_id, &saved.file_id).unwrap().project.title,
            updated.title
        );
        assert!(load("ai-shorts-other-user", &saved.file_id).is_err());

        let (image_path, _) = store::resolve(&user_id, &image.id).unwrap();
        store::delete_file(&user_id, &image_path, &image.id).unwrap();
        let (project_path, _) = store::resolve(&user_id, &saved.file_id).unwrap();
        store::delete_file(&user_id, &project_path, &saved.file_id).unwrap();
    }

    #[test]
    fn unavailable_shot_asset_is_rejected() {
        let user_id = format!("ai-shorts-ownership-{}", std::process::id());
        let image = store::import_as(
            &user_id,
            "shot.png",
            b"test image bytes",
            ArtifactKind::Image,
            "ai_shorts_test",
            None,
        )
        .unwrap();
        let mut project = StudioProject {
            version: PROJECT_VERSION,
            title: "Asset validation".into(),
            width: 360,
            height: 640,
            fps: 24,
            voice: "M1".into(),
            shots: vec![StudioShot {
                name: "Only".into(),
                narration: "hello".into(),
                duration_seconds: 1.0,
                image_file_id: image.id.clone(),
                motion: Some(MotionRequest {
                    kind: "transform".into(),
                    overlay_file_id: Some("unavailable-overlay".into()),
                    ..MotionRequest::default()
                }),
            }],
        };
        assert!(validate(&user_id, &project)
            .unwrap_err()
            .contains("overlay reference is unavailable"));

        project.shots[0].image_file_id = "unavailable-shot".into();
        assert!(validate(&user_id, &project)
            .unwrap_err()
            .contains("image reference is unavailable"));
        assert!(validate("ai-shorts-another-user", &project)
            .unwrap_err()
            .contains("image reference is unavailable"));

        let (path, _) = store::resolve(&user_id, &image.id).unwrap();
        store::delete_file(&user_id, &path, &image.id).unwrap();
    }
}
