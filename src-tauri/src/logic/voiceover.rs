//! Voiceover recording lane — microphone input through `cpal`, encoded as a
//! mono 16-bit PCM WAV by `logic::tts::pcm_to_wav` and imported into the
//! office Library as `ArtifactKind::Audio`.
//!
//! Interactive, Tauri-only op (no web route, no agent tool): a live recording
//! needs a human to grant microphone access and decide when to stop. The
//! `media_voiceover` stream emits `started` / `progress` / `finished` /
//! `error`; `cancel_stream` stops capture early and still saves the samples
//! captured so far. Runtime gate is [`supported`] — desktop builds only, and
//! never a web-bearing process (`linux-check` compiles `release-desktop,web`).
//!
//! No audio hardware is touched in [`prepare`], [`downmix_to_mono`] or
//! [`status`]'s static gate, so the validation and WAV contract are testable
//! on a headless machine.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use futures_util::Stream;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub const UNSUPPORTED_MESSAGE: &str = "voiceover recording is not available in this build";
pub const DEFAULT_SECONDS: f64 = 10.0;
pub const MIN_SECONDS: f64 = 0.5;
pub const MAX_SECONDS: f64 = 120.0;
const PROGRESS_STEP_SECS: f64 = 1.0;
const POLL_MS: u64 = 100;

/// Whether this process can capture audio: the feature is linked AND the
/// process is not the web server.
pub fn supported() -> bool {
    cfg!(all(feature = "voiceover", not(feature = "web")))
}

/// One answer for the UI gate: build support, whether a default input device
/// exists, and the names of the available input devices.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceoverStatus {
    pub supported: bool,
    pub has_input_device: bool,
    pub devices: Vec<String>,
}

pub fn status() -> VoiceoverStatus {
    if !supported() {
        return VoiceoverStatus {
            supported: false,
            has_input_device: false,
            devices: Vec::new(),
        };
    }
    let host = cpal::default_host();
    // Card-less hosts advertise capture endpoints that cannot open (ALSA's
    // "default" PCM fails at snd_pcm_open with no sound card). The name
    // filter is the fast path for the known null stub; the honest answer is
    // reading an input configuration, which opens the device.
    let has_input_device = host
        .default_input_device()
        .as_ref()
        .map(|device| match input_device_name(device) {
            Some(name) if is_unusable_input(&name) => false,
            _ => device.default_input_config().is_ok(),
        })
        .unwrap_or(false);
    let devices = host
        .devices()
        .map(|list| {
            list.filter_map(|device| input_device_name(&device))
                .filter(|name| !is_unusable_input(name))
                .collect()
        })
        .unwrap_or_default();
    VoiceoverStatus {
        supported: true,
        has_input_device,
        devices,
    }
}

fn input_device_name(device: &cpal::Device) -> Option<String> {
    device.description().map(|d| d.name().to_string()).ok()
}

/// ALSA advertises its null PCM ("Discard all samples (playback) or generate
/// zero samples (capture)") as a capture device on hosts without a sound card
/// — headless CI runners and VMs. Opening it fails at `snd_pcm_open`
/// ("Unknown PCM default"), so it is never a usable microphone.
fn is_unusable_input(name: &str) -> bool {
    name == "Discard all samples (playback) or generate zero samples (capture)"
}

/// Request for `media_voiceover`. `device` is a case-insensitive substring of
/// the input device name; omitted uses the system default.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceoverRequest {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub seconds: Option<f64>,
    #[serde(default)]
    pub device: Option<String>,
}

/// Flat envelope for the finished recording; `fileId` is the stored WAV.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceoverOutcome {
    pub file_id: String,
    pub file_name: String,
    pub duration_seconds: f64,
    pub sample_rate: u32,
    pub channels: u16,
    pub size_bytes: u64,
    pub device: String,
    pub note: String,
}

/// `media_voiceover` stream events (`#[serde(tag = "type")]`).
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum VoiceoverEvent {
    Started {
        device: String,
        sample_rate: u32,
        channels: u16,
        seconds: f64,
    },
    Progress {
        elapsed: f64,
        seconds: f64,
    },
    Finished {
        result: VoiceoverOutcome,
        file_id: String,
        file_name: String,
    },
    Error {
        message: String,
    },
}

#[derive(Debug)]
struct Prepared {
    seconds: f64,
    device_query: Option<String>,
    file_name: String,
}

