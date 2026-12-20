// Headless smoke for the still-image cutout lane (feature "vision-ai").
//
// Exercises the REAL chain end-to-end: the generator toolset merge →
// `media_cutout` over a Library still → one transparent PNG through on-device
// MNN inference. The committed portrait fixture (a real photograph) is
// imported into the office store, cut out through the merged toolset, and the
// stored PNG is decoded back: source dimensions preserved, RGBA, alpha both
// fully transparent (background) and near-opaque (subject). A second pass runs
// the lane's op directly and reports the producer envelope verbatim. Then the
// refusal contracts: a bogus file id and a non-still Library file are refused
// with a message naming the problem.
//
// Usage (from src-tauri/):
//   cargo run --example media_cutout_smoke --features vision-ai
//
// Model: `tests/fixtures/selfie-segmentation.mnn` (sha256-pinned), pointed at
// the lane through KAWAI_CUTOUT_MODEL — no network, no download.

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
    let root = std::env::temp_dir().join(format!("kawai-media-cutout-smoke-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("temp data root");
    std::env::set_var("KAWAI_DATA_DIR", &root);
    let model = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/selfie-segmentation.mnn");
    std::env::set_var("KAWAI_CUTOUT_MODEL", &model);

    assert!(
        kawai_lib::logic::media_cutout::supported(),
        "the cutout lane is not available in this build/host (needs vision-ai)"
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
        toolset.has_tool(kawai_lib::logic::media_cutout_tools::CUTOUT_TOOL),
        "toolset must carry media_cutout"
    );
    println!("[media_cutout_smoke] toolset carries media_cutout");

    // 1. the tool path: cutout through the merged toolset.
    let envelope = dispatch(
        &toolset,
        kawai_lib::logic::media_cutout_tools::CUTOUT_TOOL,
        serde_json::json!({ "fileId": portrait.id }),
    )
    .await
    .expect("cutout");
    assert_eq!(envelope["kind"], "media_cutout", "{envelope}");
    assert_eq!(envelope["lane"], "vision", "{envelope}");
    assert_eq!(envelope["engine"], "mnn", "{envelope}");
    let cut_file_id = expect(&envelope, "fileId").as_str().unwrap().to_string();
    let width = expect(&envelope, "width").as_u64().unwrap();
    let height = expect(&envelope, "height").as_u64().unwrap();
    let frac = expect(&envelope, "foregroundFrac").as_f64().unwrap();
    assert_eq!(width, u64::from(portrait_width()), "dimensions preserved");
    assert_eq!(height, u64::from(portrait_height()), "dimensions preserved");
    assert!(
        (0.05..0.95).contains(&frac),
        "foreground fraction implausible: {frac}"
    );
    println!("[media_cutout_smoke] tool envelope: {envelope}");

    // The stored PNG decodes back as RGBA with a real background cut.
    let (_, bytes) = store::read_file(user, &cut_file_id).expect("read cutout");
    let cut = image::load_from_memory(&bytes)
        .expect("decode cutout png")
        .to_rgba8();
    assert_eq!((cut.width(), cut.height()), (portrait_width(), portrait_height()));
    let clear = cut.pixels().filter(|p| p.0[3] == 0).count();
    let solid = cut.pixels().filter(|p| p.0[3] >= 200).count();
    let total = (cut.width() * cut.height()) as usize;
    assert!(clear > total / 20, "background not cut: clear={clear}/{total}");
    assert!(solid > total / 20, "subject empty: solid={solid}/{total}");
    println!(
        "[media_cutout_smoke] stored PNG {}×{}, clear={} solid={} ({total} px)",
        cut.width(),
        cut.height(),
        clear,
        solid
    );

    // 2. the op path, named output: same contract through the plain RPC shape.
    let outcome = kawai_lib::logic::media_cutout::cutout(
        user,
        kawai_lib::logic::media_cutout::CutoutRequest {
            file_id: portrait.id.clone(),
            name: Some("karakter.png".into()),
        },
    )
    .await
    .expect("op cutout");
    assert!(outcome.file_name.ends_with(".png"), "{outcome:?}");
    println!("[media_cutout_smoke] op outcome: {:?}", outcome.note);

    // 3. refusals name the problem.
    let bogus = dispatch(
        &toolset,
        kawai_lib::logic::media_cutout_tools::CUTOUT_TOOL,
        serde_json::json!({ "fileId": "f_does_not_exist" }),
    )
    .await;
    let err = match bogus {
        Err(err) => err,
        Ok(env) => panic!("bogus id must fail, got {env}"),
    };
    println!("[media_cutout_smoke] bogus id refused: {err}");

    let doc = store::import_bytes(user, "notes.md", b"# not a still").expect("import md");
    let wrong_kind = dispatch(
        &toolset,
        kawai_lib::logic::media_cutout_tools::CUTOUT_TOOL,
        serde_json::json!({ "fileId": doc.id }),
    )
    .await;
    let err = match wrong_kind {
        Err(err) => err,
        Ok(env) => panic!("non-still must fail, got {env}"),
    };
    assert!(err.contains("still image"), "{err}");
    println!("[media_cutout_smoke] refusals OK: {err}");

    println!("[media_cutout_smoke] PASS");
}

/// The portrait fixture's true dimensions (decoded once, cached).
fn portrait_size() -> (u32, u32) {
    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cutout-portrait.jpg"),
    )
    .expect("portrait fixture");
    let img = image::load_from_memory(&bytes).expect("decode portrait");
    (img.width(), img.height())
}

fn portrait_width() -> u32 {
    portrait_size().0
}

fn portrait_height() -> u32 {
    portrait_size().1
}
