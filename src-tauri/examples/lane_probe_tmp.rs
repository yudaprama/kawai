// THROWAWAY: prints real `media_level` / `media_mesh` envelopes so the
// frontend coverage fixtures are producer output, not hand-written.
// Delete after pasting. Usage (from src-tauri/):
//   cargo run --features caulker,hullyeah --example lane_probe_tmp

const ARENA: &str = r#"
nav(capsule_r=0.38, capsule_h=1.8, max_step=0.32, voxel=0.25)
atrium = room(14, 12, 4.5, wall=0.4)
hall = attach(atrium, east, w=8, d=8, h=3.6, wall=0.4, door_w=2.4, door_h=3.0)
platform(3.0, 3.0, 0.28, at=(0.0, 0.0, 0.0), name="dais")
spawn("p1", at=(-4.0, 0.0, 0.0))
goal("flag", at=(5.0, 0.0, 0.0))
assert leaks == 0
assert reachable("p1", "flag")
"#;

const LEAKY: &str = r#"r = room(10, 10, 3, wall=0.2) | carve_shaft(top, w=2, d=2, at=(0, 0))"#;

const CONDITION: &str = r#"
scan_fixture("chair", subdiv=2, noise=0.002)
| weld(eps=1e-4)
| repair_non_manifold()
| keep_largest(1)
| fix_normals()
| reorient(up="y")
| normalize(height=1.0, center=true, ground=true)
| decimate(tris=800)
| uv_pack(angle=45, margin=0.01)
| decompose(max_hulls=8, concavity=0.08, max_verts=32)
| physics(density=650.0)
"#;

const STRICT_FAIL: &str = r#"
scan_fixture("chair", subdiv=2, noise=0.002)
| weld(eps=1e-4)
| decimate(tris=400)
| assert watertight
"#;

async fn dispatch(tool: &str, args: serde_json::Value) -> serde_json::Value {
    let toolset =
        kawai_lib::logic::civitai_tools::toolset("probe-user").expect("toolset is Some");
    let result = toolset.execute(tool, args.to_string()).await;
    let body = match result.text() {
        Some(body) => body.to_string(),
        None => panic!(
            "{tool} failed: {}",
            result.error_message().unwrap_or("no error message")
        ),
    };
    serde_json::from_str(&body).expect("envelope is JSON")
}

fn show(label: &str, envelope: &serde_json::Value) {
    println!(
        "\n===== {label} =====\n{}",
        serde_json::to_string_pretty(envelope).expect("pretty")
    );
}

#[tokio::main]
async fn main() {
    kawai_lib::auth::load_dotenv();

    let root = std::env::temp_dir().join(format!("kawai-lane-probe-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("temp data root");
    std::env::set_var("KAWAI_DATA_DIR", &root);

    let level = kawai_lib::logic::caulker_tools::LEVEL_TOOL;
    let mesh = kawai_lib::logic::hullyeah_tools::MESH_TOOL;

    show(
        "LEVEL OK",
        &dispatch(level, serde_json::json!({ "script": ARENA, "name": "arena" })).await,
    );
    show(
        "LEVEL LEAKY",
        &dispatch(level, serde_json::json!({ "script": LEAKY, "name": "leaky" })).await,
    );
    show(
        "MESH OK",
        &dispatch(mesh, serde_json::json!({ "script": CONDITION, "name": "chair" })).await,
    );

    let open = kawai_office::store::import_as(
        "probe-user",
        "triangle.obj",
        b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n",
        kawai_office::store::ArtifactKind::Model3d,
        "lane_probe_tmp",
        None,
    )
    .expect("store the open mesh");
    show(
        "MESH OPEN",
        &dispatch(mesh, serde_json::json!({ "fileId": open.id, "name": "open-mesh" })).await,
    );
    show(
        "MESH STRICT FAIL",
        &dispatch(
            mesh,
            serde_json::json!({ "script": STRICT_FAIL, "name": "chair-strict" }),
        )
        .await,
    );
}
