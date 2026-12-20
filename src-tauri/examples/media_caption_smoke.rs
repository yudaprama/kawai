// Headless smoke for the captions lane (feature "captions").
//
// Exercises the REAL chain end-to-end: the generator toolset merge →
// `media_caption` over a Library audio file → 16 kHz mono decode through the
// media-edit FFmpeg seam → LiteRT-LM Omni (qwen3-asr) → transcript + SRT in
// the office Library. The fixture is the committed Indonesian clip
// (`tests/fixtures/omni-spike-short.wav`, synthesized with macOS `say`); the
// transcript must contain its ground-truth words. The SRT is read back from
// the store and its segment clocks must fall inside the clip. Refusals: an
// empty fileId, and a bogus fileId.
//
// Usage (from src-tauri/):
//   cargo run --example media_caption_smoke --features captions
//
// Prereq: the `liblitert-omni` dylib staged beside `liblitert-lm`
// (LITERT_OMNI_LIB_DIR / cognee-litert-lm/native/) and the model bundle
// `qwen3_asr_0.6b_5s_i8.litertlm` (downloaded on first use into
// ~/.kawai/models/, ~915 MB). The bazel dylib build and this smoke are CI
// work — the machine-load rule keeps them off dev laptops (the omni-spike
// workflow runs exactly this after building the dylib).

use kawai_office::store::{self, ArtifactKind};
use kawai_tools::ToolSet;

const FIXTURE: &str = "tests/fixtures/omni-spike-short.wav";
/// Ground truth of the fixture (what macOS `say -v Damayanti` was told).
const GROUND_TRUTH_MARKERS: &[&str] = &["damayanti", "menguji"];

fn wav_bytes(seconds: f64, rate: u32) -> Vec<u8> {
    let samples = (seconds * f64::from(rate)) as u32;
    let data_len = samples * 2;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes()); // byte rate
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for index in 0..samples {
        let t = f64::from(index) / f64::from(rate);
        let value = (t * 440.0 * std::f64::consts::TAU).sin() * 0.2;
        let sample = (value * f64::from(i16::MAX)) as i16;
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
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
    Err(result
        .error_message()
        .unwrap_or("no error message")
        .to_string())
}

fn main() {
    // The libsql/office stack is sync; the lane is async — run one runtime.
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime")
        .block_on(run());
}

