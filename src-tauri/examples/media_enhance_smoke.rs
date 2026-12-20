// Headless smoke for the still-image enhance lane (features "vision-ai").
//
// Exercises the REAL chain end-to-end: the generator toolset merge →
// `media_enhance` over a Library still → one restored PNG through on-device
// MNN inference. The committed portrait fixture (a real photograph) is
// imported into the office store, enhanced at Auto (twice) through the merged
// toolset, and the stored PNG is decoded back: geometry, opaque pixels. A
// second pass asks for scale 1.0 (restore at its own size) and a third runs
// the op directly with a named output. Then the contracts: a bogus file id, a
// non-still Library file, and an absurd scale (clamped to the limit, never
// past 2K) are all answered with a message naming the problem.
//
// Usage (from src-tauri/):
//   cargo run --example media_enhance_smoke --features vision-ai
//
// Model: `tests/fixtures/realesr-general-x4v3.mnn` (sha256-pinned), pointed
// at the lane through KAWAI_ENHANCE_MODEL — no network, no download.

use kawai_office::store::{self, ArtifactKind};
use kawai_tools::ToolSet;

async fn dispatch(
    toolset: &ToolSet,
    name: &str,
    args: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let result = toolset.execute(name, args.to_string()).await;
    if let Some(body) = result.text() {
        let envelope: serde_json::Value = serde_json::from_str(body).expect("envelope is JSON");
        return Ok(envelope);
    }
    Err(result
        .error_message()
        .unwrap_or("no error message")
        .to_string())
}

fn expect(envelope: &serde_json::Value, key: &str) -> serde_json::Value {
    envelope
        .get(key)
        .filter(|v| !v.is_null())
        .unwrap_or_else(|| panic!("{key} missing in {envelope}"))
        .clone()
}

#[tokio::main]
async fn main() {
    let root =
        std::env::temp_dir().join(format!("kawai-media-enhance-smoke-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("temp data root");
    std::env::set_var("KAWAI_DATA_DIR", &root);
    let model = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/realesr-general-x4v3.mnn");
    std::env::set_var("KAWAI_ENHANCE_MODEL", &model);

    assert!(
        kawai_lib::logic::media_enhance::supported(),
        "the enhance lane is not available in this build/host (needs vision-ai)"
    );

    let user = "smoke-user";
    let portrait = store::import_as(
        user,
        "cutout-portrait.jpg",
        &std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/cutout-portrait.jpg"),
        )
        .expect("portrait fixture"),
        ArtifactKind::Image,
        "smoke",
        None,
    )
    .expect("import portrait");

    // The REAL agent toolset — the merge point, not the lane alone.
    let toolset = kawai_lib::logic::civitai_tools::toolset(user).expect("toolset is Some");
    assert!(
        toolset.has_tool(kawai_lib::logic::media_enhance_tools::ENHANCE_TOOL),
        "toolset must carry media_enhance"
    );
    println!("[media_enhance_smoke] toolset carries media_enhance");

    // 1. the tool path: Auto (twice) through the merged toolset.
    let envelope = dispatch(
        &toolset,
        kawai_lib::logic::media_enhance_tools::ENHANCE_TOOL,
        serde_json::json!({ "fileId": portrait.id }),
    )
    .await
    .expect("enhance");
    assert_eq!(envelope["kind"], "media_enhance", "{envelope}");
    assert_eq!(envelope["lane"], "vision", "{envelope}");
    assert_eq!(envelope["engine"], "mnn", "{envelope}");
    let file_id = expect(&envelope, "fileId").as_str().unwrap().to_string();
    let width = expect(&envelope, "width").as_u64().unwrap();
    let height = expect(&envelope, "height").as_u64().unwrap();
    assert_eq!((width, height), (1000, 1312), "Auto doubles, sides even");
    assert_eq!(expect(&envelope, "sourceWidth").as_u64(), Some(500));
    assert_eq!(expect(&envelope, "tiles").as_u64(), Some(6), "2x3 tiles of 256");
    println!("[media_enhance_smoke] tool envelope: {envelope}");

    // The stored PNG decodes back at the promised geometry, opaque.
    let (_, bytes) = store::read_file(user, &file_id).expect("read enhanced");
    let enhanced = image::load_from_memory(&bytes).expect("decode enhanced png").to_rgba8();
    assert_eq!((enhanced.width(), enhanced.height()), (1000, 1312));
    assert!(enhanced.pixels().all(|p| p.0[3] == 255), "enhance output is opaque");
    println!("[media_enhance_smoke] stored PNG {}×{} opaque", enhanced.width(), enhanced.height());

    // 2. restore at its own size: scale 1.0 on the grid.
    let own_size = dispatch(
        &toolset,
        kawai_lib::logic::media_enhance_tools::ENHANCE_TOOL,
        serde_json::json!({ "fileId": portrait.id, "scale": 1.0, "strength": 0.5 }),
    )
    .await
    .expect("enhance at scale 1");
    assert_eq!(
        (own_size["width"].as_u64(), own_size["height"].as_u64()),
        (Some(500), Some(656)),
        "{own_size}"
    );

    // 3. the op path with an absurd ask: clamped to the picture's own limit
    // (the slider's top), never past 2K — not to Auto's softer 2×.
    let outcome = kawai_lib::logic::media_enhance::enhance(
        user,
        kawai_lib::logic::media_enhance::EnhanceRequest {
            file_id: portrait.id.clone(),
            scale: Some(99.0),
            strength: None,
            name: Some("besar.png".into()),
        },
    )
    .await
    .expect("op enhance");
    assert_eq!(
        outcome.scale,
        f64::from(media_enhance_::max_scale(500, 656)),
        "the ask clamps to max_scale, the slider top"
    );
    assert!(outcome.file_name.ends_with(".png"));
    println!("[media_enhance_smoke] op outcome: {:?}", outcome.note);

    // 4. refusals name the problem.
    let bogus = dispatch(
        &toolset,
        kawai_lib::logic::media_enhance_tools::ENHANCE_TOOL,
        serde_json::json!({ "fileId": "f_does_not_exist" }),
    )
    .await;
    let err = match bogus {
        Err(err) => err,
        Ok(env) => panic!("bogus id must fail, got {env}"),
    };
    println!("[media_enhance_smoke] bogus id refused: {err}");

    let doc = store::import_bytes(user, "notes.md", b"# not a still").expect("import md");
    let wrong_kind = dispatch(
        &toolset,
        kawai_lib::logic::media_enhance_tools::ENHANCE_TOOL,
        serde_json::json!({ "fileId": doc.id }),
    )
    .await;
    let err = match wrong_kind {
        Err(err) => err,
        Ok(env) => panic!("non-still must fail, got {env}"),
    };
    assert!(err.contains("still image"), "{err}");
    println!("[media_enhance_smoke] refusals OK: {err}");

    println!("[media_enhance_smoke] PASS");
}

use kawai_lib::logic::media_enhance as media_enhance_;