/// Validate and normalise a request without touching audio hardware.
fn prepare(request: &VoiceoverRequest) -> Result<Prepared, String> {
    let seconds = request.seconds.unwrap_or(DEFAULT_SECONDS);
    if !seconds.is_finite() || !(MIN_SECONDS..=MAX_SECONDS).contains(&seconds) {
        return Err(format!(
            "voiceover seconds must be between {MIN_SECONDS} and {MAX_SECONDS}"
        ));
    }
    let device_query = request
        .device
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_lowercase());
    let stem = request
        .name
        .as_deref()
        .unwrap_or("voiceover")
        .trim()
        .trim_end_matches(".wav")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' '))
        .take(60)
        .collect::<String>();
    let stem = stem.split_whitespace().collect::<Vec<_>>().join(" ");
    let file_name = if stem.is_empty() {
        "voiceover.wav".to_string()
    } else {
        format!("{stem}.wav")
    };
    Ok(Prepared {
        seconds,
        device_query,
        file_name,
    })
}

/// Interleaved f32 frames → mono f32 by averaging each frame's channels.
fn downmix_to_mono(data: &[f32], channels: usize) -> Vec<f32> {
    if channels == 0 || data.is_empty() {
        return Vec::new();
    }
    data.chunks(channels)
        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect()
}

fn find_input_device(query: Option<&str>) -> Result<cpal::Device, String> {
    let host = cpal::default_host();
    match query {
        None => {
            let default = host.default_input_device();
            if let Some(device) = &default {
                if input_device_name(device)
                    .is_none_or(|name| !is_unusable_input(&name))
                {
                    return Ok(device.clone());
                }
            }
            // The default is absent or the ALSA null stub: any real card
            // enumerated beside it still answers.
            host.devices()
                .map_err(|e| format!("could not list input devices: {e}"))?
                .into_iter()
                .find(|device| {
                    input_device_name(device).is_some_and(|name| !is_unusable_input(&name))
                })
                .ok_or_else(|| {
                    "no default input device found; check the microphone permission".to_string()
                })
        }
        Some(query) => host
            .devices()
            .map_err(|e| format!("could not list input devices: {e}"))?
            .into_iter()
            .find(|device| {
                input_device_name(device).is_some_and(|name| {
                    name.to_lowercase().contains(query) && !is_unusable_input(&name)
                })
            })
            .ok_or_else(|| format!("no input device matching {query:?}")),
    }
}

/// Capture on a blocking thread so the tokio worker never holds the audio
/// callback or the stop-wait loop. Dropping the `cpal::Stream` halts capture.
fn record(
    user_id: &str,
    prepared: Prepared,
    token: &CancellationToken,
    tx: &mpsc::Sender<VoiceoverEvent>,
) -> Result<VoiceoverOutcome, String> {
    let device = find_input_device(prepared.device_query.as_deref())?;
    let device_name = device
        .description()
        .map(|d| d.name().to_string())
        .unwrap_or_else(|_| "microphone".to_string());
    let config = device
        .default_input_config()
        .map_err(|e| format!("could not read the input configuration: {e}"))?;
    let stream_config = config.config();
    let sample_rate = stream_config.sample_rate;
    let channels = stream_config.channels.max(1) as usize;

    let samples: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(Vec::new()));
    let callback_samples = Arc::clone(&samples);
    let stream = device
        .build_input_stream(
            stream_config,
            move |data: &[f32], _info: &cpal::InputCallbackInfo| {
                if let Ok(mut buffer) = callback_samples.lock() {
                    buffer.extend_from_slice(&downmix_to_mono(data, channels));
                }
            },
            |err| tracing::warn!(target: "voiceover", "cpal input stream error: {err}"),
            None,
        )
        .map_err(|e| format!("could not open the input stream: {e}"))?;
    stream
        .play()
        .map_err(|e| format!("could not start the input stream: {e}"))?;
    let _ = tx.blocking_send(VoiceoverEvent::Started {
        device: device_name.clone(),
        sample_rate,
        channels: channels as u16,
        seconds: prepared.seconds,
    });

    let started = std::time::Instant::now();
    let mut last_progress = 0.0;
    loop {
        if token.is_cancelled() {
            break;
        }
        let elapsed = started.elapsed().as_secs_f64();
        if elapsed >= prepared.seconds {
            break;
        }
        std::thread::sleep(Duration::from_millis(POLL_MS));
        let elapsed = started.elapsed().as_secs_f64().min(prepared.seconds);
        if elapsed - last_progress >= PROGRESS_STEP_SECS {
            last_progress = elapsed;
            let _ = tx.blocking_send(VoiceoverEvent::Progress {
                elapsed,
                seconds: prepared.seconds,
            });
        }
    }
    drop(stream);

    let mono = samples
        .lock()
        .map_err(|_| "the capture buffer lock was poisoned".to_string())?
        .clone();
    let duration_seconds = mono.len() as f64 / sample_rate as f64;
    if duration_seconds < 0.05 {
        return Err(
            "no audio captured; check the microphone permission and input device".to_string(),
        );
    }
    let wav = crate::logic::tts::pcm_to_wav(&mono, sample_rate);
    let file = kawai_office::store::import_as(
        user_id,
        &prepared.file_name,
        &wav,
        kawai_office::store::ArtifactKind::Audio,
        "media_voiceover",
        None,
    )?;
    let note = if token.is_cancelled() && duration_seconds + 0.2 < prepared.seconds {
        "Stopped early — the captured audio was saved to the Library".to_string()
    } else {
        String::new()
    };
    Ok(VoiceoverOutcome {
        file_id: file.id,
        file_name: file.original_name,
        duration_seconds,
        sample_rate,
        channels: 1,
        size_bytes: wav.len() as u64,
        device: device_name,
        note,
    })
}

