//! Level-architecture lane — the engine behind the `media_level_design` tool.
//!
//! A model writes a Caulker-Pipe script; this evaluates it into a CSG brush
//! level, runs the engine's own verifiers (sealed-vs-leaking, navmesh,
//! reachability, sightlines, FGD entity validity), exports the requested format
//! and lands the bytes in the office Library. It all runs in-process on one
//! blocking task: the kernel is pure Rust with no C dependency and no model
//! file, so there is nothing to provision and no cloud call to meter.
//!
//! Three contracts worth stating:
//!
//! * **The verify report is the point, not the file.** A blockout that leaks
//!   into the void, has two navmesh islands or strands the spawn from the goal
//!   is worthless to a game, so the envelope carries the numbers a level
//!   designer actually grades: leak verdict, walkable area, islands, min
//!   headroom, FGD errors, and every reach/sight assertion the script declared.
//!   `VerifyReport` is not `Serialize`, so the envelope is built by hand here.
//! * **A `fileId` is a `.map` base level.** The stored Valve 220 map is parsed
//!   into a `Level` and becomes the session's starting geometry, so "add a
//!   flank route to my arena" is one call. No other extension is read: the
//!   engine's export formats (`glb`/`usda`/`tscn`) are deliberately not
//!   round-tripped.
//! * **The export is kept even when the level is broken.** Evaluation is
//!   non-strict by default, so a repair loop costs one call: `ok:false` ships
//!   the `.map` AND names the defects in `issues`.
//!
//! The runtime predicate lives here, not in the tool: [`supported`] is a
//! RUNTIME answer, because a Cargo feature cannot express "not the web build" —
//! `linux-check` compiles `release-desktop,web` and `cargo check --features web`
//! carries the `desktop` default too.

use std::time::Instant;

use caulker_core::export::{
    export_glb, export_godot_tscn, export_studio_png, export_svg_blueprint, export_usda,
    export_valve220_map, parse_valve220_map,
};
use caulker_core::level::Level;
use caulker_core::verify::{
    build_navmesh, check_brush_health, check_leaks, VerifyReport,
};
use caulker_lang::Session;
use kawai_office::store::{self, ArtifactKind};
use serde::{Deserialize, Serialize};

/// Returned instead of building when the process carries the web server.
pub const UNSUPPORTED_MESSAGE: &str = "level design is not available in this build";

/// A script bigger than this is a runaway generation, not a level.
pub const MAX_SCRIPT_BYTES: usize = 128 * 1024;

/// Export formats this lane offers. `png` is the engine's zero-GPU 4-view
/// studio sheet; `svg` is the blueprint with the navmesh and A* paths drawn in.
pub const FORMATS: &[&str] = &["map", "glb", "tscn", "usda", "svg", "png"];

/// `.map` units per metre — the Valve 220 convention the engine documents
/// (1 m = 32 u). Consistent on read and write so a round-trip is lossless.
pub const MAP_UNITS_PER_METER: f64 = 32.0;

/// Studio-sheet raster size for the `png` export.
pub const STUDIO_SIZE: (usize, usize) = (1600, 1200);

/// Extensions the engine can read back. Only the Valve 220 source map
/// round-trips.
const IMPORT_EXTS: &[&str] = &["map"];

/// The lane's runtime gate: compiled in, and no web server in this process.
pub fn supported() -> bool {
    !cfg!(feature = "web")
}

/// Level request (camelCase on the wire).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LevelRequest {
    /// A complete Caulker-Pipe script. Optional when `file_id` is set.
    pub script: Option<String>,
    /// Id of a stored `.map` to use as the base level.
    pub file_id: Option<String>,
    /// `map` (default), `glb`, `tscn`, `usda`, `svg` or `png`.
    pub format: Option<String>,
    /// Output file name; defaults to `caulker-<millis>.<format>`.
    pub name: Option<String>,
    /// Fail on FGD/gameplay-assertion errors instead of exporting anyway.
    pub strict: Option<bool>,
    /// Cut the ceiling off the `png` studio sheet so the interior is visible.
    pub cutaway: Option<bool>,
}

/// The sealed-level verdict.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LeakSummary {
    pub leaked: bool,
    pub entity_in_solid: Option<String>,
    pub leaked_entity: Option<String>,
    /// Number of points on the escape path out of the void, 0 when sealed.
    pub escape_path_points: usize,
    pub voxel_size: f64,
}

