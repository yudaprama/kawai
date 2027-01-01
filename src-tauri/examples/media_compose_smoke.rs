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

    // 4c. the parity gestures: the static opacity slider (its own edit — the
    // transform op does not carry opacity), a key's easing, the lane toggles
    // and the timeline tabs.
    let lane = effected.info.lanes[0].id.clone();
    let dimmed = kawai_lib::logic::media_compose::apply(
        kawai_lib::logic::media_compose::ApplyRequest {
            document: document.clone(),
            edits: vec![
                serde_json::from_value(serde_json::json!({
                    "op": "setClipOpacity", "item": video_clip.id, "opacity": 0.5
                }))
                .expect("edit parses"),
                serde_json::from_value(serde_json::json!({
                    "op": "setClipKey",
                    "item": video_clip.id,
                    "property": "scale",
                    "at": 0.5,
                    "value": 1.5,
                    "ease": { "x1": 0.42, "y1": 0.0, "x2": 0.58, "y2": 1.0 }
                }))
                .expect("edit parses"),
            ],
        },
    )
    .expect("apply opacity + eased key");
    document = dimmed.document;
    let dimmed_clip = dimmed
        .info
        .clips
        .iter()
        .find(|clip| clip.id == video_clip.id)
        .expect("the dimmed clip");
    assert!(
        (dimmed_clip.transform.opacity - 0.5).abs() < 1e-6,
        "static opacity {} ≈ 0.5",
        dimmed_clip.transform.opacity
    );
    let eased = dimmed_clip
        .transform
        .keys
        .iter()
        .find(|key| key.property == "scale")
        .expect("the eased key");
    assert_eq!(
        eased.ease,
        Some(media_compose::EaseInfo {
            x1: 0.42,
            y1: 0.0,
            x2: 0.58,
            y2: 1.0,
        }),
        "the key's easing round-trips"
    );
    let frame = kawai_lib::logic::media_compose::preview_frame(
        kawai_lib::logic::media_compose::PreviewRequest {
            document: document.clone(),
            time: 0.5,
            width: Some(160),
            height: Some(120),
        },
    )
    .await
    .expect("preview at half opacity");
    let dimmed_rgba = base64::engine::general_purpose::STANDARD
        .decode(&frame.rgba)
        .expect("rgba is base64");
    assert_ne!(
        effected_rgba, dimmed_rgba,
        "half opacity changes the preview pixels"
    );
    // Opacity is held to 0..=1, and a control point outside 0..=1 refuses.
    let clamped = kawai_lib::logic::media_compose::apply(
        kawai_lib::logic::media_compose::ApplyRequest {
            document: document.clone(),
            edits: vec![serde_json::from_value(serde_json::json!({
                "op": "setClipOpacity", "item": video_clip.id, "opacity": 2.0
            }))
            .expect("edit parses")],
        },
    )
    .expect("opacity above one clamps");
    document = clamped.document;
    let opaque = clamped
        .info
        .clips
        .iter()
        .find(|clip| clip.id == video_clip.id)
        .expect("the restored clip");
    assert!(
        (opaque.transform.opacity - 1.0).abs() < 1e-6,
        "opacity 2.0 clamps to 1.0, got {}",
        opaque.transform.opacity
    );
    let refusal = kawai_lib::logic::media_compose::apply(
        kawai_lib::logic::media_compose::ApplyRequest {
            document: document.clone(),
            edits: vec![serde_json::from_value(serde_json::json!({
                "op": "setClipKey",
                "item": video_clip.id,
                "property": "scale",
                "at": 2.0,
                "value": 1.0,
                "ease": { "x1": 1.5, "y1": 0.0, "x2": 0.58, "y2": 1.0 }
            }))
            .expect("edit parses")],
        },
    )
    .expect_err("a control point past the end of time is refused");
    assert!(refusal.contains("must be between 0 and 1"), "{refusal}");
    println!("[media_compose_smoke] opacity + key easing ok (clamped, refused)");

    // Moving a key is one atomic batch: clear the old tick, then set the new
    // one with the value and easing it carried.
    let moved = kawai_lib::logic::media_compose::apply(
        kawai_lib::logic::media_compose::ApplyRequest {
            document: document.clone(),
            edits: vec![serde_json::from_value(serde_json::json!({
                "op": "batch",
                "edits": [
                    { "op": "clearClipKey", "item": video_clip.id, "property": "scale", "at": 0.5 },
                    {
                        "op": "setClipKey",
                        "item": video_clip.id,
                        "property": "scale",
                        "at": 1.0,
                        "value": 1.5,
                        "ease": { "x1": 0.42, "y1": 0.0, "x2": 0.58, "y2": 1.0 }
                    }
                ]
            }))
            .expect("edit parses")],
        },
    )
    .expect("batch key move applies");
    document = moved.document;
    let moved_keys: Vec<_> = moved
        .info
        .clips
        .iter()
        .find(|clip| clip.id == video_clip.id)
        .expect("the moved clip")
        .transform
        .keys
        .iter()
        .filter(|key| key.property == "scale")
        .collect();
    assert_eq!(moved_keys.len(), 1, "the old key is cleared by the batch");
    assert!(
        (moved_keys[0].at - 1.0).abs() < 0.01,
        "the key lands at 1.0s, got {}",
        moved_keys[0].at
    );
    assert_eq!(
        moved_keys[0].ease,
        Some(media_compose::EaseInfo {
            x1: 0.42,
            y1: 0.0,
            x2: 0.58,
            y2: 1.0,
        }),
        "the easing survives the move"
    );
    println!("[media_compose_smoke] batch key move ok");

    // The lane toggles, put back the way they were so the export below keeps
    // both the picture and the tone.
    let toggled = kawai_lib::logic::media_compose::apply(
        kawai_lib::logic::media_compose::ApplyRequest {
            document: document.clone(),
            edits: vec![serde_json::from_value(serde_json::json!({
                "op": "setLaneFlag", "lane": lane, "flag": "visible", "value": false
            }))
            .expect("edit parses")],
        },
    )
    .expect("hide lane");
    document = toggled.document;
    assert!(!toggled.info.lanes[0].visible, "the lane is hidden");
    let toggled = kawai_lib::logic::media_compose::apply(
        kawai_lib::logic::media_compose::ApplyRequest {
            document: document.clone(),
            edits: vec![
                serde_json::from_value(serde_json::json!({
                    "op": "setLaneFlag", "lane": lane, "flag": "muted", "value": true
                }))
                .expect("edit parses"),
                serde_json::from_value(serde_json::json!({
                    "op": "setLaneFlag", "lane": lane, "flag": "visible", "value": true
                }))
                .expect("edit parses"),
            ],
        },
    )
    .expect("mute lane, show it again");
    document = toggled.document;
    assert!(toggled.info.lanes[0].muted, "the lane is muted");
    assert!(toggled.info.lanes[0].visible, "the lane shows again");
    let toggled = kawai_lib::logic::media_compose::apply(
        kawai_lib::logic::media_compose::ApplyRequest {
            document: document.clone(),
            edits: vec![serde_json::from_value(serde_json::json!({
                "op": "setLaneFlag", "lane": lane, "flag": "muted", "value": false
            }))
            .expect("edit parses")],
        },
    )
    .expect("unmute lane");
    document = toggled.document;
    let lane_count = toggled.info.lanes.len();
    let added = kawai_lib::logic::media_compose::apply(
        kawai_lib::logic::media_compose::ApplyRequest {
            document: document.clone(),
            edits: vec![serde_json::from_value(serde_json::json!({
                "op": "addLane", "bottom": true
            }))
            .expect("edit parses")],
        },
    )
    .expect("add a lane");
    document = added.document;
    assert_eq!(added.info.lanes.len(), lane_count + 1, "a lane joined");
    let extra_lane = added
        .info
        .lanes
        .last()
        .expect("the bottom lane")
        .id
        .clone();
    assert_ne!(extra_lane, lane, "the new lane is its own lane");
    let removed = kawai_lib::logic::media_compose::apply(
        kawai_lib::logic::media_compose::ApplyRequest {
            document: document.clone(),
            edits: vec![serde_json::from_value(serde_json::json!({
                "op": "removeLane", "lane": extra_lane
            }))
            .expect("edit parses")],
        },
    )
    .expect("remove the lane");
    document = removed.document;
    assert_eq!(removed.info.lanes.len(), lane_count, "the lane is gone");
    println!("[media_compose_smoke] lane toggles + add/remove ok");

    // The timeline tabs: add, name, frame, show, move, take off — and the
    // showing timeline ends back on the first one, so the export below still
    // renders the clips placed in step 3.
    let first = removed.info.showing.clone().expect("a showing tab");
    let first_frame = (removed.info.width, removed.info.height);
    let added = kawai_lib::logic::media_compose::apply(
        kawai_lib::logic::media_compose::ApplyRequest {
            document: document.clone(),
            edits: vec![serde_json::from_value(serde_json::json!({ "op": "addTimeline" }))
                .expect("edit parses")],
        },
    )
    .expect("add a timeline");
    document = added.document;
    assert_eq!(added.info.timelines.len(), 2, "two tabs");
    let second = added.info.showing.clone().expect("the new tab shows");
    assert_ne!(second, first, "the new tab is the showing one");
    let renamed = kawai_lib::logic::media_compose::apply(
        kawai_lib::logic::media_compose::ApplyRequest {
            document: document.clone(),
            edits: vec![serde_json::from_value(serde_json::json!({
                "op": "renameTimeline", "sequence": second, "name": "Vertical"
            }))
            .expect("edit parses")],
        },
    )
    .expect("rename the tab");
    document = renamed.document;
    assert!(
        renamed
            .info
            .timelines
            .iter()
            .any(|tab| tab.id == second && tab.name == "Vertical"),
        "the tab carries its new name"
    );
    let framed = kawai_lib::logic::media_compose::apply(
        kawai_lib::logic::media_compose::ApplyRequest {
            document: document.clone(),
            edits: vec![serde_json::from_value(serde_json::json!({
                "op": "setTimelineVideo",
                "sequence": second,
                "width": 1080,
                "height": 1920,
                "fps": 24.0
            }))
            .expect("edit parses")],
        },
    )
    .expect("frame the tab");
    document = framed.document;
    assert_eq!(
        (framed.info.width, framed.info.height),
        (1080, 1920),
        "the showing tab's frame"
    );
    assert!((framed.info.fps - 24.0).abs() < 1e-6, "the tab's rate");
    let selected = kawai_lib::logic::media_compose::apply(
        kawai_lib::logic::media_compose::ApplyRequest {
            document: document.clone(),
            edits: vec![serde_json::from_value(serde_json::json!({
                "op": "selectTimeline", "sequence": first
            }))
            .expect("edit parses")],
        },
    )
    .expect("select the first tab");
    document = selected.document;
    assert_eq!(selected.info.showing.as_deref(), Some(first.as_str()));
    assert_eq!(
        (selected.info.width, selected.info.height),
        first_frame,
        "each tab keeps its own frame"
    );
    let moved = kawai_lib::logic::media_compose::apply(
        kawai_lib::logic::media_compose::ApplyRequest {
            document: document.clone(),
            edits: vec![serde_json::from_value(serde_json::json!({
                "op": "moveTimeline", "sequence": first, "index": 1
            }))
            .expect("edit parses")],
        },
    )
    .expect("move the tab");
    document = moved.document;
    assert_eq!(moved.info.timelines[1].id, first, "the tab moved");
    let gone = kawai_lib::logic::media_compose::apply(
        kawai_lib::logic::media_compose::ApplyRequest {
            document: document.clone(),
            edits: vec![serde_json::from_value(serde_json::json!({
                "op": "removeTimeline", "sequence": second
            }))
            .expect("edit parses")],
        },
    )
    .expect("remove the tab");
    document = gone.document;
    assert_eq!(gone.info.timelines.len(), 1, "one tab left");
    assert_eq!(
        gone.info.showing.as_deref(),
        Some(first.as_str()),
        "the survivor shows"
    );
    let refusal = kawai_lib::logic::media_compose::apply(
        kawai_lib::logic::media_compose::ApplyRequest {
            document: document.clone(),
            edits: vec![serde_json::from_value(serde_json::json!({
                "op": "removeTimeline", "sequence": first
            }))
            .expect("edit parses")],
        },
    )
    .expect_err("the last timeline cannot be removed");
    println!("[media_compose_smoke] timeline tabs ok (add/name/frame/show/move/remove)");
    let _ = &refusal;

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
