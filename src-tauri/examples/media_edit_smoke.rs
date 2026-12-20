// Headless smoke for the video-editing lane (feature "media-edit").
//
// Exercises the REAL chain end-to-end: the generator toolset merge →
// `media_edit` over Library clips → one H.264 MP4. A generated PNG still plus a
// generated WAV are imported into the office store, then edited with two
// audio overlays (speed + pitch preservation + gain + fades, mixed together)
// and a sound layer over the mix; the stored MP4 is probed back (video AND
// audio streams, duration). A second pass trims two stretches of that MP4 and
// joins them. A third pass is an audio-only preview: the same mix rendered to
// a WAV with no video. Then the contracts: no clips, a bogus file id, a trim on
// a still, an odd resolution, bad audio overlay fields (rate, gain, fade,
// non-audio), a bus with no chain and an audio-only request with nothing to mix
// are all refused with a message naming the problem.
//
// Usage (from src-tauri/):
//   cargo run --example media_edit_smoke --features media-edit
//
// Prereq: FFmpeg >= 7 development libraries the linker finds (`pkg-config
// --modversion libavcodec`, or FFMPEG_DIR pointing at a prefix) and their
// shared libraries on the runtime path. The build is heavy (the whole FFmpeg
// binding); CI's media-smoke job is where it runs.

use kawai_office::store::{self, ArtifactKind};
use kawai_tools::ToolSet;

/// A solid-colour PNG.
fn png_bytes(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut image = image::RgbaImage::new(width, height);
    for pixel in image.pixels_mut() {
        *pixel = image::Rgba(rgba);
    }
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .expect("encode png");
    out
}

/// A one-second 440 Hz sine as 16-bit mono PCM WAV at `rate`.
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

fn number(envelope: &serde_json::Value, key: &str) -> f64 {
    envelope[key]
        .as_f64()
        .unwrap_or_else(|| panic!("{key} is not a number in {envelope}"))
}

