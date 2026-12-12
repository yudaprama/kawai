// Headless smoke for the 3D stills agent tool (feature "jolteon").
//
// Exercises the REAL path end-to-end: the generator toolset merge → the
// `media_3d_render` dispatch → Jolteon render on a blocking thread → the PNG
// landing in the office store → the flat `media_3d` envelope both view
// registries read. Then, when a `.glb` is supplied, the second input mode:
// a stored model imported, framed and rendered, plus the 4-view contact sheet
// the lane stores beside it.
//
// `--frames N` repeats the render and reports ms/frame: the number that
// decides whether a video/turntable lane is viable on the host it runs on
// (each call is COLD — a new scene, BVH and IBL, which is what a one-shot still
// costs). Thresholds printed with the result: <=1500 ms/frame ships a video
// lane, >4000 does not.
//
// Usage (from src-tauri/):
//   cargo run --features jolteon --example jolteon_smoke
//   cargo run --features jolteon --example jolteon_smoke -- --frames 5
//   cargo run --features jolteon --example jolteon_smoke -- --glb path/to/model.glb
//   cargo run --features jolteon --example jolteon_smoke -- --glb path/to/model.glb --sheet turn6
//   cargo run --features jolteon --example jolteon_smoke -- --res 1920x1080
//   cargo run --features jolteon,bonedry --example jolteon_smoke -- --skinned
//     (chains the rig lane: BoneDry exports a talking biped glb, the stills
//      lane poses it at three clip times and proves the frames differ)

fn main() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    rt.block_on(run());
}

struct Opts {
    glb: Option<String>,
    frames: usize,
    resolution: Option<String>,
    sheet: Option<String>,
    skinned: bool,
}

impl Opts {
    fn parse() -> Self {
        let mut opts = Opts {
            glb: None,
            frames: 1,
            resolution: None,
            sheet: None,
            skinned: false,
        };
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--glb" => opts.glb = args.next(),
                "--frames" => {
                    opts.frames = args.next().and_then(|v| v.parse().ok()).unwrap_or(1)
                }
                "--res" => opts.resolution = args.next(),
                "--sheet" => opts.sheet = args.next(),
                "--skinned" => opts.skinned = true,
                other => {
                    eprintln!("unknown argument: {other}");
                    std::process::exit(2);
                }
            }
        }
        opts
    }
}

/// The same three-material studio scene the shipped `studio_showcase.jolt`
/// uses — metal, clearcoat paint and glass. Glass is the expensive one, so it
/// belongs in a timing probe.
const STUDIO_SCRIPT: &str = r##"stage = studio_cyclorama(size=22, color=(0.14, 0.15, 0.18), rough=0.82)
steel_torus = torus(0.55, 0.18, z0=0.02)
  | move(-0.75, 0.0, 0.0)
  | rot(28, 0, 15)
  | place(z=0.0)
  | mat("brushed_steel", base=(0.72, 0.76, 0.82), metallic=0.96, rough=0.20, aniso=0.6)
paint_orb = sphere(0.45, z0=0.0)
  | move(0.35, -0.15, 0.0)
  | mat("car_paint", base=(0.62, 0.06, 0.08), metallic=0.35, rough=0.26, coat=1.0, coat_rough=0.03)
glass_cyl = cyl(0.28, 0.85, z0=0.0)
  | move(1.15, 0.25, 0.0)
  | mat("glass", trans=1.0, ior=1.52, rough=0.02, trans_color=(0.90, 0.98, 0.96))
rig = env("studio_3point", ev=0.0, rot=25)
  + area_light("key", size=(2.6, 1.6), ev=4.0, temp=5500) | aim(paint_orb, az=38, el=42, dist=5.0)
  + area_light("rim", size=(1.2, 3.0), ev=3.4, temp=7600) | aim(paint_orb, az=-138, el=26, dist=4.6)
cam = camera(fov=40) | frame(fill=0.70, az=22, el=20)
render(engine="fast", res=(1280, 720), spp=16, tone="agx", bloom=0.03, strict=false)
"##;

