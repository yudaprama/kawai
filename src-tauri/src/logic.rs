use async_stream::stream;
use futures_core::Stream;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Errors surfaced by the pure logic layer's public ops. Transports render
/// via `Display`; the variants let callers distinguish user-fixable input
/// problems from environment/infrastructure failures.
#[derive(Debug, thiserror::Error)]
pub enum LogicError {
    /// Invalid caller input (empty language, oversized deliverable, missing args).
    #[error("invalid input: {0}")]
    InvalidInput(String),
    /// The on-device model file is not installed in any standard location.
    #[error("model not found: {0}")]
    ModelNotFound(String),
    /// On-device model download failed (network/HTTP/filesystem).
    #[error("model download failed: {0}")]
    ModelDownload(String),
    /// Office file import failed (unreadable path, decode, unsupported type).
    #[error("office import failed: {0}")]
    OfficeImport(String),
    /// Remote-LLM-backed op failed (translate, suggest).
    #[error("llm call failed: {0}")]
    Llm(String),
    /// Persistence/cache failure. `DbError`'s own Display already names the
    /// category ("db config:", "not found:", "io:", "sql:") — pass through.
    #[error("{0}")]
    Db(#[from] kawai_db::DbError),
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityInput {
    pub events: u64,
    pub interval_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ActivityEvent {
    Started { total: u64 },
    Progress { done: u64, total: u64 },
    Finished,
    Error { message: String },
}

/// Request-response example.
pub fn greet(name: &str) -> String {
    format!("Hello, {name}! You've been greeted from Rust!")
}

/// Authenticated identity. Real ops take `user_id` as the first param and use
/// it to scope data. The wrappers (`commands.rs`, `web.rs`) resolve identity at
/// the edge and pass `sub` in.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserInfo {
    pub user_id: String,
}

pub fn whoami(user_id: &str) -> UserInfo {
    UserInfo {
        user_id: user_id.to_string(),
    }
}

/// Streaming example. Returns a pure async stream of typed events.
pub fn generate_activity(input: ActivityInput) -> impl Stream<Item = ActivityEvent> {
    let total = input.events;
    let interval = input.interval_ms;
    stream! {
        yield ActivityEvent::Started { total };
        for done in 1..=total {
            tokio::time::sleep(Duration::from_millis(interval)).await;
            yield ActivityEvent::Progress { done, total };
        }
        yield ActivityEvent::Finished;
    }
}

/// Suggest short follow-up requests for a just-finished deliverable (one
/// cloud/local one-shot via the remote-llm pool). Never errors: any failure
/// (pool empty, parse miss) degrades to an empty list and the frontend keeps
/// its static chips. The excerpt is truncated here so even a caller passing
/// the full deliverable stays within the local engine's materials budget.
pub async fn suggest_followups(_user_id: &str, session_id: Option<i64>, excerpt: String) -> Vec<String> {
    const MAX_EXCERPT_CHARS: usize = 2000;
    const MAX_SUGGESTIONS: usize = 4;
    let excerpt: String = excerpt.chars().take(MAX_EXCERPT_CHARS).collect();
    if excerpt.trim().is_empty() {
        return Vec::new();
    }
    let system = "You suggest short follow-up requests for a freshly produced deliverable.";
    let task = format!(
        "The deliverable below was just produced. Suggest {} short follow-up requests \
         (<=4 words each, same language as the deliverable) the user is most likely to ask next. \
         Return a JSON array of strings. Deliverable:\n{excerpt}",
        MAX_SUGGESTIONS
    );
    let response = match remote_llm::reason::reason_in(
        system,
        &task,
        "followup-suggester",
        session_id.map(|id| format!("kawai-session-{id}")),
        Some(_user_id.to_string()),
    )
    .await
    {
        Ok(r) => r,
        Err(_) => return Vec::new(),
    };
    let json = remote_llm::reason::extract_json(&response);
    serde_json::from_str::<Vec<String>>(&json)
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .take(MAX_SUGGESTIONS)
        .collect()
}

/// Drop a markdown fence the model wrapped its WHOLE answer in
/// (` ```markdown … ``` `) — the viewer wants raw markdown, not one giant
/// code block. Skipped when the SOURCE itself starts with a fence, so a
/// legitimately fence-first deliverable is never stripped; also skipped when
/// the first line isn't a plain opener (inline code at document start is
/// content, not a wrapper).
fn strip_outer_fence<'a>(source: &str, response: &'a str) -> &'a str {
    let t = response.trim();
    if !t.starts_with("```") || source.trim_start().starts_with("```") {
        return t;
    }
    let Some(newline) = t.find('\n') else {
        return t; // single line — nothing to unwrap
    };
    let (first, rest) = t.split_at(newline);
    let rest = &rest[1..]; // drop the newline
    let plain_opener = first[3..]
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'));
    if !plain_opener {
        return t;
    }
    rest.strip_suffix("```").map(str::trim_end).unwrap_or(rest)
}

