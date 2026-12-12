// Headless smoke for the rigging-and-animation agent tool (feature "bonedry").
//
// Exercises the REAL path end-to-end: the generator toolset merge → the
// `media_rig_animate` dispatch → the BoneDry engine (rig → joints → gear
// couple → animate → lint) → the export captured in memory → the office store
// → the flat `media_rig` envelope. Then the mounted-input mode: a stored
// `.glb` rigged by `load("input.glb")`, a facial clip (`blink_cycle` +
// `lip_sync` exporting glTF morph targets), and the lane's safety contracts
// (every other filesystem read refused — `load("...")`, `load_anim`,
// `load_svg` path, `policy_rollout` — plus a 3D scene refusing a 2D-only
// format).
//
// Usage (from src-tauri/):
//   cargo run --features bonedry --example bonedry_smoke

const GEARBOX: &str = r#"
units("m")
rig = part_gear("drive_gear", teeth=24, module=4.0, thickness=12.0, at=(0,0,0.048))
  | part_gear("pinion_gear", teeth=12, module=4.0, thickness=12.0, at=(0.09,0,0.048))
  | part_box("base", size=(0.2,0.12,0.02), at=(0.045,0,0.01))
  | rig_from_parts(root="base", name="gearbox", density=7850)
  | joint("j_drive", parent="base", child="drive_gear", type="hinge", anchor=(0,0,0.048), axis=(0,0,1))
  | joint("j_pinion", parent="base", child="pinion_gear", type="hinge", anchor=(0.09,0,0.048), axis=(0,0,1))
  | gear_couple("mesh", master="j_drive", slave="j_pinion", ratio=-2.0)
clip = rig | animate(name="spin", duration=2.0, fps=30, loop=true)
  | actuate("j_drive", from=0, to=360, continuous=true)
  | lint(swept_collision=true)
"#;

async fn dispatch(args: serde_json::Value) -> serde_json::Value {
    let toolset =
        kawai_lib::logic::civitai_tools::toolset("smoke-user").expect("toolset is Some");
    let name = kawai_lib::logic::bonedry_tools::RIG_TOOL;
    let result = toolset.execute(name, args.to_string()).await;
    let body = match result.text() {
        Some(body) => body.to_string(),
        None => panic!(
            "{name} failed: {}",
            result.error_message().unwrap_or("no error message")
        ),
    };
    let envelope: serde_json::Value = serde_json::from_str(&body).expect("envelope is JSON");
    assert_eq!(envelope["kind"], "media_rig");
    envelope
}

