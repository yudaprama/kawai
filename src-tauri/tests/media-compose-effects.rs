#![cfg(feature = "media-compose")]

//! Contract tests for the effect catalogue and the three effect-chain edits —
//! pins the JSON paths the React timeline panel reads from `ProjectInfo`.
//! Lives in `src-tauri` (not the seam crate) so CI runs it in `src-tauri/target`
//! alongside `media_compose_smoke` (one wgpu compile).

use std::collections::BTreeMap;

use concat_doc::commands::{self, Command};
use concat_doc::time::Tick;
use concat_doc::Document;
use media_compose::{apply, command_of, create, effect_catalog, inspect, ClipEffect, Edit};

/// A project with one title clip so effects can be attached without probing a
/// real media file (the seam's `addMedia` needs a stored file on disk).
fn project_with_clip() -> (String, String) {
    let created = create(&media_compose::CreateOptions {
        name: Some("effects".to_string()),
        width: Some(640),
        height: Some(360),
        fps: Some(30.0),
    })
    .expect("a project");
    let doc: Document<concat_doc::model::Model> =
        concat_doc::file::read(created.document.as_bytes())
            .expect("the created document")
            .document;
    let (next, applied) = commands::made(
        &doc,
        &Command::AddTextClip {
            start: Tick::ZERO,
            len: None,
            lane: None,
            above: false,
            offset_y: None,
            title: None,
        },
    )
    .expect("a clip");
    let clip = applied.created.expect("the new clip id").to_string();
    (concat_doc::file::write(&next), clip)
}

fn effect(package: &str, params: &[(&str, f64)]) -> ClipEffect {
    ClipEffect {
        id: None,
        package: package.to_string(),
        enabled: true,
        params: params.iter().map(|(k, v)| ((*k).to_string(), *v)).collect(),
    }
}

#[test]
fn effect_catalog_exposes_every_builtin_package_with_its_knobs() {
    let catalog = effect_catalog();
    assert_eq!(catalog.len(), 158);
    let counts = |kind: &str| catalog.iter().filter(|p| p.kind == kind).count();
    assert_eq!(counts("effect"), 47);
    assert_eq!(counts("filter"), 57);
    assert_eq!(counts("transition"), 29);
    assert_eq!(counts("audio"), 25);

    let mono = catalog
        .iter()
        .find(|p| p.id == "concat.mono")
        .expect("the built-in Mono");
    assert_eq!(mono.name, "Mono");
    assert_eq!(mono.intensity.as_deref(), Some("contrast"));
    let contrast = mono
        .params
        .iter()
        .find(|p| p.key == "contrast")
        .expect("Mono's contrast knob");
    assert_eq!(contrast.default, 40.0);
    assert_eq!(contrast.max, 100.0);

    let wheels = catalog
        .iter()
        .find(|p| p.id == "concat.color-wheels")
        .expect("Color Wheels");
    assert!(wheels.params.iter().any(|p| p.kind == "wheel"));
    let duotone = catalog
        .iter()
        .find(|p| p.id == "concat.duotone")
        .expect("Duotone");
    assert!(duotone.params.iter().any(|p| p.kind == "color"));
    assert!(catalog
        .iter()
        .find(|p| p.id == "concat.curves")
        .expect("Curves")
        .params
        .iter()
        .any(|p| p.kind == "curve"));
}

#[test]
fn set_clip_effects_round_trips_the_paths_the_ui_reads() {
    let (document, clip) = project_with_clip();
    let mut params = BTreeMap::new();
    params.insert("contrast".to_string(), 75.0);
    params.insert("unknown".to_string(), 1.0);
    let outcome = apply(
        &document,
        &[Edit::SetClipEffects {
            item: clip.clone(),
            effects: vec![ClipEffect {
                id: None,
                package: "concat.mono".to_string(),
                enabled: true,
                params,
            }],
        }],
    )
    .expect("attach an effect");
    let value = serde_json::to_value(&outcome.info).expect("JSON info");
    let effects = &value["clips"][0]["effects"];
    assert_eq!(effects[0]["package"], "concat.mono");
    assert_eq!(effects[0]["enabled"], true);
    assert_eq!(effects[0]["params"]["contrast"], 75.0);
    assert!(effects[0]["params"].get("unknown").is_none());
    let id = effects[0]["id"]
        .as_str()
        .expect("a minted effect id")
        .to_string();

    // Editing the attached effect keeps its id, honours enabled=false and
    // clamps a knob past the manifest's range.
    let updated = apply(
        &outcome.document,
        &[Edit::SetClipEffects {
            item: clip.clone(),
            effects: vec![ClipEffect {
                id: Some(id.clone()),
                package: "concat.mono".to_string(),
                enabled: false,
                params: [("contrast".to_string(), 999.0)].into(),
            }],
        }],
    )
    .expect("edit the effect");
    let effects = &serde_json::to_value(updated.info).expect("JSON info")["clips"][0]["effects"];
    assert_eq!(effects[0]["id"], id);
    assert_eq!(effects[0]["enabled"], false);
    assert_eq!(effects[0]["params"]["contrast"], 100.0);

    // Inspecting the saved document text answers the same chain.
    let inspected = inspect(&updated.document).expect("inspect");
    assert_eq!(inspected.clips[0].effects.len(), 1);
    assert_eq!(inspected.clips[0].effects[0].package, "concat.mono");
}

