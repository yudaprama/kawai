// Headless smoke for the solid-modeling agent tool (feature "sculta").
//
// Exercises the REAL path end-to-end: the generator toolset merge → the
// `media_3d_model` dispatch → the Sculta kernel on a blocking thread → the
// export landing in the office store → the flat `media_3d_model` envelope both
// view registries read. Then the second input mode: a stored mesh injected as
// the `imported` part and cut by a script.
//
// Also pins the lane's two safety contracts: a script cannot read the
// filesystem (`load()` fails), and an unsupported format is refused.
//
// Usage (from src-tauri/):
//   cargo run --features sculta --example sculta_smoke

fn main() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    rt.block_on(run());
}

/// A two-part assembly with one local helper: the helper must not be exported,
/// and both real parts must arrive in one file.
const BRACKET_SCRIPT: &str = r#"
units("mm")
_plate = box(40, 20, 4) | bevel(top_rim, 1.0, segs=2)
_boss = cyl(4, 6) | move(0, 0, 5) | add(_plate)
_guide = cyl(1, 20) | move(0, 0, 10)
bracket = _boss | cut(_guide)
"#;

async fn run() {
    kawai_lib::auth::load_dotenv();

    // The office store resolves the data root from the env, so a throwaway dir
    // keeps a real Library untouched.
    let root = std::env::temp_dir().join(format!("kawai-sculta-smoke-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("temp data root");
    std::env::set_var("KAWAI_DATA_DIR", &root);

    assert!(
        kawai_lib::logic::sculta::supported(),
        "the solid-modeling lane is not available in this build/host"
    );

    // The REAL agent toolset — the merge point, not the lane alone.
    let toolset =
        kawai_lib::logic::civitai_tools::toolset("smoke-user").expect("toolset is Some");
    assert!(
        toolset.has_tool(kawai_lib::logic::sculta_tools::MODEL_TOOL),
        "toolset must carry {}",
        kawai_lib::logic::sculta_tools::MODEL_TOOL
    );

    // ── 1. authored assembly → glb ─────────────────────────────────────────
    let envelope = dispatch(serde_json::json!({ "script": BRACKET_SCRIPT })).await;
    assert_eq!(envelope["ok"], true, "issues: {}", envelope["issues"]);
    assert_eq!(envelope["engine"], "Sculta");
    assert_eq!(envelope["unit"], "mm");
    let parts = envelope["parts"].as_array().expect("parts");
    assert_eq!(parts.len(), 1, "the `_guide` helper must not be exported: {parts:?}");
    assert_eq!(parts[0]["name"], "bracket");
    assert_eq!(parts[0]["watertight"], true);
    assert_eq!(parts[0]["nonManifoldEdges"], 0);
    assert_eq!(parts[0]["components"], 1);
    println!(
        "[sculta_smoke] bracket.glb: {} faces, {} tris, vol {:.4} mm3, {} ms",
        parts[0]["faces"], parts[0]["tris"], parts[0]["volume"], envelope["elapsedMs"]
    );
    // Every non-underscore assignment is a part of the file; the `_` prefix is
    // how a script keeps an intermediate out of it.
    let envelope = dispatch(serde_json::json!({
        "script": "a = box(5, 5, 5)\nb = box(3, 3, 3) | move(0, 0, 10)",
        "name": "two-parts",
    }))
    .await;
    let names: Vec<&str> = envelope["parts"]
        .as_array()
        .expect("parts")
        .iter()
        .filter_map(|p| p["name"].as_str())
        .collect();
    assert_eq!(names, ["a", "b"], "every plain assignment is a part");

    // ── 2. CAD interchange, in both unit directions ────────────────────────
    for (args, expected) in [
        (
            serde_json::json!({ "script": "case = box(100, 50, 20)\nunits(\"mm\")", "format": "step", "name": "case" }),
            "the script's own units(\"mm\") statement",
        ),
        (
            serde_json::json!({ "script": "case = box(0.1, 0.05, 0.02)", "format": "step", "unit": "mm", "name": "case" }),
            "the `unit` argument",
        ),
    ] {
        let envelope = dispatch(args).await;
        assert_eq!(envelope["ok"], true, "issues: {}", envelope["issues"]);
        assert_eq!(envelope["unit"], "mm");
        assert_eq!(envelope["format"], "step");
        println!("[sculta_smoke] step unit=mm via {expected}");
    }

    // ── 3. a stored mesh becomes the `imported` part ───────────────────────
    let glb = dispatch(
        serde_json::json!({ "script": "puck = cyl(30, 10, segs=64)", "name": "puck" }),
    )
    .await;
    let stored_id = glb["fileId"].as_str().expect("fileId").to_string();

    let envelope = dispatch(serde_json::json!({
        "fileId": stored_id,
        "script": "bore = cyl(8, 40, segs=48)\npuck2 = imported | cut(bore)",
        "format": "3mf",
        "name": "puck-bored",
        "unit": "mm",
    }))
    .await;
    assert_eq!(envelope["ok"], true, "issues: {}", envelope["issues"]);
    assert_eq!(envelope["imported"], "puck.glb");
    let parts = envelope["parts"].as_array().expect("parts");
    assert!(
        parts.iter().any(|p| p["name"] == "puck2"),
        "the script's part must export: {parts:?}"
    );
    println!("[sculta_smoke] puck.glb → bore → 3mf, {} ms", envelope["elapsedMs"]);

    // A `fileId` with no script is a plain conversion.
    let envelope = dispatch(serde_json::json!({ "fileId": stored_id, "format": "obj" })).await;
    assert_eq!(envelope["ok"], true, "issues: {}", envelope["issues"]);
    assert_eq!(envelope["script"], "");
    assert_eq!(envelope["imported"], "puck.glb");

    // ── 4. an open mesh is a reported defect, and the file is still saved ──
    let open = kawai_office::store::import_as(
        "smoke-user",
        "triangle.obj",
        b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n",
        kawai_office::store::ArtifactKind::Model3d,
        "sculta_smoke",
        None,
    )
    .expect("store the open mesh");
    let envelope = dispatch(serde_json::json!({ "fileId": open.id, "name": "open-mesh" })).await;
    assert_eq!(envelope["ok"], false, "an open mesh must not pass");
    assert_eq!(envelope["imported"], "triangle.obj");
    let issues = envelope["issues"].as_array().expect("issues");
    assert!(
        issues
            .iter()
            .any(|i| i.as_str().unwrap_or("").contains("watertight")),
        "the defect must name the hole: {issues:?}"
    );
    assert!(
        envelope["note"].as_str().unwrap_or("").contains("Library"),
        "the file is saved anyway"
    );
    println!("[sculta_smoke] open mesh reported: {issues:?}");

    // ── 5. the lane's two refusals ─────────────────────────────────────────
    let failed = toolset
        .execute(
            kawai_lib::logic::sculta_tools::MODEL_TOOL,
            serde_json::json!({ "script": "b = load(\"/etc/passwd\")" }).to_string(),
        )
        .await;
    assert!(
        failed.text().is_none(),
        "a filesystem import must be refused, got {:?}",
        failed.text()
    );
    println!(
        "[sculta_smoke] load() refused: {}",
        failed.error_message().unwrap_or("")
    );

    let failed = toolset
        .execute(
            kawai_lib::logic::sculta_tools::MODEL_TOOL,
            serde_json::json!({ "script": "b = box(1,1,1)", "format": "blend" }).to_string(),
        )
        .await;
    assert!(failed.text().is_none(), "blend export must be refused");
    println!(
        "[sculta_smoke] blend refused: {}",
        failed.error_message().unwrap_or("")
    );

    println!("[sculta_smoke] OK");
}

/// Dispatch through the toolset exactly as the scheduler does, then verify the
/// artifact really landed: the envelope claims a fileId, the store must serve
/// bytes for it and the bytes must match the format's own magic.
async fn dispatch(args: serde_json::Value) -> serde_json::Value {
    let toolset =
        kawai_lib::logic::civitai_tools::toolset("smoke-user").expect("toolset is Some");
    let name = kawai_lib::logic::sculta_tools::MODEL_TOOL;
    let result = toolset.execute(name, args.to_string()).await;
    let body = match result.text() {
        Some(body) => body.to_string(),
        None => panic!(
            "{name} failed: {}",
            result.error_message().unwrap_or("no error message")
        ),
    };
    let envelope: serde_json::Value = serde_json::from_str(&body).expect("envelope is JSON");
    assert_eq!(envelope["kind"], "media_3d_model");
    assert_eq!(envelope["lane"], "3d");

    let file_id = envelope["fileId"].as_str().expect("fileId");
    let file_name = envelope["fileName"].as_str().expect("fileName");
    let format = envelope["format"].as_str().expect("format");
    assert!(file_name.ends_with(&format!(".{format}")), "{file_name}");

    let (stored, bytes) = kawai_office::store::read_file("smoke-user", file_id)
        .unwrap_or_else(|e| panic!("{file_id} is not in the store: {e}"));
    assert_eq!(stored.original_name, file_name);
    assert_eq!(stored.bytes as usize, bytes.len());
    assert!(!bytes.is_empty(), "the stored export is empty");
    let magic: &[u8] = match format {
        "glb" => b"glTF",
        "3mf" => b"PK\x03\x04",
        "step" => b"ISO-10303-21",
        _ => b"",
    };
    if !magic.is_empty() {
        assert!(
            bytes.starts_with(magic),
            "stored .{format} does not start with its magic"
        );
    }
    println!(
        "[sculta_smoke] {file_id} → {file_name} ({} KiB, ok={}, {} ms)",
        bytes.len() / 1024,
        envelope["ok"],
        envelope["elapsedMs"]
    );
    envelope
}