/// The navigation surface the level actually offers.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NavSummary {
    pub islands: usize,
    pub walkable_area_m2: f64,
    pub min_headroom: f64,
    pub nodes: usize,
    pub voxel_xy: f64,
}

/// One gameplay assertion's result.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReachSummary {
    pub from: String,
    pub to: String,
    pub reachable: bool,
    pub path_len_m: f64,
    pub reason: Option<String>,
}

/// One sightline assertion's result.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SightSummary {
    pub from: String,
    pub to: String,
    pub clear: bool,
    pub distance_m: f64,
    pub blocker: Option<String>,
}

/// Everything the tool needs to build its flat envelope.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LevelOutcome {
    pub file_id: String,
    pub file_name: String,
    pub format: String,
    pub bytes: usize,
    /// True when the engine's own verdict passes: no leak, valid FGD, and every
    /// declared reach/sight assertion holds.
    pub ok: bool,
    pub brushes: usize,
    pub invalid_brushes: Vec<String>,
    pub volume_m3: f64,
    pub rooms: Vec<String>,
    pub leak: LeakSummary,
    pub nav: NavSummary,
    pub fgd_errors: Vec<String>,
    pub reach: Vec<ReachSummary>,
    pub sight: Vec<SightSummary>,
    /// The engine's own delta summary for the eval that ran (empty for a pure
    /// import + convert call).
    pub text: String,
    /// Hard defects, worst first. Empty when `ok`.
    pub issues: Vec<String>,
    pub elapsed_ms: f64,
    /// The script that actually ran, so a caller edits THIS instead of
    /// regenerating from nothing.
    pub script: String,
    /// Original name of the base level, when `fileId` was used.
    pub imported: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug)]
struct Prepared {
    script: String,
    file_id: Option<String>,
    format: String,
    output_name: String,
    strict: bool,
    cutaway: bool,
}

/// Build a level and land the export in the office Library.
pub async fn build(user_id: &str, request: LevelRequest) -> Result<LevelOutcome, String> {
    if !supported() {
        return Err(UNSUPPORTED_MESSAGE.to_string());
    }
    let prepared = prepare(&request)?;
    let owner = user_id.to_string();
    // Parse, evaluate, verify, export and store are all blocking; one blocking
    // task keeps a tokio worker free for the whole call.
    tokio::task::spawn_blocking(move || run(&owner, prepared))
        .await
        .map_err(|e| format!("level design failed: {e}"))?
}

fn prepare(request: &LevelRequest) -> Result<Prepared, String> {
    let script = request.script.clone().unwrap_or_default();
    if script.len() > MAX_SCRIPT_BYTES {
        return Err(format!(
            "script is {} bytes, over the {MAX_SCRIPT_BYTES}-byte limit",
            script.len()
        ));
    }
    let script = script.trim().to_string();
    let file_id = request
        .file_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if script.is_empty() && file_id.is_none() {
        return Err("provide a `script`, a `fileId`, or both".to_string());
    }

    let format = request
        .format
        .as_deref()
        .map(|f| f.trim().trim_start_matches('.').to_lowercase())
        .unwrap_or_else(|| "map".to_string());
    if !FORMATS.contains(&format.as_str()) {
        return Err(format!(
            "unsupported format '{format}' (use {})",
            FORMATS.join(", ")
        ));
    }

    let output_name = match request.name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => {
            let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
            format!("{stem}.{format}")
        }
        None => format!("caulker-{}.{format}", millis()),
    };

    Ok(Prepared {
        script,
        file_id,
        format,
        output_name,
        strict: request.strict.unwrap_or(false),
        cutaway: request.cutaway.unwrap_or(true),
    })
}

