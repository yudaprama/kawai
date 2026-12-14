// Headless smoke for the video lane (features "jolteon" + "tts").
//
// Exercises the REAL chain end-to-end: the generator toolset merge →
// `media_storyboard` (2 shots: stills + Supertonic narration, one manifest in
// the Library) → `media_video_render` on that manifest → one MP4 (single-pass
// ffmpeg, H.264 + AAC). The MP4's bytes are verified directly (ftyp box) and
// its MEASURED duration (parsed from the sidecar's own `-i` output) must
// match the storyboard's declared shot-second sum. Then the contracts: a
// video without a manifest is refused, a bogus manifest id is refused.
//
// An unconditional third pass runs `kenburns` — an `imageFileId` shot that
// slow-zooms with NO renderer (the one motion available on Android): the
// manifest must carry the zoom defaults and the video must report
// `motionShots: 1` with an empty `issues`.
//
// With `--glb <path>` a second, MOVING storyboard runs: the stored model is one
// shot whose frame is a camera orbit (`motion: {kind:"orbit", from:22, to:382}`).
// The still stays the poster; `media_video_render` renders the frames at video
// time and flattens them into the same single-pass encode. The envelope must
// report `motionShots: 1` with NO issue — that is the proof the motion ladder
// ran instead of quietly falling back to the still (a refused or over-cap
// motion lands in `issues` and keeps the still).
//
// Usage (from src-tauri/):
//   cargo run --features jolteon,tts --example video_smoke
//   cargo run --features jolteon,tts --example video_smoke -- --glb path/to/model.glb
//     (any mesh the Jolteon loader reads works — a committed cube fixture
//      lives at tests/fixtures/motion-cube.obj, which CI's media-smoke job
//      passes; .glb/.gltf/.obj/.stl are all valid orbit inputs)
//
// Prereq: the sidecar binary exists (scripts/ffmpeg/build-minimal.sh) or is
// installed (ffmpeg_setup) — the toolset is None without it and the smoke
// says so instead of failing mysteriously.

use kawai_tools::ToolSet;

const SHOTS: &str = r#"{
  "shots": [
    { "name": "pembuka", "narration": "Selamat pagi, warga desa!", "script": "box(0.5, 0.5, 0.5) | mat(\"plain\", base=(0.4, 0.6, 0.4))\nrender(engine=\"fast\", res=(640, 360), spp=4, strict=false)" },
    { "name": "tutup", "narration": "Terima kasih sudah menonton.", "script": "sphere(0.4) | mat(\"paint\", base=(0.6, 0.2, 0.2))\nrender(engine=\"fast\", res=(640, 360), spp=4, strict=false)" }
  ],
  "name": "kisah-desa",
  "resolution": "640x360",
  "voice": "F1"
}"#;

/// `--glb <path>` adds the moving-shot pass (see the header).
struct Opts {
    glb: Option<String>,
}

impl Opts {
    fn parse() -> Self {
        let mut opts = Opts { glb: None };
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--glb" => opts.glb = args.next(),
                other => {
                    eprintln!("unknown argument: {other}");
                    std::process::exit(2);
                }
            }
        }
        opts
    }
}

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
    Err(result.error_message().unwrap_or("no error message").to_string())
}

