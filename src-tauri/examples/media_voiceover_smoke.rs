//! Headless smoke for the voiceover lane (feature "voiceover").
//!
//! Proves the `media_voiceover` path: build/device status, request validation,
//! and — when a microphone is present — a real 1-second `cpal` capture
//! downmixed to mono, encoded as a 16-bit PCM WAV and imported into the
//! office Library. No cloud call, no model, no sidecar.
//!
//! Usage (from src-tauri/):
//!   cargo run --example media_voiceover_smoke --features voiceover

use futures_util::StreamExt;
use tokio_util::sync::CancellationToken;

use kawai_lib::logic::voiceover::{
    record_stream, status, supported, VoiceoverEvent, VoiceoverRequest,
};

#[tokio::main]
async fn main() {
    let root = std::env::temp_dir().join(format!("kawai-voiceover-smoke-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("temp data root");
    std::env::set_var("KAWAI_DATA_DIR", &root);

    assert!(supported(), "voiceover must be linked in this build");
    let state = status();
    assert!(state.supported);
    println!(
        "status: has_input_device={}, devices={:?}",
        state.has_input_device, state.devices
    );

    // Validation is pure: no audio hardware needed.
    let invalid = record_stream(
        "smoke".into(),
        VoiceoverRequest {
            seconds: Some(0.0),
            ..Default::default()
        },
        CancellationToken::new(),
    )
    .collect::<Vec<_>>()
    .await;
    assert!(matches!(
        invalid.first(),
        Some(VoiceoverEvent::Error { .. })
    ));
    println!("validation refusal: ok");

    if !state.has_input_device {
        println!("no input device — skipping live capture");
        return;
    }

    let events = record_stream(
        "smoke".into(),
        VoiceoverRequest {
            name: Some("smoke / take!.wav".into()),
            seconds: Some(1.0),
            device: None,
        },
        CancellationToken::new(),
    )
    .collect::<Vec<_>>()
    .await;
    let finished = events
        .iter()
        .find_map(|event| match event {
            VoiceoverEvent::Finished { result, .. } => Some(result),
            _ => None,
        })
        .expect("a finished event with captured audio");
    assert_eq!(finished.file_name, "smoke take.wav");
    assert_eq!(finished.channels, 1);
    assert!(finished.duration_seconds > 0.05);
    assert!(finished.sample_rate > 0);
    let path = kawai_office::store::file_path("smoke", &finished.file_id).expect("stored WAV");
    let bytes = std::fs::read(path).expect("read stored WAV");
    assert_eq!(&bytes[0..4], b"RIFF");
    assert_eq!(&bytes[8..12], b"WAVE");
    assert_eq!(bytes.len(), finished.size_bytes as usize);
    println!(
        "captured {}s at {} Hz → {} ({} bytes)",
        finished.duration_seconds, finished.sample_rate, finished.file_name, finished.size_bytes
    );
}