#[tokio::main]
async fn main() {
    let root = std::env::temp_dir().join(format!("kawai-media-edit-smoke-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("temp data root");
    std::env::set_var("KAWAI_DATA_DIR", &root);

    assert!(
        kawai_lib::logic::media_edit::supported(),
        "the editing lane is not available in this build/host (needs media-edit)"
    );

    let user = "smoke-user";
    let still = store::import_as(
        user,
        "still.png",
        &png_bytes(64, 64, [200, 40, 40, 255]),
        ArtifactKind::Image,
        "smoke",
        None,
    )
    .expect("import still");
    let sound = store::import_as(
        user,
        "tone.wav",
        &wav_bytes(1.0, 48_000),
        ArtifactKind::Audio,
        "smoke",
        None,
    )
    .expect("import wav");

    // The REAL agent toolset — the merge point, not the lane alone.
    let toolset = kawai_lib::logic::civitai_tools::toolset(user).expect("toolset is Some");
    assert!(
        toolset.has_tool(kawai_lib::logic::media_edit_tools::EDIT_TOOL),
        "toolset must carry media_edit"
    );
    println!("[media_edit_smoke] toolset carries media_edit");

    // 1. still + two audio overlays (speed/preservePitch/volume/fades) and a
    //    sound layer over the mix → MP4
    let envelope = dispatch(
        &toolset,
        "media_edit",
        serde_json::json!({
            "clips": [{
                "fileId": still.id,
                "seconds": 1.0,
                "audios": [
                    {
                        "fileId": sound.id,
                        "trimStart": 0.0,
                        "trimEnd": 1.0,
                        "at": 0.0,
                        "speed": 0.5,
                        "preservePitch": true,
                        "volume": 0.6,
                        "fadeIn": 0.1,
                        "fadeOut": 0.2
                    },
                    {
                        "fileId": sound.id,
                        "trimStart": 0.2,
                        "trimEnd": 0.8,
                        "at": 0.2,
                        "speed": 1.0,
                        "preservePitch": false,
                        "volume": 0.3,
                        "fadeIn": 0.05,
                        "fadeOut": 0.1
                    }
                ]
            }],
            "buses": [{ "chain": "volume=1.2", "strength": 0.5, "fadeIn": 0.1 }],
            "name": "edit-still",
            "resolution": "320x180",
            "fps": 12
        }),
    )
    .await
    .expect("still edit");
    assert_eq!(envelope["kind"], "media_edit", "{envelope}");
    assert_eq!(envelope["lane"], "video", "{envelope}");
    assert_eq!(envelope["engine"], "media-codec", "{envelope}");
    assert_eq!(envelope["resolution"], "320x180", "{envelope}");
    assert_eq!(envelope["fps"], 12, "{envelope}");
    assert_eq!(envelope["clips"], 1, "{envelope}");
    assert_eq!(envelope["audioClips"], 2, "{envelope}");
    assert_eq!(envelope["audioBuses"], 1, "{envelope}");
    assert_eq!(envelope["audioOnly"], false, "{envelope}");
    assert_eq!(number(&envelope, "durationSecs"), 1.0);
    let first_id = envelope["fileId"].as_str().expect("fileId").to_string();
    let (first_path, _) = store::resolve(user, &first_id).expect("resolve first");
    let summary = media_codec::probe(&first_path).expect("probe first");
    assert!(summary.has_video, "the edit must carry video: {summary:?}");
    assert!(
        summary.has_audio,
        "the edit must carry the overlay: {summary:?}"
    );
    assert_eq!((summary.width, summary.height), (320, 180));
    assert!(
        (summary.duration_secs - 1.0).abs() < 0.2,
        "duration {} != 1.0",
        summary.duration_secs
    );
    println!(
        "[media_edit_smoke] still + audio → {} ({:.2}s, {}x{})",
        first_id, summary.duration_secs, summary.width, summary.height
    );

    // 2. trim two stretches of it and join them
    let envelope = dispatch(
        &toolset,
        "media_edit",
        serde_json::json!({
            "clips": [
                { "fileId": first_id, "trimStart": 0.2, "trimEnd": 0.7 },
                { "fileId": first_id, "trimStart": 0.2, "trimEnd": 0.7 }
            ],
            "name": "edit-joined",
            "resolution": "320x180",
            "fps": 12
        }),
    )
    .await
    .expect("trim + concat");
    assert_eq!(envelope["clips"], 2, "{envelope}");
    assert_eq!(envelope["audioClips"], 0, "{envelope}");
    assert_eq!(number(&envelope, "durationSecs"), 1.0);
    let second_id = envelope["fileId"].as_str().expect("fileId").to_string();
    let (second_path, _) = store::resolve(user, &second_id).expect("resolve second");
    let bytes = std::fs::read(&second_path).expect("read second");
    assert_eq!(&bytes[4..8], b"ftyp", "not an MP4 container");
    let summary = media_codec::probe(&second_path).expect("probe second");
    assert!(
        (summary.duration_secs - 1.0).abs() < 0.2,
        "joined duration {} != 1.0",
        summary.duration_secs
    );
    println!(
        "[media_edit_smoke] trim + concat → {} ({:.2}s, {} bytes)",
        second_id,
        summary.duration_secs,
        bytes.len()
    );

    // 3. audio-only preview: the same overlays + a bus mixed to a WAV, no video
    let envelope = dispatch(
        &toolset,
        "media_edit",
        serde_json::json!({
            "clips": [{
                "fileId": still.id,
                "seconds": 1.0,
                "audios": [{
                    "fileId": sound.id,
                    "trimStart": 0.0,
                    "trimEnd": 1.0,
                    "volume": 0.5,
                    "fadeIn": 0.1,
                    "fadeOut": 0.1
                }]
            }],
            "buses": [{ "chain": "volume=1.5" }],
            "audioOnly": true,
            "name": "edit-preview"
        }),
    )
    .await
    .expect("audio preview");
    assert_eq!(envelope["audioOnly"], true, "{envelope}");
    assert_eq!(envelope["audioBuses"], 1, "{envelope}");
    assert_eq!(envelope["audioClips"], 1, "{envelope}");
    let preview_id = envelope["fileId"].as_str().expect("fileId").to_string();
    let (preview_path, preview_file) = store::resolve(user, &preview_id).expect("resolve preview");
    assert!(
        preview_file.ext.eq_ignore_ascii_case("wav"),
        "the preview must be a WAV (got .{})",
        preview_file.ext
    );
    let summary = media_codec::probe(&preview_path).expect("probe preview");
    assert!(
        summary.has_audio,
        "the preview must carry audio: {summary:?}"
    );
    assert!(
        !summary.has_video,
        "the preview must carry no video: {summary:?}"
    );
    println!(
        "[media_edit_smoke] audio-only preview → {} ({:.2}s, {})",
        preview_id, summary.duration_secs, preview_file.ext
    );

    // 4. contracts: each refusal names what is wrong
    let err = dispatch(&toolset, "media_edit", serde_json::json!({ "clips": [] }))
        .await
        .unwrap_err();
    assert!(err.contains("at least one clip"), "{err}");

    let err = dispatch(
        &toolset,
        "media_edit",
        serde_json::json!({ "clips": [{ "fileId": "nope_nope" }] }),
    )
    .await
    .unwrap_err();
    assert!(err.contains("unknown file id"), "{err}");

    let err = dispatch(
        &toolset,
        "media_edit",
        serde_json::json!({ "clips": [{ "fileId": still.id, "seconds": 1.0, "trimStart": 0.1 }] }),
    )
    .await
    .unwrap_err();
    assert!(err.contains("still image"), "{err}");

    let err = dispatch(
        &toolset,
        "media_edit",
        serde_json::json!({ "clips": [{ "fileId": still.id, "seconds": 1.0 }], "resolution": "321x180" }),
    )
    .await
    .unwrap_err();
    assert!(err.contains("even"), "{err}");

    let err = dispatch(
        &toolset,
        "media_edit",
        serde_json::json!({
            "clips": [{ "fileId": still.id, "seconds": 1.0,
                        "audios": [{ "fileId": sound.id, "speed": 32.0 }] }]
        }),
    )
    .await
    .unwrap_err();
    assert!(err.contains("speed"), "{err}");

    let err = dispatch(
        &toolset,
        "media_edit",
        serde_json::json!({
            "clips": [{ "fileId": still.id, "seconds": 1.0,
                        "audios": [{ "fileId": sound.id, "volume": -1.0 }] }]
        }),
    )
    .await
    .unwrap_err();
    assert!(err.contains("volume"), "{err}");

    let err = dispatch(
        &toolset,
        "media_edit",
        serde_json::json!({
            "clips": [{ "fileId": still.id, "seconds": 1.0,
                        "audios": [{ "fileId": sound.id, "fadeOut": 2.0 }] }]
        }),
    )
    .await
    .unwrap_err();
    assert!(err.contains("fadeOut"), "{err}");

    let err = dispatch(
        &toolset,
        "media_edit",
        serde_json::json!({
            "clips": [{ "fileId": still.id, "seconds": 1.0,
                        "audios": [{ "fileId": still.id }] }]
        }),
    )
    .await
    .unwrap_err();
    assert!(err.contains("not audio"), "{err}");

    let err = dispatch(
        &toolset,
        "media_edit",
        serde_json::json!({
            "clips": [{ "fileId": still.id, "seconds": 1.0,
                        "audios": [{ "fileId": sound.id, "at": 5.0 }] }]
        }),
    )
    .await
    .unwrap_err();
    assert!(err.contains("inside the clip"), "{err}");

    let err = dispatch(
        &toolset,
        "media_edit",
        serde_json::json!({
            "clips": [{ "fileId": still.id, "seconds": 1.0 }],
            "buses": [{ "chain": "" }]
        }),
    )
    .await
    .unwrap_err();
    assert!(err.contains("chain"), "{err}");

    let err = dispatch(
        &toolset,
        "media_edit",
        serde_json::json!({
            "clips": [{ "fileId": still.id, "seconds": 1.0 }],
            "audioOnly": true
        }),
    )
    .await
    .unwrap_err();
    assert!(err.contains("audioOnly"), "{err}");
    println!("[media_edit_smoke] refusals name their cause");

    let _ = std::fs::remove_dir_all(&root);
    println!("[media_edit_smoke] OK");
}