#[tokio::main]
async fn main() {
    kawai_lib::auth::load_dotenv();

    let root = std::env::temp_dir().join(format!("kawai-bonedry-smoke-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("temp data root");
    std::env::set_var("KAWAI_DATA_DIR", &root);

    assert!(
        kawai_lib::logic::bonedry::supported(),
        "the rig lane is not available in this build/host"
    );

    // The REAL agent toolset — the merge point, not the lane alone.
    let toolset =
        kawai_lib::logic::civitai_tools::toolset("smoke-user").expect("toolset is Some");
    assert!(
        toolset.has_tool(kawai_lib::logic::bonedry_tools::RIG_TOOL),
        "toolset must carry {}",
        kawai_lib::logic::bonedry_tools::RIG_TOOL
    );

    // ── 1. the gearbox rig + clip → .glb, kinematics in the envelope ───────
    let envelope = dispatch(serde_json::json!({ "script": GEARBOX, "name": "gearbox" })).await;
    assert_eq!(envelope["ok"], true, "issues: {}", envelope["issues"]);
    assert_eq!(envelope["engine"], "BoneDry");
    assert_eq!(envelope["domain"], "3d");
    assert_eq!(envelope["joints"], 2);
    assert!(envelope["totalMassKg"].as_f64().unwrap_or(0.0) > 0.0, "exact mass from density");
    assert_eq!(envelope["clipName"], "spin");
    assert_eq!(envelope["clipFrames"], 61);
    let file_id = envelope["fileId"].as_str().expect("fileId").to_string();
    let (stored, bytes) = kawai_office::store::read_file("smoke-user", &file_id)
        .unwrap_or_else(|e| panic!("{file_id} is not in the store: {e}"));
    assert_eq!(&bytes[0..4], b"glTF", "GLB magic");
    assert_eq!(stored.bytes as usize, bytes.len());
    println!(
        "[bonedry_smoke] gearbox.glb: {} links, {} joints, {} loop, mass {:.3} kg, residual {:?} m, {} ms",
        envelope["links"],
        envelope["joints"],
        envelope["loops"],
        envelope["totalMassKg"],
        envelope["maxLoopResidualM"],
        envelope["elapsedMs"]
    );

    // ── 2. the contact sheet: the 8-frame preview of the clip ──────────────
    let envelope = dispatch(serde_json::json!({ "script": GEARBOX, "format": "png" })).await;
    assert_eq!(envelope["ok"], true, "issues: {}", envelope["issues"]);
    let (_, bytes) = kawai_office::store::read_file(
        "smoke-user",
        envelope["fileId"].as_str().expect("fileId"),
    )
    .expect("sheet is stored");
    assert_eq!(&bytes[0..4], b"\x89PNG", "the contact sheet is a PNG");
    println!("[bonedry_smoke] contact sheet: {} bytes", bytes.len());

    // ── 3. a stored .glb mounted as `input.glb` and rigged ─────────────────
    // A simple two-box glb built by the engine itself, exported, stored, then
    // re-mounted as the rig input.
    let rig_source = dispatch(serde_json::json!({
        "script": r#"
units("m")
r = part_box("beam_a", size=(0.4,0.06,0.06), at=(0,0,0))
  | part_box("beam_b", size=(0.4,0.06,0.06), at=(0.5,0,0))
  | rig_from_parts(root="beam_a", name="frame")
"#,
        "name": "frame",
    }))
    .await;
    assert_eq!(rig_source["ok"], true, "issues: {}", rig_source["issues"]);
    let frame_id = rig_source["fileId"].as_str().expect("fileId").to_string();

    let envelope = dispatch(serde_json::json!({
        "fileId": frame_id,
        "script": r#"
rig = load("input.glb") | rig_from_parts(root="beam_a", name="frame")
  | joint("j_hinge", parent="beam_a", child="beam_b", type="hinge", anchor=(0.4,0,0), axis=(0,1,0))
clip = rig | animate(name="swing", duration=1.0, fps=24, loop=true)
  | actuate("j_hinge", from=0, to=45)
"#,
        "format": "glb",
        "name": "frame-rigged",
    }))
    .await;
    assert_eq!(envelope["ok"], true, "issues: {}", envelope["issues"]);
    assert_eq!(envelope["imported"], "frame.glb");
    assert_eq!(envelope["joints"], 1, "the hinge arrives");
    println!(
        "[bonedry_smoke] input.glb → rigged → clip, {} ms",
        envelope["elapsedMs"]
    );

    // ── 4. a script-level export lands as an extra file ────────────────────
    let envelope = dispatch(serde_json::json!({
        "script": &format!("{GEARBOX}\nexport(rig, clip, out=[\"gearbox-sheet.png\"])"),
        "format": "glb",
        "name": "gearbox-2",
    }))
    .await;
    assert_eq!(envelope["ok"], true, "issues: {}", envelope["issues"]);
    let extras = envelope["extraFiles"].as_array().expect("extraFiles");
    assert!(!extras.is_empty(), "the script-level export is captured too");
    println!(
        "[bonedry_smoke] script-level export → {} extra file(s)",
        extras.len()
    );

    // ── 5. a facial clip: blink + lip-sync export glTF morph targets ───────
    // Text-driven grapheme→viseme at a fixed cps — NOT aligned to an audio
    // track; the export writes `blink`/`jaw_open`/`smile` morph target names
    // into the glTF JSON chunk, which is uncompressed inside the GLB. The
    // body motion (`idle_breathe`) is required: facial statements alone
    // leave the clip inactive (no clipName).
    let envelope = dispatch(serde_json::json!({
        "script": r#"
units("m")
rig = biped_rig("villager", res=32, mode="cor")
clip = rig | animate(name="talk", duration=3.0, fps=24, loop=true)
  | idle_breathe(amp=1.0)
  | blink_cycle(interval=1.2, duration=0.15)
  | lip_sync("Selamat pagi, warga desa!", at=0.1, cps=12)
"#,
        "format": "glb",
        "name": "talker",
    }))
    .await;
    assert_eq!(envelope["ok"], true, "issues: {}", envelope["issues"]);
    assert_eq!(envelope["clipName"], "talk");
    let frames = envelope["clipFrames"].as_i64().unwrap_or(0);
    assert!(frames > 1, "the talk clip has frames, got {frames}");
    let (_, bytes) = kawai_office::store::read_file(
        "smoke-user",
        envelope["fileId"].as_str().expect("fileId"),
    )
    .unwrap_or_else(|e| panic!("talker.glb is not in the store: {e}"));
    for morph in ["blink", "jaw_open", "smile"] {
        assert!(
            bytes.windows(morph.len()).any(|w| w == morph.as_bytes()),
            "{morph} morph target missing from the exported glb"
        );
    }
    println!(
        "[bonedry_smoke] talker.glb: facial morphs exported, {} frames, {} ms",
        frames, envelope["elapsedMs"]
    );

    // ── 6. the safety contracts ────────────────────────────────────────────
    let toolset =
        kawai_lib::logic::civitai_tools::toolset("smoke-user").expect("toolset is Some");
    for bad in [
        "m = load(\"/etc/passwd\")",
        "m = load(\"mesh.glb\")",
        "m = load()",
        "c = load_anim(\"walk.glb\")",
        "p = load_svg(\"art.svg\")",
        "x = policy_rollout(\"p.bdpol.json\", duration=2.0)",
    ] {
        let refused = toolset
            .execute(
                kawai_lib::logic::bonedry_tools::RIG_TOOL,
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
    // A 3D scene refuses a 2D-only format.
    let refused = toolset
        .execute(
            kawai_lib::logic::bonedry_tools::RIG_TOOL,
            serde_json::json!({ "script": GEARBOX, "format": "spritesheet_png" }).to_string(),
        )
        .await;
    assert!(
        refused
            .error_message()
            .unwrap_or_default()
            .contains("2D-only"),
        "a 2D-only format on a 3D scene must be refused: {:?}",
        refused.error_message()
    );
    println!("[bonedry_smoke] filesystem reads refused, 2D-only format refused ✓");
}