fn run(user_id: &str, prepared: Prepared) -> Result<LevelOutcome, String> {
    let started = Instant::now();

    let mut session = Session::new();
    let imported = match &prepared.file_id {
        Some(file_id) => {
            let (file, bytes) = store::read_file(user_id, file_id)?;
            let ext = file.ext.to_lowercase();
            if !IMPORT_EXTS.contains(&ext.as_str()) {
                return Err(format!(
                    "cannot open '{}' (.{ext}) — the level engine reads {}",
                    file.original_name,
                    IMPORT_EXTS
                        .iter()
                        .map(|e| format!(".{e}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            let text = String::from_utf8(bytes)
                .map_err(|e| format!("read '{}': {e}", file.original_name))?;
            session.level = parse_valve220_map(&text, MAP_UNITS_PER_METER)
                .map_err(|e| format!("import '{}': {e}", file.original_name))?;
            Some(file.original_name)
        }
        None => None,
    };

    let outcome = if prepared.script.is_empty() {
        None
    } else {
        Some(session.eval(&prepared.script, prepared.strict))
    };

    let level = &session.level;
    if level.brushes.is_empty() && level.entities.is_empty() {
        return Err(
            "the script produced no geometry — start with a room (r = room(12, 10, 4.5))".to_string(),
        );
    }

    // The report a pure import never got from `eval`: recompute the geometry
    // and entity checks and leave the assertion lists empty. A script's own
    // report is preferred because it also carries the reach/sight assertions.
    let report = match &outcome {
        Some(o) => o.report.clone(),
        None => verify(level),
    };

    let bytes: Vec<u8> = match prepared.format.as_str() {
        "map" => export_valve220_map(level, MAP_UNITS_PER_METER).into_bytes(),
        "glb" => export_glb(level),
        "tscn" => export_godot_tscn(level).into_bytes(),
        "usda" => export_usda(level, 1.0).into_bytes(),
        "svg" => export_svg_blueprint(level, &report).into_bytes(),
        _ => export_studio_png(level, prepared.cutaway, STUDIO_SIZE.0, STUDIO_SIZE.1),
    };

    let (ok, issues) = verdict(&report, outcome.as_ref().map(|o| o.errors.as_slice()).unwrap_or(&[]));

    let kind = ArtifactKind::for_ext(&prepared.format);
    let file = store::import_as(
        user_id,
        &prepared.output_name,
        &bytes,
        kind,
        "caulker",
        None,
    )?;

    let note = if ok {
        format!(
            "Level tersimpan di Library — sisipkan dengan kawai-file://{}.",
            file.id
        )
    } else {
        format!(
            "File tetap tersimpan di Library, tapi level belum lolos verifikasi ({} masalah) — \
             perbaiki `issues` pada script di bawah, lalu panggil ulang.",
            issues.len()
        )
    };

    Ok(LevelOutcome {
        file_id: file.id,
        file_name: file.original_name,
        format: prepared.format,
        bytes: bytes.len(),
        ok,
        brushes: report.health.brush_count,
        invalid_brushes: report.health.invalid_brushes.clone(),
        volume_m3: report.health.total_volume_m3,
        rooms: level.rooms.keys().cloned().collect(),
        leak: LeakSummary {
            leaked: report.leak.leaked,
            entity_in_solid: report.leak.entity_in_solid.clone(),
            leaked_entity: report.leak.leaked_entity.clone(),
            escape_path_points: report.leak.escape_path.len(),
            voxel_size: report.leak.voxel_size,
        },
        nav: NavSummary {
            islands: report.nav.islands,
            walkable_area_m2: report.nav.walkable_area_m2,
            min_headroom: report.nav.min_headroom,
            nodes: report.nav.nodes.len(),
            voxel_xy: report.nav.voxel_xy,
        },
        fgd_errors: report.fgd_errors.clone(),
        reach: report
            .reach_checks
            .iter()
            .map(|r| ReachSummary {
                from: r.from.clone(),
                to: r.to.clone(),
                reachable: r.reachable,
                path_len_m: r.path_len_m,
                reason: r.reason.clone(),
            })
            .collect(),
        sight: report
            .sight_checks
            .iter()
            .map(|s| SightSummary {
                from: s.from.clone(),
                to: s.to.clone(),
                clear: s.clear,
                distance_m: s.distance_m,
                blocker: s.blocker.clone(),
            })
            .collect(),
        text: outcome.map(|o| o.summary).unwrap_or_default(),
        issues,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
        script: prepared.script,
        imported,
        note: Some(note),
    })
}

/// The geometry + entity checks on their own, for a level that arrived from a
/// stored `.map` rather than from an eval (which would have reported them).
fn verify(level: &Level) -> VerifyReport {
    VerifyReport {
        health: check_brush_health(level),
        leak: check_leaks(level),
        nav: build_navmesh(level),
        fgd_errors: level.fgd.validate_entities(&level.entities),
        reach_checks: Vec::new(),
        sight_checks: Vec::new(),
    }
}

/// Turn the report (plus the eval's own errors) into a verdict and a repair
/// list, worst first. A leak is the head of the list because it invalidates
/// every other measurement — an unsealed level's navmesh is meaningless.
fn verdict(report: &VerifyReport, eval_errors: &[String]) -> (bool, Vec<String>) {
    let mut issues: Vec<String> = eval_errors.to_vec();
    if report.leak.leaked {
        let leak = &report.leak;
        let who = leak
            .leaked_entity
            .as_deref()
            .or(leak.entity_in_solid.as_deref())
            .unwrap_or("the level");
        issues.push(format!(
            "the level LEAKS to the void at '{who}' ({} escape path point(s)) — seal the shell: \
             every room needs floor, ceiling and all four walls, and a doorway is a carve_door \
             on a sealed wall",
            leak.escape_path.len()
        ));
    }
    for name in &report.health.invalid_brushes {
        issues.push(format!(
            "brush '{name}' is invalid (degenerate or non-planar) — check its size and position"
        ));
    }
    for err in &report.fgd_errors {
        issues.push(format!("FGD: {err}"));
    }
    for reach in &report.reach_checks {
        if !reach.reachable {
            issues.push(format!(
                "{} is NOT reachable from {} ({}) — connect them with a door, arch, stairs or ramp",
                reach.to,
                reach.from,
                reach.reason.as_deref().unwrap_or("no path")
            ));
        }
    }
    if report.nav.islands > 1 {
        issues.push(format!(
            "the navmesh has {} disconnected island(s) — players on one island can never reach the \
             others; add a connection or remove the stray geometry",
            report.nav.islands
        ));
    }
    let ok = issues.is_empty();
    (ok, issues)
}

fn millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ARENA: &str = r#"
nav(capsule_r=0.38, capsule_h=1.8, max_step=0.32, eye_h=1.6, voxel=0.25)
atrium = room(12, 10, 4.5, wall=0.4, at=(0, 0), mat=concrete)
hall = attach(atrium, east, w=8, d=6, h=4.5, wall=0.4, door_w=2.4, door_h=3.0)
pillar = box(1.2, 4.0, 3.5, at=(0, 0, 0), mat=steel, tag=cover)
spawn("p1", at=(0, 0, 0.5), team=1, angle=0)
goal("flag", at=(14, 0, 0.5))
assert reachable("p1", "flag")
assert leaks == 0
"#;

    fn request(script: &str) -> LevelRequest {
        LevelRequest {
            script: Some(script.to_string()),
            ..Default::default()
        }
    }

    #[test]
    fn prepare_defaults_to_map_and_refuses_an_empty_request() {
        assert!(prepare(&LevelRequest::default()).is_err());
        let p = prepare(&request("r = room(10, 10, 4)")).unwrap();
        assert_eq!(p.format, "map");
        assert!(p.output_name.ends_with(".map"));
        assert!(p.cutaway);
        assert!(!p.strict);
    }

    #[test]
    fn prepare_takes_a_format_name_and_resolves_the_name() {
        let mut req = request("r = room(10, 10, 4)");
        req.format = Some(".PNG".into());
        req.name = Some("Arena.map".into());
        let p = prepare(&req).unwrap();
        assert_eq!(p.format, "png");
        assert_eq!(p.output_name, "Arena.png");
        assert!(prepare(&LevelRequest {
            format: Some("obj".into()),
            ..request("r = room(10, 10, 4)")
        })
        .is_err());
    }

    #[test]
    fn the_engine_seals_a_real_arena_and_reports_the_verdict() {
        let mut session = Session::new();
        let outcome = session.eval(ARENA, false);
        let (ok, issues) = verdict(&outcome.report, &outcome.errors);
        assert!(
            outcome.report.health.brush_count > 0,
            "brushes={}",
            outcome.report.health.brush_count
        );
        assert!(
            !outcome.report.leak.leaked,
            "a sealed two-room arena must not leak: {issues:?}"
        );
        assert!(ok, "issues={issues:?}");
        assert_eq!(outcome.report.reach_checks.len(), 1);
    }

    #[test]
    fn an_unsealed_level_is_reported_as_a_leak_not_as_a_file_error() {
        // A sealed room with a shaft carved through the ceiling: the void
        // flood-fill escapes.
        let mut session = Session::new();
        let outcome = session.eval(
            "r = room(10, 10, 3, wall=0.2) | carve_shaft(top, w=2, d=2, at=(0, 0))",
            false,
        );
        let (ok, issues) = verdict(&outcome.report, &outcome.errors);
        assert!(outcome.report.leak.leaked, "a ceiling shaft must leak");
        assert!(!ok);
        assert!(
            issues.iter().any(|i| i.contains("LEAK")),
            "issues={issues:?}"
        );
    }
}
