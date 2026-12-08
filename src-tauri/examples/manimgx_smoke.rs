// Headless smoke test for the ManimGX animation lane (logic::manimgx).
// Exercises the REAL path end to end: runtime provisioning (pinned uv
// download + managed CPython + ManimGX wheel install — cached after the first
// run) → scene render → office-store import of the MP4 + storyboard.
//
// Usage:
//   cargo run --example manimgx_smoke
//   KAWAI_DATA_DIR=/tmp/kawai-manimgx-smoke cargo run --example manimgx_smoke
//   KAWAI_MANIMGX_PROMPT="a square becomes a circle" cargo run --example manimgx_smoke
//
// The runtime lives under the data root's manimgx/ dir, so a second run is
// seconds (no re-download). With no KAWAI_DATA_DIR the headless default
// (<temp>/kawai) is used, like every other smoke. KAWAI_MANIMGX_PROMPT also
// drives the prompt-first lane (scene writer → inspect/repair → render); it
// is opt-in because it spends real model calls.

use futures_util::StreamExt as _;
use kawai_lib::logic::manimgx::{self, RenderEvent, SetupEvent};

fn main() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    rt.block_on(run());
}

const SCENE: &str = r#"
import manimgx as m

class SmokeScene(m.Scene):
    def construct(self) -> None:
        square = m.Square()
        self.play(m.Create(square))
        self.play(m.Transform(square, m.Circle()))
        self.wait()
"#;

async fn drain_setup() -> String {
    let mut stream = Box::pin(manimgx::setup_stream());
    let mut version = None;
    while let Some(event) = stream.next().await {
        match event {
            SetupEvent::Stage { stage, message } => println!("[setup] {stage}: {message}"),
            SetupEvent::Progress { received, total } => println!(
                "[setup] {received} / {total} bytes ({:.0}%)",
                if total > 0 { received as f64 / total as f64 * 100.0 } else { 0.0 }
            ),
            SetupEvent::Log { line } => println!("[setup]   {line}"),
            SetupEvent::Ready { version: v } => {
                println!("[setup] ready: {v}");
                version = Some(v);
            },
            SetupEvent::Error { message } => panic!("setup failed: {message}"),
        }
    }
    version.expect("setup stream must end in Ready")
}

async fn drain_render() -> manimgx::RenderOutcome {
    let request = manimgx::RenderRequest {
        script: SCENE.to_string(),
        resolution: Some("320x180".to_string()),
        fps: Some(10),
        preset: Some("ultrafast".to_string()),
        crf: Some(30),
        scene: None,
    };
    let mut stream = Box::pin(manimgx::render_stream("smoke-user".to_string(), request));
    let mut file_id = None;
    while let Some(event) = stream.next().await {
        match event {
            RenderEvent::Stage { stage, message } => println!("[render] {stage}: {message}"),
            RenderEvent::Log { line } => println!("[render]   {line}"),
            // Only `manimgx_generate` emits script events.
            RenderEvent::Script { .. } => {},
            RenderEvent::Rendered {
                file_id: id,
                file_name,
                storyboard_file_id,
                report,
                duration_seconds,
                resolution,
                fps,
                ..
            } => {
                println!("[render] rendered {file_name} ({report})");
                file_id = Some((id, storyboard_file_id, duration_seconds, resolution, fps));
            },
            RenderEvent::Error { message } => panic!("render failed: {message}"),
        }
    }
    let (id, storyboard, duration, resolution, fps) = file_id.expect("render must end in Rendered");
    println!(
        "[render] video file id {id}, storyboard {:?}, {duration:?} s at {resolution:?} / {fps:?} fps",
        storyboard.as_deref().unwrap_or("-"),
    );
    manimgx::render(
        "smoke-user",
        manimgx::RenderRequest {
            script: SCENE.to_string(),
            resolution: Some("320x180".to_string()),
            fps: Some(10),
            preset: Some("ultrafast".to_string()),
            crf: Some(30),
            scene: None,
        },
    )
    .await
    .expect("the tool path (no stream) must render the same scene")
}

