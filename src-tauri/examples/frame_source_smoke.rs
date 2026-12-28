// Headless smoke for the one frame-source registry (feature "media-edit").
//
// Exercises the REAL path from Library fileId → `motion::resolve` →
// `frame_source::render_sweep`: a still from any generator lane with an
// interpolated transform + alpha-over overlay, a stored video clip sampled
// through the in-process FFmpeg seam, and cancellation between frames.
//
// Usage (from src-tauri/):
//   cargo run --example frame_source_smoke --features media-edit

use kawai_lib::logic::{frame_source, motion, storyboard};
use kawai_office::store::{self, ArtifactKind};
use tokio_util::sync::CancellationToken;

fn rgba_png(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    let mut img = image::RgbaImage::new(width, height);
    for y in 0..height {
        for x in 0..width {
            img.put_pixel(x, y, image::Rgba(pixel(x, y)));
        }
    }
    kawai_frame::RgbaFrame::from_image(img).to_png().expect("png")
}

#[tokio::main]
async fn main() {
    let root = std::env::temp_dir().join(format!("kawai-frame-source-smoke-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("temp data root");
    std::env::set_var("KAWAI_DATA_DIR", &root);
    let user = "smoke-user";

    // Two stills — the first stands in for ANY generator lane's PNG, the
    // second for a `media_title` overlay.
    let still = store::import_as(
        user,
        "clipen-frame.png",
        &rgba_png(64, 64, |x, y| [x as u8 * 3, y as u8 * 3, 80, 255]),
        ArtifactKind::for_ext("png"),
        "smoke",
        None,
    )
    .expect("import still");
    let overlay = store::import_as(
        user,
        "title.png",
        &rgba_png(64, 64, |x, _| {
            if (8..24).contains(&x) {
                [255, 255, 255, 255]
            } else {
                [0, 0, 0, 0]
            }
        }),
        ArtifactKind::for_ext("png"),
        "smoke",
        None,
    )
    .expect("import overlay");

    let request = storyboard::MotionRequest {
        kind: "transform".to_string(),
        transform: Some(storyboard::MotionTransform {
            zoom_from: 1.0,
            zoom_to: 2.0,
            pan_x_from: 0.0,
            pan_x_to: 0.5,
            pan_y_from: 0.0,
            pan_y_to: 0.0,
            rotate_from: 0.0,
            rotate_to: 10.0,
            opacity: 0.9,
        }),
        overlay_file_id: Some(overlay.id.clone()),
        ..Default::default()
    };
    let resolved = motion::resolve(user, &still.id, &request, None, None).expect("resolve");
    assert_eq!(resolved.kind, "transform");
    assert_eq!(resolved.overlay_file_id.as_deref(), Some(overlay.id.as_str()));
    let dir = root.join("still-frames");
    let paths = motion::render_frames(
        motion::FrameRequest {
            user_id: user,
            motion: &resolved,
            width: 64,
            height: 64,
            frames: 3,
            dir: &dir,
        },
        CancellationToken::new(),
    )
    .await
    .expect("render still sweep");
    assert_eq!(paths.len(), 3);
    let first = image::open(&paths[0]).unwrap().to_rgba8();
    let last = image::open(&paths[2]).unwrap().to_rgba8();
    assert_ne!(first, last, "transform interpolates across the shot");
    let alpha = last.get_pixel(16, 32)[3];
    assert_eq!(alpha, 255, "overlay alpha-overs the transformed frame");
    println!("[frame_source_smoke] still + transform + overlay → 3 PNG frames");

    // Cancellation stops the sweep cleanly.
    let token = CancellationToken::new();
    token.cancel();
    assert!(motion::render_frames(
        motion::FrameRequest {
            user_id: user,
            motion: &resolved,
            width: 64,
            height: 64,
            frames: 3,
            dir: &root.join("cancelled"),
        },
        token,
    )
    .await
    .is_err());
    println!("[frame_source_smoke] cancellation honored");

    // A stored video clip sampled through the shared in-process FFmpeg seam.
    let wav_bytes = kawai_audio::pcm_to_wav(&vec![0.1f32; 24_000], 16_000);
    let wav = store::import_as(
        user,
        "tone.wav",
        &wav_bytes,
        ArtifactKind::for_ext("wav"),
        "smoke",
        None,
    )
    .expect("import wav");
    let mp4 = media_codec::render(
        &media_codec::RenderSpec {
            width: 64,
            height: 64,
            fps: 8,
        },
        &[media_codec::Segment::Still {
            path: store::resolve(user, &still.id).unwrap().0,
            seconds: 1.5,
        }],
        &[media_codec::AudioOverlay {
            path: store::resolve(user, &wav.id).unwrap().0,
            at: 0.0,
            source_start: 0.0,
            seconds: 1.5,
            speed: 1.0,
            preserve_pitch: false,
            volume: 1.0,
            fade_in: 0.0,
            fade_out: 0.0,
        }],
        &[],
        root.join("clip.mp4"),
    )
    .map(|_| {
        store::import_as(
            user,
            "clip.mp4",
            &std::fs::read(root.join("clip.mp4")).unwrap(),
            ArtifactKind::for_ext("mp4"),
            "smoke",
            None,
        )
        .expect("import mp4")
    })
    .expect("render mp4");

    assert_eq!(frame_source::classify_ext("mp4"), Some(frame_source::AssetKind::Video));
    let video_motion = motion::resolve(
        user,
        &mp4.id,
        &storyboard::MotionRequest {
            kind: "video".to_string(),
            from: Some(0.0),
            to: Some(1.0),
            ..Default::default()
        },
        None,
        None,
    )
    .expect("resolve video motion");
    let video_paths = motion::render_frames(
        motion::FrameRequest {
            user_id: user,
            motion: &video_motion,
            width: 64,
            height: 64,
            frames: 2,
            dir: &root.join("video-frames"),
        },
        CancellationToken::new(),
    )
    .await
    .expect("render video sweep");
    assert_eq!(video_paths.len(), 2);
    assert_eq!(image::open(&video_paths[0]).unwrap().to_rgba8().dimensions(), (64, 64));
    println!("[frame_source_smoke] video clip → 2 sampled RGBA frames");
}
