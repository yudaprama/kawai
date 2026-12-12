// Headless smoke for the procedural-world agent tool (feature "rootcause").
//
// Exercises the REAL path end-to-end: the generator toolset merge → the
// `media_world_generate` dispatch → the Rootcause engine (terrain → erosion →
// coupled water/cliffs/ecosystem → a rigged tree) → the export landing in the
// office store → the flat `media_world` envelope. Then the lane's safety
// contracts (`import_heightmap(...)` and `guide_blueprint(front=…)` refused;
// an unknown format refused).
//
// Usage (from src-tauri/):
//   cargo run --features rootcause --example rootcause_smoke

const WORLD: &str = r#"
units("m")
seed(42)
target("threejs")
alpine = uplift_ridge(size=64, cell_m=5.0, peak_m=150.0, azimuth=28.0)
  | erode_analytical(time_myr=0.85, stages=16)
  | soil_creep(years=280.0)
  | detail_zero_drift(amp_m=1.2)
water = water_network(terrain="alpine", river_thresh=0.032, lake_height_m=7.5)
cliffs = extract_cliffs(terrain="alpine", lithology="limestone", min_slope=35.0, moss=0.45)
forest = ecosystem(terrain="alpine", biome="temperate", years=65, cliffs="cliffs")
pine = tree(species="scots_pine", age=0.85, height=13.5)
  | auto_rig(beam="habel", preload="sag_free", buckling_margin=4.0)
  | wind(mode="pivot_painter_2", gust_mps=12.0)
"#;

async fn dispatch(args: serde_json::Value) -> serde_json::Value {
    let toolset =
        kawai_lib::logic::civitai_tools::toolset("smoke-user").expect("toolset is Some");
    let name = kawai_lib::logic::rootcause_tools::WORLD_TOOL;
    let result = toolset.execute(name, args.to_string()).await;
    let body = match result.text() {
        Some(body) => body.to_string(),
        None => panic!(
            "{name} failed: {}",
            result.error_message().unwrap_or("no error message")
        ),
    };
    let envelope: serde_json::Value = serde_json::from_str(&body).expect("envelope is JSON");
    assert_eq!(envelope["kind"], "media_world");
    envelope
}

#[tokio::main]
async fn main() {
    kawai_lib::auth::load_dotenv();

    let root = std::env::temp_dir().join(format!("kawai-rootcause-smoke-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("temp data root");
    std::env::set_var("KAWAI_DATA_DIR", &root);

    assert!(
        kawai_lib::logic::rootcause::supported(),
        "the world lane is not available in this build/host"
    );

    // The REAL agent toolset — the merge point, not the lane alone.
    let toolset =
        kawai_lib::logic::civitai_tools::toolset("smoke-user").expect("toolset is Some");
    assert!(
        toolset.has_tool(kawai_lib::logic::rootcause_tools::WORLD_TOOL),
        "toolset must carry {}",
        kawai_lib::logic::rootcause_tools::WORLD_TOOL
    );

    // ── 1. the world script → the tree (the last changed asset) exports ────
    let envelope = dispatch(serde_json::json!({ "script": WORLD, "name": "valley" })).await;
    assert_eq!(envelope["ok"], true, "issues: {}", envelope["issues"]);
    assert_eq!(envelope["engine"], "Rootcause");
    assert_eq!(envelope["seed"], 42, "deterministic seeding");
    assert_eq!(envelope["target"], "three_js");
    // One asset per call: the LAST changed asset is the tree.
    assert_eq!(envelope["asset"], "pine");
    let touched: Vec<&str> = envelope["assets"]
        .as_array()
        .expect("assets")
        .iter()
        .filter_map(|a| a["name"].as_str())
        .collect();
    assert!(touched.contains(&"alpine"), "every changed asset is listed: {touched:?}");
    assert!(touched.contains(&"forest"), "{touched:?}");
    let file_id = envelope["fileId"].as_str().expect("fileId").to_string();
    let (stored, bytes) = kawai_office::store::read_file("smoke-user", &file_id)
        .unwrap_or_else(|e| panic!("{file_id} is not in the store: {e}"));
    assert_eq!(&bytes[0..4], b"glTF", "GLB magic");
    let _ = stored;
    println!(
        "[rootcause_smoke] valley → pine.glb: {} tris, {} joints, {} assets touched, {} ms",
        envelope["triangles"],
        envelope["skinJoints"],
        envelope["totalAssets"],
        envelope["elapsedMs"]
    );

    // ── 2. pick another asset from the same scene ──────────────────────────
    let envelope = dispatch(serde_json::json!({
        "script": WORLD,
        "asset": "forest",
        "format": "instances_rcsi",
        "name": "valley-forest",
    }))
    .await;
    assert_eq!(envelope["ok"], true, "issues: {}", envelope["issues"]);
    assert_eq!(envelope["asset"], "forest");
    let (stored, bytes) = kawai_office::store::read_file(
        "smoke-user",
        envelope["fileId"].as_str().expect("fileId"),
    )
    .expect("rcsi is stored");
    assert_eq!(stored.ext, "rcsi");
    assert!(!bytes.is_empty());
    println!("[rootcause_smoke] forest → instances_rcsi: {} bytes", bytes.len());

    // ── 3. the terrain's diagnostic sheet carries its metrics ──────────────
    let envelope = dispatch(serde_json::json!({
        "script": "t = uplift_ridge(size=64, cell_m=5.0, peak_m=120.0) | erode_analytical(time_myr=0.8)",
        "asset": "t",
        "format": "terrain_diag_png",
        "name": "ridge-diag",
    }))
    .await;
    assert_eq!(envelope["ok"], true, "issues: {}", envelope["issues"]);
    let terrain = &envelope["terrain"];
    assert!(
        terrain["reliefM"].as_f64().unwrap_or(0.0) > 0.0,
        "the terrain carries its relief: {terrain}"
    );
    let (_, bytes) = kawai_office::store::read_file(
        "smoke-user",
        envelope["fileId"].as_str().expect("fileId"),
    )
    .expect("diag is stored");
    assert_eq!(&bytes[0..4], b"\x89PNG", "the diagnostic sheet is a PNG");
    println!(
        "[rootcause_smoke] ridge → terrain_diag_png, relief {:.1} m, max slope {:.1}°",
        terrain["reliefM"],
        terrain["maxSlopeDeg"]
    );

    // ── 4. the safety contracts ────────────────────────────────────────────
    let toolset =
        kawai_lib::logic::civitai_tools::toolset("smoke-user").expect("toolset is Some");
    for bad in [
        "t = import_heightmap(\"/etc/passwd\")",
        "t = tree(species=\"scots_pine\") | guide_blueprint(front=\"front.svg\")",
    ] {
        let refused = toolset
            .execute(
                kawai_lib::logic::rootcause_tools::WORLD_TOOL,
                serde_json::json!({ "script": bad }).to_string(),
            )
            .await;
        assert!(
            refused
                .error_message()
                .unwrap_or_default()
                .contains("DISABLED"),
            "{bad} must be refused: {:?}",
            refused.error_message()
        );
    }
    let refused = toolset
        .execute(
            kawai_lib::logic::rootcause_tools::WORLD_TOOL,
            serde_json::json!({ "script": "seed(1)", "format": "height_r16" }).to_string(),
        )
        .await;
    assert!(
        refused
            .error_message()
            .unwrap_or_default()
            .contains("unsupported format"),
        "a CLI-only format must be refused: {:?}",
        refused.error_message()
    );
    println!("[rootcause_smoke] import_heightmap/front= refused, unknown format refused ✓");
}
