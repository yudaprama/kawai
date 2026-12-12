//! 2D vector CAD lane — the engine behind the `media_vector_draw` agent tool.
//!
//! A model writes a Clipen-Pipe script; this evaluates it into a document,
//! exports the requested format and lands the bytes in the office Library. It
//! all runs in-process on one blocking task: the engine is pure Rust with no C
//! dependency and no model file, so there is nothing to provision and no cloud
//! call to meter.
//!
//! Three contracts worth stating:
//!
//! * **A `fileId` becomes the base document.** A stored `.svg`/`.ai`/`.png` is
//!   parsed here (a PNG goes through the tracer) and handed to the evaluator as
//!   the document the script edits, so "recolour my logo" is one call and the
//!   script never names a path. The engine's own `load("file.ai")` statement is
//!   NOT reachable from this lane — an agent-authored script must not read the
//!   filesystem.
//! * **`.forma` output is a bridge, not a picture.** The engine's Forma export
//!   turns closed contours into an `extrude2d(...)` profile script, which is
//!   what the solid-modeling lane (`media_3d_model`) consumes. A document with
//!   no closed shape therefore exports nothing, and that is a reported defect
//!   (`ok:false` + `issues`), not a silent empty file.
//! * **Raster size follows the artboard.** `png` derives the missing dimension
//!   from the artboard aspect at a 2048-px long edge, so a 240x160 mm artboard
//!   does not come back squashed; explicit `width`/`height` win.
//!
//! The runtime predicate lives here, not in the tool: [`supported`] is a
//! RUNTIME answer, because a Cargo feature cannot express "not the web build" —
//! `linux-check` compiles `release-desktop,web` and `cargo check --features web`
//! carries the `desktop` default too.

use std::time::Instant;

use clipen_dsl::{eval_script, EvalOptions};
use clipen_export::{
    export_ai, export_dxf, export_forma_script, export_pdf, export_svg, import_ai, import_svg,
    trace_png, AiOptions, DxfOptions, FormaOptions, PdfOptions, SvgOptions, TraceOptions,
};
use clipen_render::{encode_png, render_document};
use clipen_scene::Document;
use kawai_office::store::{self, ArtifactKind};
use serde::{Deserialize, Serialize};

/// Returned instead of drawing when the process carries the web server.
pub const UNSUPPORTED_MESSAGE: &str = "vector drafting is not available in this build";

/// A script bigger than this is a runaway generation, not a drawing.
pub const MAX_SCRIPT_BYTES: usize = 64 * 1024;

/// Export formats this lane offers. `audit_png` (the engine's 4-panel quality
/// sheet) is deliberately absent: the `png` export already shows the drawing
/// and a second, squashed panel render costs a model a whole token budget to
/// read.
pub const FORMATS: &[&str] = &["svg", "ai", "pdf", "dxf", "png", "forma"];

/// Long edge of a derived `png` raster.
pub const DEFAULT_RASTER_EDGE: u32 = 2048;

/// Extensions the engine can read back as a base document. `.ai` goes through
/// the native Illustrator importer, `.png` through the tracer, `.svg` through
/// the SVG importer.
const IMPORT_EXTS: &[&str] = &["svg", "ai", "png"];

/// The lane's runtime gate: compiled in, and no web server in this process.
pub fn supported() -> bool {
    !cfg!(feature = "web")
}

/// Drawing request (camelCase on the wire).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DrawRequest {
    /// A complete Clipen-Pipe script. Optional when `file_id` is set.
    pub script: Option<String>,
    /// Id of a stored `.svg`/`.ai`/`.png` to use as the base document.
    pub file_id: Option<String>,
    /// `svg` (default), `ai`, `pdf`, `dxf`, `png` or `forma`.
    pub format: Option<String>,
    /// Output file name; defaults to `clipen-<millis>.<format>`.
    pub name: Option<String>,
    /// Raster width for `png`. Omitted = derived from the artboard aspect.
    pub width: Option<u32>,
    /// Raster height for `png`. Omitted = derived from the artboard aspect.
    pub height: Option<u32>,
    /// Turn the engine's lint findings into a hard error instead of exporting
    /// anyway. Off by default: a drawing that is merely untidy still ships.
    pub strict: Option<bool>,
    /// Extrusion thickness for the `forma` bridge, in millimetres.
    pub depth_mm: Option<f64>,
}

