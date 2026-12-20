// Headless smoke for the title lane (feature "title").
//
// Exercises the REAL chain end-to-end: the generator toolset merge →
// `media_title` over plain words → one transparent PNG in the office store
// through the vendored concat-text engine. The defaults path (house look),
// a fully-specified style, and the contracts: empty words refused, a
// separator-laden name sanitised, and the PNG decoded back — transparent
// canvas, opaque ink, exact frame geometry.
//
// Usage (from src-tauri/):
//   cargo run --example media_title_smoke --features title

use kawai_office::store;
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

/// Decodes a stored PNG and counts fully-opaque and fully-clear pixels.
fn alpha_census(bytes: &[u8]) -> (usize, usize, u32, u32) {
    let img = image::load_from_memory(bytes).expect("decode title png").to_rgba8();
    let opaque = img.pixels().filter(|p| p.0[3] > 200).count();
    let clear = img.pixels().filter(|p| p.0[3] == 0).count();
    (opaque, clear, img.width(), img.height())
}

#[tokio::main]
async fn main() {
    let root = std::env::temp_dir().join(format!("kawai-media-title-smoke-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("temp data root");
    std::env::set_var("KAWAI_DATA_DIR", &root);

    assert!(
        kawai_lib::logic::media_title::supported(),
        "the title lane is not available in this build/host (needs title)"
    );

    let user = "smoke-user";

    // The REAL agent toolset — the merge point, not the lane alone.
    let toolset = kawai_lib::logic::civitai_tools::toolset(user).expect("toolset is Some");
    assert!(
        toolset.has_tool(kawai_lib::logic::media_title_tools::TITLE_TOOL),
        "toolset must carry media_title"
    );
    println!("[media_title_smoke] toolset carries media_title");

    // 1. defaults: the house look, the words alone.
    let envelope = dispatch(
        &toolset,
        kawai_lib::logic::media_title_tools::TITLE_TOOL,
        serde_json::json!({ "content": "Judul Besar" }),
    )
    .await
    .expect("title");
    assert_eq!(envelope["kind"], "media_title", "{envelope}");
    assert_eq!(envelope["lane"], "text", "{envelope}");
    assert_eq!(envelope["engine"], "concat-text", "{envelope}");
    let file_id = expect(&envelope, "fileId").as_str().unwrap().to_string();
    assert_eq!(expect(&envelope, "fileName"), "Judul Besar.png");
    assert_eq!(expect(&envelope, "width").as_u64(), Some(1280));
    assert_eq!(expect(&envelope, "height").as_u64(), Some(720));
    assert_eq!(expect(&envelope, "overscan"), 1.0, "the house look fits the frame");
    println!("[media_title_smoke] defaults envelope: {envelope}");

    // The stored PNG decodes back: the exact frame, ink over transparency.
    let (_, bytes) = store::read_file(user, &file_id).expect("read title");
    let (opaque, clear, width, height) = alpha_census(&bytes);
    assert_eq!((width, height), (1280, 720));
    assert!(opaque > 2_000, "ink expected, got {opaque}");
    assert!(clear > 1280 * 720 / 2, "canvas must stay mostly transparent");
    println!("[media_title_smoke] defaults PNG {width}×{height}: opaque={opaque} clear={clear}");

    // 2. a fully-specified style: plate, outline, alignment, wrap.
    let styled = dispatch(
        &toolset,
        kawai_lib::logic::media_title_tools::TITLE_TOOL,
        serde_json::json!({
            "content": "Jacarta\u{1f600}\nKita sedang membangun",
            "name": "kartu/pembuka.png",
            "fontFamily": "Inter",
            "fontWeight": 900,
            "fontSize": 0.14,
            "color": "#0f172a",
            "align": "left",
            "strokeWidth": 0.003,
            "strokeColor": "#ffffff",
            "shadow": false,
            "background": "#fbbf24cc",
            "backgroundRadius": 0.03,
            "lineHeight": 1.4
        }),
    )
    .await
    .expect("styled title");
    // The plate concentrates ink; the name is sanitised.
    assert_eq!(expect(&styled, "fileName"), "kartupembuka.png", "{styled}");
    let styled_id = expect(&styled, "fileId").as_str().unwrap().to_string();
    let (_, styled_bytes) = store::read_file(user, &styled_id).expect("read styled");
    let (opaque, clear, w, h) = alpha_census(&styled_bytes);
    // The canvas is the frame, or a little past it where the plate's air
    // crossed the edge — growth, never a cut.
    assert_eq!(h, 720);
    assert!((1280..=1300).contains(&w), "{w}");
    assert!(opaque > 30_000, "a full plate should be mostly ink: {opaque}");
    println!("[media_title_smoke] styled PNG: opaque={opaque} clear={clear} (plate + words)");

    // 3. ink past the frame grows the canvas, never cuts it.
    let grown = dispatch(
        &toolset,
        kawai_lib::logic::media_title_tools::TITLE_TOOL,
        serde_json::json!({
            "content": "sebuahjudulsuperpanjangtanpaspasisekali",
            "fontSize": 0.3,
            "width": 320,
            "height": 180
        }),
    )
    .await
    .expect("grown title");
    let overscan = expect(&grown, "overscan").as_f64().unwrap();
    assert!(overscan > 1.0, "a long line must grow the canvas: {overscan}");
    println!(
        "[media_title_smoke] overscan OK: canvas {}×{} for a 320×180 frame",
        expect(&grown, "width"),
        expect(&grown, "height")
    );

    // 4. the op path with two lines: geometry preserved, block reported.
    let outcome = kawai_lib::logic::media_title::title(
        user,
        kawai_lib::logic::media_title::TitleOpRequest {
            content: "baris satu\nbaris dua".into(),
            width: Some(640),
            height: Some(360),
            ..Default::default()
        },
    )
    .await
    .expect("op title");
    assert_eq!((outcome.width, outcome.height), (640, 360));
    assert!(outcome.block_height > 0);
    println!("[media_title_smoke] op outcome: {:?}", outcome.note);

    // 5. refusals name the problem.
    let empty = dispatch(
        &toolset,
        kawai_lib::logic::media_title_tools::TITLE_TOOL,
        serde_json::json!({ "content": "   " }),
    )
    .await;
    let err = match empty {
        Err(err) => err,
        Ok(env) => panic!("empty content must fail, got {env}"),
    };
    assert!(err.contains("empty"), "{err}");
    println!("[media_title_smoke] refusals OK: {err}");

    println!("[media_title_smoke] PASS");
}
