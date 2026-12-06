// Headless smoke for the speech agent tool (features "tts" + "office").
// Exercises the REAL path end-to-end: toolset gate → `speech_synthesize`
// dispatch → on-device Supertonic synthesis → office-store WAV import → the
// flat `speech_audio` envelope the view registries read.
//
// Usage (from src-tauri/):
//   cargo run --features tts,office --example speech_tool_smoke
//   cargo run --features tts,office --example speech_tool_smoke -- "Teks bebas"

fn main() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    rt.block_on(run());
}

async fn run() {
    kawai_lib::auth::load_dotenv();

    // Isolate the smoke's artefact — the office store resolves the data root
    // from the env, so a throwaway dir keeps a real Library untouched.
    let root = std::env::temp_dir().join(format!("kawai-speech-smoke-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("temp data root");
    std::env::set_var("KAWAI_DATA_DIR", &root);

    let text = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "Kawai membacakan kalimat ini dengan suara di perangkat.".into());

    assert!(
        kawai_lib::logic::tts::available(),
        "speech synthesis is not available in this build/host"
    );

    let toolset =
        kawai_lib::logic::tts_tools::toolset("smoke-user").expect("desktop toolset is Some");
    let name = kawai_lib::logic::tts_tools::SPEECH_TOOL;
    assert!(toolset.has_tool(name), "toolset must carry {name}");

    let args = serde_json::json!({ "text": text, "voice": "F2" }).to_string();
    let started = std::time::Instant::now();
    let result = toolset.execute(name, args).await;
    let body = match result.text() {
        Some(body) => body.to_string(),
        None => panic!(
            "{name} failed: {}",
            result.error_message().unwrap_or("no error message")
        ),
    };

    let envelope: serde_json::Value = serde_json::from_str(&body).expect("envelope is JSON");
    assert_eq!(envelope["kind"], "speech_audio");
    let file_id = envelope["fileId"].as_str().expect("fileId");
    let file_name = envelope["fileName"].as_str().expect("fileName");
    assert!(file_name.ends_with(".wav"), "{file_name}");
    assert_eq!(envelope["voice"], "F2");
    assert!(envelope["durationSeconds"].as_f64().unwrap_or(0.0) > 0.0);

    // The envelope must name a file that really landed in the store — read it
    // back through the same seam the file preview uses.
    let (stored, bytes) = kawai_office::store::read_file("smoke-user", file_id)
        .unwrap_or_else(|e| panic!("{file_id} is not in the store: {e}"));
    assert_eq!(stored.original_name, file_name);
    assert_eq!(&bytes[0..4], b"RIFF", "stored audio is not a WAV");

    println!(
        "[speech_tool_smoke] {} in {:.1}s → {} ({file_id}, {} chars, {}s audio, {} bytes)",
        name,
        started.elapsed().as_secs_f32(),
        file_name,
        envelope["characters"],
        envelope["durationSeconds"],
        bytes.len(),
    );
    println!("[speech_tool_smoke] envelope: {envelope}");
}