/// Translate a finished deliverable into another language (one cloud/local
/// one-shot via the remote-llm pool). Returns translated markdown with its
/// structure intact — headings, lists, tables, links and `kawai-file://`
/// chart tokens survive, so the viewer renders it and the export pipeline
/// accepts it exactly like the original. Errors instead of degrading: the
/// viewer shows the message next to the translate control.
///
/// Read-through cache keyed by (source hash, language): a repeat translate
/// of the same text serves the stored body with zero LLM calls, and the write
/// lands inside this op — there is no frontend write path to lose.
pub async fn translate_deliverable(
    user_id: &str,
    session_id: Option<i64>,
    markdown: &str,
    language: &str,
) -> Result<String, LogicError> {
    // Hard cap: one pass, no chunking. The deliverable writer's own output
    // budget (~8192 tokens) keeps real deliverables well under this.
    const MAX_SOURCE_CHARS: usize = 48_000;
    let language = language.trim();
    if language.is_empty() {
        return Err(LogicError::InvalidInput("target language required".into()));
    }
    let source = markdown.trim();
    if source.is_empty() {
        return Err(LogicError::InvalidInput("nothing to translate".into()));
    }
    if source.chars().count() > MAX_SOURCE_CHARS {
        return Err(LogicError::InvalidInput(format!(
            "deliverable too long to translate in one pass (limit {MAX_SOURCE_CHARS} characters)"
        )));
    }
    // Asking for the language the text is already written in is a no-op —
    // return the source with zero LLM calls and no cache write. The viewer
    // short-circuits this client-side; the guard also covers web callers.
    if detect_source_language(source).is_some_and(|detected| detected == language) {
        return Ok(source.to_string());
    }
    // Citation links are LIFTED before the model sees the text: `[[1]](url
    // "title")` is nested brackets plus a link title, and a translator told to
    // "change only the text" routinely mangles that shape. The model copies a
    // short `⟦ref:N⟧` marker instead; the original link goes back afterwards.
    let (protected, links) = crate::citations::protect_citation_links(source);
    let source_hash = translation_source_hash(source);
    if let Some(stored) =
        kawai_db::get_deliverable_translation(user_id, &source_hash, language).await?
    {
        // A translation cached before link protection lost every citation.
        // Total loss is stale, not a result — translate again; a partial loss
        // is a real (degraded) translation and is served as stored.
        if links.is_empty() || crate::citations::has_citation_link(&stored) {
            return Ok(stored);
        }
        tracing::warn!(
            component = "deliverable",
            links = links.len(),
            "cached translation lost its citations — translating again"
        );
    }
    let citation_rule = if links.is_empty() {
        String::new()
    } else {
        "- Markers like `⟦ref:1⟧` are opaque citation placeholders: copy each one exactly where it sits in the sentence — never translate, reorder, duplicate or drop it.\n".to_string()
    };
    let system = "You are a professional translator of finished report deliverables. You reply with the translated markdown and nothing else.";
    let task = format!(
        "Translate the markdown deliverable below into {language}.\n\
         - Keep the markdown structure exactly: headings, lists, tables, links, bold/italic, inline code and fences change only their TEXT, never their markup.\n\
         - In image tokens `![caption](kawai-file://ID)`, translate only the caption and copy the `(kawai-file://ID)` URL exactly.\n\
         {citation_rule}\
         - Keep numbers, dates, proper nouns and code identifiers unchanged.\n\
         - Reply with ONLY the translated markdown — no commentary, no code fence around the whole answer.\n\n\
         Deliverable:\n{protected}"
    );
    let response = remote_llm::reason::reason_in(
        system,
        &task,
        "deliverable-translator",
        session_id.map(|id| format!("kawai-session-{id}")),
        Some(user_id.to_string()),
    )
    .await
    .map_err(|e| LogicError::Llm(format!("translation failed: {e}")))?;
    let translated = strip_outer_fence(source, &response);
    if translated.trim().is_empty() {
        // The caller's input was valid — an empty result is an upstream
        // model failure, not invalid input.
        return Err(LogicError::Llm(
            "translator returned an empty result".into(),
        ));
    }
    let (translated, restored) = crate::citations::restore_citation_links(translated, &links);
    if restored < links.len() {
        // A citation the translator dropped is gone from this view only — the
        // stored deliverable still cites it, so the reader can reopen the
        // original. Log it; never fail the user's translation over it.
        tracing::warn!(
            component = "deliverable",
            restored,
            expected = links.len(),
            "translation dropped citation links"
        );
    }
    // Persist (read-through write): the translation itself already succeeded,
    // so a storage failure only costs future cache hits — warn, don't fail the
    // user's result away.
    if let Err(e) = kawai_db::put_deliverable_translation(
        user_id,
        &source_hash,
        language,
        &translated,
        session_id,
    )
    .await
    {
        tracing::warn!(component = "deliverable", error = %e, "translation not persisted");
    }
    Ok(translated)
}

/// Storage identity for a translation: sha256 hex of the canonical (trimmed)
/// source markdown. Content-keyed on purpose — planKey-less legacy records
/// and any session holding the same deliverable resolve to one row.
fn translation_source_hash(source: &str) -> String {
    use sha2::Digest;
    hex::encode(sha2::Sha256::digest(source.as_bytes()))
}

/// The deliverable's own language, named from the same fixed menu the
/// translate picker carries (`TRANSLATE_LANGUAGES` in the viewer), so a pick
/// of that language means "already written in it" rather than a translation
/// target. `None` = too little text, unreliable detection, or a language
/// outside the menu — the picker falls back to English (the pre-detection
/// default).
fn detect_source_language(markdown: &str) -> Option<String> {
    use whatlang::Lang;
    let sample: String = strip_link_targets(markdown).chars().take(4000).collect();
    if sample.trim().chars().count() < 40 {
        return None;
    }
    let info = whatlang::detect(&sample)?;
    if !info.is_reliable() {
        return None;
    }
    let name = match info.lang() {
        Lang::Eng => "English",
        Lang::Ind => "Bahasa Indonesia",
        Lang::Jpn => "Japanese",
        Lang::Kor => "Korean",
        Lang::Cmn => "Simplified Chinese",
        Lang::Spa => "Spanish",
        Lang::Fra => "French",
        Lang::Deu => "German",
        Lang::Por => "Portuguese",
        Lang::Rus => "Russian",
        Lang::Ara => "Arabic",
        Lang::Hin => "Hindi",
        _ => return None,
    };
    Some(name.to_string())
}

