// Headless smoke for the storyboard agent tool (features "jolteon" + "tts";
// the rigged-shot case adds "bonedry").
//
// Exercises the REAL path end-to-end: the generator toolset merge → the
// `media_storyboard` dispatch → per shot a posed Jolteon still + a Supertonic
// narration clip → the office store → the flat `media_storyboard` envelope
// with per-shot `posedAt`/`seconds`. Then the lane's contracts: an empty shot
// list is refused, the shot cap is refused, and a failing shot is skipped
// into `issues` while the rest of the storyboard still lands.
//
// Usage (from src-tauri/):
//   cargo run --features jolteon,tts --example storyboard_smoke
//   cargo run --features jolteon,tts,bonedry --example storyboard_smoke -- --rigged
//     (shot 1 poses a BoneDry talking biped mid-clip)

const TALKER_SCRIPT: &str = r#"
units("m")
rig = biped_rig("villager", res=32, mode="cor")
clip = rig | animate(name="talk", duration=3.0, fps=24, loop=true)
  | idle_breathe(amp=1.0)
  | blink_cycle(interval=1.2, duration=0.15)
  | lip_sync("Selamat pagi, warga desa!", at=0.1, cps=12)
"#;

async fn dispatch(args: serde_json::Value) -> Result<serde_json::Value, String> {
    let toolset =
        kawai_lib::logic::civitai_tools::toolset("smoke-user").expect("toolset is Some");
    let name = kawai_lib::logic::storyboard_tools::STORY_TOOL;
    let result = toolset.execute(name, args.to_string()).await;
    if let Some(body) = result.text() {
        let envelope: serde_json::Value =
            serde_json::from_str(&body).expect("envelope is JSON");
        assert_eq!(envelope["kind"], "media_storyboard");
        return Ok(envelope);
    }
    Err(result.error_message().unwrap_or("no error message").to_string())
}

