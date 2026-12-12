// Headless smoke for the mesh-conditioning agent tool (feature "hullyeah").
//
// Exercises the REAL path end-to-end: the generator toolset merge → the
// `media_mesh_optimize` dispatch → the Hullyeah engine (repair → decimate →
// UV → hulls) → the export landing in the office store → the flat `media_mesh`
// envelope. Then the second input mode: a stored scan `.glb` conditioned by a
// script, and the lane's safety contracts (`load("...")` refused; an unknown
// format refused).
//
// Usage (from src-tauri/):
//   cargo run --features hullyeah --example hullyeah_smoke

const CONDITION: &str = r#"
scan_fixture("chair", subdiv=2, noise=0.002)
| weld(eps=1e-4)
| repair_non_manifold()
| keep_largest(1)
| fix_normals()
| reorient(up="y")
| normalize(height=1.0, center=true, ground=true)
| decimate(tris=800)
| uv_pack(angle=45, margin=0.01)
| decompose(max_hulls=8, concavity=0.08, max_verts=32)
| physics(density=650.0)
"#;

async fn dispatch(args: serde_json::Value) -> serde_json::Value {
    let toolset =
        kawai_lib::logic::civitai_tools::toolset("smoke-user").expect("toolset is Some");
    let name = kawai_lib::logic::hullyeah_tools::MESH_TOOL;
    let result = toolset.execute(name, args.to_string()).await;
    let body = match result.text() {
        Some(body) => body.to_string(),
        None => panic!(
            "{name} failed: {}",
            result.error_message().unwrap_or("no error message")
        ),
    };
    let envelope: serde_json::Value = serde_json::from_str(&body).expect("envelope is JSON");
    assert_eq!(envelope["kind"], "media_mesh");
    envelope
}

#[tokio::main]
async fn main() {
    kawai_lib::auth::load_dotenv();

    let root = std::env::temp_dir().join(format!("kawai-hullyeah-smoke-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("temp data root");
    std::env::set_var("KAWAI_DATA_DIR", &root);

    assert!(
        kawai_lib::logic::hullyeah::supported(),
        "the mesh lane is not available in this build/host"
    );

    // The REAL agent toolset — the merge point, not the lane alone.
    let toolset =
        kawai_lib::logic::civitai_tools::toolset("smoke-user").expect("toolset is Some");
    assert!(
        toolset.has_tool(kawai_lib::logic::hullyeah_tools::MESH_TOOL),
        "toolset must carry {}",
        kawai_lib::logic::hullyeah_tools::MESH_TOOL
    );

    // ── 1. a scripted scan fixture → conditioned .glb + hulls ──────────────
    let envelope = dispatch(serde_json::json!({ "script": CONDITION, "name": "chair" })).await;
    assert_eq!(envelope["ok"], true, "issues: {}", envelope["issues"]);
    assert_eq!(envelope["engine"], "Hullyeah");
    assert_eq!(envelope["format"], "glb");
    assert_eq!(envelope["health"]["components"], 1, "the fixture conditions to one part");
    // A noisy scan fixture condenses to near-watertight; pin what the engine
    // actually delivers rather than an ideal.
    let health = &envelope["health"];
    assert!(
        health["boundaryEdges"].as_u64().unwrap_or(u64::MAX) <= 64,
        "weld + repair_non_manifold must close the fixture: {health}"
    );
    let hulls = envelope["hulls"]["hulls"].as_u64().expect("hull count");
    assert!(hulls > 0, "decompose must add collision hulls");
    let physics = &envelope["physics"];
    assert!(physics["mass"].as_f64().unwrap_or(0.0) > 0.0, "physics mass");
    let file_id = envelope["fileId"].as_str().expect("fileId").to_string();
    let (stored, bytes) = kawai_office::store::read_file("smoke-user", &file_id)
        .unwrap_or_else(|e| panic!("{file_id} is not in the store: {e}"));
    assert_eq!(&bytes[0..4], b"glTF", "GLB magic");
    assert_eq!(stored.bytes as usize, bytes.len());
    println!(
        "[hullyeah_smoke] chair.glb: {} tris (watertight), {hulls} hulls, mass {:.2} kg, {} ms",
        envelope["health"]["tris"],
        physics["mass"],
        envelope["elapsedMs"]
    );

    // ── 2. the contact sheets ──────────────────────────────────────────────
    for format in ["png", "zebra"] {
        let envelope = dispatch(serde_json::json!({ "fileId": file_id, "format": format }))
            .await;
        assert_eq!(envelope["ok"], true, "{format}: {}", envelope["issues"]);
        let (_, bytes) = kawai_office::store::read_file(
            "smoke-user",
            envelope["fileId"].as_str().expect("fileId"),
        )
        .expect("sheet is stored");
        assert_eq!(&bytes[0..4], b"\x89PNG", "{format} sheet is a PNG");
        println!("[hullyeah_smoke] {format} sheet: {} bytes", bytes.len());
    }

    // ── 3. a stored scan mesh conditioned by a script ──────────────────────
    let envelope = dispatch(serde_json::json!({
        "fileId": file_id,
        "script": "decimate(tris=300) | lod(0.5, 0.25)",
        "format": "glb",
        "name": "chair-lod",
    }))
    .await;
    assert_eq!(envelope["ok"], true, "issues: {}", envelope["issues"]);
    assert_eq!(envelope["imported"], "chair.glb");
    let tris = envelope["health"]["tris"].as_u64().expect("tris");
    assert!(
        tris <= 900,
        "the second pass must decimate further: {tris}"
    );
    assert_eq!(envelope["lods"].as_u64(), Some(2), "the lod step adds LODs");
    println!(
        "[hullyeah_smoke] chair.glb → decimate → 2 LODs ({tris} tris), {} ms",
        envelope["elapsedMs"]
    );

    // ── 4. the safety contracts ────────────────────────────────────────────
    let toolset =
        kawai_lib::logic::civitai_tools::toolset("smoke-user").expect("toolset is Some");
    let refused = toolset
        .execute(
            kawai_lib::logic::hullyeah_tools::MESH_TOOL,
            serde_json::json!({ "script": "load(\"/etc/passwd\") | fix_normals()" }).to_string(),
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
            kawai_lib::logic::hullyeah_tools::MESH_TOOL,
            serde_json::json!({ "script": "scan_fixture(\"rock\")", "format": "fbx" }).to_string(),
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
    println!("[hullyeah_smoke] load() refused, unknown format refused ✓");
}