/// Drop URL bodies (`kawai-file://…`, `https://…`, `http://…` up to the next
/// whitespace or closing bracket) — chart tokens and links are detection
/// noise, not language evidence.
fn strip_link_targets(markdown: &str) -> String {
    const MARKERS: [&str; 3] = ["kawai-file://", "https://", "http://"];
    let mut out = String::with_capacity(markdown.len());
    let mut rest = markdown;
    while let Some((at, marker)) = MARKERS
        .iter()
        .filter_map(|m| rest.find(m).map(|at| (at, *m)))
        .min_by_key(|(at, _)| *at)
    {
        out.push_str(&rest[..at]);
        let after = &rest[at + marker.len()..];
        let end = after
            .find([')', ']', ' ', '\n', '\t', '"', '\''])
            .unwrap_or(after.len());
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

/// Saved translations (language chips) for this exact deliverable text.
/// Read-only metadata — restoring a chip rides `translate_deliverable`'s
/// cache hit, so no stored body ships and no LLM call happens. The response
/// also names the source text's own detected language so the translate
/// picker can default to the content's language instead of hardcoded
/// English.
pub async fn deliverable_translations(
    user_id: &str,
    markdown: &str,
) -> Result<kawai_db::DeliverableTranslations, LogicError> {
    let source = markdown.trim();
    if source.is_empty() {
        return Ok(kawai_db::DeliverableTranslations {
            translations: Vec::new(),
            source_language: None,
        });
    }
    let rows = kawai_db::list_deliverable_translations(user_id, &translation_source_hash(source))
        .await?;
    Ok(kawai_db::DeliverableTranslations {
        translations: rows,
        source_language: detect_source_language(source),
    })
}

/// Generator panel history (all Civitai lanes), newest first — the results
/// strip's source of truth (replaced the frontend localStorage log).
pub async fn generation_history(
    user_id: &str,
    lane: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
) -> Result<Vec<kawai_db::generation_jobs::GenerationJob>, kawai_db::DbError> {
    kawai_db::generation_jobs::list_generation_jobs(
        user_id,
        lane.as_deref(),
        limit.unwrap_or(50),
        offset.unwrap_or(0),
    )
    .await
}

/// Remove one history row (failed/abandoned running job, or the panel's
/// "remove from history"). The office-store files are NOT touched.
pub async fn generation_job_delete(
    user_id: &str,
    job_id: &str,
) -> Result<bool, kawai_db::DbError> {
    kawai_db::generation_jobs::generation_job_delete(user_id, job_id).await
}

/// Resolve the on-device model path from standard development and bundled locations.
///   3. `~/.kawai/models/gemma-4-E4B-it.litertlm` (user home)
pub fn resolve_model_path() -> Result<String, LogicError> {
    let filename = kawai_paths::LLM_MODEL_FILENAME;
    kawai_paths::find_model(filename)
        .map(|path| path.to_string_lossy().into_owned())
        .ok_or_else(|| {
            LogicError::ModelNotFound(format!(
                "install {filename} in the app resources or ~/.kawai/models/"
            ))
        })
}

/// Download the on-device model from HuggingFace Hub if not locally present.
/// Uses reqwest with resume support. Downloads to `~/.kawai/models/<filename>`
/// so subsequent `resolve_model_path()` calls find it. Prints progress to
/// stderr (visible in the Tauri dev console and `app.log`).
///
/// Repo: `litert-community/gemma-4-E4B-it-litert-lm` (Apache-2.0, public,
/// not gated — no token needed).
#[cfg(feature = "litert")]
pub async fn ensure_model() -> Result<String, LogicError> {
    let filename = "gemma-4-E4B-it.litertlm";
    let repo_id = "litert-community/gemma-4-E4B-it-litert-lm";
    let model_url = format!("https://huggingface.co/{repo_id}/resolve/main/{filename}");

    // Fast path: already on disk.
    if let Ok(path) = resolve_model_path() {
        tracing::info!("[ensure_model] found locally: {path}");
        return Ok(path);
    }

    // Reset download progress for a fresh attempt.
    local_llm::reset_download_state();

    // Determine target: ~/.kawai/models/<filename>
    let model_dir = kawai_paths::user_models_dir().ok_or_else(|| {
        LogicError::ModelDownload("HOME not set — cannot download model".into())
    })?;
    let target_path = model_dir.join(filename);
    let tmp_path = model_dir.join(format!("{filename}.part"));

    std::fs::create_dir_all(&model_dir).map_err(|e| {
        LogicError::ModelDownload(format!("create model dir {}: {e}", model_dir.display()))
    })?;

    // Check for a partial download (supports resume).
    let existing_size = std::fs::metadata(&tmp_path)
        .ok()
        .map(|m| m.len())
        .unwrap_or(0);

    let client = kawai_http_client::builder()
        .build()
        .map_err(|e| LogicError::ModelDownload(format!("reqwest client: {e}")))?;

    let response = if existing_size > 0 {
        tracing::info!(
            "[ensure_model] resuming partial download ({:.1} MB already done)",
            existing_size as f64 / 1e6
        );
        client
            .get(&model_url)
            .header("Range", format!("bytes={}-", existing_size))
            .send()
            .await
            .map_err(|e| LogicError::ModelDownload(format!("http request (resume): {e}")))?
    } else {
        client
            .get(&model_url)
            .send()
            .await
            .map_err(|e| LogicError::ModelDownload(format!("http request: {e}")))?
    };

    if response.status() == 206 || response.status().is_success() {
        if let Err(e) = download_stream(response, &tmp_path, existing_size, filename).await {
            local_llm::mark_download_failed();
            return Err(LogicError::ModelDownload(e));
        }
    } else {
        local_llm::mark_download_failed();
        return Err(LogicError::ModelDownload(format!(
            "HTTP {} for {model_url}",
            response.status()
        )));
    }

    // Atomically move the completed file into place.
    std::fs::rename(&tmp_path, &target_path)
        .map_err(|e| LogicError::ModelDownload(format!("rename to target: {e}")))?;

    local_llm::mark_download_complete();

    tracing::info!(
        "[ensure_model] download complete: {}",
        target_path.display()
    );

    Ok(target_path.to_string_lossy().into_owned())
}

/// Helper: stream a download response to a temp file with progress logging.
#[cfg(feature = "litert")]
async fn download_stream(
    response: reqwest::Response,
    tmp_path: &std::path::Path,
    existing_size: u64,
    filename: &str,
) -> Result<(), String> {
    use futures_util::StreamExt;
    use std::io::Write;

    let total_size = existing_size + response.content_length().unwrap_or(0);

    // Publish initial total so the frontend can display "0 / 3.7 GB".
    local_llm::update_download_progress(existing_size, total_size);

    tracing::info!(
        "[ensure_model] downloading {filename} ({:.1} GB) ...",
        total_size as f64 / 1e9
    );

    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(existing_size > 0)
        .write(true)
        .open(tmp_path)
        .map_err(|e| format!("open tmp file: {e}"))?;

    let mut stream = response.bytes_stream();
    let mut downloaded = existing_size;

    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("download chunk: {e}"))?;
        file.write_all(&chunk)
            .map_err(|e| format!("write chunk: {e}"))?;
        downloaded += chunk.len() as u64;

        // Publish progress for the status endpoint (every chunk).
        local_llm::update_download_progress(downloaded, total_size);

        // Log progress every ~100 MB.
        let prev_mb = (downloaded - chunk.len() as u64) / 100_000_000;
        let cur_mb = downloaded / 100_000_000;
        if cur_mb > prev_mb && total_size > 0 {
            let pct = downloaded as f64 / total_size as f64 * 100.0;
            tracing::info!(
                "[ensure_model] {:.1}/{:.1} GB ({:.0}%)",
                downloaded as f64 / 1e9,
                total_size as f64 / 1e9,
                pct
            );
        }
    }

    tracing::info!("[ensure_model] finalizing ...");
    Ok(())
}