#[tokio::main]
async fn main() {
    kawai_lib::auth::load_dotenv();

    let root = std::env::temp_dir().join(format!("kawai-storyboard-smoke-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("temp data root");
    std::env::set_var("KAWAI_DATA_DIR", &root);

    assert!(
        kawai_lib::logic::storyboard::supported(),
        "the storyboard lane is not available in this build/host (needs on-device speech)"
    );

    // The REAL agent toolset — the merge point, not the lane alone.
    let toolset =
        kawai_lib::logic::civitai_tools::toolset("smoke-user").expect("toolset is Some");
    assert!(
        toolset.has_tool(kawai_lib::logic::storyboard_tools::STORY_TOOL),
        "toolset must carry {}",
        kawai_lib::logic::storyboard_tools::STORY_TOOL
    );

    // ── 1. the rigged shot, when bonedry is linked ─────────────────────────
    #[cfg(feature = "bonedry")]
    let rig_file = if std::env::args().any(|a| a == "--rigged") {
        let talker = kawai_lib::logic::bonedry::animate(
            "smoke-user",
            kawai_lib::logic::bonedry::RigRequest {
                script: Some(TALKER_SCRIPT.to_string()),
                file_id: None,
                format: Some("glb".to_string()),
                name: Some("talker".to_string()),
                strict: Some(false),
            },
        )
        .await
        .expect("rig lane runs");
        assert!(talker.ok, "rig issues: {:?}", talker.issues);
        println!(
            "[storyboard_smoke] talker.glb stored as {} ({} frames)",
            talker.file_id,
            talker.clip_frames.unwrap_or_default()
        );
        Some(talker.file_id)
    } else {
        None
    };
    #[cfg(not(feature = "bonedry"))]
    let rig_file: Option<String> = {
        if std::env::args().any(|a| a == "--rigged") {
            eprintln!("[storyboard_smoke] --rigged ignored: build with --features bonedry");
        }
        None
    };

    // ── 2. a two-shot storyboard ───────────────────────────────────────────
    let mut shot_one = serde_json::json!({
        "name": "pembuka",
        "narration": "Selamat pagi, warga desa. Hari kita mulai dengan kabar baik.",
    });
    if let Some(file_id) = &rig_file {
        // `at` poses a stored rigged glb; a `script` render has nothing to
        // pose, so the fallback path must leave it off.
        shot_one["fileId"] = serde_json::json!(file_id);
        shot_one["at"] = serde_json::json!(0.5);
    } else {
        shot_one["script"] = serde_json::json!(
            "box(0.5, 0.5, 0.5) | mat(\"plain\", base=(0.4,0.6,0.4))\nrender(engine=\"fast\", res=(640, 360), spp=4, strict=false)"
        );
    }
    let envelope = dispatch(serde_json::json!({
        "shots": [
            shot_one,
            {
                "name": "tutup",
                "narration": "Terima kasih sudah menonton cerita hari ini.",
                "script": "sphere(0.4) | mat(\"paint\", base=(0.6,0.2,0.2))\nrender(engine=\"fast\", res=(640, 360), spp=4, strict=false)",
            },
        ],
        "name": "desa",
        "resolution": "640x360",
        "voice": "F1",
    }))
    .await
    .expect("storyboard runs");
    assert_eq!(envelope["ok"], true, "issues: {}", envelope["issues"]);
    let shots = envelope["shots"].as_array().expect("shots");
    assert_eq!(shots.len(), 2, "both shots landed, issues: {}", envelope["issues"]);
    assert!(
        envelope["totalSeconds"].as_f64().unwrap_or(0.0) > 0.0,
        "narration durations accumulate"
    );
    if rig_file.is_some() {
        assert_eq!(
            shots[0]["posedAt"].as_f64(),
            Some(0.5),
            "the rigged shot reports its pose time"
        );
    } else {
        assert!(shots[0]["posedAt"].is_null(), "a script shot never poses");
    }
    println!(
        "[storyboard_smoke] index doc: {} (kawai-file://{}), total {:.1}s, {} ms",
        envelope["fileName"],
        envelope["fileId"],
        envelope["totalSeconds"].as_f64().unwrap_or(0.0),
        envelope["elapsedMs"]
    );

    // The store serves every artifact, with the right magic bytes.
    for (index, shot) in shots.iter().enumerate() {
        let image_id = shot["imageFileId"].as_str().expect("imageFileId");
        let audio_id = shot["audioFileId"].as_str().expect("audioFileId");
        let (_, image) = kawai_office::store::read_file("smoke-user", image_id)
            .unwrap_or_else(|e| panic!("{image_id} is not in the store: {e}"));
        let (_, audio) = kawai_office::store::read_file("smoke-user", audio_id)
            .unwrap_or_else(|e| panic!("{audio_id} is not in the store: {e}"));
        assert_eq!(&image[0..4], b"\x89PNG", "shot {index} still is a PNG");
        assert_eq!(&audio[0..4], b"RIFF", "shot {index} narration is a WAV");
        println!(
            "[storyboard_smoke] shot {}: {} bytes of PNG + {} bytes of WAV, {:.1}s, posedAt={}",
            shot["name"].as_str().unwrap_or("?"),
            image.len(),
            audio.len(),
            shot["seconds"].as_f64().unwrap_or(0.0),
            shot["posedAt"]
        );
    }

    // ── 3. a Library image is reused verbatim (the Android-capable path) ──
    let source_image = shots[0]["imageFileId"].as_str().expect("source image id");
    let image_only = dispatch(serde_json::json!({
        "shots": [{
            "name": "reuse",
            "narration": "Gambar Library ini menjadi frame tanpa render ulang.",
            "imageFileId": source_image,
        }],
        "name": "reuse-image",
        "voice": "F1",
    }))
    .await
    .expect("image-backed storyboard runs");
    assert_eq!(image_only["ok"], true, "issues: {}", image_only["issues"]);
    assert_eq!(image_only["shots"][0]["imageFileId"], source_image);
    assert_eq!(image_only["shots"][0]["width"], shots[0]["width"]);
    assert_eq!(image_only["shots"][0]["height"], shots[0]["height"]);
    println!("[storyboard_smoke] Library image reused as an Android-capable shot ✓");
 
    let envelope = dispatch(serde_json::json!({
        "shots": [
            { "name": "mati", "narration": "shot ini gagal", "fileId": "doc_does_not_exist" },
            {
                "name": "hidup",
                "narration": "Adegan ini tetap jalan.",
                "script": "box(0.4,0.4,0.4)\nrender(engine=\"fast\", res=(320, 320), spp=4, strict=false)",
            },
        ],
        "name": "sebagian",
        "resolution": "320x320",
    }))
    .await
    .expect("partial storyboard still runs");
    assert_eq!(envelope["ok"], true);
    assert_eq!(envelope["shots"].as_array().map(Vec::len), Some(1));
    assert!(
        envelope["issues"]
            .as_array()
            .expect("issues")
            .iter()
            .any(|i| i.as_str().unwrap_or("").contains("mati")),
        "the failed shot is named in issues: {}",
        envelope["issues"]
    );
    println!(
        "[storyboard_smoke] partial run: 1 of 2 shots landed, issue: {}",
        envelope["issues"][0]
    );

    // ── 5. the refusals ────────────────────────────────────────────────────
    let refused = dispatch(serde_json::json!({ "shots": [] })).await;
    assert!(refused.is_err(), "an empty shot list is refused");
    let refused = dispatch(serde_json::json!({
        "shots": (0..9).map(|i| serde_json::json!({
            "name": format!("s{i}"),
            "narration": "x",
            "script": "box(0.1,0.1,0.1)"
        })).collect::<Vec<_>>(),
    }))
    .await;
    assert!(refused.is_err(), "past MAX_SHOTS is refused");
    println!("[storyboard_smoke] empty list and shot cap refused ✓");

    println!("[storyboard_smoke] OK");
}
