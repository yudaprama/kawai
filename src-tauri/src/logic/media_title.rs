//! Title lane — the engine behind the `media_title` agent tool and op
//! (feature "title").
//!
//! Words become a transparent PNG: the vendored `concat-text` engine shapes
//! each line (rustybuzz), breaks them by UAX #14, orders bidirectional runs,
//! and rasterises fills, outlines, plates and shadows onto a canvas the size
//! of the frame through tiny-skia. The pixels land in the office Library as
//! an `ArtifactKind::Image` the compositor — or any surface — fits at one
//! pixel to one.
//!
//! Contracts:
//!
//! * **No model, no network, no spend.** The faces are the bundled display
//!   set (Hanken Grotesk, Inter, the title presets, SIL OFL / Apache-2.0 —
//!   licences beside the files in `crates/vendor/concat-text/fonts/`) plus
//!   whatever the machine has; shaping is pure Rust. A title is local CPU
//!   work, so the tool carries no confirmation gate.
//! * **Sizes are fractions of frame height** (the document convention), so a
//!   title looks the same at 720p and 4K. The canvas is the frame the caller
//!   names (default 1280×720); ink past its edges grows the canvas evenly
//!   instead of being cut, and [`TitleOutcome`] reports `overscan` so a
//!   consumer can draw it back at one pixel to one.
//! * **The runtime predicate is [`supported`], not the Cargo feature**: the
//!   feature decides whether the crate links; the predicate answers for the
//!   process, which the web build never offers (the lean web shape compiles
//!   no Generator media lanes).

use std::time::Instant;

use serde::{Deserialize, Serialize};

use kawai_office::store::{self, ArtifactKind};

/// Returned instead of rendering when the process cannot run the lane.
pub const UNSUPPORTED_MESSAGE: &str = "title rendering is not available in this build";

/// The frame a title paints onto when the caller names none.
const DEFAULT_WIDTH: u32 = 1280;
const DEFAULT_HEIGHT: u32 = 720;

/// Whether this process can render titles: the feature is linked AND the
/// process is not the web server.
pub fn supported() -> bool {
    cfg!(all(feature = "title", not(feature = "web")))
}

/// A title request (camelCase on the wire): the words plus every style field
/// optional — the house look is the contract for anything unset.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TitleOpRequest {
    /// The words, newlines included.
    pub content: String,
    /// Output file name (always stored as `.png`; default the first line).
    pub name: Option<String>,
    /// The frame the canvas paints, in pixels.
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// Everything about the look — flattened into this request, so the tool's
    /// JSON is one flat object.
    #[serde(flatten)]
    pub style: media_title::TitleRequest,
}

/// Everything the tool and the op need for the flat envelope.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TitleOutcome {
    pub file_id: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub width: u32,
    pub height: u32,
    /// How many times the canvas is the frame, along the axis it grew the
    /// most — `1.0` when every pixel stayed inside the frame.
    pub overscan: f64,
    pub block_width: u32,
    pub block_height: u32,
    pub elapsed_ms: u64,
    pub note: Option<String>,
}

/// `name` with any extension replaced by `.png`, or the title's first line.
/// Either way the stem is file-name safe: separators and control characters
/// never reach the store.
fn output_name(name: Option<&str>, content: &str) -> String {
    let safe_stem = |text: &str| {
        let stem = match text.rsplit_once('.') {
            Some((stem, _)) if !stem.is_empty() => stem,
            _ => text,
        };
        let mut stem: String = stem.chars().take(40).collect();
        stem.retain(|c| !matches!(c, '/' | '\\' | ':' | '\0'..='\u{1f}') && !c.is_control());
        match stem.trim() {
            "" => "title".to_owned(),
            stem => stem.to_owned(),
        }
    };
    match name.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => format!("{}.png", safe_stem(name)),
        None => format!("{}.png", safe_stem(content.lines().next().unwrap_or("title"))),
    }
}

/// Shapes and paints the words onto a transparent frame, PNG-encoded, and
/// stores the picture in the office Library.
pub async fn title(user_id: &str, request: TitleOpRequest) -> Result<TitleOutcome, String> {
    let user_id = user_id.to_owned();
    if !supported() {
        return Err(UNSUPPORTED_MESSAGE.to_owned());
    }
    if request.content.trim().is_empty() {
        return Err("title content is empty — give the words to paint".to_owned());
    }
    let width = request.width.unwrap_or(DEFAULT_WIDTH).max(2);
    let height = request.height.unwrap_or(DEFAULT_HEIGHT).max(2);
    let name = output_name(request.name.as_deref(), &request.content);
    // `content` is the request's own required field; serde(flatten) leaves the
    // style's copy empty, so the words are copied in here.
    let mut style = request.style;
    style.content = request.content;

    tokio::task::spawn_blocking(move || -> Result<TitleOutcome, String> {
        let started = Instant::now();
        let rendered = media_title::render(&style, width, height)?;
        let size_bytes = rendered.png.len() as u64;
        let stored = store::import_as(
            &user_id,
            &name,
            &rendered.png,
            ArtifactKind::Image,
            "media_title",
            None,
        )
        .map_err(|e| format!("store title: {e}"))?;
        let note = format!(
            "Judul \u{201c}{}\u{201d} tersimpan di Library — kawai-file://{}",
            style.content.lines().next().unwrap_or("").trim(),
            stored.id
        );
        let elapsed_ms = started.elapsed().as_millis() as u64;
        Ok(TitleOutcome {
            file_id: stored.id,
            file_name: stored.original_name,
            size_bytes,
            width: rendered.geometry.width,
            height: rendered.geometry.height,
            overscan: rendered.geometry.overscan,
            block_width: rendered.block_width,
            block_height: rendered.block_height,
            elapsed_ms,
            note: Some(note),
        })
    })
    .await
    .map_err(|e| format!("title task: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_names_follow_the_words_or_the_ask() {
        assert_eq!(output_name(None, "Judul Besar\nbaris dua"), "Judul Besar.png");
        assert_eq!(output_name(Some("kartu.png"), "x"), "kartu.png");
        assert_eq!(output_name(Some("kartu"), "x"), "kartu.png");
        assert_eq!(output_name(Some("  "), "x"), "x.png");
        // Separators and control characters never reach the file name.
        assert_eq!(output_name(Some("a/b\\c:d"), "x"), "abcd.png");
        // Emoji is a valid file-name character and stays.
        assert_eq!(output_name(None, "\u{1f600} emoji"), "\u{1f600} emoji.png");
        // A first line of nothing falls back.
        assert_eq!(output_name(None, "\n\n"), "title.png");
    }

    #[test]
    fn the_request_flattens_its_style() {
        let json = serde_json::json!({
            "content": "Halo",
            "color": "#123456",
            "fontSize": 0.2,
            "name": "kartu.png"
        });
        let request: TitleOpRequest = serde_json::from_value(json).expect("parses");
        assert_eq!(request.content, "Halo");
        assert_eq!(request.name.as_deref(), Some("kartu.png"));
        assert_eq!(request.style.color.as_deref(), Some("#123456"));
        assert_eq!(request.style.font_size, Some(0.2));
    }

    #[test]
    fn empty_words_are_refused_with_guidance() {
        if !supported() {
            return;
        }
        let error = tokio::runtime::Runtime::new()
            .expect("runtime")
            .block_on(title("u", TitleOpRequest::default()))
            .expect_err("empty content");
        assert!(error.contains("empty"), "{error}");
    }
}