async fn run() {
    if !kawai_lib::logic::media_caption::supported() {
        panic!("this build must carry the captions feature");
    }
    let user_id = "smoke-captions";

    // 1. the model bundle (download on first use — the app's exact path)
    let started = std::time::Instant::now();
    let token = tokio_util::sync::CancellationToken::new();
    let model_path = kawai_lib::logic::media_caption::ensure_model(&token, |received, total| {
        if total > 0 && received % (200 << 20) < (1 << 20) {
            eprintln!(
                "[model] {:.0}/{:.0} MB",
                received as f64 / 1e6,
                total as f64 / 1e6
            );
        }
    })
    .await
    .expect("model bundle present");
    eprintln!(
        "[model] {} ({:.0} MB) ready in {:.1}s",
        model_path.display(),
        std::fs::metadata(&model_path).map(|m| m.len()).unwrap_or(0) as f64 / 1e6,
        started.elapsed().as_secs_f64()
    );
    let status = kawai_lib::logic::media_caption::model_status();
    assert!(status.installed, "model status must see the bundle");

    // 2. the fixture in the Library (a REAL spoken clip, not the sine wave —
    // the sine is only the refusal target below)
    let spoken = std::path::Path::new(FIXTURE).to_path_buf();
    let spoken = if spoken.is_file() {
        spoken
    } else {
        panic!("fixture missing: {FIXTURE} (commit it with the repo)");
    };
    let spoken_bytes = std::fs::read(&spoken).expect("read fixture");
    let spoken_file = store::import_as(
        user_id,
        "omni-spike-short.wav",
        &spoken_bytes,
        ArtifactKind::for_ext("wav"),
        "media_caption_smoke",
        None,
    )
    .expect("import fixture");
    let _sine_file = store::import_as(
        user_id,
        "sine.wav",
        &wav_bytes(1.0, 16_000),
        ArtifactKind::for_ext("wav"),
        "media_caption_smoke",
        None,
    )
    .expect("import sine");

    // 3. the generator toolset carries the captions tool
    let set = kawai_lib::logic::media_caption_tools::toolset(user_id).expect("captions toolset");
    assert!(set.has_tool(kawai_lib::logic::media_caption_tools::CAPTION_TOOL));

    // 4. the real transcription
    let started = std::time::Instant::now();
    let envelope = dispatch(
        &set,
        kawai_lib::logic::media_caption_tools::CAPTION_TOOL,
        serde_json::json!({ "fileId": spoken_file.id, "language": "id", "name": "omni spike" }),
    )
    .await
    .expect("caption the fixture");
    eprintln!(
        "[caption] done in {:.1}s: {}",
        started.elapsed().as_secs_f64(),
        envelope["text"].as_str().unwrap_or("")
    );
    assert_eq!(envelope["kind"], "media_captions", "flat envelope");
    assert_eq!(envelope["engine"], "litert-omni");
    assert!(envelope["timingsEstimated"].as_bool().unwrap_or(false));
    let text = envelope["text"].as_str().unwrap_or_default().to_lowercase();
    for marker in GROUND_TRUTH_MARKERS {
        assert!(
            text.contains(marker),
            "transcript must mention '{marker}': {text}"
        );
    }
    let duration = envelope["durationSecs"].as_f64().expect("durationSecs");
    assert!(
        (duration - 7.4).abs() < 1.0,
        "clip is 7.4 s, envelope says {duration}"
    );

    // 5. the SRT landed in the Library and its clocks are inside the clip
    let srt_id = envelope["srtFileId"].as_str().expect("srtFileId");
    let srt_path = store::file_path(user_id, srt_id).expect("srt path");
    let srt = std::fs::read_to_string(&srt_path).expect("read srt");
    assert!(srt.contains("-->"), "srt carries timing lines: {srt}");
    assert!(srt.contains("00:00:"), "srt clocks start at zero");
    for line in srt.lines().filter(|line| line.contains("-->")) {
        let end = line
            .split("-->")
            .nth(1)
            .and_then(|clock| clock.trim().split(',').next())
            .and_then(parse_hms)
            .expect("srt end clock parses");
        assert!(end <= duration + 0.5, "srt clock {end} within {duration}");
    }
    let segments = envelope["segments"].as_array().expect("segments");
    assert!(!segments.is_empty(), "segments present");
    assert_eq!(
        segments.last().and_then(|last| last["end"].as_f64()),
        Some(duration),
        "last segment ends at the clip end"
    );

    // 6. refusals
    let missing = dispatch(
        &set,
        kawai_lib::logic::media_caption_tools::CAPTION_TOOL,
        serde_json::json!({ "fileId": "does-not-exist" }),
    )
    .await;
    assert!(missing.is_err(), "a bogus fileId must be refused");
    let empty = dispatch(
        &set,
        kawai_lib::logic::media_caption_tools::CAPTION_TOOL,
        serde_json::json!({}),
    )
    .await;
    // Empty fileId reaches the engine path and fails on the file lookup —
    // either way it must not panic or produce an envelope.
    assert!(empty.is_err() || empty.unwrap().get("text").is_none());

    eprintln!("media_caption_smoke: OK");
}

/// `HH:MM:SS` to seconds (SRT clock without the millis part).
fn parse_hms(clock: &str) -> Option<f64> {
    let mut parts = clock.trim().split(':').rev();
    let seconds: f64 = parts.next()?.parse().ok()?;
    let minutes: f64 = parts.next().unwrap_or("0").parse().ok()?;
    let hours: f64 = parts.next().unwrap_or("0").parse().ok()?;
    Some(hours * 3600.0 + minutes * 60.0 + seconds)
}