/// The document's canvas facts.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtboardSummary {
    pub width: f64,
    pub height: f64,
    pub units: String,
}

/// Everything the tool needs to build its flat envelope.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DrawOutcome {
    pub file_id: String,
    pub file_name: String,
    pub format: String,
    pub bytes: usize,
    /// True when the drawing exported. A `forma` bridge with no closed contour
    /// is the one case that lands a file and still reports `false`.
    pub ok: bool,
    pub shapes: usize,
    pub artboard: ArtboardSummary,
    /// Raster size actually produced, for `png` only.
    pub raster: Option<[u32; 2]>,
    /// The engine's own `query`/`measure` output lines, when the script asked
    /// for any.
    pub text: String,
    /// Hard defects. Empty when `ok`.
    pub issues: Vec<String>,
    pub elapsed_ms: f64,
    /// The script that actually ran, so a caller edits THIS instead of
    /// regenerating from nothing.
    pub script: String,
    /// Original name of the base document, when `fileId` was used.
    pub imported: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug)]
struct Prepared {
    script: String,
    file_id: Option<String>,
    format: String,
    output_name: String,
    raster: Option<(u32, u32)>,
    strict: bool,
    depth_mm: f64,
}

/// Draw a vector document and land the export in the office Library.
pub async fn draw(user_id: &str, request: DrawRequest) -> Result<DrawOutcome, String> {
    if !supported() {
        return Err(UNSUPPORTED_MESSAGE.to_string());
    }
    let prepared = prepare(&request)?;
    let owner = user_id.to_string();
    // Parse, evaluate, rasterize, export and store are all blocking; one
    // blocking task keeps a tokio worker free for the whole call.
    tokio::task::spawn_blocking(move || run(&owner, prepared))
        .await
        .map_err(|e| format!("vector drafting failed: {e}"))?
}

fn prepare(request: &DrawRequest) -> Result<Prepared, String> {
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
    // The language's `load("path")` statement reads the process filesystem; an
    // agent-authored script must not. The base document arrives as `fileId`
    // instead — `fileId` alone is even a format conversion.
    if script.contains("load(") {
        return Err(
            "`load(\"...\")` is DISABLED in this lane (an agent script must not read the \
             filesystem) — pass the base document as `fileId` instead"
                .to_string(),
        );
    }

    let format = request
        .format
        .as_deref()
        .map(|f| f.trim().trim_start_matches('.').to_lowercase())
        .unwrap_or_else(|| "svg".to_string());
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
        None => format!("clipen-{}.{format}", millis()),
    };

    // An explicit pair wins outright; otherwise the given edge (or the default)
    // is the long edge and the other dimension follows the artboard, resolved
    // in `run` once the document exists.
    let raster = match (request.width, request.height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => Some((w, h)),
        (Some(w), _) if w > 0 => Some((w, 0)),
        (_, Some(h)) if h > 0 => Some((0, h)),
        _ => None,
    };

    Ok(Prepared {
        script,
        file_id,
        format,
        output_name,
        raster,
        strict: request.strict.unwrap_or(false),
        depth_mm: request.depth_mm.unwrap_or(1.0).clamp(0.01, 10_000.0),
    })
}