#[test]
fn compound_knobs_survive_round_trip() {
    let (document, clip) = project_with_clip();
    let outcome = apply(
        &document,
        &[Edit::SetClipEffects {
            item: clip.clone(),
            effects: vec![
                effect(
                    "concat.color-wheels",
                    &[("lift.x", 0.35), ("lift.y", -0.6), ("lift.m", 0.2)],
                ),
                effect("concat.duotone", &[("shadows", 4_294_967_295.0)]),
                effect("concat.curves", &[("luma.1.x", 0.25), ("luma.1.y", 0.18)]),
            ],
        }],
    )
    .expect("attach compound params");
    let effects = &serde_json::to_value(outcome.info).expect("JSON info")["clips"][0]["effects"];
    assert_eq!(effects[0]["params"]["lift.x"], 0.35);
    assert_eq!(effects[0]["params"]["lift.y"], -0.6);
    assert_eq!(effects[0]["params"]["lift.m"], 0.2);
    assert_eq!(effects[1]["params"]["shadows"], 4_294_967_295.0);
    assert_eq!(effects[2]["params"]["luma.1.x"], 0.25);
}

#[test]
fn transition_and_audio_filters_round_trip_and_can_be_removed() {
    let (document, clip) = project_with_clip();
    let outcome = apply(
        &document,
        &[
            Edit::SetClipTransition {
                item: clip.clone(),
                effect: Some(effect("concat.fade-white", &[])),
                seconds: 0.75,
            },
            Edit::SetClipAudioFilters {
                item: clip.clone(),
                filters: vec![effect("concat.cathedral", &[("size", 70.0)])],
            },
        ],
    )
    .expect("set transition and audio filter");
    let value = serde_json::to_value(&outcome.info).expect("JSON info");
    let clip = &value["clips"][0];
    assert_eq!(clip["transition"]["package"], "concat.fade-white");
    assert_eq!(clip["transition"]["seconds"], 0.75);
    assert_eq!(clip["transition"]["enabled"], true);
    assert_eq!(clip["audioFilters"][0]["package"], "concat.cathedral");
    assert_eq!(clip["audioFilters"][0]["params"]["size"], 70.0);

    let cleared = apply(
        &outcome.document,
        &[
            Edit::SetClipTransition {
                item: clip["id"].as_str().unwrap().to_string(),
                effect: None,
                seconds: 0.5,
            },
            Edit::SetClipAudioFilters {
                item: clip["id"].as_str().unwrap().to_string(),
                filters: vec![],
            },
        ],
    )
    .expect("clear both chains");
    let cleared = &serde_json::to_value(cleared.info).expect("JSON info")["clips"][0];
    assert!(cleared["transition"].is_null());
    assert_eq!(cleared["audioFilters"].as_array().expect("array").len(), 0);
}

#[test]
fn effect_edits_refuse_unknown_and_wrong_kind_packages() {
    let edit = Edit::SetClipEffects {
        item: "c1".to_string(),
        effects: vec![effect("concat.nope", &[])],
    };
    assert!(command_of(&edit, &())
        .unwrap_err()
        .contains("unknown effect package"));

    let edit = Edit::SetClipEffects {
        item: "c1".to_string(),
        effects: vec![effect("concat.echo", &[])],
    };
    assert!(command_of(&edit, &())
        .unwrap_err()
        .contains("not a visual clip effect"));

    let edit = Edit::SetClipTransition {
        item: "c1".to_string(),
        effect: Some(effect("concat.mono", &[])),
        seconds: 0.5,
    };
    assert!(command_of(&edit, &())
        .unwrap_err()
        .contains("not a transition"));

    let edit = Edit::SetClipTransition {
        item: "c1".to_string(),
        effect: Some(effect("concat.fade-white", &[])),
        seconds: 0.0,
    };
    assert!(command_of(&edit, &())
        .unwrap_err()
        .contains("transition seconds"));

    let edit = Edit::SetClipAudioFilters {
        item: "c1".to_string(),
        filters: vec![effect("concat.mono", &[])],
    };
    assert!(command_of(&edit, &())
        .unwrap_err()
        .contains("not an audio filter"));
}
