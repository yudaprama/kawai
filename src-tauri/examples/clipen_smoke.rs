// Headless smoke for the vector-drafting agent tool (feature "clipen").
//
// Exercises the REAL path end-to-end: the generator toolset merge → the
// `media_vector_draw` dispatch → the Clipen engine → the export landing in the
// office store → the flat `media_vector` envelope. Then the second input mode:
// a stored `.svg` as the base document (format conversion), and the lane's
// safety contracts (a script cannot `load("...")`; an unsupported format is
// refused).
//
// Usage (from src-tauri/):
//   cargo run --features clipen --example clipen_smoke

async fn dispatch(args: serde_json::Value) -> serde_json::Value {
    let toolset =
        kawai_lib::logic::civitai_tools::toolset("smoke-user").expect("toolset is Some");
    let name = kawai_lib::logic::clipen_tools::DRAW_TOOL;
    let result = toolset.execute(name, args.to_string()).await;
    let body = match result.text() {
        Some(body) => body.to_string(),
        None => panic!(
            "{name} failed: {}",
            result.error_message().unwrap_or("no error message")
        ),
    };
    let envelope: serde_json::Value = serde_json::from_str(&body).expect("envelope is JSON");
    assert_eq!(envelope["kind"], "media_vector");
    envelope
}

#[tokio::main]
async fn main() {
    kawai_lib::auth::load_dotenv();

    // The office store resolves the data root from the env, so a throwaway dir
    // keeps a real Library untouched.
    let root = std::env::temp_dir().join(format!("kawai-clipen-smoke-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("temp data root");
    std::env::set_var("KAWAI_DATA_DIR", &root);

    assert!(
        kawai_lib::logic::clipen::supported(),
        "the drafting lane is not available in this build/host"
    );

    // The REAL agent toolset — the merge point, not the lane alone.
    let toolset =
        kawai_lib::logic::civitai_tools::toolset("smoke-user").expect("toolset is Some");
    assert!(
        toolset.has_tool(kawai_lib::logic::clipen_tools::DRAW_TOOL),
        "toolset must carry {}",
        kawai_lib::logic::clipen_tools::DRAW_TOOL
    );

    // ── 1. an authored drawing → svg ───────────────────────────────────────
    let envelope = dispatch(serde_json::json!({
        "script": "r = rect(120, 80)\nc = circle(40) | move(60, 40)\nshape = r | union(c)",
        "name": "plate",
    }))
    .await;
    assert_eq!(envelope["ok"], true, "issues: {}", envelope["issues"]);
    assert_eq!(envelope["engine"], "Clipen");
    assert_eq!(envelope["format"], "svg");
    let file_id = envelope["fileId"].as_str().expect("fileId").to_string();
    let (stored, bytes) = kawai_office::store::read_file("smoke-user", &file_id)
        .unwrap_or_else(|e| panic!("{file_id} is not in the store: {e}"));
    assert!(bytes.starts_with(b"<?xml") || bytes.starts_with(b"<svg"), "svg magic");
    assert_eq!(stored.bytes as usize, bytes.len());
    println!(
        "[clipen_smoke] plate.svg: {} bytes, {} ms",
        bytes.len(),
        envelope["elapsedMs"]
    );

    // ── 2. raster: the missing dimension follows the artboard ──────────────
    let envelope = dispatch(serde_json::json!({
        "script": "r = rect(240, 160)",
        "format": "png",
        "height": 1024,
        "name": "plate",
    }))
    .await;
    assert_eq!(envelope["ok"], true, "issues: {}", envelope["issues"]);
    let (_, png) = kawai_office::store::read_file(
        "smoke-user",
        envelope["fileId"].as_str().expect("fileId"),
    )
    .expect("png is stored");
    assert_eq!(&png[0..4], b"\x89PNG", "PNG magic");
    println!(
        "[clipen_smoke] plate.png on a 240x160 artboard at height=1024: {} bytes",
        png.len()
    );

    // ── 3. a stored svg as the base document (format conversion) ───────────
    let envelope = dispatch(serde_json::json!({ "fileId": file_id, "format": "pdf" }))
    .await;
    assert_eq!(envelope["ok"], true, "issues: {}", envelope["issues"]);
    assert_eq!(envelope["imported"], "plate.svg");
    assert_eq!(envelope["script"], "");
    println!(
        "[clipen_smoke] plate.svg → pdf conversion, {} ms",
        envelope["elapsedMs"]
    );

    // ── 4. the safety contracts ────────────────────────────────────────────
    let toolset =
        kawai_lib::logic::civitai_tools::toolset("smoke-user").expect("toolset is Some");
    let refused = toolset
        .execute(
            kawai_lib::logic::clipen_tools::DRAW_TOOL,
            serde_json::json!({ "script": "x = load(\"/etc/passwd\")" }).to_string(),
        )
        .await;
    assert!(
        refused
            .error_message()
            .unwrap_or_default()
            .contains("DISABLED"),
        "a filesystem load must be refused: {:?}",
        refused.error_message()
    );
    let refused = toolset
        .execute(
            kawai_lib::logic::clipen_tools::DRAW_TOOL,
            serde_json::json!({ "script": "r = rect(10, 10)", "format": "fig" }).to_string(),
        )
        .await;
    assert!(
        refused
            .error_message()
            .unwrap_or_default()
            .contains("unsupported format"),
        "an unknown format must be refused: {:?}",
        refused.error_message()
    );
    println!("[clipen_smoke] load() refused, unknown format refused ✓");
}