/// Record a voiceover and stream its progress. `cancel_stream` stops capture
/// at the next poll and saves the samples taken so far.
pub fn record_stream(
    user_id: String,
    request: VoiceoverRequest,
    token: CancellationToken,
) -> impl Stream<Item = VoiceoverEvent> {
    async_stream::stream! {
        let prepared = match prepare(&request) {
            Ok(prepared) => prepared,
            Err(message) => {
                yield VoiceoverEvent::Error { message };
                return;
            }
        };
        let (tx, mut rx) = mpsc::channel::<VoiceoverEvent>(32);
        let worker_token = token.clone();
        let owner = user_id.clone();
        let worker = tokio::task::spawn_blocking(move || match record(&owner, prepared, &worker_token, &tx) {
            Ok(result) => {
                let _ = tx.blocking_send(VoiceoverEvent::Finished {
                    file_id: result.file_id.clone(),
                    file_name: result.file_name.clone(),
                    result,
                });
            }
            Err(message) => {
                let _ = tx.blocking_send(VoiceoverEvent::Error { message });
            }
        });
        while let Some(event) = rx.recv().await {
            let terminal = matches!(event, VoiceoverEvent::Finished { .. } | VoiceoverEvent::Error { .. });
            yield event;
            if terminal {
                break;
            }
        }
        let _ = worker.await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepare_validates_seconds_and_device_and_sanitises_the_name() {
        let err = prepare(&VoiceoverRequest {
            seconds: Some(0.0),
            ..Default::default()
        })
        .unwrap_err();
        assert!(err.contains("between"));
        let err = prepare(&VoiceoverRequest {
            seconds: Some(999.0),
            ..Default::default()
        })
        .unwrap_err();
        assert!(err.contains("between"));

        let prepared = prepare(&VoiceoverRequest {
            name: Some("  My /Voice:over!.wav  ".into()),
            seconds: Some(3.5),
            device: Some("  MacBook Microphone  ".into()),
        })
        .unwrap();
        assert_eq!(prepared.seconds, 3.5);
        assert_eq!(prepared.device_query.as_deref(), Some("macbook microphone"));
        assert_eq!(prepared.file_name, "My Voiceover.wav");

        let prepared = prepare(&VoiceoverRequest {
            name: Some("///".into()),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(prepared.seconds, DEFAULT_SECONDS);
        assert_eq!(prepared.file_name, "voiceover.wav");
    }

    #[test]
    fn name_cleaning_collapses_spaces_left_by_stripped_separators() {
        let prepared = prepare(&VoiceoverRequest {
            name: Some("smoke / take!.wav".into()),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(prepared.file_name, "smoke take.wav");
    }

    #[test]
    fn downmix_averages_channels_and_handles_empty_input() {
        assert_eq!(downmix_to_mono(&[], 2), Vec::<f32>::new());
        assert_eq!(downmix_to_mono(&[1.0, 0.0], 0), Vec::<f32>::new());
        assert_eq!(
            downmix_to_mono(&[1.0, 0.0, 0.5, 0.5, -1.0, -0.5], 2),
            vec![0.5, 0.5, -0.75]
        );
    }

    #[test]
    fn the_alsa_null_stub_never_counts_as_an_input_device() {
        assert!(is_unusable_input(
            "Discard all samples (playback) or generate zero samples (capture)"
        ));
        assert!(!is_unusable_input("MacBook Pro Microphone"));
        assert!(!is_unusable_input("default"));
    }
}