/// Parse `Duration: 00:00:06.00` out of `ffmpeg -i`'s stderr (no ffprobe in
/// the minimal sidecar — `-i` IS the probe).
fn measured_duration_seconds(bin: &std::path::Path, mp4: &std::path::Path) -> Result<f64, String> {
    let output = std::process::Command::new(bin)
        .arg("-hide_banner")
        .arg("-i")
        .arg(mp4)
        .output()
        .map_err(|e| format!("gagal menjalankan sidecar: {e}"))?;
    let text = String::from_utf8_lossy(&output.stderr);
    let line = text
        .lines()
        .find(|l| l.contains("Duration:"))
        .ok_or_else(|| format!("tidak ada Duration di output: {text}"))?;
    let stamp = line
        .split("Duration:")
        .nth(1)
        .and_then(|s| s.split(',').next())
        .map(str::trim)
        .ok_or_else(|| format!("Duration tidak terbaca: {line}"))?;
    let parts: Vec<&str> = stamp.split(':').collect();
    if parts.len() != 3 {
        return Err(format!("Duration tidak berformat h:mm:ss.cs: {stamp}"));
    }
    let (h, m, s) = (
        parts[0].parse::<f64>().map_err(|e| format!("{stamp}: {e}"))?,
        parts[1].parse::<f64>().map_err(|e| format!("{stamp}: {e}"))?,
        parts[2].parse::<f64>().map_err(|e| format!("{stamp}: {e}"))?,
    );
    Ok(h * 3600.0 + m * 60.0 + s)
}