// Database (local SQLite), chat-session persistence lives in `db`; the
// on-device LLM in `local_llm`; office tooling in `office`; the prompt-based
// tool-calling agent loop in `agent`; the cloud subagent client (hybrid LLM
// tier) is the `remote-llm` crate. Re-exported so `logic::X` paths used by
// the wrappers stay stable across the split.
pub mod db;
pub mod db_migrations;
pub mod connector;
#[cfg(feature = "litert")]
pub use local_llm;
/// Convenience re-export so wrappers can call `logic::local_model_status()`.
#[cfg(feature = "litert")]
pub use local_llm::local_model_status;
// Session-scoped evidence cache for the agent loop (cross-turn reuse of
// unchanged-file reads). In-process only — no SQLite, no schema.
pub mod evidence_cache;
pub mod knowledge;
pub mod office;

/// Import an office file from either a desktop path or base64 payload.
/// Uploads also trigger best-effort tabular prewarming; this shared helper
/// keeps the Tauri and Axum transport wrappers behaviorally identical.
pub fn import_office_file(
    user_id: &str,
    source_path: Option<&str>,
    name: Option<&str>,
    data_base64: Option<&str>,
) -> Result<office::OfficeFile, LogicError> {
    let imported = match (source_path, (name, data_base64)) {
        (Some(src), _) => office::import_path(user_id, src),
        (None, (Some(name), Some(data))) => office::import_base64(user_id, name, data),
        _ => Err("provide sourcePath, or name + dataBase64".into()),
    }
    .map_err(LogicError::OfficeImport)?;
    analytics::prewarm_tabular(user_id, &imported);
    Ok(imported)
}

