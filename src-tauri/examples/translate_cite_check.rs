// Headless check for the deliverable translate path's citation handling.
//
// A deliverable carries inline citations as nested-bracket links —
// `[[1]](https://… "title")`. A translator is a model, and asking it to keep
// that shape is asking it to preserve nested brackets plus a link title in
// another language. `logic::translate_deliverable` therefore LIFTS the links
// into `⟦ref:N⟧` markers before the call and puts the originals back after
// (`citations::protect_citation_links` / `restore_citation_links`). This smoke
// proves the round-trip on the REAL provider pool, and that a translation
// cached before link protection (no citations left) is re-translated instead
// of served.
//
// Usage:
//   cd src-tauri && cargo run --example translate_cite_check
//
// The user's own stored session arms the worker gateway when present (the same
// restore the desktop app runs at launch); CI has none and rides the direct
// pool. Optional explicit credentials:
//   KAWAI_SMOKE_EMAIL=… KAWAI_SMOKE_PASSWORD=… cargo run --example translate_cite_check

use std::time::Instant;

use kawai_lib::logic::local_auth;

/// Smoke-local identity: its own per-user data dir, so the check never touches
/// the signed-in user's translations.
const USER: &str = "smoke-translate";
const LANGUAGE: &str = "Bahasa Indonesia";

/// Two pages, one cited twice — the numbering contract (one number per page,
/// first appearance wins) must survive translation.
const SOURCE: &str = "\
# Gold market brief

Gold rose 2% last week [[1]](https://example.com/gold \"Gold hits record\") on safe-haven demand.
Silver lagged [[2]](https://news.test/silver \"Silver stalls\") despite a weaker dollar.

## Takeaways

- Real yields eased.
- ETF inflows resumed [[1]](https://example.com/gold \"Gold hits record\").
";

const GOLD_URL: &str = "https://example.com/gold";
const SILVER_URL: &str = "https://news.test/silver";
const STALE_BODY: &str = "Terjemahan lama tanpa sitasi.";

#[tokio::main]
async fn main() {
    run().await;
    // Flush OTel OUTSIDE the runtime (the blocking exporter must not run in a
    // tokio context).
    kawai_telemetry::shutdown();
}

async fn run() {
    kawai_lib::auth::load_dotenv();
    kawai_telemetry::init();

    // The real app-data root is what a stored session lives under; CI has no
    // such dir, so the fallback isolates the run in temp.
    let root = kawai_paths::tauri_app_data_dir(kawai_paths::APP_IDENTIFIER)
        .filter(|dir| dir.join("last_session").exists())
        .unwrap_or_else(|| std::env::temp_dir().join("kawai-translate-smoke"));
    kawai_paths::set_data_root(root);
    println!("[translate_cite_check] data root: {}", kawai_paths::data_root().display());

    if remote_llm::RemoteLlm::from_env().is_none() {
        println!("[translate_cite_check] remote tier DISABLED (no vault keys) — nothing to check");
        return;
    }

    match (
        std::env::var("KAWAI_SMOKE_EMAIL"),
        std::env::var("KAWAI_SMOKE_PASSWORD"),
    ) {
        (Ok(email), Ok(password)) => match local_auth::auth_sign_in(&email, &password).await {
            Ok(user) => {
                if let Some(token) = local_auth::stored_token(&user.email) {
                    remote_llm::set_gateway_bearer(Some(token));
                }
                println!("[translate_cite_check] gateway armed for the smoke account");
            }
            Err(e) => println!("[translate_cite_check] smoke sign-in failed — direct pool only: {e}"),
        },
        _ => match local_auth::restore_session() {
            Some(email) => println!("[translate_cite_check] gateway armed from the stored session ({email})"),
            None => println!("[translate_cite_check] no stored session — direct pool only"),
        },
    }

    // A translation cached BEFORE link protection carries no citation at all;
    // the op must treat that as stale, not as a result.
    let source_hash = sha256_hex(SOURCE.trim());
    if let Err(e) = kawai_db::put_deliverable_translation(USER, &source_hash, LANGUAGE, STALE_BODY, None).await {
        println!("[translate_cite_check] could not seed the stale row: {e}");
        std::process::exit(1);
    }

    let started = Instant::now();
    let translated = match kawai_lib::logic::translate_deliverable(USER, None, SOURCE, LANGUAGE).await {
        Ok(text) => text,
        Err(e) => {
            println!("[FAIL] translate_deliverable: {e}");
            std::process::exit(1);
        }
    };
    let live_ms = started.elapsed().as_millis();

    println!("\n----- translated -----\n{translated}\n----------------------\n");

    let mut failures = 0usize;
    let mut check = |ok: bool, label: &str| {
        println!("[{}] {label}", if ok { "ok" } else { "FAIL" });
        if !ok {
            failures += 1;
        }
    };

    check(translated != STALE_BODY, "stale cached translation was re-translated");
    check(translated.contains(GOLD_URL), "gold citation link survived");
    check(translated.contains(SILVER_URL), "silver citation link survived");
    check(
        translated.matches(&format!("[[1]]({GOLD_URL} \"Gold hits record\")")).count() == 2,
        "the twice-cited page keeps one number and both positions",
    );
    check(
        translated.contains(&format!("[[2]]({SILVER_URL} \"Silver stalls\")")),
        "second citation keeps its number and title",
    );
    check(!translated.contains("⟦ref"), "no placeholder leaked");
    check(!translated.contains("[[ref"), "no ASCII placeholder leaked");
    check(translated.contains("# "), "heading structure survived");
    check(translated.contains("## "), "subheading structure survived");
    check(translated.contains("- "), "list structure survived");

    // Second call is the read-through cache: same body, no model call.
    let started = Instant::now();
    let cached = kawai_lib::logic::translate_deliverable(USER, None, SOURCE, LANGUAGE)
        .await
        .unwrap_or_default();
    let cached_ms = started.elapsed().as_millis();
    check(cached == translated, "cached translation is served identically");
    println!(
        "[translate_cite_check] live call {live_ms} ms, cache hit {cached_ms} ms"
    );

    if failures > 0 {
        println!("[FAIL] {failures} check(s) failed");
        std::process::exit(1);
    }
    println!("[PASS] citations survive translation");
}

/// Same identity the op keys the cache by: sha256 hex of the trimmed source.
fn sha256_hex(source: &str) -> String {
    use sha2::Digest;
    hex::encode(sha2::Sha256::digest(source.as_bytes()))
}