async fn run() {
    kawai_lib::auth::load_dotenv();

    // The office store resolves the data root from the env, so a throwaway dir
    // keeps a real Library untouched.
    let root = std::env::temp_dir().join(format!("kawai-jolteon-smoke-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("temp data root");
    std::env::set_var("KAWAI_DATA_DIR", &root);
    let opts = Opts::parse();

    assert!(
        kawai_lib::logic::jolteon::supported(),
        "the 3D stills lane is not available in this build/host"
    );

    // The REAL agent toolset — the merge point, not the lane alone.
    let toolset =
        kawai_lib::logic::civitai_tools::toolset("smoke-user").expect("toolset is Some");
    let name = kawai_lib::logic::jolteon_tools::STILL_TOOL;
    assert!(toolset.has_tool(name), "toolset must carry {name}");

    // ── 1. authored scene ───────────────────────────────────────────────────
    let envelope = dispatch(&toolset, &opts, serde_json::json!({ "script": STUDIO_SCRIPT })).await;
    assert_eq!(envelope["kind"], "media_3d");
    assert_eq!(envelope["lane"], "3d");
    assert_eq!(envelope["source"], "script");
    println!("[jolteon_smoke] script still → {}", envelope["resolution"]);
    println!("[jolteon_smoke] report:\n{}", envelope["report"].as_str().unwrap_or(""));
    if let Some(issues) = envelope["issues"].as_array() {
        if !issues.is_empty() {
            println!("[jolteon_smoke] issues: {}", envelope["issues"]);
        }
    }

    // ── 2. stored model (the Generator 3D loop) ────────────────────────────
    if let Some(glb) = &opts.glb {
        let bytes = std::fs::read(glb).unwrap_or_else(|e| panic!("read {glb}: {e}"));
        let file_name = std::path::Path::new(glb)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("model.glb");
        let stored = kawai_office::store::import_bytes("smoke-user", file_name, &bytes)
            .unwrap_or_else(|e| panic!("import {glb}: {e}"));
        let mut args = serde_json::json!({ "fileId": stored.id });
        if let Some(resolution) = &opts.resolution {
            args["resolution"] = serde_json::json!(resolution);
        }
        if let Some(sheet) = &opts.sheet {
            args["sheet"] = serde_json::json!(sheet);
        }
        let envelope = dispatch(&toolset, &opts, args).await;
        assert_eq!(envelope["kind"], "media_3d");
        assert_eq!(envelope["source"], format!("file:{}", stored.id));
        println!(
            "[jolteon_smoke] model still ({file_name}) → {} in {} ms, {} contact sheet(s)",
            envelope["resolution"],
            envelope["elapsedMs"],
            envelope["sheets"].as_array().map(Vec::len).unwrap_or(0)
        );
        println!("[jolteon_smoke] generated scene:\n{}", envelope["script"].as_str().unwrap_or(""));
        println!("[jolteon_smoke] report:\n{}", envelope["report"].as_str().unwrap_or(""));
    }

    // ── 3. ms/frame (the video-lane go/no-go) ──────────────────────────────
    if opts.frames > 1 {
        let mut samples = Vec::new();
        for index in 0..opts.frames {
            let started = std::time::Instant::now();
            let envelope = dispatch(
                &toolset,
                &opts,
                serde_json::json!({ "script": STUDIO_SCRIPT, "name": format!("frame-{index}") }),
            )
            .await;
            let elapsed = started.elapsed().as_secs_f64() * 1000.0;
            samples.push(elapsed);
            println!("[jolteon_smoke] frame {}/{}: {elapsed:.0} ms (tool envelope ok={})", index + 1, opts.frames, envelope["ok"]);
        }
        samples.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let median = samples[samples.len() / 2];
        let verdict = if median <= 1500.0 {
            "GO"
        } else if median > 4000.0 {
            "NO-GO"
        } else {
            "MARGINAL"
        };
        println!(
            "[jolteon_smoke] cold still: median {median:.0} ms (best {:.0}, worst {:.0}) — {verdict} \
             for a video lane (<=1500 ships, >4000 does not)",
            samples[0],
            samples[samples.len() - 1]
        );
    }

    // ── 4. the rigged chain: BoneDry clip → posed stills (needs "bonedry") ─
    // BoneDry exports a talking biped (`media_rig_animate`'s exact shape),
    // the stills tool poses the clip at three times, and the PNGs must
    // differ — that is the pose-bake visibly moving the character.
    #[cfg(feature = "bonedry")]
    if opts.skinned {
        let talker = kawai_lib::logic::bonedry::animate(
            "smoke-user",
            kawai_lib::logic::bonedry::RigRequest {
                script: Some(
                    r#"
units("m")
rig = biped_rig("villager", res=32, mode="cor")
clip = rig | animate(name="talk", duration=3.0, fps=24, loop=true)
  | idle_breathe(amp=1.0)
  | blink_cycle(interval=1.2, duration=0.15)
  | lip_sync("Selamat pagi, warga desa!", at=0.1, cps=12)
"#
                    .to_string(),
                ),
                file_id: None,
                format: Some("glb".to_string()),
                name: Some("talker".to_string()),
                strict: Some(false),
            },
        )
        .await
        .expect("rig lane runs");
        assert!(talker.ok, "rig issues: {:?}", talker.issues);
        let rig_file = talker.file_id.clone();
        println!(
            "[jolteon_smoke] bonedry talker.glb stored as {rig_file} ({} frames)",
            talker.clip_frames.unwrap_or_default()
        );

        let mut renders: Vec<(f64, String, Vec<u8>)> = Vec::new();
        for at in [0.0_f64, 1.5, 2.9] {
            let envelope = dispatch(
                &toolset,
                &opts,
                serde_json::json!({ "fileId": rig_file, "at": at, "sheet": "off", "name": format!("pose-{at}") }),
            )
            .await;
            assert_eq!(envelope["ok"], true, "issues: {}", envelope["issues"]);
            assert_eq!(
                envelope["posedAt"].as_f64(),
                Some(at.clamp(0.0, 3.0)),
                "the bake must report its sampled time"
            );
            let file_id = envelope["fileId"].as_str().expect("fileId").to_string();
            let (_, bytes) = kawai_office::store::read_file("smoke-user", &file_id)
                .unwrap_or_else(|e| panic!("{file_id} is not in the store: {e}"));
            println!(
                "[jolteon_smoke] pose at {at:>3.1}s → {} ({} ms, {} bytes)",
                file_id,
                envelope["elapsedMs"],
                bytes.len()
            );
            renders.push((at, file_id, bytes));
        }
        // Three different times → three different images. A pose-bake that
        // silently ignored `at` would produce byte-identical PNGs.
        let (_, _, a) = &renders[0];
        let (_, _, b) = &renders[1];
        let (_, _, c) = &renders[2];
        assert_ne!(a, b, "t=0.0 and t=1.5 rendered identical frames");
        assert_ne!(b, c, "t=1.5 and t=2.9 rendered identical frames");
        assert_ne!(a, c, "t=0.0 and t=2.9 rendered identical frames");

        // A STATIC mesh ignores `at` — the mounted frame.glb path renders
        // bind pose with posedAt null instead of failing.
        let envelope = dispatch(
            &toolset,
            &opts,
            serde_json::json!({
                "script": r#"r = box(0.4, 0.4, 0.4) | mat("plain", base=(0.5,0.5,0.5))
render(engine="fast", res=(320, 320), spp=4, strict=false)"#,
            }),
        )
        .await;
        assert!(envelope["posedAt"].is_null());
    }
    #[cfg(not(feature = "bonedry"))]
    if opts.skinned {
        panic!("--skinned needs --features jolteon,bonedry");
    }

    println!("[jolteon_smoke] OK");
}

/// Dispatch through the toolset exactly as the scheduler does, then verify the
/// artifact really landed: the envelope claims a fileId, the store must serve
/// PNG bytes for it.
async fn dispatch(
    toolset: &kawai_tools::ToolSet,
    opts: &Opts,
    mut args: serde_json::Value,
) -> serde_json::Value {
    if let Some(resolution) = &opts.resolution {
        if args.get("resolution").is_none() {
            args["resolution"] = serde_json::json!(resolution);
        }
    }
    let result = toolset
        .execute(kawai_lib::logic::jolteon_tools::STILL_TOOL, args.to_string())
        .await;
    let body = match result.text() {
        Some(body) => body.to_string(),
        None => panic!(
            "{} failed: {}",
            kawai_lib::logic::jolteon_tools::STILL_TOOL,
            result.error_message().unwrap_or("no error message")
        ),
    };
    let envelope: serde_json::Value = serde_json::from_str(&body).expect("envelope is JSON");
    let file_id = envelope["fileId"].as_str().expect("fileId");
    let file_name = envelope["fileName"].as_str().expect("fileName");
    assert!(file_name.ends_with(".png"), "{file_name}");

    let (stored, bytes) = kawai_office::store::read_file("smoke-user", file_id)
        .unwrap_or_else(|e| panic!("{file_id} is not in the store: {e}"));
    assert_eq!(stored.original_name, file_name);
    assert_eq!(
        &bytes[0..8],
        b"\x89PNG\r\n\x1a\n",
        "stored image is not a PNG"
    );
    println!(
        "[jolteon_smoke] {file_id} → {file_name} ({} KiB, ok={}, {} ms)",
        bytes.len() / 1024,
        envelope["ok"],
        envelope["elapsedMs"]
    );

    // A contact sheet is an artifact the envelope claims, so the store must
    // serve it too — a card that lists a file the Library cannot open is a
    // dead link, not a feature.
    if let Some(sheets) = envelope["sheets"].as_array() {
        for sheet in sheets {
            let sheet_id = sheet["fileId"].as_str().expect("sheet fileId");
            let sheet_name = sheet["fileName"].as_str().expect("sheet fileName");
            let (row, sheet_bytes) = kawai_office::store::read_file("smoke-user", sheet_id)
                .unwrap_or_else(|e| panic!("sheet {sheet_id} is not in the store: {e}"));
            assert_eq!(row.original_name, sheet_name);
            assert_eq!(
                &sheet_bytes[0..8],
                b"\x89PNG\r\n\x1a\n",
                "stored contact sheet is not a PNG"
            );
            println!(
                "[jolteon_smoke] sheet {} → {} ({} KiB)",
                sheet["kind"].as_str().unwrap_or("sheet"),
                sheet_name,
                sheet_bytes.len() / 1024
            );
        }
    }
    envelope
}
