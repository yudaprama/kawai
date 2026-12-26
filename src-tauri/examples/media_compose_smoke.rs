// Headless smoke for the NLE compose lane (feature "media-compose").
//
// Exercises the REAL op chain end-to-end: create a one-timeline project →
// import a Library still + tone (fileId resolved server-side) → place clips
// (`addClipAtFirstFree`) → preview one RGBA frame → export the timeline to an
// MP4 through the concat compositor with live progress events → sniff the MP4
// back (ftyp + non-trivial size, duration = the reported timeline end). Then
// the contracts: an unknown media id is refused, a bogus document is refused,
// and `supported()` gates every entry point.
//
// Usage (from src-tauri/):
//   cargo run --example media_compose_smoke --features media-compose
//
// Prereq: FFmpeg >= 7 dev libs for the concat-media link (same as
// media-codec) and a usable wgpu adapter (GPU or the software rasteriser —
// `previews_on_cpu` says which).

use base64::Engine as _;
use kawai_office::store::{self, ArtifactKind};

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

/// The media id an `addMedia` edit minted (the apply outcome's first created
/// id), falling back to the inspected media pool's last entry.
fn minted_media_id(outcome: &kawai_lib::logic::media_compose::ApplyOutcome) -> String {
    outcome
        .results
        .first()
        .and_then(|r| r.created.clone())
        .or_else(|| outcome.info.media.last().map(|m| m.id.clone()))
        .expect("addMedia minted a media id")
}