#[tokio::main]
async fn main() {
    let opts = Opts::parse();
    kawai_lib::auth::load_dotenv();

    let root = std::env::temp_dir().join(format!("kawai-video-smoke-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("temp data root");
    std::env::set_var("KAWAI_DATA_DIR", &root);

    assert!(
        kawai_lib::logic::video::supported(),
        "the video lane is not available in this build/host (needs jolteon + tts)"
    );
    assert!(
        kawai_lib::logic::ffmpeg::ready_fast(),
        "the sidecar binary is missing — run scripts/ffmpeg/build-minimal.sh first"
    );

    // The REAL agent toolset — the merge point, not the lane alone.
    let toolset =
        kawai_lib::logic::civitai_tools::toolset("smoke-user").expect("toolset is Some");
    assert!(
        toolset.has_tool(kawai_lib::logic::video_tools::VIDEO_TOOL),
        "toolset must carry {}",
        kawai_lib::logic::video_tools::VIDEO_TOOL
    );
    println!("[video_smoke] toolset carries media_video_render");

    // 1. the storyboard that produces the manifest
    let board = dispatch(
        &toolset,
        kawai_lib::logic::storyboard_tools::STORY_TOOL,
        serde_json::from_str(SHOTS).expect("shot args"),
    )
    .await
    .expect("storyboard lands");
    let manifest_id = board["manifestFileId"]
        .as_str()
        .expect("manifestFileId in the storyboard envelope")
        .to_string();
    let declared = board["totalSeconds"].as_f64().expect("totalSeconds");
    println!(
        "[video_smoke] storyboard: {} shots, {:.1}s declared, manifest {}",
        board["shots"].as_array().map(Vec::len).unwrap_or_default(),
        declared,
        manifest_id
    );

    // 2. the video render on that manifest
    let video = dispatch(
        &toolset,
        kawai_lib::logic::video_tools::VIDEO_TOOL,
        serde_json::json!({ "manifestFileId": manifest_id }),
    )
    .await
    .expect("video lands");
    assert_eq!(video["kind"], "media_video");
    assert_eq!(video["fps"], 24);
    assert_eq!(video["shots"], 2);
    let video_id = video["fileId"].as_str().expect("fileId").to_string();
    let size = video["sizeBytes"].as_u64().expect("sizeBytes");
    assert!(size > 1_000, "an MP4 of {size} bytes is not a video");
    println!(
        "[video_smoke] video: {} ({} bytes, {}x{})",
        video_id,
        size,
        video["width"].as_u64().unwrap_or_default(),
        video["height"].as_u64().unwrap_or_default()
    );

    // 3. the bytes: a real MP4 (ftyp box) whose MEASURED duration matches the
    //    storyboard's declared total
    let (_, mp4) = kawai_office::store::read_file("smoke-user", &video_id).expect("stored mp4");
    assert!(mp4.len() > 12, "an MP4 of {} bytes is not a video", mp4.len());
    assert_eq!(&mp4[4..8], b"ftyp", "not an MP4 container");
    // write to temp for the sidecar's own -i probe
    let mp4_path = root.join("probe.mp4");
    std::fs::write(&mp4_path, &mp4).expect("temp mp4");
    let bin = kawai_lib::logic::ffmpeg::bin_path().await.expect("sidecar");
    let measured = measured_duration_seconds(&bin, &mp4_path).expect("duration parses");
    assert!(
        (measured - declared).abs() < 0.5,
        "measured {measured:.2}s vs declared {declared:.2}s"
    );
    println!(
        "[video_smoke] measured duration {measured:.2}s ≈ declared {declared:.2}s — the timeline is the narration"
    );

    // 4. the contracts
    let bogus = dispatch(
        &toolset,
        kawai_lib::logic::video_tools::VIDEO_TOOL,
        serde_json::json!({ "manifestFileId": "doc_does_not_exist" }),
    )
    .await;
    assert!(bogus.is_err(), "a bogus manifest id must fail");
    let no_manifest = dispatch(
        &toolset,
        kawai_lib::logic::video_tools::VIDEO_TOOL,
        serde_json::json!({}),
    )
    .await;
    assert!(
        no_manifest.err().map(|m| m.contains("manifestFileId")).unwrap_or(false),
        "a missing manifestFileId must say so"
    );
    println!("[video_smoke] refusals hold");

    // 5. kenburns: an image shot that moves with NO renderer — the one motion
    //    available on Android. The source is a gradient PNG generated HERE (no
    //    committed fixture), so this pass runs everywhere the smoke runs.
    let src = image::RgbaImage::from_fn(64, 64, |x, y| {
        image::Rgba([(x * 4) as u8, (y * 4) as u8, 128, 255])
    });
    let mut kb_png = Vec::new();
    src.write_to(&mut std::io::Cursor::new(&mut kb_png), image::ImageFormat::Png)
        .expect("gradient png");
    let stored_ken = kawai_office::store::import_bytes("smoke-user", "kenburns.png", &kb_png)
        .expect("store the gradient");
    let zoomed = dispatch(
        &toolset,
        kawai_lib::logic::storyboard_tools::STORY_TOOL,
        serde_json::json!({
            "name": "kenburns",
            "voice": "F1",
            "shots": [{
                "name": "mendekat",
                "narration": "Perlahan mendekat ke gambar.",
                "imageFileId": stored_ken.id,
                "motion": { "kind": "kenburns" }
            }]
        }),
    )
    .await
    .expect("the kenburns storyboard lands");
    let kb_shot = &zoomed["shots"][0];
    assert_eq!(kb_shot["motion"]["kind"], "kenburns");
    assert_eq!(kb_shot["motion"]["from"].as_f64(), Some(1.0), "zoom default");
    assert_eq!(kb_shot["motion"]["to"].as_f64(), Some(1.2), "zoom default");
    let kb_manifest = zoomed["manifestFileId"]
        .as_str()
        .expect("manifestFileId")
        .to_string();
    let kb_declared = zoomed["totalSeconds"].as_f64().expect("totalSeconds");

    let kb_video = dispatch(
        &toolset,
        kawai_lib::logic::video_tools::VIDEO_TOOL,
        serde_json::json!({ "manifestFileId": kb_manifest }),
    )
    .await
    .expect("the kenburns video lands");
    assert_eq!(kb_video["motionShots"], 1, "the image shot swept");
    let kb_issues = kb_video["issues"].as_array().cloned().unwrap_or_default();
    assert!(kb_issues.is_empty(), "kenburns fell back: {kb_issues:?}");
    let kb_id = kb_video["fileId"].as_str().expect("fileId").to_string();
    let (_, kb_mp4) = kawai_office::store::read_file("smoke-user", &kb_id).expect("stored mp4");
    assert_eq!(&kb_mp4[4..8], b"ftyp", "not an MP4 container");
    let kb_path = root.join("kenburns.mp4");
    std::fs::write(&kb_path, &kb_mp4).expect("temp kenburns mp4");
    let kb_measured = measured_duration_seconds(&bin, &kb_path).expect("duration parses");
    assert!(
        (kb_measured - kb_declared).abs() < 0.5,
        "kenburns: measured {kb_measured:.2}s vs declared {kb_declared:.2}s"
    );
    println!(
        "[video_smoke] kenburns: zoom 1.0×→1.2× over {kb_declared:.1}s → {kb_id} ({} bytes, measured {kb_measured:.2}s) — the image swept with no renderer",
        kb_mp4.len()
    );

    // 6. motion: a stored model whose frame sweeps the camera for the whole line
    if let Some(glb) = opts.glb.as_deref() {
        let bytes = std::fs::read(glb).unwrap_or_else(|e| panic!("read {glb}: {e}"));
        let file_name = std::path::Path::new(glb)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("model.glb");
        let stored = kawai_office::store::import_bytes("smoke-user", file_name, &bytes)
            .unwrap_or_else(|e| panic!("import {glb}: {e}"));
        println!("[video_smoke] model stored as {}", stored.id);

        // the storyboard validates the motion request (a bad range fails HERE)
        // and carries it into the manifest; the still is the poster frame
        let moving = dispatch(
            &toolset,
            kawai_lib::logic::storyboard_tools::STORY_TOOL,
            serde_json::json!({
                "name": "orbit",
                "resolution": "640x360",
                "voice": "F1",
                "shots": [{
                    "name": "keliling",
                    "narration": "Desa ini indah saat senja.",
                    "fileId": stored.id,
                    "motion": { "kind": "orbit", "from": 22, "to": 382 }
                }]
            }),
        )
        .await
        .expect("the moving storyboard lands");
        let shot = &moving["shots"][0];
        assert_eq!(shot["motion"]["kind"], "orbit", "motion must reach the manifest");
        assert_eq!(shot["motion"]["from"].as_f64(), Some(22.0), "orbit start");
        assert_eq!(shot["motion"]["to"].as_f64(), Some(382.0), "orbit end");
        let board_issues = moving["issues"].as_array().cloned().unwrap_or_default();
        assert!(
            board_issues.is_empty(),
            "the motion request was refused: {board_issues:?}"
        );
        let moving_manifest = moving["manifestFileId"]
            .as_str()
            .expect("manifestFileId")
            .to_string();
        let moving_declared = moving["totalSeconds"].as_f64().expect("totalSeconds");

        // the video re-renders the shot's frames at video time and flattens
        // them into the same single-pass encode
        let moving_video = dispatch(
            &toolset,
            kawai_lib::logic::video_tools::VIDEO_TOOL,
            serde_json::json!({ "manifestFileId": moving_manifest }),
        )
        .await
        .expect("the moving video lands");
        assert_eq!(moving_video["kind"], "media_video");
        assert_eq!(moving_video["shots"], 1);
        assert_eq!(moving_video["motionShots"], 1, "one moving shot expected");
        let video_issues = moving_video["issues"].as_array().cloned().unwrap_or_default();
        assert!(
            video_issues.is_empty(),
            "motion fell back to the still: {video_issues:?}"
        );
        let moving_id = moving_video["fileId"].as_str().expect("fileId").to_string();

        let (_, moving_mp4) =
            kawai_office::store::read_file("smoke-user", &moving_id).expect("stored mp4");
        assert_eq!(&moving_mp4[4..8], b"ftyp", "not an MP4 container");
        let moving_path = root.join("orbit.mp4");
        std::fs::write(&moving_path, &moving_mp4).expect("temp orbit mp4");
        let moving_measured =
            measured_duration_seconds(&bin, &moving_path).expect("duration parses");
        assert!(
            (moving_measured - moving_declared).abs() < 0.5,
            "orbit: measured {moving_measured:.2}s vs declared {moving_declared:.2}s"
        );
        println!(
            "[video_smoke] motion: orbit 22°→382° over {moving_declared:.1}s → {moving_id} ({} bytes, measured {moving_measured:.2}s) — frames rendered, not the still",
            moving_mp4.len()
        );
    }

    println!("[video_smoke] OK");
}