pub mod rag;
// Web read/search tiering — implementation lives in the `webread` toolset
// crate; re-exported so `logic::scrape::*` call sites (incl. the desktop
// webview engine) stay stable.
pub use webread::scrape;
// Data analysis agent tools (builtin.analytics). Implies office — the
// tabular files live in the office store.
pub mod analytics;
// Remote SQL sources (Postgres/MySQL) behind the narrower `analytics-sql`
// feature — sqlx stays out of builds that only serve local SQLite.
#[cfg(feature = "analytics-sql")]
pub mod sql_remote;
// GraphRAG (libSQL-native, feature "graph"): Naive/Local/Global/Hybrid/Mix
// over one DB file. No office/analytics dependency.
#[cfg(feature = "graph")]
pub mod graph;
// When graph + office are both on, logic::graph re-exports from knowledge::graph.
// When only graph is on (no office), logic::graph compiles the full implementation
// directly (graph.rs handles both cases internally).
// Skills — reusable SKILL.md instruction sets (ungated; plain libsql).
pub mod skills;
// L1 memories — atomic long-term memory items + cloud extraction (ungated
// CRUD; extraction needs the hybrid vault, manual CRUD never does).
pub mod memory;
pub mod experience;
pub mod onboarding;
// CodeGraph bridge — phase0 sidecar (`codegraph` feature) + phase1 native
// (`codegraph-native` implies `codegraph`; kernel rlib wired when available).
pub mod codegraph;
// Per-user Binance API key management (Settings → Binance API): storage in
// the user's local DB (`venue_credentials`, migration 0036) with the baked
// kawai-vault pair as fallback. Always compiled (stable surface for
// the always-registered commands); without the `binance` feature it serves
// guidance-error stubs (codegraph/tts pattern).
pub mod binance_credentials;
// Per-user MEXC API key management (Settings → MEXC API): storage in the
// user's local DB (`venue_credentials`, migration 0036). No product-baked
// pair exists for MEXC, so there is no fallback to resolve. Always compiled
// (stable surface for the always-registered commands); without the `mexc`
// feature it serves guidance-error stubs.
pub mod mexc_credentials;
// Per-user Git provider access tokens (Settings → Git providers): GitHub /
// GitLab PATs in the user's local DB (`git_provider_tokens`, migration 0040),
// keyed by (provider, host, account) so a self-managed install is its own
// connection. No provider SDK here, and no op returns the token — the status
// op answers a masked preview only.
pub mod git_provider;
pub mod code;
// Git checkpoints for the code tier (feature `code`): a snapshot chain on a
// kawai-owned ref (`refs/kawai/checkpoints`) — status/diff/commit + per-turn
// rollback for the agent's edits, through the git CLI, without ever touching
// the user's own branches, index or worktree (only an explicit restore does).
// Desktop-only surface — no web route, same deliberate break as `code_revert`.
#[cfg(feature = "code")]
pub mod code_git;
// The coding loop (feature `code` + `litert`): the Coding page's open agent
// loop — model → tool call → result → repeat over the coder's workspace-bound
// toolset. Needs the shared fence parser (`kawai-agent/litert`).
#[cfg(all(feature = "code", feature = "litert"))]
pub mod code_ask;
#[cfg(all(feature = "code", feature = "litert"))]
pub mod code_checkpoint_tools;
#[cfg(all(feature = "code", feature = "litert"))]
pub mod code_context;
#[cfg(all(feature = "code", feature = "litert"))]
pub mod code_run;
#[cfg(all(feature = "code", feature = "litert"))]
pub mod code_subagent;
// Vibe director mode (`/vibe` adaptation): a read-only director over
// persistent worker sessions on the real workspace.
#[cfg(all(feature = "code", feature = "litert"))]
pub mod code_vibe;
pub mod binance_trade;
pub mod mexc_trade;
// In-process futures risk guard (feature `binance`): 15-minute timer over
// the active user's toggle; the cron binary covers closed periods with the
// same cycle function. Always compiled; no-op without the feature.
pub mod risk_guard;
// TTS via supertonic (neural MNN TTS, multilingual). Feature-gated internally;
// always compiled so the command stays registered in generate_handler!.
pub mod tts;
// The `speech_synthesize` agent tool (desktop + Android TTS lane → Library WAV). Needs
// the office store to land the file, so it rides both features.
#[cfg(all(feature = "tts", feature = "office"))]
pub mod tts_tools;
pub mod email;
// Email deliverability check (syntax + MX + SMTP probe via
// check-if-email-exists). Pure async — shared by both transports.
pub mod email_check;
// Local email+password auth (user directory, vault-encoded passwords).
pub mod local_auth;
pub mod dyntoken;
// In-app reports of problematic AI output (Play Generative AI policy).
pub mod ai_report;
// QRIS top-up + token-balance worker proxies.
// Pure reqwest — shared by the Tauri commands and the web routes.
pub mod topup;
// App self-update for the Android builds (sideload + Play channels): GitHub
// releases manifest check + sha256-verified APK download. Pure reqwest/futures
// — the Android package-installer intents live at the transport edge
// (update_installer.rs), never here.
pub mod update;
// Per-tool-call app-token surcharge table — consumed by the
// supervisor's dispatch choke point.
pub mod tool_pricing;
// Civitai image generation (Generator panel) — submit/estimate/poll/save
// over the Orchestration API. Pure reqwest — shared by both transports;
// the API key is product-baked via `kawai-vault/constants`
// (`civitai::get_civitai()`).
pub mod civitai;
// The Generator agent's tools (`builtin.generator`) — the same four civitai
// lanes as agent-callable `AgentTool`s. Composition root, so it lives beside
// the other agent registries rather than in a domain crate.
pub mod civitai_tools;
// The animation lane of the Generator panel: a Manim scene renderer with a
// self-provisioning runtime (pinned `uv` + managed CPython + ManimGX wheel in
// the app data dir) and its one agent tool. Desktop hosts only — runtime-gated
// (see manimgx.rs), and stored artifacts land in the office Library.
pub mod manimgx;
pub mod manimgx_tools;
// The 3D stills lane of the Generator panel: a pure-Rust headless renderer that
// turns a `.jolt` scene — or a stored `.glb` from the Civitai 3D lane — into a
// PNG in the office Library. Desktop-only at RUNTIME (`supported()` answers no
// in a web-bearing process); the feature is what LINKS the renderer, so the
// declarations are cfg-gated.
#[cfg(feature = "jolteon")]
pub mod jolteon;
#[cfg(feature = "jolteon")]
pub mod jolteon_tools;
/// Pose-bake for rigged `.glb` inputs: samples a skin + animation clip +
/// facial morph weights at `t` seconds into a posed static glb, so the 3D
/// stills lane can render a BoneDry rig mid-motion instead of its bind pose.
/// Pure preprocessing (serde_json over glb bytes) — compiled everywhere so
/// motion's `pose` validation is honest in every build.
pub mod glb_pose;
/// Motion shots for the storyboard/video lanes: validates a shot's motion
/// request and renders the frame sweep into a scratch dir at encode time
/// (frames are never stored in the Library). COMPILES EVERYWHERE (like
/// `logic::tts`): `kenburns` (a slow zoom over a stored Library image) needs
/// no renderer and works on Android, while `pose`/`orbit` sweep the Jolteon
/// renderer and are feature-gated + runtime-gated inside.
pub mod motion;
/// The one frame-source registry for the generator's media lanes (§5.1): a
/// stored `fileId` — image from any lane, video clip, or 3D mesh — resolves to
/// a `FrameSource` yielding `RgbaFrame`, with one set of transforms and one
/// alpha-over overlay path shared by every shot.
pub mod frame_source;
/// Standalone chroma-key and audio-denoise lanes (`media_chroma_key`,
/// `media_denoise`): params and the FFmpeg chain come from the vendored
/// `concat-effects` catalogue, shared with the Timeline effects panel.
#[cfg(feature = "media-fx")]
pub mod media_fx;
#[cfg(feature = "media-fx")]
pub mod media_fx_tools;
// The storyboard lane of the Generator panel: an ordered shot list becomes
// frames + Supertonic narration clips in the office Library — the composition
// step between the frame sources and the video lane. Runtime gate is
// `tts::available()`: an image shot (`imageFileId`, e.g. a Civitai result on
// Android) runs anywhere speech runs, while a render-source shot
// (`script`/`fileId` → Jolteon) requires the desktop renderer and fails with
// a clear message elsewhere. COMPILES EVERYWHERE (like `logic::tts`): the
// Jolteon call is feature-gated inside, the runtime gate answers per process.
pub mod storyboard;
pub mod storyboard_tools;
pub mod ai_shorts;

