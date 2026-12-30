// Headless smoke for Vibe director mode with a REAL model (cloud pool first,
// on-device Gemma 4 last). Proves the director/worker protocol end-to-end:
// spawn a worker → worker edits the real workspace → director verifies with a
// read tool → final answer + terminal frame.
//
// Usage (from src-tauri/):
//   cargo run --example code_vibe_smoke --features litert,code
//   cargo run --example code_vibe_smoke --features litert,code -- "/abs/workspace" "custom goal"
//
// Opt-in, not CI-gated (needs a real provider/model, same family as remote_smoke).
use std::path::PathBuf;

use futures_util::StreamExt;
use kawai_lib::logic::code_run::CodeRunEvent;
use kawai_lib::logic::code_vibe::run_director;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

const DEFAULT_GOAL: &str = "Create hello.txt containing exactly 'hello from vibe', then verify its contents by reading hello.txt.";

fn main() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    rt.block_on(run());
    kawai_telemetry::shutdown();
}

async fn run() {
    kawai_lib::auth::load_dotenv();
    kawai_telemetry::init();
    tracing::info!(component = "code_vibe_smoke", "smoke run started");

    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = match args.first() {
        Some(path) if path.starts_with('/') => PathBuf::from(path),
        _ => std::env::temp_dir().join(format!("kawai-vibe-smoke-{}", std::process::id())),
    };
    let goal = args.get(1).cloned().unwrap_or_else(|| DEFAULT_GOAL.to_string());
    std::fs::create_dir_all(&root).expect("create workspace");
    println!(
        "[code_vibe_smoke] workspace {} · goal: {goal}",
        root.display()
    );

    let mut stream = Box::pin(run_director(
        "vibe_smoke",
        root.clone(),
        goal,
        Some(8),
        CancellationToken::new(),
    ));

    let mut saw_spawn = false;
    let mut spawn_ok = false;
    let mut saw_verify_read = false;
    let mut worker_verified_files: Vec<String> = Vec::new();
    let mut saw_answer = false;
    let mut finished = false;
    let mut error: Option<String> = None;

    while let Some(event) = stream.next().await {
        match event {
            CodeRunEvent::Started { tier, max_rounds, .. } => {
                println!("[code_vibe_smoke] started · tier={tier} · max_rounds={max_rounds}");
                assert_eq!(tier, "vibe");
            }
            CodeRunEvent::Round { index, max_rounds } => {
                println!("[code_vibe_smoke] round {index}/{max_rounds}");
            }
            CodeRunEvent::TextDelta { text } => print!("{text}"),
            CodeRunEvent::Thinking { text } => {
                println!("[code_vibe_smoke] thinking ({} chars)", text.chars().count());
            }
            CodeRunEvent::VibeProgress { worker, kind, text } => {
                println!("[code_vibe_smoke] worker {worker} · {kind} · {}", text.chars().take(120).collect::<String>());
            }
            CodeRunEvent::ToolCall { tool, intent, .. } => {
                println!("[code_vibe_smoke] call {tool}{}", intent.map(|i| format!(" ({i})")).unwrap_or_default());
                if tool == "vibe_spawn" {
                    saw_spawn = true;
                }
            }
            CodeRunEvent::ToolResult { tool, ok, output, .. } => {
                let kind = serde_json::from_str::<Value>(&output)
                    .ok()
                    .and_then(|v| v.get("kind").and_then(|k| k.as_str()).map(str::to_string));
                println!("[code_vibe_smoke] result {tool} · ok={ok} · kind={kind:?}");
                if kind.as_deref() == Some("code_vibe_spawn") {
                    spawn_ok = ok;
                }
                if matches!(kind.as_deref(), Some("code_vibe_spawn" | "code_vibe_send")) {
                    if let Ok(env) = serde_json::from_str::<Value>(&output) {
                        if let Some(files) = env.get("verifiedFiles").and_then(|v| v.as_array()) {
                            worker_verified_files.extend(files.iter().filter_map(|f| f.as_str().map(str::to_string)));
                        }
                    }
                }
                if matches!(tool.as_str(), "code_read" | "code_grep" | "code_outline") && ok {
                    saw_verify_read = true;
                }
            }
            CodeRunEvent::Answer { text } => {
                saw_answer = true;
                println!("[code_vibe_smoke] answer: {}", text.chars().take(300).collect::<String>());
            }
            CodeRunEvent::Compacted { summarized } => {
                println!("[code_vibe_smoke] compacted {summarized} steps");
            }
            CodeRunEvent::Finished {
                stop_reason,
                rounds,
                tool_calls,
                files,
                elapsed_ms,
                input_tokens,
                output_tokens,
            } => {
                finished = true;
                println!(
                    "[code_vibe_smoke] finished · {stop_reason} · {rounds} rounds · {tool_calls} tools · {:?} · {elapsed_ms} ms · {input_tokens}+{output_tokens} tok",
                    files
                );
                assert_eq!(stop_reason, "answered", "director did not settle with an answer");
            }
            CodeRunEvent::Error { message } => {
                error = Some(message.clone());
                println!("[code_vibe_smoke] ERROR: {message}");
            }
            _ => {}
        }
    }

    assert!(error.is_none(), "director errored: {error:?}");
    assert!(finished, "stream ended without a Finished frame");
    assert!(saw_spawn, "director never called vibe_spawn");
    assert!(spawn_ok, "worker spawn did not settle successfully");
    assert!(
        saw_verify_read || worker_verified_files.iter().any(|f| f.ends_with("hello.txt")),
        "neither the director nor the worker verified hello.txt with a read tool (worker verified: {worker_verified_files:?})"
    );
    assert!(saw_answer, "director never answered");
    let hello = root.join("hello.txt");
    let content = std::fs::read_to_string(&hello).expect("worker's hello.txt exists in the real workspace");
    assert!(content.contains("hello from vibe"), "unexpected hello.txt: {content:?}");
    println!("[code_vibe_smoke] PASS — worker edited the real workspace and the director verified it");

    // Give the agento11y export worker time to POST before process exit.
    std::thread::sleep(std::time::Duration::from_secs(3));
}