fn run(user_id: &str, prepared: Prepared) -> Result<DrawOutcome, String> {
    let started = Instant::now();

    let mut base = Document::default();
    let imported = match &prepared.file_id {
        Some(file_id) => {
            let (file, bytes) = store::read_file(user_id, file_id)?;
            let ext = file.ext.to_lowercase();
            if !IMPORT_EXTS.contains(&ext.as_str()) {
                return Err(format!(
                    "cannot open '{}' (.{ext}) — the drafting engine reads {}",
                    file.original_name,
                    IMPORT_EXTS
                        .iter()
                        .map(|e| format!(".{e}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            base = match ext.as_str() {
                "svg" => {
                    let text = String::from_utf8(bytes)
                        .map_err(|e| format!("read '{}': {e}", file.original_name))?;
                    import_svg(&text).map_err(|e| format!("{e}"))
                }
                "ai" => import_ai(&bytes).map_err(|e| format!("{e}")),
                _ => trace_png(&bytes, TraceOptions::default()).map_err(|e| format!("{e}")),
            }
            .map_err(|e| format!("import '{}': {e}", file.original_name))?;
            Some(file.original_name)
        }
        None => None,
    };

    let mut doc = base;
    if !prepared.script.is_empty() {
        doc = eval_script(
            &prepared.script,
            &doc,
            EvalOptions {
                strict: prepared.strict,
            },
        )
        .map_err(|e| e.to_string())?;
    }
    if doc.shapes.is_empty() {
        return Err("the document has no shapes — define at least one (rect, circle, path…)".to_string());
    }

    let mut issues: Vec<String> = Vec::new();
    let mut raster: Option<[u32; 2]> = None;
    let bytes: Vec<u8> = match prepared.format.as_str() {
        "svg" => export_svg(&doc, SvgOptions::default()).into_bytes(),
        "ai" => export_ai(&doc, AiOptions::default()),
        "pdf" => export_pdf(&doc, PdfOptions::default()),
        "dxf" => export_dxf(&doc, DxfOptions::default()).into_bytes(),
        "forma" => {
            let text = export_forma_script(
                &doc,
                FormaOptions {
                    depth_m: prepared.depth_mm / 1000.0,
                    flatten_tol: FormaOptions::default().flatten_tol,
                },
            );
            if !text.contains("extrude2d(") {
                issues.push(
                    "no closed contour to extrude — the Forma bridge only exports closed shapes; \
                     close the path (`close()`, or end it where it started) and export again"
                        .to_string(),
                );
            }
            text.into_bytes()
        }
        _ => {
            let (w, h) = raster_size(&doc, prepared.raster);
            let img = render_document(&doc, w, h);
            raster = Some([img.width, img.height]);
            encode_png(img.width, img.height, &img.pixels)
        }
    };

    let artboard = &doc.artboard;
    let kind = ArtifactKind::for_ext(&prepared.format);
    let file = store::import_as(
        user_id,
        &prepared.output_name,
        &bytes,
        kind,
        "clipen",
        None,
    )?;

    let ok = issues.is_empty();
    let note = if !ok {
        format!(
            "File tetap tersimpan di Library, tapi ada {} masalah — baca `issues`, perbaiki \
             `script` di bawah, lalu panggil ulang.",
            issues.len()
        )
    } else if prepared.format == "forma" {
        format!(
            "Profil ekstrusi ({} mm) tersimpan di Library — kirim script ini sebagai `script` ke \
             media_3d_model untuk menjadikannya solid (kawai-file://{}).",
            prepared.depth_mm, file.id
        )
    } else {
        format!(
            "Gambar tersimpan di Library — sisipkan ke dokumen dengan kawai-file://{}.",
            file.id
        )
    };

    Ok(DrawOutcome {
        file_id: file.id,
        file_name: file.original_name,
        format: prepared.format,
        bytes: bytes.len(),
        ok,
        shapes: doc.shapes.len(),
        artboard: ArtboardSummary {
            width: artboard.width,
            height: artboard.height,
            units: artboard.units.suffix().to_string(),
        },
        raster,
        text: doc.query_outputs.join("\n"),
        issues,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
        script: prepared.script,
        imported,
        note: Some(note),
    })
}

/// The raster size for a `png` export. An explicit pair is used as-is; a single
/// given dimension is honoured verbatim with the other derived from the artboard
/// aspect; with neither, [`DEFAULT_RASTER_EDGE`] is the long edge. So a `240x160`
/// artboard asked for `height: 1024` comes back `1536x1024`, never squashed.
fn raster_size(doc: &Document, requested: Option<(u32, u32)>) -> (u32, u32) {
    let ab = &doc.artboard;
    let aspect = if ab.height > 0.0 && ab.width > 0.0 {
        ab.width / ab.height
    } else {
        1.0
    };
    match requested {
        // An explicit pair is respected verbatim.
        Some((w, h)) if w > 0 && h > 0 => (w, h),
        // Width given, height follows the aspect.
        Some((w, _)) if w > 0 => {
            let h = (f64::from(w) / aspect).round() as u32;
            (w, h.max(1))
        }
        // Height given, width follows the aspect.
        Some((_, h)) if h > 0 => {
            let w = (f64::from(h) * aspect).round() as u32;
            (w.max(1), h)
        }
        // Nothing given: the default long edge, the short one from the aspect.
        _ => {
            let edge = DEFAULT_RASTER_EDGE;
            if aspect >= 1.0 {
                let h = (f64::from(edge) / aspect).round() as u32;
                (edge, h.max(1))
            } else {
                let w = (f64::from(edge) * aspect).round() as u32;
                (w.max(1), edge)
            }
        }
    }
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

    const PLATE: &str = r##"
artboard(w=240, h=160, units="mm");
swatch("accent", "#38bdf8");
plate = rect(140, 90, at=(50, 35))
      | fillet(all, 14, shape="inverted")
      | stroke("$accent", width=1.4);
"##;

    fn request(script: &str) -> DrawRequest {
        DrawRequest {
            script: Some(script.to_string()),
            ..Default::default()
        }
    }

    #[test]
    fn prepare_defaults_to_svg_and_refuses_an_empty_request() {
        assert!(prepare(&DrawRequest::default()).is_err());
        let p = prepare(&request("r = rect(10, 10)")).unwrap();
        assert_eq!(p.format, "svg");
        assert!(p.output_name.ends_with(".svg"));
        assert!(!p.strict);
    }

    #[test]
    fn the_scripts_load_statement_is_refused_outright() {
        let err = prepare(&request("x = load(\"/etc/passwd\")"))
            .expect_err("a filesystem load must be refused");
        assert!(err.contains("DISABLED"), "{err}");
        let err = prepare(&request("x = load(\"logo.ai\") | scale(2.0)"))
            .expect_err("a relative-path load is equally refused");
        assert!(err.contains("DISABLED"), "{err}");
    }

    #[test]
    fn prepare_takes_a_format_name_and_resolves_the_name() {
        let mut req = request("r = rect(10, 10)");
        req.format = Some(".AI".into());
        req.name = Some("Logo.svg".into());
        let p = prepare(&req).unwrap();
        assert_eq!(p.format, "ai");
        assert_eq!(p.output_name, "Logo.ai");
        assert!(prepare(&DrawRequest {
            format: Some("audit_png".into()),
            ..request("r = rect(10, 10)")
        })
        .is_err());
    }

    #[test]
    fn the_engine_evaluates_a_real_script() {
        let doc = eval_script(PLATE, &Document::default(), EvalOptions::default())
            .expect("engine evaluates the example");
        assert_eq!(doc.artboard.units.suffix(), "mm");
        assert!(doc.shapes.len() >= 1, "shapes={}", doc.shapes.len());
    }

    #[test]
    fn raster_size_follows_the_artboard_aspect() {
        let mut doc = Document::default();
        doc.artboard.width = 240.0;
        doc.artboard.height = 160.0;
        // Landscape artboard: the long edge is the width.
        assert_eq!(raster_size(&doc, None), (2048, 1365));
        // An explicit pair is respected verbatim.
        assert_eq!(raster_size(&doc, Some((100, 50))), (100, 50));
        // A single given dimension is honoured; the other follows the aspect.
        assert_eq!(raster_size(&doc, Some((0, 1024))), (1536, 1024));
        assert_eq!(raster_size(&doc, Some((1536, 0))), (1536, 1024));
    }
}