// The video-encoder seam: in-process `media_codec` on desktop and Android
// (feature `media-edit`, static arm64 FFmpeg prefix on the phone), behind one
// `encode` call shape. `video_encode` owns the frame count and motion caps.
pub mod video_encode;
// The video lane: a storyboard manifest becomes one MP4 (H.264 + AAC,
// fast-start) in the office Library — the composition step after the
// storyboard. Runtime gate = the storyboard's (speech; per-shot frame rules).
pub mod video;
pub mod video_tools;
// The solid-modeling lane of the Generator panel: a polyhedral CAD kernel and
// its scripting language turn a script into a real solid, lint it, and export
// STEP/3MF/STL/OBJ/GLB into the office Library. Desktop-only at RUNTIME
// (`supported()` answers no in a web-bearing process); the feature is what
// LINKS the kernel, so the declarations are cfg-gated.
#[cfg(feature = "sculta")]
pub mod sculta;
#[cfg(feature = "sculta")]
pub mod sculta_tools;
// The vector-drafting lane of the Generator panel: a 2D/NURBS/AI-vector engine
// plus its scripting language turns a script into a drawing and exports
// SVG/AI/PDF/DXF/PNG (or a `.forma` extrusion profile for the solid lane) into
// the office Library. Desktop-only at RUNTIME (`supported()` answers no in a
// web-bearing process); the feature is what LINKS the engine, so the
// declarations are cfg-gated.
#[cfg(feature = "clipen")]
pub mod clipen;
#[cfg(feature = "clipen")]
pub mod clipen_tools;
// The level-architecture lane of the Generator panel: CSG brush geometry plus
// the leak/navmesh/sightline/FGD verifiers, exported as `.map`/`.glb`/`.tscn`/
// `.usda`/`.svg`/`.png` into the office Library. Desktop-only at RUNTIME
// (`supported()` answers no in a web-bearing process); the feature is what
// LINKS the kernel, so the declarations are cfg-gated.
#[cfg(feature = "caulker")]
pub mod caulker;
#[cfg(feature = "caulker")]
pub mod caulker_tools;
// The mesh-conditioning lane of the Generator panel: repair/retopo/UV/LOD/hull/
// physics over a scan or GenAI mesh, exported as `.glb`/`.obj`/`.stl`/`.usd*`/
// `.tscn`/`.mjcf`/`.urdf`/PNG into the office Library. Desktop-only at RUNTIME
// (`supported()` answers no in a web-bearing process); the feature is what LINKS
// the engine, so the declarations are cfg-gated.
#[cfg(feature = "hullyeah")]
pub mod hullyeah;
#[cfg(feature = "hullyeah")]
pub mod hullyeah_tools;
// The procedural-world lane of the Generator panel: terrain / flora / geology /
// atmosphere from a Rootcause-Pipe script, exported as `.glb` or PNG (plus the
// packed instance stream) into the office Library. Desktop-only at RUNTIME
// (`supported()` answers no in a web-bearing process); the feature is what LINKS
// the engine, so the declarations are cfg-gated.
#[cfg(feature = "rootcause")]
pub mod rootcause;
// The rigging-and-animation lane of the Generator panel: BoneDry-Pipe rigs,
// joints, closed loops, clips and XPBD cloth, exported as `.glb`/contact-sheet
// PNG (3D) or the 2D set (`.svg`, `.anim.svg`, `.spritesheet.png`,
// `.bd2d.json`) into the office Library. Desktop-only at RUNTIME (`supported()`
// answers no in a web-bearing process); the feature is what LINKS the engine,
// so the declarations are cfg-gated.
#[cfg(feature = "bonedry")]
pub mod bonedry;
#[cfg(feature = "bonedry")]
pub mod bonedry_tools;
#[cfg(feature = "rootcause")]
pub mod rootcause_tools;
// The video-editing lane of the Generator panel: Library clips (stills held,
// video trimmed) compose into one MP4 with optional audio overlays through the
// in-process FFmpeg seam (`media-codec`). Desktop + Android at RUNTIME
// (`supported()` answers no on web and iOS); Android links a static arm64
// FFmpeg prefix, and the feature is what LINKS FFmpeg, so the declarations are
// cfg-gated.
#[cfg(feature = "media-edit")]
pub mod media_edit;
#[cfg(feature = "media-edit")]
pub mod media_edit_tools;
// The captions lane of the Generator panel: Library audio/video decoded to
// 16 kHz mono by the media-edit seam, transcribed on-device by LiteRT-LM Omni
// (qwen3-asr) through the liblitert-omni C shim. Desktop + Android at RUNTIME
// (`supported()`); the feature is what LINKS the omni shim's Rust bindings.
#[cfg(feature = "captions")]
pub mod media_caption;
#[cfg(feature = "captions")]
pub mod media_caption_tools;
// The still-image cutout lane of the Generator panel: a Library still
// (png/jpg/jpeg/webp) becomes a transparent PNG through on-device MNN
// inference (the ocr-rs seam, MediaPipe selfie segmentation) — no ONNX
// Runtime, no subprocess. Desktop-only at RUNTIME (`supported()`); the feature
// is what LINKS ocr-rs, and the segmentation model is a pinned model-store
// artifact the lane refuses without, never a surprise download.
#[cfg(feature = "vision-ai")]
pub mod media_cutout;
#[cfg(feature = "vision-ai")]
pub mod media_cutout_tools;
// The still-image enhance lane of the Generator panel: a Library still is
// restored and enlarged through on-device MNN inference (the ocr-rs seam,
// Real-ESRGAN tiled windows — no ONNX Runtime, no subprocess). Desktop-only
// at RUNTIME (`supported()`); the model is a pinned model-store artifact.
#[cfg(feature = "vision-ai")]
pub mod media_enhance;
#[cfg(feature = "vision-ai")]
pub mod media_enhance_tools;
// The voice-isolation lane: a Library clip splits into vocals and
// accompaniment (two WAVs that sum back to the song) through the two Spleeter
// MNN U-Nets plus a realfft STFT/overlap-add. Rides `vision-ai` AND
// `media-edit` — the decode goes through the media-codec FFmpeg seam (same
// pairing as captions). Desktop-only at RUNTIME (`supported()`).
#[cfg(all(feature = "vision-ai", feature = "media-edit"))]
pub mod media_isolate;
#[cfg(all(feature = "vision-ai", feature = "media-edit"))]
pub mod media_isolate_tools;
// The title lane: words become a transparent PNG through the vendored
// concat-text engine (rustybuzz shaping, UAX#14 wrapping, bidi runs,
// tiny-skia rasterising) — pure Rust, no model, no network, the display faces
// ride the binary. Desktop-only at RUNTIME (`supported()`); the `title`
// feature is what links the engine, and a web-bearing process never offers
// the lane.
#[cfg(feature = "title")]
pub mod media_title;
#[cfg(feature = "title")]
pub mod media_title_tools;
// Voiceover recording: cpal microphone input → mono 16-bit WAV in the office
// Library, streamed with live progress and stop via `cancel_stream`.
// Desktop-only at RUNTIME (`supported()` answers false in a web-bearing
// process); `release-desktop` and the dev set link cpal.
#[cfg(feature = "voiceover")]
pub mod voiceover;
// The NLE compose lane: a timeline project (the concat-doc JOSS document
// text, owned by the frontend) edited/previewed/rendered through the vendored
// concat compositor — wgpu/naga GPU graph + concat-media FFmpeg, in-process,
// no sidecar. Desktop-only at RUNTIME (`supported()` answers no in a
// web-bearing process); `release-desktop` only, so Android and web never
// compile the GPU graph.
#[cfg(feature = "media-compose")]
pub mod media_compose;
// The computer-use lane of the agent tier: the vendored agent-desktop
// accessibility engines in-process — desktop apps read as JSON snapshots with
// actionable refs, clicked/typed/verified by the agent. Desktop-only at
// RUNTIME (`supported()` answers no in a web-bearing process); the feature is
// what LINKS the engines, and the adapter crates are target-gated, so Android
// and web never compile the module at all.
#[cfg(feature = "computer")]
pub mod computer;
#[cfg(feature = "computer")]
pub mod computer_tools;
// Monad EVM chain client (`monad` feature): public RPC reads — native
// balance, chain status, ERC-20 balance/info, gas price. Pure alloy HTTP
// provider; RPC URL via `KAWAI_MONAD_RPC_URL` (default: Monad mainnet). The
// module is always compiled (stable surface for the always-registered
// commands); without the feature it serves guidance-error stubs
// (codegraph/tts pattern).
pub mod monad;
// Hardcoded Monad contract addresses (source of truth: NETWORKS.md at the
// repo root) — wallet feature source of truth.
pub mod monad_contracts;
// Per-user Monad hot wallet (`monad` feature): key lives ONLY in the OS
// keychain (`monad-wallet/<user_id>`); create/sign/delete orchestration +
// user-initiated transfers (native/ERC-20/vault deposit, signed on-device).
// Always compiled (stable surface for the always-registered commands); without
// the feature it serves guidance-error stubs (codegraph/tts pattern).
pub mod monad_wallet;