#[tokio::main]
async fn main() {
    let root =
        std::env::temp_dir().join(format!("kawai-media-compose-smoke-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("temp data root");
    std::env::set_var("KAWAI_DATA_DIR", &root);

    let status = kawai_lib::logic::media_compose::status();
    assert!(
        status.supported,
        "the compose lane is not available in this build (needs media-compose)"
    );
    println!(
        "[media_compose_smoke] codecs {:?} · previews on cpu: {}",
        status.codecs, status.previews_on_cpu
    );

    let user = "smoke-user";
    let still = store::import_as(
        user,
        "still.png",
        &png_bytes(64, 64, [40, 90, 200, 255]),
        ArtifactKind::Image,
        "smoke",
        None,
    )
    .expect("import still");
    let tone = store::import_as(
        user,
        "tone.wav",
        &wav_bytes(1.0, 48_000),
        ArtifactKind::Audio,
        "smoke",
        None,
    )
    .expect("import wav");

    // 1. create — the document text is the project.
    let created =
        kawai_lib::logic::media_compose::create(&kawai_lib::logic::media_compose::CreateOptions {
            name: Some("smoke".to_string()),
            width: Some(320),
            height: Some(240),
            fps: Some(24.0),
        })
        .expect("create project");
    assert_eq!(created.info.timelines.len(), 1, "one timeline");
    assert_eq!((created.info.width, created.info.height), (320, 240));
    assert_eq!(created.info.rate_num, 24);
    let mut document = created.document;
    println!(
        "[media_compose_smoke] project created ({} bytes of JOSS text)",
        document.len()
    );

    // 2. add media — fileId resolved server-side.
    let outcome = kawai_lib::logic::media_compose::add_media(
        user,
        kawai_lib::logic::media_compose::AddMediaRequest {
            document: document.clone(),
            file_id: still.id.clone(),
        },
    )
    .expect("add still media");
    let still_media = minted_media_id(&outcome);
    document = outcome.document;
    let outcome = kawai_lib::logic::media_compose::add_media(
        user,
        kawai_lib::logic::media_compose::AddMediaRequest {
            document: document.clone(),
            file_id: tone.id.clone(),
        },
    )
    .expect("add tone media");
    let tone_media = minted_media_id(&outcome);
    document = outcome.document;
    assert_eq!(outcome.info.media.len(), 2, "two media entries");
    println!("[media_compose_smoke] media: still={still_media} tone={tone_media}");

    // 3. place clips — the still on the video stack, the tone beside it.
    let outcome =
        kawai_lib::logic::media_compose::apply(kawai_lib::logic::media_compose::ApplyRequest {
            document: document.clone(),
            edits: vec![
                serde_json::from_value(serde_json::json!({
                    "op": "addClipAtFirstFree", "media": still_media, "start": 0.0
                }))
                .expect("edit parses"),
                serde_json::from_value(serde_json::json!({
                    "op": "addClipAtFirstFree", "media": tone_media, "start": 0.0
                }))
                .expect("edit parses"),
            ],
        })
        .expect("place clips");
    document = outcome.document;
    assert_eq!(outcome.info.clips.len(), 2, "two clips placed");
    let end = outcome.info.end_seconds;
    assert!(end > 0.0, "timeline end {end} is positive");
    println!("[media_compose_smoke] clips placed, timeline end {end:.2}s");

    // 4. preview — one RGBA frame at half size (the caller sizes the canvas).
    let frame = kawai_lib::logic::media_compose::preview_frame(
        kawai_lib::logic::media_compose::PreviewRequest {
            document: document.clone(),
            time: 0.5,
            width: Some(160),
            height: Some(120),
        },
    )
    .await
    .expect("preview frame");
    assert_eq!((frame.width, frame.height), (160, 120));
    let rgba = base64::engine::general_purpose::STANDARD
        .decode(&frame.rgba)
        .expect("rgba is base64");
    assert_eq!(rgba.len(), (160 * 120 * 4) as usize, "RGBA byte count");
    assert!(rgba.chunks(4).any(|p| p[3] == 255), "some pixel is opaque");
    println!("[media_compose_smoke] preview frame 160x120 ok");

    // 4b. effects — all three chains on the video clip (visual look, cut-in
    // transition, audio filter), then a second preview to prove the shader
    // passes actually change the picture rather than just the document text.
    let video_clip = outcome
        .info
        .clips
        .iter()
        .find(|clip| clip.media.as_deref() == Some(&still_media))
        .expect("the placed video clip");
    let effected = kawai_lib::logic::media_compose::apply(kawai_lib::logic::media_compose::ApplyRequest {
        document: document.clone(),
        edits: vec![
            serde_json::from_value(serde_json::json!({
                "op": "setClipEffects",
                "item": video_clip.id,
                "effects": [{ "package": "concat.mono", "enabled": true, "params": { "contrast": 80.0 } }]
            }))
            .expect("edit parses"),
            serde_json::from_value(serde_json::json!({
                "op": "setClipTransition",
                "item": video_clip.id,
                "seconds": 0.2,
                "effect": { "package": "concat.fade-white", "enabled": true, "params": {} }
            }))
            .expect("edit parses"),
            serde_json::from_value(serde_json::json!({
                "op": "setClipAudioFilters",
                "item": video_clip.id,
                "filters": [{ "package": "concat.cathedral", "enabled": true, "params": { "size": 40.0 } }]
            }))
            .expect("edit parses"),
        ],
    })
    .expect("apply all three effect chains");
    document = effected.document;
    let clip = effected
        .info
        .clips
        .iter()
        .find(|clip| clip.id == video_clip.id)
        .expect("the edited clip");
    assert_eq!(clip.effects.len(), 1, "one visual effect");
    assert_eq!(clip.effects[0].package, "concat.mono");
    assert_eq!(clip.effects[0].params.get("contrast"), Some(&80.0));
    let transition = clip.transition.as_ref().expect("cut-in transition");
    assert_eq!(transition.package, "concat.fade-white");
    assert!(
        (transition.seconds - 0.2).abs() < 0.01,
        "transition duration"
    );
    assert_eq!(clip.audio_filters.len(), 1, "one audio filter");
    assert_eq!(clip.audio_filters[0].package, "concat.cathedral");
    let frame = kawai_lib::logic::media_compose::preview_frame(
        kawai_lib::logic::media_compose::PreviewRequest {
            document: document.clone(),
            time: 0.5,
            width: Some(160),
            height: Some(120),
        },
    )
    .await
    .expect("preview with effects");
    let effected_rgba = base64::engine::general_purpose::STANDARD
        .decode(&frame.rgba)
        .expect("rgba is base64");
    assert_ne!(
        rgba, effected_rgba,
        "the Mono effect changes the preview pixels"
    );
    println!(
        "[media_compose_smoke] visual + transition + audio chains ok (preview pixels changed)"
    );

    // 5. export — stream progress, then sniff the MP4 back.
    let token = tokio_util::sync::CancellationToken::new();
    let stream = kawai_lib::logic::media_compose::render_stream(
        user,
        document.clone(),
        kawai_lib::logic::media_compose::RenderRequest {
            output: root
                .join("compose-smoke.mp4")
                .to_string_lossy()
                .into_owned(),
            width: Some(320),
            height: Some(240),
            fps: Some(24.0),
            crf: Some(30),
            ..Default::default()
        },
        token.clone(),
    );
    use futures_util::StreamExt;
    let mut stream = Box::pin(stream);
    let mut output = String::new();
    let mut progress_events = 0usize;
    while let Some(event) = stream.next().await {
        match event {
            kawai_lib::logic::media_compose::ComposeEvent::Started { output: path } => {
                output = path;
                println!("[media_compose_smoke] export started → {output}");
            }
            kawai_lib::logic::media_compose::ComposeEvent::Progress { done, total, stage } => {
                progress_events += 1;
                let _ = (done, total, stage);
            }
            kawai_lib::logic::media_compose::ComposeEvent::Finished {
                result,
                file_id,
                file_name,
                size_bytes,
            } => {
                assert_eq!(result.output, output, "finished names the started output");
                assert!(
                    (result.seconds - end).abs() < 1.0,
                    "duration {} ≈ timeline end {end}",
                    result.seconds
                );
                let file_id = file_id.expect("the MP4 landed in the Library");
                assert!(file_name.is_some(), "library name present");
                assert!(size_bytes.unwrap_or(0) > 1024, "size reported");
                println!("[media_compose_smoke] library copy: {file_id}");
            }
            kawai_lib::logic::media_compose::ComposeEvent::Error { message } => {
                panic!("export failed: {message}");
            }
        }
    }
    assert!(progress_events > 0, "progress streamed");
    let bytes = std::fs::read(&output).expect("mp4 exists");
    assert!(
        bytes.len() > 1024,
        "mp4 is non-trivial ({} bytes)",
        bytes.len()
    );
    assert_eq!(&bytes[4..8], b"ftyp", "output is an MP4");
    // The voiceover contract: a sound-only clip placed beside the picture is
    // IN the export — the rendered MP4 carries the tone's audio stream.
    let probed = media_compose::probe_media(&output).expect("probe the rendered MP4");
    assert!(probed.has_sound, "the export carries the tone's audio");
    assert!(!probed.streams.is_empty(), "the export exposes an audio stream");
    println!("[media_compose_smoke] export carries the tone's audio (voiceover ok)");
    println!(
        "[media_compose_smoke] export ok ({} bytes, {progress_events} progress events)",
        bytes.len()
    );

    // 6. contracts — an unknown media id, then a bogus document.
    let refusal =
        kawai_lib::logic::media_compose::apply(kawai_lib::logic::media_compose::ApplyRequest {
            document: document.clone(),
            edits: vec![serde_json::from_value(serde_json::json!({
                "op": "addClipAtFirstFree", "media": "zzzz", "start": 0.0
            }))
            .expect("edit parses")],
        })
        .expect_err("unknown media id is refused");
    println!("[media_compose_smoke] unknown id refused: {refusal}");
    let refusal = kawai_lib::logic::media_compose::inspect("not a project")
        .expect_err("bogus document refused");
    println!("[media_compose_smoke] bogus document refused: {refusal}");
    let refusal =
        kawai_lib::logic::media_compose::apply(kawai_lib::logic::media_compose::ApplyRequest {
            document: document.clone(),
            edits: vec![serde_json::from_value(serde_json::json!({
                "op": "setClipEffects",
                "item": video_clip.id,
                "effects": [{ "package": "concat.echo" }]
            }))
            .expect("edit parses")],
        })
        .expect_err("an audio-only package is refused in the visual chain");
    assert!(refusal.contains("not a visual clip effect"), "{refusal}");
    let refusal =
        kawai_lib::logic::media_compose::apply(kawai_lib::logic::media_compose::ApplyRequest {
            document,
            edits: vec![serde_json::from_value(serde_json::json!({
                "op": "setClipTransition",
                "item": video_clip.id,
                "seconds": 99.0,
                "effect": { "package": "concat.fade-white" }
            }))
            .expect("edit parses")],
        })
        .expect_err("an out-of-range transition duration is refused");
    assert!(refusal.contains("transition seconds"), "{refusal}");
    println!("[media_compose_smoke] effect chain refusals ok");

    println!("[media_compose_smoke] OK");
}
