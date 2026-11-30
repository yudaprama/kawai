//! In-app reports of problematic AI-generated output (Play's Generative AI
//! policy: apps that generate content must offer a way to report it). The
//! report is a LOCAL record in the user's own database — nothing about the
//! content leaves the device except a content-free telemetry event (reason
//! + size, never the text: a Loki event carrying user content would ship
//! private data to Grafana).

use kawai_db::{db_connection, DbError};

/// The fixed reason set the report dialog offers. Closed server-side: an
/// unknown reason is a caller bug, not data to store.
pub const REPORT_REASONS: [&str; 5] = ["offensive", "dangerous", "illegal", "inaccurate", "other"];

/// The note is the user's own words ABOUT content already on their device;
/// both free-text fields are bounded here (the schema has no CHECK — the
/// bound is a promise the callers keep, enforced at this one door).
const NOTE_MAX_CHARS: usize = 500;
const EXCERPT_MAX_CHARS: usize = 400;

fn bound_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// Record a report of AI-generated output. `session_id` is the
/// observability conversation key (may be none — past runs can lose it);
/// `excerpt` is a slice of what the user saw.
pub async fn report_ai_output(
    user_id: &str,
    session_id: Option<i64>,
    reason: &str,
    note: &str,
    excerpt: &str,
) -> Result<(), String> {
    let reason = reason.trim().to_lowercase();
    if !REPORT_REASONS.contains(&reason.as_str()) {
        return Err(format!(
            "reason must be one of: {}",
            REPORT_REASONS.join(", ")
        ));
    }
    let note = bound_chars(note, NOTE_MAX_CHARS);
    let excerpt = bound_chars(excerpt, EXCERPT_MAX_CHARS);
    kawai_db::insert_ai_output_report(user_id, session_id, &reason, &note, &excerpt)
        .await
        .map_err(|e: DbError| e.to_string())?;
    // WARN (not INFO): an abuse report is an operational event ops must see
    // — this is the only channel that reaches Grafana from a phone. Bounded
    // fields only; the note/excerpt text never enters the event.
    tracing::warn!(
        component = "ai_report",
        reason = %reason,
        session_id = session_id.unwrap_or(0),
        note_chars = note.chars().count(),
        excerpt_chars = excerpt.chars().count(),
        "ai output reported"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_reasons_are_rejected_before_any_storage() {
        // A fixed reason set keeps the column closed; the rejection must
        // happen before the DB is even opened.
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let err = report_ai_output("user", Some(1), "annoying", "", "")
                .await
                .expect_err("an unknown reason must fail");
            assert!(err.contains("reason must be one of"), "{err}");
        });
    }

    #[test]
    fn the_reason_set_covers_the_policy_basics() {
        // The dialog offers exactly these — adding one means updating the
        // frontend's reason list in lockstep.
        assert_eq!(REPORT_REASONS, ["offensive", "dangerous", "illegal", "inaccurate", "other"]);
    }

    /// char-bounded, not byte-bounded: a 400-char cut must never split a
    /// multibyte character mid-way (the excerpt is user content — a panicking
    /// or mojibake cut would be worse than a longer one).
    #[test]
    fn bounds_are_char_safe() {
        let multibyte = "öhöhöh".repeat(200); // 1200 chars, 2 bytes each
        let cut = bound_chars(&multibyte, EXCERPT_MAX_CHARS);
        assert_eq!(cut.chars().count(), EXCERPT_MAX_CHARS);
        let note = bound_chars(&"x".repeat(600), NOTE_MAX_CHARS);
        assert_eq!(note.chars().count(), NOTE_MAX_CHARS);
    }
}
