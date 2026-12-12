// Headless smoke for the level-architecture agent tool (feature "caulker").
//
// Exercises the REAL path end-to-end: the generator toolset merge → the
// `media_level_design` dispatch → the Caulker kernel (CSG + leak/navmesh/sight
// verification) → the export landing in the office store → the flat
// `media_level` envelope. Then the second input mode: a stored `.map` as the
// base level, and the lane's safety contracts (a leaking level is a VERDICT —
// the file still ships with `ok:false` — and an unsupported format is refused).
//
// Usage (from src-tauri/):
//   cargo run --features caulker --example caulker_smoke

const ARENA: &str = r#"
nav(capsule_r=0.38, capsule_h=1.8, max_step=0.32, voxel=0.25)
atrium = room(14, 12, 4.5, wall=0.4)
hall = attach(atrium, east, w=8, d=8, h=3.6, wall=0.4, door_w=2.4, door_h=3.0)
platform(3.0, 3.0, 0.28, at=(0.0, 0.0, 0.0), name="dais")
spawn("p1", at=(-4.0, 0.0, 0.0))
goal("flag", at=(5.0, 0.0, 0.0))
assert leaks == 0
assert reachable("p1", "flag")
"#;

async fn dispatch(args: serde_json::Value) -> serde_json::Value {
    let toolset =
        kawai_lib::logic::civitai_tools::toolset("smoke-user").expect("toolset is Some");
    let name = kawai_lib::logic::caulker_tools::LEVEL_TOOL;
    let result = toolset.execute(name, args.to_string()).await;
    let body = match result.text() {
        Some(body) => body.to_string(),
        None => panic!(
            "{name} failed: {}",
            result.error_message().unwrap_or("no error message")
        ),
    };
    let envelope: serde_json::Value = serde_json::from_str(&body).expect("envelope is JSON");
    assert_eq!(envelope["kind"], "media_level");
    envelope
}

#[tokio::main]
async fn main() {
    kawai_lib::auth::load_dotenv();

    let root = std::env::temp_dir().join(format!("kawai-caulker-smoke-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("temp data root");
    std::env::set_var("KAWAI_DATA_DIR", &root);

    assert!(
        kawai_lib::logic::caulker::supported(),
        "the level lane is not available in this build/host"
    );

    // The REAL agent toolset — the merge point, not the lane alone.
    let toolset =
        kawai_lib::logic::civitai_tools::toolset("smoke-user").expect("toolset is Some");
    assert!(
        toolset.has_tool(kawai_lib::logic::caulker_tools::LEVEL_TOOL),
        "toolset must carry {}",
        kawai_lib::logic::caulker_tools::LEVEL_TOOL
    );

    // ── 1. a sealed arena → .map, verdict green ────────────────────────────
    let envelope = dispatch(serde_json::json!({ "script": ARENA, "name": "arena" })).await;
    assert_eq!(envelope["ok"], true, "issues: {}", envelope["issues"]);
    assert_eq!(envelope["engine"], "Caulker");
    assert_eq!(envelope["format"], "map");
    assert_eq!(envelope["leak"]["leaked"], false, "a sealed arena holds");
    let file_id = envelope["fileId"].as_str().expect("fileId").to_string();
    let (stored, bytes) = kawai_office::store::read_file("smoke-user", &file_id)
        .unwrap_or_else(|e| panic!("{file_id} is not in the store: {e}"));
    assert!(bytes.starts_with(b"//"), "a Valve 220 map opens with comments");
    let _ = stored;
    println!(
        "[caulker_smoke] arena.map: {} brushes, nav {} m² across {} islands, {} ms",
        envelope["brushes"],
        envelope["nav"]["walkableAreaM2"],
        envelope["nav"]["islands"],
        envelope["elapsedMs"]
    );

    // ── 2. one format per lane, all real (each re-evaluates the arena) ─────
    for format in ["glb", "tscn", "usda", "svg", "png"] {
        let envelope =
            dispatch(serde_json::json!({ "script": ARENA, "format": format, "name": "arena" }))
                .await;
        assert_eq!(envelope["ok"], true, "{format}: {}", envelope["issues"]);
        let (stored, bytes) = kawai_office::store::read_file(
            "smoke-user",
            envelope["fileId"].as_str().expect("fileId"),
        )
        .unwrap_or_else(|e| panic!("{format} is not in the store: {e}"));
        assert!(!bytes.is_empty(), "{format} export is empty");
        println!(
            "[caulker_smoke] arena.{format} → {} ({} bytes)",
            stored.original_name,
            bytes.len()
        );
    }

    // ── 3. a stored .map as the base level ─────────────────────────────────
    // The Valve 220 round trip quantizes to 1/32 m, so the parsed level's
    // navmesh verdict is its OWN fact — the smoke pins that the file round
    // trips and re-verifies, not that the numbers are bit-identical.
    let envelope =
        dispatch(serde_json::json!({ "fileId": file_id, "name": "arena-reread" })).await;
    assert_eq!(envelope["imported"], "arena.map");
    assert!(
        envelope["nav"]["islands"].as_u64().unwrap_or(0) >= 1,
        "the parsed level still has a navmesh: {:?}",
        envelope["nav"]
    );
    let (stored, bytes) = kawai_office::store::read_file(
        "smoke-user",
        envelope["fileId"].as_str().expect("fileId"),
    )
    .expect("re-read map is stored");
    assert!(bytes.starts_with(b"//"), "the re-exported map is Valve 220");
    let _ = stored;
    println!(
        "[caulker_smoke] arena.map → parse → arena-reread.map ({} bytes, {} islands after \
         quantization)",
        bytes.len(),
        envelope["nav"]["islands"]
    );

    // ── 3. a leaking level is a VERDICT: the file still ships ──────────────
    let envelope = dispatch(serde_json::json!({
        "script": "r = room(10, 10, 3, wall=0.2) | carve_shaft(top, w=2, d=2, at=(0, 0))",
        "name": "leaky",
    }))
    .await;
    assert_eq!(envelope["ok"], false, "a ceiling shaft must leak");
    assert_eq!(envelope["leak"]["leaked"], true);
    assert!(
        envelope["issues"].as_array().expect("issues").iter().any(|i| i.as_str().unwrap().contains("LEAK")),
        "issues: {:?}",
        envelope["issues"]
    );
    let leaky_id = envelope["fileId"].as_str().expect("fileId").to_string();
    let (_, bytes) = kawai_office::store::read_file("smoke-user", &leaky_id)
        .unwrap_or_else(|e| panic!("{leaky_id} is not in the store: {e}"));
    assert!(!bytes.is_empty(), "a failing level still saves its file");
    println!(
        "[caulker_smoke] leaky.map shipped with ok:false, {} bytes, escape path {} points",
        bytes.len(),
        envelope["leak"]["escapePathPoints"]
    );

    // ── 4. an unsupported format is refused ────────────────────────────────
    let toolset =
        kawai_lib::logic::civitai_tools::toolset("smoke-user").expect("toolset is Some");
    let refused = toolset
        .execute(
            kawai_lib::logic::caulker_tools::LEVEL_TOOL,
            serde_json::json!({ "script": "r = room(10, 10, 3)", "format": "vmf" }).to_string(),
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
    println!("[caulker_smoke] unknown format refused ✓");
}