/// Live proof of the prompt-first path (scene writer → inspect/repair → render).
/// Opt-in via `KAWAI_MANIMGX_PROMPT` because it spends one or more real model
/// calls, which the default smoke must not.
async fn drain_generate(prompt: &str) {
    let request = manimgx::RenderRequest {
        script: String::new(),
        resolution: Some("320x180".to_string()),
        fps: Some(10),
        preset: Some("ultrafast".to_string()),
        crf: Some(30),
        scene: None,
    };
    let mut stream = Box::pin(manimgx::generate_stream(
        "smoke-user".to_string(),
        prompt.to_string(),
        request,
    ));
    let mut writes = 0u32;
    let mut rendered = None;
    while let Some(event) = stream.next().await {
        match event {
            RenderEvent::Stage { stage, message } => println!("[generate] {stage}: {message}"),
            RenderEvent::Log { line } => println!("[generate]   {line}"),
            RenderEvent::Script {
                attempt,
                scene,
                compiles,
                layout_ok,
                issues,
                ..
            } => {
                writes += 1;
                println!(
                    "[generate] write {attempt}: scene={scene:?} compiles={compiles} \
                     layout_ok={layout_ok} issues={issues:?}"
                );
            },
            RenderEvent::Rendered {
                file_id,
                file_name,
                report,
                ..
            } => {
                println!("[generate] rendered {file_name} ({report})");
                rendered = Some(file_id);
            },
            RenderEvent::Error { message } => panic!("generate failed: {message}"),
        }
    }
    assert!(writes > 0, "the writer must emit at least one script event");
    let id = rendered.expect("generate must end in Rendered");
    println!("[generate] stored video file id {id}");
}

async fn run() {
    kawai_lib::auth::load_dotenv();

    assert!(manimgx::supported(), "smoke must run on a desktop host");
    let status = manimgx::status();
    println!(
        "[status] supported={} ready={:?} version={:?} error={:?}",
        status.supported, status.ready, status.version, status.error
    );

    let version = drain_setup().await;
    let ready = manimgx::status();
    assert!(ready.ready, "status must answer ready after setup");
    assert_eq!(ready.version.as_deref(), Some(version.as_str()));

    let outcome = drain_render().await;
    assert!(outcome.file_id.starts_with("file_") || !outcome.file_id.is_empty());
    assert!(outcome.scene.as_deref() == Some("SmokeScene"), "scene must be learned from inspect");
    assert!(outcome.layout_ok, "layout must be clean on the smoke scene");
    assert!(outcome.issues.is_empty(), "a clean scene has no layout issues");
    assert!(outcome.storyboard_file_id.is_some(), "storyboard must be stored");
    assert_eq!(
        outcome.storyboard_file_ids.len(),
        1,
        "a short scene writes one storyboard sheet"
    );
    assert_eq!(outcome.resolution.as_deref(), Some("320x180"));
    assert_eq!(outcome.fps, Some(10));

    // The artifacts must be readable back from the office store — the render
    // only counts as done when the Library can serve them.
    let video = std::path::PathBuf::from(
        kawai_office::store::file_path("smoke-user", &outcome.file_id)
            .expect("video readable from the store"),
    );
    let storyboard = std::path::PathBuf::from(
        kawai_office::store::file_path(
            "smoke-user",
            outcome.storyboard_file_id.as_ref().expect("storyboard id"),
        )
        .expect("storyboard readable from the store"),
    );
    println!(
        "[store] video {} ({} bytes), storyboard {} ({} bytes)",
        video.display(),
        std::fs::metadata(&video).map(|m| m.len()).unwrap_or(0),
        storyboard.display(),
        std::fs::metadata(&storyboard).map(|m| m.len()).unwrap_or(0),
    );
    assert!(std::fs::metadata(&video).map(|m| m.len() > 0).unwrap_or(false));

    // Prompt-first lane (opt-in): the writer is a real model call, so only run
    // it when the operator asks for it.
    if let Ok(prompt) = std::env::var("KAWAI_MANIMGX_PROMPT") {
        drain_generate(&prompt).await;
    }
    println!("[manimgx_smoke] OK");
}