pub use db::*;

/// Delete a chat session and drop its session-scoped state (the agent loop's
/// evidence cache). Explicit definition shadowing the `db::*` glob re-export
/// so both transport wrappers get the cleanup without changes.
pub async fn delete_chat_session(user_id: &str, session_id: i64) -> Result<(), DbError> {
    evidence_cache::drop_session(user_id, session_id);
    db::delete_chat_session(user_id, session_id).await
}
// ── Ask About Step Result ───────────────────────────────────────────────────


/// Ask a follow-up question about a specific supervisor step result.
/// Loads the step result from `supervisor_step_results` (by plan_key + step_id),
/// then executes a 1-step mini-plan with the `explain_step_result` tool.
/// BILLABLE: the explainer runs the remote pool, so `bearer` (resolved at the
/// transport edge) flows into the execution gate — the same Fase 0a
/// enforcement + offline tolerance every other submit gets.
#[cfg(feature = "litert")]
pub async fn ask_about_step_result(
    user_id: &str,
    session_id: i64,
    plan_key: &str,
    step_id: &str,
    question: &str,
    bearer: Option<&str>,
) -> Result<impl Stream<Item = kawai_events::SupervisorEvent> + Send, crate::supervisor::SupervisorError> {
    use crate::supervisor::{SupervisorError, build_registry_from_toolset, execute_plan_stream_with_cancel, supervisor_toolset_with_explainer};
    use kawai_agent::ExplainStepResultArgs;
    use kawai_router::{TaskPlan, TaskStep};
    use serde_json::Value;
    use std::collections::HashMap;
    use std::sync::Arc;
    use tokio_util::sync::CancellationToken;

    // 1. Load the step result from supervisor_step_results (user-scoped),
    //    with the session-scope fallback the live read path uses.
    let rows = kawai_db::list_supervisor_step_results(user_id, session_id, plan_key).await?;
    let hit = rows
        .into_iter()
        .rev()
        .find(|r| r.step_id == step_id)
        .map(|r| (r.tool, r.output, r.artifacts_json));
    let hit = if hit.is_some() {
        hit
    } else {
        kawai_db::list_supervisor_step_results_by_session(user_id, session_id, 200)
            .await?
            .into_iter()
            .find(|r| r.step_id == step_id && r.plan_key == plan_key)
            .map(|r| (r.tool, r.output, String::new()))
    };
    let (step_tool_name, step_output, artifacts_json) = hit.ok_or_else(|| {
        SupervisorError::StepNotFound(format!("{step_id} (plan_key={plan_key})"))
    })?;

    // The persisted artifacts are typed kawai_router::Artifact values —
    // passed through verbatim as JSON context for the explainer.
    let step_artifacts: Value = serde_json::from_str(&artifacts_json).unwrap_or(Value::Null);

    // 2. Build the 1-step TaskPlan over explain_step_result.
    let plan = TaskPlan {
        goal: format!("Explain step {step_id} result to the user"),
        steps: vec![TaskStep {
            id: "explain".into(),
            // `dispatch_key()` is `tool` when present, else `agent_id` — the
            // registry knows the tool as `explain_step_result`, so naming only
            // the agent id made `validate_plan` reject the plan with
            // `UnknownTool` before the first wave (every ask failed).
            agent_id: "builtin.explain".into(),
            tool: Some("explain_step_result".into()),
            task: question.to_string(),
            arguments: serde_json::to_value(ExplainStepResultArgs {
                step_tool: step_tool_name,
                step_args: Value::Null,
                step_output,
                step_artifacts,
                question: question.to_string(),
            })
            .map_err(|e| SupervisorError::Internal(format!("serialize args failed: {e}")))?,
            depends_on: vec![],
            ..Default::default()
        }],
        final_writer: Some(crate::supervisor::WRITER_RAW.to_string()),
        summary: None,
        template: None,
};

    // 3. Registry: merged supervisor catalog + the explainer tool.
    let toolset = supervisor_toolset_with_explainer(user_id, session_id).await?;
    let registry = build_registry_from_toolset(user_id, session_id, toolset, plan_key).await?;

    // 4. Execute the mini-plan — same scheduler, same event lifecycle.
    let cancel = CancellationToken::new();
    let pending: crate::supervisor::PendingConfirmations =
        Arc::new(std::sync::Mutex::new(HashMap::new()));
    let stream_id = format!(
        "ask-{step_id}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or_default()
    );

    Ok(execute_plan_stream_with_cancel(
        plan,
        registry,
        cancel,
        pending,
        stream_id,
        user_id.to_string(),
        session_id,
        Some(question.to_string()), // user_goal = the question
        None,                       // internal call — no source video
        bearer,                     // billing bearer — the explainer IS billable
        false,                      // fixed one-shot explainer — never revised
        Arc::new(HashMap::new()),   // fresh run — no pre-decided gates
    ))
}

