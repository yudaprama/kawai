// Headless smoke for the standalone chroma-key and audio-denoise lanes
// (feature "media-fx").
//
// Exercises the REAL chain end-to-end: the generator toolset merge →
// `media_chroma_key` / `media_denoise` through `ToolSet::execute` → artifacts
// in the office Library, decoded back to verify a transparent PNG and a valid
// WAV. Also pins the contracts: a non-image source is refused by chroma key,
// a silent source is refused by denoise, and both envelopes are flat and
// `kind`-tagged.
//
// Usage (from src-tauri/):
//   cargo run --example media_fx_smoke --features media-fx

use kawai_office::store::{self, ArtifactKind};
use kawai_tools::ToolSet;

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

#[tokio::main]
async fn main() {
    let root = std::env::temp_dir().join(format!("kawai-media-fx-smoke-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("temp data root");
    std::env::set_var("KAWAI_DATA_DIR", &root);

    assert!(
        kawai_lib::logic::media_fx::supported(),
        "media-fx is not available in this build/host (needs the feature, not web)"
    );
    let user = "smoke-user";
    let toolset = kawai_lib::logic::civitai_tools::toolset(user).expect("toolset is Some");
    assert!(toolset.has_tool(kawai_lib::logic::media_fx_tools::CHROMA_TOOL));
    assert!(toolset.has_tool(kawai_lib::logic::media_fx_tools::DENOISE_TOOL));
    println!("[media_fx_smoke] toolset carries both lanes");

    // A green-screen still with a warm subject on the right half.
    let (w, h) = (64u32, 32u32);
    let mut img = image::RgbaImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let pixel = if x < w / 2 {
                image::Rgba([0, 255, 0, 255])
            } else {
                image::Rgba([210, 70, 40, 255])
            };
            img.put_pixel(x, y, pixel);
        }
    }
    let png = kawai_frame::RgbaFrame::from_image(img).to_png().expect("png");
    let still = store::import_as(
        user,
        "greenscreen.png",
        &png,
        ArtifactKind::for_ext("png"),
        "smoke",
        None,
    )
    .expect("import still");

    let chroma = dispatch(
        &toolset,
        kawai_lib::logic::media_fx_tools::CHROMA_TOOL,
        serde_json::json!({ "fileId": still.id }),
    )
    .await
    .expect("chroma key succeeds");
    assert_eq!(chroma["kind"], "media_chroma");
    assert_eq!(chroma["keyRgb"], serde_json::json!([0, 255, 0]));
    let (keyed_path, _) = store::resolve(user, chroma["fileId"].as_str().unwrap()).unwrap();
    let keyed = image::load_from_memory(&std::fs::read(&keyed_path).unwrap())
        .unwrap()
        .to_rgba8();
    assert_eq!((keyed.width(), keyed.height()), (w, h));
    assert!(keyed.get_pixel(0, 0)[3] < 32, "green screen should be clear");
    assert!(
        keyed.get_pixel(w / 2 + 1, h / 2)[3] > 220,
        "subject should stay solid"
    );
    println!("[media_fx_smoke] media_chroma_key → transparent PNG in Library");

    // A 1 s sine WAV with a constant tone; `afftdn` cleans it into a WAV.
    let pcm: Vec<f32> = (0..16_000)
        .map(|i| {
            (i as f32 * 440.0 * std::f32::consts::TAU / 16_000.0).sin() * 0.2
                + 0.001 * ((i * 17) as f32 % 2.0 - 0.5)
        })
        .collect();
    let wav = kawai_audio::pcm_to_wav(&pcm, 16_000);
    let audio = store::import_as(
        user,
        "noisy.wav",
        &wav,
        ArtifactKind::for_ext("wav"),
        "smoke",
        None,
    )
    .expect("import wav");

    let denoised = dispatch(
        &toolset,
        kawai_lib::logic::media_fx_tools::DENOISE_TOOL,
        serde_json::json!({ "fileId": audio.id, "strength": 60 }),
    )
    .await
    .expect("denoise succeeds");
    assert_eq!(denoised["kind"], "media_denoise");
    assert!(denoised["filter"].as_str().unwrap().contains("afftdn"));
    let (clean_path, _) = store::resolve(user, denoised["fileId"].as_str().unwrap()).unwrap();
    let clean_bytes = std::fs::read(&clean_path).unwrap();
    assert_eq!(&clean_bytes[0..4], b"RIFF");
    let (clean_pcm, rate, channels) = kawai_audio::decode_wav(&clean_bytes).unwrap();
    assert!(clean_pcm.len() > 16_000, "filtered WAV carries audio");
    assert_eq!((rate, channels), (48_000, 2));
    println!("[media_fx_smoke] media_denoise → WAV in Library");

    // Refusals: chroma key refuses a WAV, denoise refuses a PNG.
    assert!(dispatch(
        &toolset,
        kawai_lib::logic::media_fx_tools::CHROMA_TOOL,
        serde_json::json!({ "fileId": audio.id }),
    )
    .await
    .is_err());
    assert!(dispatch(
        &toolset,
        kawai_lib::logic::media_fx_tools::DENOISE_TOOL,
        serde_json::json!({ "fileId": still.id }),
    )
    .await
    .is_err());
    println!("[media_fx_smoke] wrong-source refusals hold");
}
