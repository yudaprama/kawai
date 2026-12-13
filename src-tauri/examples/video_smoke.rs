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
// Usage (from src-tauri/):
//   cargo run --features jolteon,tts --example video_smoke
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

    println!("[video_smoke] OK");
}