#[cfg(test)]
mod tests {
    use super::strip_outer_fence;

    #[test]
    fn strip_outer_fence_unwraps_model_wrapper() {
        // Model wrapped its whole answer → the wrapper goes, content stays.
        assert_eq!(
            strip_outer_fence("# Judul", "```markdown\n# Terjemahan\n```"),
            "# Terjemahan"
        );
        // No wrapper → the answer passes through untouched.
        assert_eq!(strip_outer_fence("# Judul", "# Terjemahan"), "# Terjemahan");
    }

    #[test]
    fn strip_outer_fence_never_touches_fence_first_source() {
        // A source that IS fence-first keeps its fences even when the
        // answer mirrors it (the heuristic can't tell wrapper from content).
        let md = "```json\n{}\n```";
        assert_eq!(strip_outer_fence(md, md), md);
        // An unterminated wrapper still loses its opener line.
        assert_eq!(strip_outer_fence("# Judul", "```markdown\n# X"), "# X");
        // A first line carrying inline code is content, not a wrapper.
        let inline = "```js x``` tail";
        assert_eq!(strip_outer_fence("# Judul", inline), inline);
    }

    /// Read-through cache contract: a stored (source-hash, language) row is
    /// served by `translate_deliverable` with ZERO LLM calls — the identity
    /// is the private hash fn itself, so any path that reached the model
    /// instead would come back `Err("llm call failed: translation failed …")`,
    /// never the
    /// stored body. The list op reports the same row as one chip, and input
    /// validation precedes cache and model alike.
    #[tokio::test]
    async fn translate_deliverable_serves_stored_row_without_llm() {
        use super::{deliverable_translations, translation_source_hash, translate_deliverable};

        let dir = tempfile::tempdir().unwrap();
        super::db::set_data_root(dir.path());
        // Leaked on purpose — parallel tests share the first-set data root;
        // dropping it mid-run breaks the others (same pattern as kawai-db's).
        std::mem::forget(dir);
        let user = format!(
            "xlate-logic-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );

        let source = "# Laporan\n\nIsi deliverable.";
        let language = "Klingon";
        let stored = "# bogh\n\nDeliverable mu.";
        kawai_db::put_deliverable_translation(
            &user,
            &translation_source_hash(source.trim()),
            language,
            stored,
            None,
        )
        .await
        .unwrap();

        // Cache hit serves the row verbatim — no pool, no vault, no model.
        let out = translate_deliverable(&user, None, source, language)
            .await
            .unwrap();
        assert_eq!(out, stored, "stored translation is served as-is");

        // The chip list reads the same row for the same (trimmed) source.
        // The 30-char source is below the detection floor → no source
        // language, the picker's fallback stays in charge.
        let chips = deliverable_translations(&user, source).await.unwrap();
        assert_eq!(chips.translations.len(), 1);
        assert_eq!(chips.translations[0].language, language);
        assert_eq!(chips.source_language, None);

        // Validation runs before cache and model: empty input is refused
        // with a user-facing message, never a phantom row or a model call.
        let empty_source = translate_deliverable(&user, None, "   ", language)
            .await
            .unwrap_err()
            .to_string();
        assert!(empty_source.contains("nothing to translate"), "{empty_source}");
        let empty_lang = translate_deliverable(&user, None, source, "  ")
            .await
            .unwrap_err()
            .to_string();
        assert!(empty_lang.contains("target language required"), "{empty_lang}");
        assert!(
            deliverable_translations(&user, " ").await.unwrap().translations.is_empty(),
            "empty source → no chips"
        );
    }

    /// The source-language pick is a no-op: `translate_deliverable` returns
    /// the source unchanged with zero LLM calls (an empty provider pool
    /// would surface as an `Err("translation failed …")` if the model were
    /// ever reached).
    #[tokio::test]
    async fn translate_deliverable_self_language_is_a_noop() {
        use super::translate_deliverable;

        let dir = tempfile::tempdir().unwrap();
        super::db::set_data_root(dir.path());
        std::mem::forget(dir);
        let user = "xlate-logic-self-noop";

        let source = "# Laporan Keuangan\n\nPendapatan bersih naik delapan persen \
                      dibanding kuartal lalu, sementara biaya operasional tetap stabil.";
        let out = translate_deliverable(&user, None, source, "Bahasa Indonesia")
            .await
            .unwrap();
        assert_eq!(out, source, "self-language pick returns the source untouched");
    }

    #[test]
    fn detect_source_language_names_menu_languages() {
        use super::detect_source_language;

        let indonesian = "Laporan ini merangkum kinerja portofolio selama \
                          kuartal ketiga. Nilai tukar rupiah melemah, namun \
                          dividen dari emiten perbankan menopang imbal hasil.";
        assert_eq!(detect_source_language(indonesian).as_deref(), Some("Bahasa Indonesia"));

        let english = "This report summarizes portfolio performance for the \
                       third quarter. The currency weakened, but bank dividends \
                       supported the overall return for the period.";
        assert_eq!(detect_source_language(english).as_deref(), Some("English"));

        // kawai-file tokens and links are stripped before sampling — an
        // English-captioned chart inside a Turkish deliverable must not
        // flip the verdict away from an out-of-menu language.
        let turkish = format!(
            "{}\n\n![Chart](kawai-file://abc123)\n[DuckDuckGo](https://duckduckgo.com)",
            "Bu rapor üçüncü çeyrek portföy performansını özetlemektedir. \
             Kur zayıfladı, ancak banka temettüleri genel getiriyi destekledi."
        );
        assert_eq!(detect_source_language(&turkish), None, "outside the menu → None");

        // Too little text — below the detection floor.
        assert_eq!(detect_source_language("# Laporan\n\nIsi."), None);
    }
}

