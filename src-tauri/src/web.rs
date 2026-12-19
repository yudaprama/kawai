use crate::logic::{self, ActivityEvent, ActivityInput, ChatMessage, ChatSession, RecentRun, UserInfo};
use axum::{
    extract::{Json, Request},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    middleware::{from_fn, Next},
    response::{sse::Event as SseFrame, sse::KeepAlive, IntoResponse, Response, Sse},
    routing::post,
    Extension, Router,
};
use futures_core::Stream;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::{convert::Infallible, path::PathBuf};
// The supervisor SSE handlers (and only they) build the resume pre-approval
// map — every other use of these lives in a litert-gated block.
#[cfg(feature = "litert")]
use std::{collections::HashMap, sync::Arc};
use tower_http::services::ServeDir;

/// Cookie name carrying the JWT in web mode. HttpOnly so JS cannot read it
/// (XSS cannot exfiltrate); SameSite=Lax so it rides along on same-origin
/// `/api/*` calls including SSE. Same-origin because kawai-web serves `dist/`
/// itself — no cross-origin cookie problem.
const SESSION_COOKIE: &str = "kawai_session";
const COOKIE_MAX_AGE: u32 = 30 * 24 * 60 * 60; // 30 days, seconds

/// Uniform 500 mapping for a failed store/logic call: the message becomes
/// the error body (the `e: String` error convention shared by `logic` fns,
/// plus any other `Display` error the store layer surfaces).
fn err500(msg: impl std::fmt::Display) -> (StatusCode, String) {
    (StatusCode::INTERNAL_SERVER_ERROR, msg.to_string())
}

/// Request body of every op whose payload is exactly one stored-file id
/// (onboarding import, data preview, office read/delete/export, graph index).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileIdRequest {
    file_id: String,
}

#[derive(Deserialize)]
struct GreetRequest {
    name: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct CreateChatSessionRequest {}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ListChatSessionsRequest {
    archived: Option<bool>,
    query: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListRecentRunsRequest {
    limit: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RenameChatSessionRequest {
    session_id: i64,
    title: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetChatSessionArchivedRequest {
    session_id: i64,
    archived: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListChatMessagesRequest {
    session_id: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AppendChatMessageRequest {
    session_id: i64,
    role: String,
    content: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateChatMessageRequest {
    session_id: i64,
    message_id: i64,
    content: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeleteChatSessionRequest {
    session_id: i64,
}

// ── Skills (ungated; plain libsql CRUD) ────────────────────────────────────

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SkillCreateRequest {
    name: String,
    description: Option<String>,
    content: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SkillGetRequest {
    skill_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SkillUpdateRequest {
    skill_id: String,
    name: Option<String>,
    description: Option<String>,
    content: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SkillDeleteRequest {
    skill_id: String,
}

// ── L1 memories (ungated CRUD; extraction uses the hybrid cloud tier) ──────

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MemoryCreateRequest {
    kind: String,
    title: String,
    content: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MemoryUpdateRequest {
    memory_id: String,
    kind: Option<String>,
    title: Option<String>,
    content: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MemoryDeleteRequest {
    memory_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExperienceListRequest {
    agent_id: Option<String>,
    session_id: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExperienceDeleteRequest {
    experience_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MemoryExtractRequest {
    session_id: i64,
}

async fn memory_create_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<MemoryCreateRequest>,
) -> Result<Json<logic::memory::MemoryItem>, (StatusCode, String)> {
    logic::memory::memory_create(&user_id, &req.kind, &req.title, &req.content)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

/// Best-effort startup location sync (see the Tauri twin). No body — the op
/// takes no args, like `topup_qris_preview`.
async fn memory_location_sync_handler(
    Extension(user_id): Extension<String>,
) -> Result<Json<Option<logic::memory::MemoryItem>>, (StatusCode, String)> {
    let uid = user_id.clone();
    tokio::spawn(async move { crate::agent_registry::location_sync_via_tool(&uid).await });
    Ok(Json(None))
}

async fn memory_list_handler(
    Extension(user_id): Extension<String>,
) -> Result<Json<Vec<logic::memory::MemoryItem>>, (StatusCode, String)> {
    logic::memory::memory_list(&user_id)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

async fn memory_update_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<MemoryUpdateRequest>,
) -> Result<Json<Option<logic::memory::MemoryItem>>, (StatusCode, String)> {
    logic::memory::memory_update(
        &user_id,
        &req.memory_id,
        req.kind.as_deref(),
        req.title.as_deref(),
        req.content.as_deref(),
    )
    .await
    .map(Json)
    .map_err(|e| (db_status(&e), e.to_string()))
}

async fn memory_delete_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<MemoryDeleteRequest>,
) -> Result<Json<bool>, (StatusCode, String)> {
    logic::memory::memory_delete(&user_id, &req.memory_id)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

async fn experience_list_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<ExperienceListRequest>,
) -> Result<Json<Vec<logic::experience::ExperienceItem>>, (StatusCode, String)> {
    logic::experience::experience_list(
        &user_id,
        req.agent_id.as_deref(),
        req.session_id,
        None,
    )
    .await
    .map(Json)
    .map_err(|e| (db_status(&e), e.to_string()))
}

async fn experience_delete_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<ExperienceDeleteRequest>,
) -> Result<Json<bool>, (StatusCode, String)> {
    logic::experience::experience_delete(&user_id, &req.experience_id)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FacetPinRequest {
    key: String,
    pinned: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FacetKeyRequest {
    key: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FacetListRequest {
    include_dropped: Option<bool>,
}

async fn facet_list_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<FacetListRequest>,
) -> Result<Json<Vec<logic::memory::ProfileFacet>>, (StatusCode, String)> {
    logic::memory::facet_list(&user_id, req.include_dropped.unwrap_or(false))
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

async fn facet_pin_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<FacetPinRequest>,
) -> Result<Json<bool>, (StatusCode, String)> {
    logic::memory::facet_pin(&user_id, &req.key, req.pinned)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

async fn facet_forget_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<FacetKeyRequest>,
) -> Result<Json<bool>, (StatusCode, String)> {
    logic::memory::facet_forget(&user_id, &req.key)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

async fn facet_reset_handler(
    Extension(user_id): Extension<String>,
) -> Result<Json<usize>, (StatusCode, String)> {
    logic::memory::facet_reset_non_pinned(&user_id)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

async fn onboarding_status_handler(
    Extension(user_id): Extension<String>,
) -> Result<Json<logic::onboarding::OnboardingStatus>, (StatusCode, String)> {
    logic::onboarding::onboarding_status(&user_id)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

async fn onboarding_skip_handler(
    Extension(user_id): Extension<String>,
) -> Result<Json<()>, (StatusCode, String)> {
    logic::onboarding::onboarding_skip(&user_id)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

async fn onboarding_reset_handler(
    Extension(user_id): Extension<String>,
) -> Result<Json<usize>, (StatusCode, String)> {
    logic::onboarding::onboarding_reset(&user_id)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}


async fn onboarding_import_document_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<FileIdRequest>,
) -> Result<Json<u32>, (StatusCode, String)> {
    logic::onboarding::onboarding_import_document(&user_id, &req.file_id)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

async fn onboarding_run_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<logic::onboarding::OnboardingSources>,
) -> Sse<impl Stream<Item = Result<SseFrame, Infallible>>> {
    let s = logic::onboarding::onboarding_run_stream(user_id, req)
        .map(|event| Ok::<_, Infallible>(onboarding_event_to_sse(event)));
    Sse::new(s).keep_alive(KeepAlive::default())
}

fn onboarding_event_to_sse(event: kawai_events::OnboardingEvent) -> SseFrame {    use kawai_events::OnboardingEvent as E;
    let name = match &event {
        E::SourceStarted { .. } => "sourceStarted",
        E::SourceProgress { .. } => "sourceProgress",
        E::SourceCompleted { .. } => "sourceCompleted",
        E::CompressStarted => "compressStarted",
        E::ProfileReady { .. } => "profileReady",
        E::OnboardingFinished { .. } => "onboardingFinished",
        E::OnboardingError { .. } => "onboardingError",
    };
    let data = serde_json::to_string(&event).unwrap_or_default();
    SseFrame::default().event(name).data(data)
}

async fn memory_extract_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<MemoryExtractRequest>,
) -> Result<Json<Vec<logic::memory::MemoryItem>>, (StatusCode, String)> {
    logic::memory::memory_extract(&user_id, req.session_id)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MemorySearchRequest {
    query: String,
    limit: Option<usize>,
}

async fn memory_search_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<MemorySearchRequest>,
) -> Result<Json<Vec<logic::memory::MemoryItem>>, (StatusCode, String)> {
    logic::memory::memory_search(&user_id, &req.query, req.limit)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

async fn memory_consolidate_handler(
    Extension(user_id): Extension<String>,
) -> Result<Json<logic::memory::ConsolidationReport>, (StatusCode, String)> {
    logic::memory::memory_consolidate(&user_id)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MemoryGraphSearchRequest {
    query: String,
    limit: Option<usize>,
}

async fn memory_graph_search_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<MemoryGraphSearchRequest>,
) -> Result<Json<Vec<logic::memory::MemoryGraphHit>>, (StatusCode, String)> {
    logic::memory::memory_graph_search(&user_id, &req.query, req.limit)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MemoryGraphExportRequest {
    limit: Option<usize>,
}

async fn memory_graph_export_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<MemoryGraphExportRequest>,
) -> Result<Json<logic::memory::MemoryGraphExport>, (StatusCode, String)> {
    logic::memory::memory_graph_export(&user_id, req.limit)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

async fn memory_scene_extract_handler(
    Extension(user_id): Extension<String>,
) -> Result<Json<Vec<logic::memory::SceneHit>>, (StatusCode, String)> {
    logic::memory::memory_scene_extract(&user_id)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

async fn memory_scene_list_handler(
    Extension(user_id): Extension<String>,
) -> Result<Json<Vec<logic::memory::SceneHit>>, (StatusCode, String)> {
    logic::memory::memory_scene_list(&user_id)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

async fn memory_persona_generate_handler(
    Extension(user_id): Extension<String>,
) -> Result<Json<String>, (StatusCode, String)> {
    logic::memory::memory_persona_generate(&user_id)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

async fn memory_persona_get_handler(
    Extension(user_id): Extension<String>,
) -> Result<Json<Option<String>>, (StatusCode, String)> {
    logic::memory::memory_persona_get(&user_id)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

async fn skill_create_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<SkillCreateRequest>,
) -> Result<Json<logic::skills::Skill>, (StatusCode, String)> {
    logic::skills::skill_create(
        &user_id,
        &req.name,
        req.description.as_deref().unwrap_or(""),
        &req.content,
    )
    .await
    .map(Json)
    .map_err(|e| (db_status(&e), e.to_string()))
}

/// Authenticated RPC: suggest follow-up chips for a finished deliverable.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SuggestFollowupsReq {
    excerpt: String,
    session_id: Option<i64>,
}

async fn suggest_followups_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<SuggestFollowupsReq>,
) -> Json<Vec<String>> {
    Json(logic::suggest_followups(&user_id, req.session_id, req.excerpt).await)
}

/// Authenticated RPC: translate a finished deliverable — one remote-llm
/// one-shot returning the translated markdown.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TranslateDeliverableReq {
    markdown: String,
    language: String,
    session_id: Option<i64>,
}

async fn translate_deliverable_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<TranslateDeliverableReq>,
) -> Result<Json<String>, (StatusCode, String)> {
    logic::translate_deliverable(&user_id, req.session_id, &req.markdown, &req.language)
        .await
        .map(Json)
        .map_err(err500)
}

/// Authenticated RPC: saved translations (language chips) for this exact
/// deliverable text — metadata only; restoring a chip rides the translate
/// op's cache hit.
#[derive(Deserialize)]
struct DeliverableTranslationsReq {
    markdown: String,
}

async fn deliverable_translations_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<DeliverableTranslationsReq>,
) -> Result<Json<logic::DeliverableTranslations>, (StatusCode, String)> {
    logic::deliverable_translations(&user_id, &req.markdown)
        .await
        .map(Json)
        .map_err(err500)
}

async fn skill_list_handler(
    Extension(user_id): Extension<String>,
) -> Result<Json<Vec<logic::skills::SkillSummary>>, (StatusCode, String)> {
    logic::skills::skill_list(&user_id)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

async fn skill_get_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<SkillGetRequest>,
) -> Result<Json<Option<logic::skills::Skill>>, (StatusCode, String)> {
    logic::skills::skill_get(&user_id, &req.skill_id)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

async fn skill_update_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<SkillUpdateRequest>,
) -> Result<Json<Option<logic::skills::Skill>>, (StatusCode, String)> {
    logic::skills::skill_update(
        &user_id,
        &req.skill_id,
        req.name.as_deref(),
        req.description.as_deref(),
        req.content.as_deref(),
    )
    .await
    .map(Json)
    .map_err(|e| (db_status(&e), e.to_string()))
}

async fn skill_delete_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<SkillDeleteRequest>,
) -> Result<Json<bool>, (StatusCode, String)> {
    logic::skills::skill_delete(&user_id, &req.skill_id)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

// ── Local email+password auth (public; same ops as the Tauri commands) ──────

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuthCredentialsRequest {
    email: String,
    password: String,
}

/// Send-code only needs the address; a dedicated struct keeps the web contract
/// honest (a shared email+password struct would 422 on `{email}` alone).
#[derive(Deserialize)]
struct AuthEmailRequest {
    email: String,
}

/// Body `POST /api/auth_reset_confirm` — the emailed code plus the NEW
/// password (camelCase → snake_case via rename, the Axum landmine).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuthResetConfirmRequest {
    email: String,
    code: String,
    new_password: String,
}

async fn session_cookie_response(token: &str) -> Response {
    // The cookie carries the Ed25519 bearer token from the auth worker — the
    // middleware resolves it to the user email (with an in-memory cache).
    // NOTE: `Secure` is intentionally omitted for plain-HTTP localhost dev.
    let cookie = format!(
        "{SESSION_COOKIE}={token}; HttpOnly; SameSite=Lax; Path=/; Max-Age={COOKIE_MAX_AGE}"
    );
    let email = match resolve_cookie_email(token).await {
        CookieIdentity::Verified(email) => email,
        // The caller just minted this bearer at the worker, so a non-verified
        // answer is an outage — hand back an empty identity rather than fail
        // the response (the cookie is already being set).
        CookieIdentity::Rejected | CookieIdentity::Unreachable => String::new(),
    };
    let mut resp = Json(logic::whoami(&email)).into_response();
    if let Ok(val) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().append(header::SET_COOKIE, val);
    }
    resp
}

/// Bearer → email cache, shared by `auth_middleware` and `logout_handler`.
///
/// `logout` MUST evict the entry after revoking the token: the cache would
/// otherwise keep accepting a signed-out cookie for up to `COOKIE_CACHE_TTL`.
fn cookie_cache(
) -> &'static std::sync::RwLock<std::collections::HashMap<String, (String, std::time::Instant)>> {
    use std::sync::OnceLock;
    static CACHE: OnceLock<
        std::sync::RwLock<std::collections::HashMap<String, (String, std::time::Instant)>>,
    > = OnceLock::new();
    CACHE.get_or_init(|| std::sync::RwLock::new(std::collections::HashMap::new()))
}

// Bounded staleness, not just a perf knob: an out-of-band worker-side
// revocation (the password reset's session-epoch bump) CANNOT evict entries
// here — it happens at the worker, and the reset request may arrive on a
// different process than the cached cookie. Anything longer keeps accepting
// a bearer the worker already rejects (the same hazard the logout eviction
// comment warns about). 60s = one worker verify per active token per minute.
const COOKIE_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(60);
const COOKIE_CACHE_CAP: usize = 1024;

/// Drop a token from the cache — used by logout once the worker has revoked
/// it (and by nothing else: a rejected token is cached as absent by omission).
fn forget_cookie_email(token: &str) {
    if let Ok(mut guard) = cookie_cache().write() {
        guard.remove(token);
    }
}

/// Drop every cached token belonging to `email` — a password reset revokes
/// them at the worker (epoch bump), so the tokens are dead before the client
/// can name them individually.
fn forget_cookie_emails_for(email: &str) {
    if let Ok(mut guard) = cookie_cache().write() {
        guard.retain(|_, (cached, _)| !cached.eq_ignore_ascii_case(email));
    }
}

/// `Set-Cookie` that erases the session cookie (logout and password reset).
fn clear_session_cookie(status: StatusCode) -> Response {
    let cookie = format!("{SESSION_COOKIE}=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0");
    let mut resp = status.into_response();
    if let Ok(val) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().append(header::SET_COOKIE, val);
    }
    resp
}

/// Outcome of mapping the session cookie to an identity. The three states are
/// load-bearing: the middleware must not answer 401 for a worker that simply
/// did not answer, or an outage signs every browser out.
enum CookieIdentity {
    Verified(String),
    /// The worker explicitly rejected the bearer (revoked, expired, reset).
    Rejected,
    /// The worker could not be reached / answered a non-auth status.
    Unreachable,
}

/// Token → email, with a 60-second in-memory cache so protected requests do
/// not hit the auth worker on every call. Only a verified token is cached.
///
/// The map is bounded: expired entries are dropped on every insert, and when
/// it is still at capacity the oldest entry is evicted. Without that, one
/// entry per bearer token would live for the life of the process.
async fn resolve_cookie_email(token: &str) -> CookieIdentity {
    use std::time::Instant;
    let cache = cookie_cache();

    if let Ok(guard) = cache.read() {
        if let Some((email, at)) = guard.get(token) {
            if at.elapsed() < COOKIE_CACHE_TTL {
                return CookieIdentity::Verified(email.clone());
            }
        }
    }
    // Cache miss / stale — ask the worker through the shared bearer check so
    // "rejected" and "could not ask" stay apart (see `BearerCheck`).
    let checked = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        logic::local_auth::verify_bearer(token),
    )
    .await;
    let identity = match checked {
        Ok(logic::local_auth::BearerCheck::Verified(email)) => CookieIdentity::Verified(email),
        Ok(logic::local_auth::BearerCheck::Rejected(reason)) => {
            tracing::info!(component = "auth", "session cookie rejected: {reason}");
            CookieIdentity::Rejected
        }
        Ok(logic::local_auth::BearerCheck::Unreachable(reason)) => {
            tracing::warn!(component = "auth", error = %reason, "session cookie check unavailable");
            CookieIdentity::Unreachable
        }
        Err(_) => {
            tracing::warn!(component = "auth", "session cookie check timed out");
            CookieIdentity::Unreachable
        }
    };
    if let CookieIdentity::Verified(email) = &identity {
        if let Ok(mut guard) = cache.write() {
            guard.retain(|_, (_, at)| at.elapsed() < COOKIE_CACHE_TTL);
            if guard.len() >= COOKIE_CACHE_CAP {
                if let Some(oldest) = guard
                    .iter()
                    .min_by_key(|(_, (_, at))| *at)
                    .map(|(k, _)| k.clone())
                {
                    guard.remove(&oldest);
                }
            }
            guard.insert(token.to_string(), (email.clone(), Instant::now()));
        }
    }
    identity
}

async fn auth_send_code_handler(
    Json(req): Json<AuthEmailRequest>,
) -> Result<Response, (StatusCode, String)> {
    match logic::email::send_sign_up_code(&req.email).await {
        Ok(()) => Ok(StatusCode::NO_CONTENT.into_response()),
        // The endpoint is public and drives a real SMTP send: a resend loop
        // must answer 429, not a generic 400, so clients can back off.
        Err(logic::email::EmailError::TooManyRequests) => Err((
            StatusCode::TOO_MANY_REQUESTS,
            logic::email::EmailError::TooManyRequests.to_string(),
        )),
        Err(e) => Err((StatusCode::BAD_REQUEST, e.to_string())),
    }
}

#[derive(Deserialize)]
struct AuthCodeRequest {
    email: String,
    code: String,
}

async fn auth_verify_code_handler(
    Json(req): Json<AuthCodeRequest>,
) -> Result<Response, (StatusCode, String)> {
    if logic::email::verify_sign_up_code(&req.email, &req.code) {
        Ok(StatusCode::NO_CONTENT.into_response())
    } else {
        Err((StatusCode::UNAUTHORIZED, "verification code is invalid or expired".into()))
    }
}

async fn auth_sign_up_handler(
    Json(req): Json<AuthCredentialsRequest>,
) -> Result<Response, (StatusCode, String)> {
    let user = logic::local_auth::auth_sign_up(&req.email, &req.password)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let token = logic::local_auth::stored_token(&user.email)
        .ok_or_else(|| (StatusCode::INTERNAL_SERVER_ERROR, "missing auth token".to_string()))?;
    Ok(session_cookie_response(&token).await)
}

async fn auth_sign_in_handler(
    Json(req): Json<AuthCredentialsRequest>,
) -> Result<Response, (StatusCode, String)> {
    // Every identity verdict already collapses to one line inside
    // `auth_sign_in` (`sign_in_rejection`: 401 and 404 both become
    // "incorrect email or password"), so there is nothing left to classify
    // here — matching on the message text only invited a stale branch.
    let user = logic::local_auth::auth_sign_in(&req.email, &req.password)
        .await
        .map_err(|e| (StatusCode::UNAUTHORIZED, e))?;
    let token = logic::local_auth::stored_token(&user.email)
        .ok_or_else(|| (StatusCode::INTERNAL_SERVER_ERROR, "missing auth token".to_string()))?;
    Ok(session_cookie_response(&token).await)
}

/// The reset code lives entirely at the worker (generated, emailed,
/// verified); the handler is a pass-through that keeps the error CLASS:
/// the quota answer stays 429 (the caller must wait), bad input stays 400,
/// and an upstream/delivery failure is 502 with a generic message — the
/// worker's ops text (a missing `BREVO_API_KEY` names the wrangler command)
/// belongs in the log, never in the UI.
async fn auth_reset_request_handler(
    Json(req): Json<AuthEmailRequest>,
) -> Result<Response, (StatusCode, String)> {
    use logic::local_auth::ResetRequestError;
    match logic::local_auth::auth_reset_request(&req.email).await {
        Ok(()) => Ok(StatusCode::NO_CONTENT.into_response()),
        Err(ResetRequestError::RateLimited(msg)) => Err((StatusCode::TOO_MANY_REQUESTS, msg)),
        Err(ResetRequestError::Invalid(msg)) => Err((StatusCode::BAD_REQUEST, msg)),
        Err(ResetRequestError::Upstream(detail)) => {
            tracing::warn!(component = "auth", error = %detail, "reset request failed upstream");
            Err((
                StatusCode::BAD_GATEWAY,
                "could not send the reset code".to_string(),
            ))
        }
    }
}

/// On success the worker has already bumped the session epoch, so every
/// bearer handed out before the reset is dead — including this browser's
/// cookie. Drop the cookie AND the token→email cache entries for the reset
/// user: a cached entry would keep answering `auth_middleware` from memory
/// for up to `COOKIE_CACHE_TTL` after the credential changed.
async fn auth_reset_confirm_handler(
    Json(req): Json<AuthResetConfirmRequest>,
) -> Result<Response, (StatusCode, String)> {
    logic::local_auth::auth_reset_confirm(&req.email, &req.code, &req.new_password)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    forget_cookie_emails_for(&req.email.trim().to_lowercase());
    Ok(clear_session_cookie(StatusCode::NO_CONTENT))
}

/// Permanently delete the account (same op as the Tauri command). The proof
/// is the derived credential (the password never reaches any server). On
/// success the worker has purged the account and bumped the session epoch —
/// every cookie for this email is dead, so drop the cookie AND the
/// token→email cache entries exactly like the reset handler does.
async fn auth_delete_account_handler(
    Json(req): Json<AuthCredentialsRequest>,
) -> Result<Response, (StatusCode, String)> {
    logic::local_auth::auth_delete_account(&req.email, &req.password)
        .await
        .map_err(|e| (StatusCode::UNAUTHORIZED, e))?;
    forget_cookie_emails_for(&req.email.trim().to_lowercase());
    Ok(clear_session_cookie(StatusCode::NO_CONTENT))
}

/// Protected RPC: report a problematic AI-generated output (same op as the
/// Tauri command). camelCase → snake_case rename — the Axum landmine.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AiOutputReportRequest {
    session_id: Option<i64>,
    reason: String,
    note: String,
    excerpt: String,
}

async fn report_ai_output_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<AiOutputReportRequest>,
) -> Result<StatusCode, (StatusCode, String)> {
    logic::ai_report::report_ai_output(&user_id, req.session_id, &req.reason, &req.note, &req.excerpt)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
struct ErrorResponse {
    error: String,
}

async fn greet_handler(Json(req): Json<GreetRequest>) -> Json<String> {
    Json(logic::greet(&req.name))
}

/// Public RPC: the agent catalog (same op as the Tauri `list_agents` command).
async fn list_agents_handler() -> Json<Vec<crate::agent_registry::AgentInfo>> {
    Json(crate::agent_registry::builtin().list())
}

/// Public RPC: native MON balance on Monad (same op as the Tauri
/// `check_monad_balance` command). Request needs `#[serde(rename_all)]` —
/// Axum `Json<T>` does NOT map camelCase → snake_case like Tauri does.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct MonadBalanceRequest {
    wallet_address: String,
    rpc_url: Option<String>,
}

async fn check_monad_balance_handler(
    Json(req): Json<MonadBalanceRequest>,
) -> Result<Json<logic::monad::BalanceInfo>, (StatusCode, String)> {
    match logic::monad::check_balance(req.rpc_url.as_deref(), &req.wallet_address).await {
        Ok(info) => Ok(Json(info)),
        Err(e) => Err((StatusCode::BAD_REQUEST, e)),
    }
}

/// Public RPC: Monad chain status probe.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct MonadChainStatusRequest {
    rpc_url: Option<String>,
}

async fn monad_chain_status_handler(
    Json(req): Json<MonadChainStatusRequest>,
) -> Result<Json<logic::monad::ChainStatus>, (StatusCode, String)> {
    match logic::monad::chain_status(req.rpc_url.as_deref()).await {
        Ok(status) => Ok(Json(status)),
        Err(e) => Err((StatusCode::BAD_REQUEST, e)),
    }
}

/// Public RPC: ERC-20 balance (same op as the Tauri `get_token_balance`).
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct TokenBalanceRequest {
    token_address: String,
    wallet_address: String,
    rpc_url: Option<String>,
}

async fn get_token_balance_handler(
    Json(req): Json<TokenBalanceRequest>,
) -> Result<Json<logic::monad::TokenBalance>, (StatusCode, String)> {
    logic::monad::erc20_balance(req.rpc_url.as_deref(), &req.token_address, &req.wallet_address)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

/// Public RPC: ERC-20 metadata (same op as the Tauri `get_token_info`).
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct TokenInfoRequest {
    token_address: String,
    rpc_url: Option<String>,
}

async fn get_token_info_handler(
    Json(req): Json<TokenInfoRequest>,
) -> Result<Json<logic::monad::TokenInfo>, (StatusCode, String)> {
    logic::monad::erc20_info(req.rpc_url.as_deref(), &req.token_address)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

/// Public RPC: gas price (same op as the Tauri `estimate_gas`).
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct EstimateGasRequest {
    rpc_url: Option<String>,
}

async fn estimate_gas_handler(
    Json(req): Json<EstimateGasRequest>,
) -> Result<Json<logic::monad::GasEstimate>, (StatusCode, String)> {
    logic::monad::gas_estimate(req.rpc_url.as_deref())
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}


async fn generate_activity_handler(
    Json(input): Json<ActivityInput>,
) -> Sse<impl Stream<Item = Result<SseFrame, Infallible>>> {
    let s = logic::generate_activity(input).map(|event| Ok::<_, Infallible>(event_to_sse(event)));
    Sse::new(s).keep_alive(KeepAlive::default())
}

/// Sign out on web: revoke the bearer at the worker, drop it from the
/// resolution cache, then clear the cookie.
///
/// Clearing the cookie alone is not a sign-out — the cookie value IS the
/// 7-day signed bearer, so anyone holding a copy (another browser profile, a
/// devtools dump, a proxy log) could keep using it. Revoking first and
/// evicting the cache is what makes the token actually dead.
///
/// Public on purpose: logout must work even when the session is already
/// invalid, so a missing/invalid cookie still clears it.
async fn logout_handler(headers: HeaderMap) -> Response {
    if let Some(token) = headers
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| extract_cookie(s, SESSION_COOKIE))
    {
        if let Err(e) = logic::local_auth::revoke_token(token).await {
            // Best-effort: a worker hiccup must still clear the local cookie.
            tracing::warn!(component = "auth", "web session revocation failed: {e}");
        }
        forget_cookie_email(token);
    }
    clear_session_cookie(StatusCode::NO_CONTENT)
}

/// Protected: identity is injected by `auth_middleware` as `Extension<String>`.
async fn whoami_handler(Extension(user_id): Extension<String>) -> Json<UserInfo> {
    Json(logic::whoami(&user_id))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CheckEmailExistsRequest {
    email: String,
}

/// Protected: identity gate only (outbound SMTP probing is abuse-prone, so it
/// is never offered signed-out); the check itself is identity-free.
async fn check_email_exists_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<CheckEmailExistsRequest>,
) -> Result<Json<logic::email_check::EmailCheckResult>, (StatusCode, String)> {
    let _ = user_id;
    logic::email_check::check_email_exists(&req.email)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))
}

/// Map DbError to an HTTP status: NotFound → 404, everything else 500.
fn db_status(e: &logic::DbError) -> StatusCode {
    if matches!(e, logic::DbError::NotFound(_)) {
        StatusCode::NOT_FOUND
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    }
}

/// Protected RPC: start a new chat session. Sessions are created lazily on
/// the first message; no agent identity — supervisor runs in `auto` mode.
async fn create_chat_session_handler(
    Extension(user_id): Extension<String>,
    _req: Json<CreateChatSessionRequest>,
) -> Result<Json<ChatSession>, (StatusCode, String)> {
    logic::create_chat_session(&user_id)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

/// Protected RPC: regenerate a session title via Cloudflare Workers AI
/// (3-6 words from the session's goal + final output).
async fn generate_session_title_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<GenerateSessionTitleRequest>,
) -> Result<StatusCode, (StatusCode, String)> {
    logic::generate_session_title(&user_id, req.session_id)
        .await
        .map(|_| StatusCode::NO_CONTENT)
        .map_err(|e| (db_status(&e), e.to_string()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GenerateSessionTitleRequest {
    session_id: i64,
}

/// Protected RPC: list the user's chat sessions, newest first. Defaults to the
/// active (non-archived) sidebar list; `{ "archived": true }` for the archive.
/// `query` filters by title or message content. The body is optional so an
/// empty POST lists the active sessions.
async fn list_chat_sessions_handler(
    Extension(user_id): Extension<String>,
    body: Option<Json<ListChatSessionsRequest>>,
) -> Result<Json<Vec<ChatSession>>, (StatusCode, String)> {
    let (archived, query) = match body {
        Some(Json(req)) => (req.archived.unwrap_or(false), req.query),
        None => (false, None),
    };
    logic::list_chat_sessions(&user_id, archived, query.as_deref())
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

/// Protected RPC: the most recent supervisor runs across sessions (landing
/// hero's cross-session recents), newest first. The body is optional so an
/// empty POST uses the default limit.
async fn list_recent_runs_handler(
    Extension(user_id): Extension<String>,
    body: Option<Json<ListRecentRunsRequest>>,
) -> Result<Json<Vec<RecentRun>>, (StatusCode, String)> {
    let limit = body.and_then(|Json(req)| req.limit).unwrap_or(20);
    logic::list_recent_runs(&user_id, limit)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

/// Protected RPC: rename a session (sidebar inline rename).
async fn rename_chat_session_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<RenameChatSessionRequest>,
) -> Result<Json<ChatSession>, (StatusCode, String)> {
    logic::rename_chat_session(&user_id, req.session_id, &req.title)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

/// Protected RPC: archive or restore a session.
async fn set_chat_session_archived_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<SetChatSessionArchivedRequest>,
) -> Result<Json<ChatSession>, (StatusCode, String)> {
    logic::set_chat_session_archived(&user_id, req.session_id, req.archived)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

/// Protected RPC: list a session's messages, oldest first.
async fn list_chat_messages_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<ListChatMessagesRequest>,
) -> Result<Json<Vec<ChatMessage>>, (StatusCode, String)> {
    logic::list_chat_messages(&user_id, req.session_id)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

/// Protected RPC: append a message to a session.
async fn append_chat_message_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<AppendChatMessageRequest>,
) -> Result<Json<ChatMessage>, (StatusCode, String)> {
    logic::append_chat_message(&user_id, req.session_id, &req.role, &req.content)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

/// Protected RPC: overwrite one message's content in place (the supervisor's
/// partial-plan snapshots — appended once, updated per step).
async fn update_chat_message_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<UpdateChatMessageRequest>,
) -> Result<Json<ChatMessage>, (StatusCode, String)> {
    logic::update_chat_message(&user_id, req.session_id, req.message_id, &req.content)
        .await
        .map(Json)
        .map_err(|e| (db_status(&e), e.to_string()))
}

async fn delete_chat_session_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<DeleteChatSessionRequest>,
) -> Result<StatusCode, (StatusCode, String)> {
    logic::delete_chat_session(&user_id, req.session_id)
        .await
        .map(|_| StatusCode::NO_CONTENT)
        .map_err(|e| (db_status(&e), e.to_string()))
}

/// Protected RPC: archive every session idle past the auto-archive window,
/// returning how many were archived. Idempotent — a re-run only sweeps what
/// is still stale. The sweep is maintenance, so a db failure degrades to 0
/// (logged) and the client may simply retry.
async fn archive_stale_sessions_handler(Extension(user_id): Extension<String>) -> Json<i64> {
    match logic::archive_stale_sessions(&user_id).await {
        Ok(count) => Json(count),
        Err(e) => {
            tracing::warn!(component = "chat", user = %user_id, error = %e, "archive_stale_sessions sweep failed");
            Json(0)
        }
    }
}

/// Protected RPC: load an on-device model (`.litertlm`).
#[cfg(feature = "litert")]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LocalLoadModelRequest {
    model_path: Option<String>,
    gpu: Option<bool>,
    speculative_decoding: Option<bool>,
    max_num_images: Option<i32>,
    tools_json: Option<String>,
}

#[cfg(feature = "litert")]
async fn local_load_model_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<LocalLoadModelRequest>,
) -> Result<Json<logic::local_llm::LocalModelInfo>, (StatusCode, String)> {
    let model_path = match req.model_path {
        Some(p) if !p.is_empty() => p,
        _ => {
            // Try local candidates first, then download from HuggingFace Hub.
            match logic::resolve_model_path() {
                Ok(p) => p,
                Err(_) => logic::ensure_model()
                    .await
                    .map_err(err500)?,
            }
        }
    };
    logic::local_llm::load_model(
        &user_id,
        &model_path,
        req.gpu.unwrap_or(crate::commands::default_gpu()),
        req.speculative_decoding.unwrap_or(false),
        req.max_num_images.unwrap_or(0),
        req.tools_json,
    )
    .await
    .map(Json)
    .map_err(err500)
}

/// Protected RPC: return the current on-device model status.
#[cfg(feature = "litert")]
async fn local_model_status_handler(
    Extension(_user_id): Extension<String>,
) -> Result<Json<logic::local_llm::LocalModelStatus>, (StatusCode, String)> {
    Ok(Json(logic::local_model_status()))
}

/// Protected streaming: on-device chat via SSE.
#[cfg(feature = "litert")]
#[derive(Deserialize)]
struct LocalChatRequest {
    prompt: String,
    image: Option<String>,
    audio: Option<String>,
}

#[cfg(feature = "litert")]
async fn local_chat_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<LocalChatRequest>,
) -> Sse<impl Stream<Item = Result<SseFrame, Infallible>>> {
    let s = logic::local_llm::local_chat(user_id, req.prompt, req.image, req.audio, true)
        .map(|event| Ok::<_, Infallible>(local_event_to_sse(event)));
    Sse::new(s).keep_alive(KeepAlive::default())
}

#[cfg(feature = "litert")]
fn local_event_to_sse(event: logic::local_llm::LocalChatEvent) -> SseFrame {
    use logic::local_llm::LocalChatEvent;
    let name = match &event {
        LocalChatEvent::Started => "started",
        LocalChatEvent::Token { .. } => "token",
        LocalChatEvent::Thinking { .. } => "thinking",
        LocalChatEvent::ToolCall { .. } => "toolCall",
        LocalChatEvent::ToolResult { .. } => "toolResult",
        LocalChatEvent::Finished => "finished",
        LocalChatEvent::Error { .. } => "error",
    };
    let data = serde_json::to_string(&event).unwrap_or_default();
    SseFrame::default().event(name).data(data)
}

/// Protected RPC: reset the on-device conversation history (same model).
#[cfg(feature = "litert")]
async fn local_llm_reset_handler(
    Extension(user_id): Extension<String>,
) -> Result<StatusCode, (StatusCode, String)> {
    logic::local_llm::reset_conversation(&user_id)
        .await
        .map(|_| StatusCode::NO_CONTENT)
        .map_err(err500)
}

/// Protected RPC: toggle thinking mode for subsequent on-device chats.
#[cfg(feature = "litert")]
#[derive(Deserialize)]
struct LocalSetThinkingRequest {
    enabled: bool,
}

#[cfg(feature = "litert")]
async fn local_llm_set_thinking_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<LocalSetThinkingRequest>,
) -> Result<StatusCode, (StatusCode, String)> {
    logic::local_llm::set_thinking(&user_id, req.enabled);
    Ok(StatusCode::NO_CONTENT)
}

/// Protected RPC: unload the on-device model and free all resources.
#[cfg(feature = "litert")]
async fn local_llm_unload_handler(
    Extension(user_id): Extension<String>,
) -> Result<StatusCode, (StatusCode, String)> {
    logic::local_llm::unload_model(&user_id)
        .await
        .map(|_| StatusCode::NO_CONTENT)
        .map_err(err500)
}

// ── Office document ops (feature "office") ──────────────────────────────────

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OfficeImportFileRequest {
    source_path: Option<String>,
    name: Option<String>,
    data_base64: Option<String>,
}

async fn office_import_file_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<OfficeImportFileRequest>,
) -> Result<Json<logic::office::OfficeFile>, (StatusCode, String)> {
    if req.source_path.is_some() {
        return Err((
            StatusCode::BAD_REQUEST,
            "sourcePath is only available through the desktop app".into(),
        ));
    }
    logic::import_office_file(
        &user_id,
        None,
        req.name.as_deref(),
        req.data_base64.as_deref(),
    )
    .map(Json)
    .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KnowledgeContextRequest {
    file_ids: Vec<String>,
}

async fn knowledge_context_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<KnowledgeContextRequest>,
) -> Result<Json<logic::rag::KnowledgeContext>, (StatusCode, String)> {
    logic::rag::knowledge_context(&user_id, &req.file_ids)
        .await
        .map(Json)
        .map_err(err500)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KnowledgeSearchRequest {
    session_id: i64,
    query: String,
    mode: Option<logic::rag::SearchMode>,
}

async fn knowledge_search_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<KnowledgeSearchRequest>,
) -> Result<Json<Vec<logic::rag::RagHit>>, (StatusCode, String)> {
    logic::rag::knowledge_search(user_id, req.session_id, req.query, req.mode)
        .await
        .map(Json)
        .map_err(err500)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KnowledgeForgetRequest {
    session_id: Option<i64>,
    file_ids: Vec<String>,
}

async fn knowledge_forget_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<KnowledgeForgetRequest>,
) -> Result<Json<usize>, (StatusCode, String)> {
    logic::rag::forget_file(user_id, req.session_id, req.file_ids)
        .await
        .map(Json)
        .map_err(err500)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListSessionFilesRequest {
    session_id: i64,
}

async fn list_session_files_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<ListSessionFilesRequest>,
) -> Result<Json<Vec<logic::office::OfficeFile>>, (StatusCode, String)> {
    logic::rag::list_session_files(&user_id, req.session_id)
        .await
        .map(Json)
        .map_err(err500)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OfficeIndexFileRequest {
    session_id: Option<i64>,
    file_id: String,
}

async fn office_index_file_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<OfficeIndexFileRequest>,
) -> Result<Json<usize>, (StatusCode, String)> {
    logic::rag::office_index_file(user_id, req.session_id, req.file_id)
        .await
        .map(Json)
        .map_err(err500)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KnowledgeListRequest {
    session_id: Option<i64>,
}

async fn knowledge_list_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<KnowledgeListRequest>,
) -> Result<Json<Vec<logic::rag::KnowledgeFileInfo>>, (StatusCode, String)> {
    logic::rag::knowledge_list(&user_id, req.session_id)
        .await
        .map(Json)
        .map_err(err500)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KnowledgeAddToSessionRequest {
    session_id: i64,
    file_ids: Vec<String>,
}

async fn knowledge_add_to_session_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<KnowledgeAddToSessionRequest>,
) -> Result<Json<usize>, (StatusCode, String)> {
    logic::rag::knowledge_add_to_session(&user_id, req.session_id, &req.file_ids)
        .await
        .map(Json)
        .map_err(err500)
}

async fn knowledge_backfill_media_handler(
    Extension(user_id): Extension<String>,
) -> Result<Json<Vec<logic::rag::BackfillOutcome>>, (StatusCode, String)> {
    logic::rag::knowledge_backfill_media(&user_id)
        .await
        .map(Json)
        .map_err(err500)
}

// ── SQL data-source profiles (analytics agent) ──────────────────────────────


async fn data_preview_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<FileIdRequest>,
) -> Result<Json<logic::analytics::SchemaInfo>, (StatusCode, String)> {
    logic::analytics::data_preview(&user_id, &req.file_id)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

async fn sql_profile_list_handler(
    Extension(user_id): Extension<String>,
) -> Result<Json<Vec<logic::analytics::SqlProfile>>, (StatusCode, String)> {
    logic::analytics::sql_profile_list(&user_id)
        .await
        .map(Json)
        .map_err(err500)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SqlProfileSaveRequest {
    name: String,
    source: String,
}

async fn sql_profile_save_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<SqlProfileSaveRequest>,
) -> Result<Json<logic::analytics::SqlProfile>, (StatusCode, String)> {
    logic::analytics::sql_profile_save(&user_id, &req.name, &req.source)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SqlProfileDeleteRequest {
    name: String,
}

async fn sql_profile_delete_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<SqlProfileDeleteRequest>,
) -> Result<Json<()>, (StatusCode, String)> {
    logic::analytics::sql_profile_delete(&user_id, &req.name)
        .await
        .map(Json)
        .map_err(err500)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SqlProfileTestRequest {
    name: String,
}

async fn sql_profile_test_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<SqlProfileTestRequest>,
) -> Result<Json<logic::analytics::SqlProfileTest>, (StatusCode, String)> {
    logic::analytics::sql_profile_test(&user_id, &req.name)
        .await
        .map(Json)
        .map_err(err500)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KnowledgeImportYoutubeRequest {
    url: String,
    session_id: Option<i64>,
}

async fn knowledge_import_youtube_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<KnowledgeImportYoutubeRequest>,
) -> Result<Json<logic::office::OfficeFile>, (StatusCode, String)> {
    logic::rag::knowledge_import_youtube(&user_id, req.session_id, &req.url)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}


async fn office_delete_file_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<FileIdRequest>,
) -> Result<StatusCode, (StatusCode, String)> {
    logic::rag::office_delete_file(&user_id, &req.file_id)
        .await
        .map(|_| StatusCode::NO_CONTENT)
        .map_err(err500)
}

async fn office_restore_backup_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<FileIdRequest>,
) -> Result<Json<logic::office::OfficeFile>, (StatusCode, String)> {
    logic::office::store::restore_backup(&user_id, &req.file_id)
        .map(Json)
        .map_err(err500)
}

/// Re-theme a stored deck (.html) with another template pack in place — the
/// deck viewer's template switcher. Deterministic: slides never change, only
/// the theme; no LLM call.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApplyTemplateRequest {
    file_id: String,
    template_id: String,
}

async fn office_apply_template_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<ApplyTemplateRequest>,
) -> Result<Json<logic::office::ApplyTemplateResult>, (StatusCode, String)> {
    logic::office::apply_template(&user_id, &req.file_id, &req.template_id)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))
}

async fn office_list_templates_handler() -> Json<Vec<logic::office::TemplateListing>> {
    Json(logic::office::list_templates())
}

async fn office_list_files_handler(
    Extension(user_id): Extension<String>,
) -> Result<Json<Vec<logic::office::OfficeFile>>, (StatusCode, String)> {
    logic::office::list_files(&user_id)
        .map(Json)
        .map_err(err500)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportDeliverableRequest {
    markdown: String,
    filename: String,
}

async fn export_deliverable_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<ExportDeliverableRequest>,
) -> Result<Json<logic::office::OfficeFile>, (StatusCode, String)> {
    logic::office::export_deliverable(&user_id, &req.markdown, &req.filename)
        .await
        .map(Json)
        .map_err(err500)
}


async fn office_read_document_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<FileIdRequest>,
) -> Result<Json<logic::office::ReadDocumentResult>, (StatusCode, String)> {
    let markdown = logic::office::read_document(&user_id, &req.file_id)
        .await
        .map_err(err500)?;
    Ok(Json(logic::office::ReadDocumentResult { markdown }))
}


async fn office_export_deck_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<FileIdRequest>,
) -> Result<Json<logic::office::OfficeFile>, (StatusCode, String)> {
    let deck = logic::office::export_deck_pptx(&user_id, &req.file_id)
        .map_err(err500)?;
    Ok(Json(deck))
}


async fn office_export_deck_html_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<FileIdRequest>,
) -> Result<Json<logic::office::OfficeFile>, (StatusCode, String)> {
    let file = logic::office::render_deck_html(&user_id, &req.file_id)
        .await
        .map_err(err500)?;
    Ok(Json(file))
}


async fn office_read_deck_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<FileIdRequest>,
) -> Result<Json<logic::office::ReadDeckResult>, (StatusCode, String)> {
    let deck = logic::office::read_deck(&user_id, &req.file_id)
        .map_err(err500)?;
    Ok(Json(deck))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OfficeExportFileRequest {
    file_id: String,
    dest_path: Option<String>,
}

async fn office_export_file_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<OfficeExportFileRequest>,
) -> Result<Json<std::collections::HashMap<String, String>>, (StatusCode, String)> {
    if req.dest_path.is_some() {
        return Err((
            StatusCode::BAD_REQUEST,
            "destPath is only available through the desktop app".into(),
        ));
    }
    logic::office::export_file(&user_id, &req.file_id, None)
        .map(|path| {
            Json(std::collections::HashMap::from([(
                "path".to_string(),
                path,
            )]))
        })
        .map_err(err500)
}

async fn office_capabilities_handler(
    Extension(user_id): Extension<String>,
) -> Json<logic::office::OfficeCapabilities> {
    let _ = &user_id;
    Json(logic::office::capabilities())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OfficeExportDocumentRequest {
    markdown: String,
    format: String,
}

async fn office_export_document_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<OfficeExportDocumentRequest>,
) -> Result<Response, (StatusCode, String)> {
    let _ = &user_id;
    let bytes = logic::office::export_markdown(&req.markdown, &req.format)
        .map_err(err500)?;
    let (content_type, ext) = match req.format.to_ascii_lowercase().as_str() {
        "xlsx" => (
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            "xlsx",
        ),
        "pptx" => (
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            "pptx",
        ),
        _ => (
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "docx",
        ),
    };
    let cd = format!("attachment; filename=\"kawai-export.{ext}\"");
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CONTENT_DISPOSITION, cd)
        .body(axum::body::Body::from(bytes))
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("response build: {e}")))
}


async fn office_read_file_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<FileIdRequest>,
) -> Result<Json<logic::office::ReadFileResult>, (StatusCode, String)> {
    logic::office::read_file_b64(&user_id, &req.file_id)
        .map(Json)
        .map_err(err500)
}

/// Web twin of `office_read_thumbnail` — the downscaled JPEG preview a result
/// grid renders per tile instead of the document's full bytes.
async fn office_read_thumbnail_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<FileIdRequest>,
) -> Result<Json<logic::office::ReadFileResult>, (StatusCode, String)> {
    logic::office::read_thumbnail_b64(&user_id, &req.file_id)
        .map(Json)
        .map_err(err500)
}

async fn tauri_open_file_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<FileIdRequest>,
) -> Result<Json<String>, (StatusCode, String)> {
    logic::office::file_path(&user_id, &req.file_id)
        .map(Json)
        .map_err(err500)
}

// ── CodeGraph bridge (feature `codegraph` → sidecar, `codegraph-native` → native) ─
// Always compiled so the router is static; inner dispatch is cfg-gated.

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodegraphExploreRequest {
    query: String,
    project_path: Option<String>,
}
async fn codegraph_explore_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<CodegraphExploreRequest>,
) -> Result<Json<logic::codegraph::CodegraphExploreResult>, (StatusCode, String)> {
    logic::codegraph::codegraph_explore(&user_id, req.query, req.project_path)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::NOT_IMPLEMENTED, e.to_string()))
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodegraphStatusRequest {
    project_path: Option<String>,
}
async fn codegraph_status_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<CodegraphStatusRequest>,
) -> Result<Json<logic::codegraph::CodegraphStatusResult>, (StatusCode, String)> {
    logic::codegraph::codegraph_status(&user_id, req.project_path)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::NOT_IMPLEMENTED, e.to_string()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodeSetWorkspaceRequest {
    path: String,
}
async fn code_set_workspace_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<CodeSetWorkspaceRequest>,
) -> Result<Json<logic::code::CodeWorkspaceState>, (StatusCode, String)> {
    logic::code::code_set_workspace(&user_id, &req.path)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))
}
async fn code_get_workspace_handler(
    Extension(user_id): Extension<String>,
) -> Result<Json<logic::code::CodeWorkspaceState>, (StatusCode, String)> {
    logic::code::code_get_workspace(&user_id)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}
async fn codegraph_is_available_handler() -> Json<bool> {
    Json(logic::codegraph::codegraph_is_available().await)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodegraphInitRequest {
    project_path: Option<String>,
}
async fn codegraph_init_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<CodegraphInitRequest>,
) -> Result<Json<logic::codegraph::CodegraphStatusResult>, (StatusCode, String)> {
    logic::codegraph::codegraph_init(&user_id, req.project_path)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::NOT_IMPLEMENTED, e.to_string()))
}

// ── GraphRAG ops (feature "graph") ────────────────────────────────────────
// Always compiled so the router is static; inner dispatch is cfg-gated.

async fn graph_index_file_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<FileIdRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let (n, e) = logic::graph::graph_index_file(user_id, req.file_id)
        .await
        .map_err(err500)?;
    Ok(Json(serde_json::json!({"nodes": n, "edges": e})))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphIndexTextRequest {
    file_id: String,
    text: String,
}
async fn graph_index_text_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<GraphIndexTextRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let (n, e) = logic::graph::graph_index_text(&user_id, &req.file_id, &req.text)
        .await
        .map_err(err500)?;
    Ok(Json(serde_json::json!({"nodes": n, "edges": e})))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphSearchRequest {
    query: String,
    mode: Option<String>,
    limit: Option<usize>,
}
async fn graph_search_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<GraphSearchRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let m = logic::graph::GraphSearchMode::parse(req.mode.as_deref());
    let hits = logic::graph::graph_search(user_id, req.query, Some(m), req.limit)
        .await
        .map_err(err500)?;
    Ok(Json(
        serde_json::to_value(hits).unwrap_or(serde_json::Value::Array(vec![])),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphListRequest {
    limit: Option<usize>,
}
async fn graph_list_handler(
    Extension(user_id): Extension<String>,
    body: Option<Json<GraphListRequest>>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let lim = body.and_then(|Json(r)| r.limit);
    let (nodes, edges) = logic::graph::graph_list(&user_id, lim)
        .await
        .map_err(err500)?;
    Ok(Json(serde_json::json!({"nodes": nodes, "edges": edges})))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphForgetRequest {
    file_ids: Vec<String>,
}
async fn graph_forget_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<GraphForgetRequest>,
) -> Result<Json<usize>, (StatusCode, String)> {
    logic::graph::graph_forget(&user_id, req.file_ids)
        .await
        .map(Json)
        .map_err(err500)
}

async fn graph_stats_handler(
    Extension(user_id): Extension<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let stats = logic::graph::graph_stats(&user_id)
        .await
        .map_err(err500)?;
    Ok(Json(
        serde_json::to_value(stats).unwrap_or(serde_json::json!({})),
    ))
}







/// ── QRIS top-up ─────────────────────────────────────────────────────────────
/// Auth-required thin proxies sharing `logic::topup` with the Tauri commands.
/// The worker bearer here is the RAW `kawai_session` cookie value (the
/// Ed25519 token) read straight from the request headers; the middleware
/// still only resolves it to the email extension, unchanged.
fn cookie_bearer(headers: &HeaderMap) -> Result<String, (StatusCode, String)> {
    headers
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| extract_cookie(s, SESSION_COOKIE))
        .map(str::to_string)
        .ok_or_else(|| (StatusCode::UNAUTHORIZED, "no session".to_string()))
}

async fn topup_qris_preview_handler(
    headers: HeaderMap,
) -> Result<Json<logic::topup::Preview>, (StatusCode, String)> {
    let token = cookie_bearer(&headers)?;
    logic::topup::topup_qris_preview(&token)
        .await
        .map(Json)
        .map_err(err500)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TopupQrisClaimRequest {
    amount: i64,
}

async fn topup_qris_claim_handler(
    headers: HeaderMap,
    Json(req): Json<TopupQrisClaimRequest>,
) -> Result<Json<logic::topup::Claim>, (StatusCode, String)> {
    let token = cookie_bearer(&headers)?;
    logic::topup::topup_qris_claim(&token, req.amount)
        .await
        .map(Json)
        .map_err(err500)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TopupQrisStatusRequest {
    tx_id: String,
}

async fn topup_qris_status_handler(
    headers: HeaderMap,
    Json(req): Json<TopupQrisStatusRequest>,
) -> Result<Json<Option<logic::topup::Status>>, (StatusCode, String)> {
    let token = cookie_bearer(&headers)?;
    logic::topup::topup_qris_status(&token, &req.tx_id)
        .await
        .map(Json)
        .map_err(err500)
}

async fn topup_qris_active_handler(
    headers: HeaderMap,
) -> Result<Json<Option<logic::topup::Claim>>, (StatusCode, String)> {
    let token = cookie_bearer(&headers)?;
    logic::topup::topup_qris_active(&token)
        .await
        .map(Json)
        .map_err(err500)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TopupQrisCancelRequest {
    tx_id: String,
}

async fn topup_qris_cancel_handler(
    headers: HeaderMap,
    Json(req): Json<TopupQrisCancelRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let token = cookie_bearer(&headers)?;
    logic::topup::topup_qris_cancel(&token, &req.tx_id)
        .await
        .map(|_| Json(serde_json::json!({ "cancelled": true })))
        .map_err(err500)
}

async fn topup_balance_handler(
    user: Extension<String>,
    headers: HeaderMap,
) -> Result<Json<logic::topup::Balance>, (StatusCode, String)> {
    let token = cookie_bearer(&headers)?;
    // Cached variant: refresh the offline snapshot on every real read (see
    // the desktop twin in commands.rs).
    logic::topup::topup_balance_cached(&user.0, &token)
        .await
        .map(Json)
        .map_err(err500)
}

/// Balance ledger history (no body — the op takes no args, like
/// `topup_qris_preview`).
async fn topup_history_handler(
    headers: HeaderMap,
) -> Result<Json<logic::topup::History>, (StatusCode, String)> {
    let token = cookie_bearer(&headers)?;
    logic::topup::topup_history(&token)
        .await
        .map(Json)
        .map_err(err500)
}

/// Redeem a single-use voucher code for tokens (Top Up page card).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TopupVoucherRedeemRequest {
    code: String,
}

async fn topup_voucher_redeem_handler(
    headers: HeaderMap,
    Json(req): Json<TopupVoucherRedeemRequest>,
) -> Result<Json<logic::topup::VoucherRedeem>, (StatusCode, String)> {
    let token = cookie_bearer(&headers)?;
    logic::topup::topup_voucher_redeem(&token, &req.code)
        .await
        .map(Json)
        .map_err(err500)
}

// ── IAP top-up (Google Play Billing — release-android-play build) ───────────
// Same thin proxies as the Tauri commands; the web build never enables the
// `iap` feature, so `topup_iap_available` answers false here. Kept for the
// one-op-both-wrappers invariant (and in case a future storefront reuses the
// same verify+credit lane).

async fn topup_iap_available_handler(
    user: Extension<String>,
) -> Json<logic::topup::IapAvailable> {
    Json(logic::topup::iap_available(&user.0))
}

async fn topup_iap_products_handler(
    headers: HeaderMap,
) -> Result<Json<logic::topup::IapProducts>, (StatusCode, String)> {
    let token = cookie_bearer(&headers)?;
    logic::topup::topup_iap_products(&token)
        .await
        .map(Json)
        .map_err(err500)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TopupIapRedeemRequest {
    product_id: String,
    purchase_token: String,
    order_id: String,
}

async fn topup_iap_redeem_handler(
    headers: HeaderMap,
    Json(req): Json<TopupIapRedeemRequest>,
) -> Result<Json<logic::topup::IapRedeem>, (StatusCode, String)> {
    let token = cookie_bearer(&headers)?;
    logic::topup::topup_iap_redeem(&token, &req.product_id, &req.purchase_token, &req.order_id)
        .await
        .map(Json)
        .map_err(err500)
}

// ── App self-update (Android builds; sideload + Play channels) ─────────────
// One-op-both-wrappers parity with commands.rs. The web build never drives
// the Android updater, so the Cargo manifest version is the honest
// `current_version` here (tauri.conf.json only rides the app bundles); the
// download route serves the same sha256-verified events minus the installer
// hand-off, which is a JNI concern that cannot exist in a server process.

async fn update_check_handler(
) -> Result<Json<Option<logic::update::UpdateInfo>>, (StatusCode, String)> {
    logic::update::check_update(env!("CARGO_PKG_VERSION"))
        .await
        .map(Json)
        .map_err(err500)
}

async fn update_download_and_install_handler(
) -> Sse<impl Stream<Item = Result<SseFrame, Infallible>>> {
    let stream = match logic::update::check_update(env!("CARGO_PKG_VERSION")).await {
        Ok(Some(info)) => {
            let dest = logic::update::apk_path(&info.version);
            logic::update::download_stream(info, dest).left_stream()
        }
        no_update => futures_util::stream::once(async move {
            logic::update::UpdateEvent::Error {
                message: match no_update {
                    Ok(None) => "already up to date".to_string(),
                    Err(message) => message,
                    Ok(Some(_)) => unreachable!(),
                },
            }
        })
        .right_stream(),
    };
    Sse::new(stream.map(|event| Ok::<_, Infallible>(update_event_to_sse(event))))
}

fn update_event_to_sse(event: logic::update::UpdateEvent) -> SseFrame {
    use logic::update::UpdateEvent;
    let name = match &event {
        UpdateEvent::Progress { .. } => "progress",
        UpdateEvent::Finished { .. } => "finished",
        UpdateEvent::Error { .. } => "error",
    };
    let data = serde_json::to_string(&event).unwrap_or_default();
    SseFrame::default().event(name).data(data)
}

async fn update_open_store_handler() -> Json<String> {
    Json(logic::update::STORE_URL.to_string())
}

// ── Civitai image generation (Generator panel) ─────────────────────────────
// Auth-required thin proxies sharing `logic::civitai` with the Tauri
// commands. The API key is vault-baked; generate binds the middleware's
// user id (Buzz spend + office store writes).

async fn civitai_api_key_status_handler(
) -> Json<logic::civitai::ApiKeyStatus> {
    Json(logic::civitai::civitai_api_key_status())
}

#[derive(Debug, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct CivitaiPromptAuditBody {
    prompt: String,
    #[serde(default)]
    negative_prompt: Option<String>,
}

async fn civitai_prompt_audit_handler(
    Json(body): Json<CivitaiPromptAuditBody>,
) -> Json<logic::civitai::CivitaiPromptAudit> {
    Json(logic::civitai::civitai_prompt_audit(
        body.prompt,
        body.negative_prompt,
    ))
}

async fn civitai_model_covers_handler(
) -> Result<Json<Vec<logic::civitai::ModelCover>>, (StatusCode, String)> {
    logic::civitai::civitai_model_covers()
        .await
        .map(Json)
        .map_err(err500)
}

async fn civitai_video_template_gallery_handler(
) -> Result<Json<Vec<logic::civitai::VideoTemplatePreset>>, (StatusCode, String)> {
    logic::civitai::civitai_video_template_gallery()
        .await
        .map(Json)
        .map_err(err500)
}

async fn civitai_music_template_gallery_handler(
) -> Result<Json<Vec<logic::civitai::MusicTemplatePreset>>, (StatusCode, String)> {
    logic::civitai::civitai_music_template_gallery()
        .await
        .map(Json)
        .map_err(err500)
}

async fn civitai_template_gallery_handler(
) -> Result<Json<Vec<logic::civitai::TemplatePreset>>, (StatusCode, String)> {
    logic::civitai::civitai_template_gallery()
        .await
        .map(Json)
        .map_err(err500)
}

async fn civitai_search_models_handler(
    Json(args): Json<logic::civitai::SearchModelsArgs>,
) -> Result<Json<logic::civitai::SearchModelPage>, (StatusCode, String)> {
    logic::civitai::civitai_search_models(args)
        .await
        .map(Json)
        .map_err(err500)
}

async fn civitai_generate_handler(
    Extension(user_id): Extension<String>,
    headers: HeaderMap,
    Json(params): Json<civitai::ImageGenParams>,
) -> Result<Json<Vec<logic::civitai::SavedImage>>, (StatusCode, String)> {
    let token = cookie_bearer(&headers)?;
    logic::civitai::civitai_generate(&user_id, &token, params)
        .await
        .map(Json)
        .map_err(err500)
}

// ── Civitai VIDEO generation (workflows API) ───────────────────────────────
// Same four ops as the Tauri commands; status/fetch are user-bound where
// they touch the office store, cost/submit only spend the baked account.

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CivitaiVideoStatusRequest {
    workflow_id: String,
    #[serde(default)]
    wait_secs: Option<u64>,
}

async fn civitai_video_cost_handler(
    Json(req): Json<logic::civitai::VideoGenRequest>,
) -> Result<Json<logic::civitai::VideoCostView>, (StatusCode, String)> {
    logic::civitai::civitai_video_cost(req)
        .await
        .map(Json)
        .map_err(err500)
}

async fn civitai_video_submit_handler(
    Extension(user_id): Extension<String>,
    headers: HeaderMap,
    Json(req): Json<logic::civitai::VideoGenRequest>,
) -> Result<Json<logic::civitai::VideoSubmitView>, (StatusCode, String)> {
    let token = cookie_bearer(&headers)?;
    logic::civitai::civitai_video_submit(&user_id, &token, req)
        .await
        .map(Json)
        .map_err(err500)
}

async fn civitai_video_status_handler(
    Json(req): Json<CivitaiVideoStatusRequest>,
) -> Result<Json<logic::civitai::VideoStatusView>, (StatusCode, String)> {
    logic::civitai::civitai_video_status(req.workflow_id, req.wait_secs)
        .await
        .map(Json)
        .map_err(err500)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CivitaiVideoFetchRequest {
    workflow_id: String,
    video_url: String,
    #[serde(default)]
    thumbnail_url: Option<String>,
    #[serde(default)]
    additional_urls: Vec<String>,
}

async fn civitai_video_fetch_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<CivitaiVideoFetchRequest>,
) -> Result<Json<logic::civitai::SavedVideo>, (StatusCode, String)> {
    logic::civitai::civitai_video_fetch(
        &user_id,
        req.workflow_id,
        req.video_url,
        req.thumbnail_url,
        req.additional_urls,
    )
    .await
    .map(Json)
    .map_err(err500)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CivitaiVideoCancelRequest {
    workflow_id: String,
}

async fn civitai_video_cancel_handler(
    Json(req): Json<CivitaiVideoCancelRequest>,
) -> Result<Json<()>, (StatusCode, String)> {
    logic::civitai::civitai_video_cancel(req.workflow_id)
        .await
        .map(Json)
        .map_err(err500)
}

// ── Civitai MUSIC generation (txt2music) — same 4-op shape ─────────────────
// Cancel reuses `civitai_video_cancel` — it is workflow-generic (a PUT on
// the workflow id), the engine does not matter.

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CivitaiMusicStatusRequest {
    workflow_id: String,
    #[serde(default)]
    wait_secs: Option<u64>,
}

async fn civitai_music_cost_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<logic::civitai::MusicGenRequest>,
) -> Result<Json<logic::civitai::VideoCostView>, (StatusCode, String)> {
    logic::civitai::civitai_music_cost(&user_id, req)
        .await
        .map(Json)
        .map_err(err500)
}

async fn civitai_music_submit_handler(
    Extension(user_id): Extension<String>,
    headers: HeaderMap,
    Json(req): Json<logic::civitai::MusicGenRequest>,
) -> Result<Json<logic::civitai::MusicSubmitView>, (StatusCode, String)> {
    let token = cookie_bearer(&headers)?;
    logic::civitai::civitai_music_submit(&user_id, &token, req)
        .await
        .map(Json)
        .map_err(err500)
}

async fn civitai_music_status_handler(
    Json(req): Json<CivitaiMusicStatusRequest>,
) -> Result<Json<logic::civitai::MusicStatusView>, (StatusCode, String)> {
    logic::civitai::civitai_music_status(req.workflow_id, req.wait_secs)
        .await
        .map(Json)
        .map_err(err500)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CivitaiMusicFetchRequest {
    workflow_id: String,
    audio_url: String,
}

async fn civitai_music_fetch_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<CivitaiMusicFetchRequest>,
) -> Result<Json<logic::civitai::SavedAudio>, (StatusCode, String)> {
    logic::civitai::civitai_music_fetch(&user_id, req.workflow_id, req.audio_url)
        .await
        .map(Json)
        .map_err(err500)
}

// ── Civitai 3D MODEL generation (polyGen) — same 4-op shape ────────────────
// Cancel reuses `civitai_video_cancel` — workflow-generic, same as music.

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CivitaiModel3dStatusRequest {
    workflow_id: String,
    #[serde(default)]
    wait_secs: Option<u64>,
}

async fn civitai_model3d_cost_handler(
    Json(req): Json<logic::civitai::Model3dGenRequest>,
) -> Result<Json<logic::civitai::VideoCostView>, (StatusCode, String)> {
    logic::civitai::civitai_model3d_cost(req)
        .await
        .map(Json)
        .map_err(err500)
}

async fn civitai_model3d_submit_handler(
    Extension(user_id): Extension<String>,
    headers: HeaderMap,
    Json(req): Json<logic::civitai::Model3dGenRequest>,
) -> Result<Json<logic::civitai::VideoSubmitView>, (StatusCode, String)> {
    let token = cookie_bearer(&headers)?;
    logic::civitai::civitai_model3d_submit(&user_id, &token, req)
        .await
        .map(Json)
        .map_err(err500)
}

async fn civitai_model3d_status_handler(
    Json(req): Json<CivitaiModel3dStatusRequest>,
) -> Result<Json<logic::civitai::Model3dStatusView>, (StatusCode, String)> {
    logic::civitai::civitai_model3d_status(req.workflow_id, req.wait_secs)
        .await
        .map(Json)
        .map_err(err500)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CivitaiModel3dFetchRequest {
    workflow_id: String,
    model_url: String,
    #[serde(default)]
    model_format: Option<String>,
    #[serde(default)]
    fbx_url: Option<String>,
    #[serde(default)]
    fbx_format: Option<String>,
    #[serde(default)]
    preview_url: Option<String>,
    #[serde(default)]
    extra_urls: Vec<logic::civitai::Model3dVariantView>,
}

async fn civitai_model3d_fetch_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<CivitaiModel3dFetchRequest>,
) -> Result<Json<logic::civitai::SavedModel3d>, (StatusCode, String)> {
    logic::civitai::civitai_model3d_fetch(
        &user_id,
        req.workflow_id,
        req.model_url,
        req.model_format,
        req.fbx_url,
        req.fbx_format,
        req.preview_url,
        req.extra_urls,
    )
    .await
    .map(Json)
    .map_err(err500)
}

// ── Generation history (Generator panel, all Civitai lanes) ────────────────
// Auth-required thin proxies sharing `logic::generation_history` /
// `logic::generation_job_delete` with the Tauri commands.

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GenerationHistoryRequest {
    #[serde(default)]
    lane: Option<String>,
    #[serde(default)]
    limit: Option<i64>,
    #[serde(default)]
    offset: Option<i64>,
}

async fn generation_history_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<GenerationHistoryRequest>,
) -> Result<Json<Vec<logic::generation_jobs::GenerationJob>>, (StatusCode, String)> {
    logic::generation_history(&user_id, req.lane, req.limit, req.offset)
        .await
        .map(Json)
        .map_err(err500)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GenerationJobDeleteRequest {
    job_id: String,
}

async fn generation_job_delete_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<GenerationJobDeleteRequest>,
) -> Result<Json<bool>, (StatusCode, String)> {
    logic::generation_job_delete(&user_id, &req.job_id)
        .await
        .map(Json)
        .map_err(err500)
}

// ── Connector (third-party OAuth via Composio) ─────────────────────────────
// Auth-required thin proxies sharing `logic::connector` with the Tauri
// commands; the user id rides the auth middleware's Extension.

async fn connector_list_connections_handler(
    Extension(user_id): Extension<String>,
) -> Result<Json<Vec<logic::connector::Connection>>, (StatusCode, String)> {
    logic::connector::list_connections(&user_id)
        .await
        .map(Json)
        .map_err(err500)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConnectorConnectRequest {
    toolkit: String,
}

async fn connector_connect_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<ConnectorConnectRequest>,
) -> Result<Json<logic::connector::ConnectStart>, (StatusCode, String)> {
    logic::connector::connect(&user_id, &req.toolkit)
        .await
        .map(Json)
        .map_err(err500)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConnectorPollRequest {
    connection_id: String,
}

async fn connector_poll_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<ConnectorPollRequest>,
) -> Result<Json<logic::connector::Connection>, (StatusCode, String)> {
    logic::connector::poll(&user_id, &req.connection_id)
        .await
        .map(Json)
        .map_err(err500)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConnectorDisconnectRequest {
    connection_id: String,
}

async fn connector_disconnect_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<ConnectorDisconnectRequest>,
) -> Result<Json<()>, (StatusCode, String)> {
    logic::connector::disconnect(&user_id, &req.connection_id)
        .await
        .map(Json)
        .map_err(err500)
}

/// Web no-op: the browser opens the OAuth redirect itself (window/popup), so
/// there is nothing to open server-side. Exists purely so the frontend's
/// `call("connector_open_url", …)` never errors on the web transport.
async fn connector_open_url_handler() -> Json<()> {
    Json(())
}

/// Reads the `kawai_session` cookie (the signed-in email) and injects it as a
/// request extension. 401 on missing/foreign cookie. Uses
/// `from_fn` (state `()`), so it composes with a `Router<()>`.
async fn auth_middleware(mut req: Request, next: Next) -> Response {
    let token = req
        .headers()
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| extract_cookie(s, SESSION_COOKIE))
        .map(str::to_string);
    let Some(token) = token else {
        return error_response(StatusCode::UNAUTHORIZED, "no session");
    };
    // The cookie carries the Ed25519 bearer token; resolve it to the user
    // email through the shared cached resolver. Every protected request used
    // to call the auth worker directly — a network hop per call, parked on a
    // runtime worker via `block_in_place` + `Handle::block_on`. The resolver
    // is already async, so just await it: cache hit = no network at all.
    //
    // 401 is reserved for "the worker rejected this bearer". An unreachable
    // worker answers 503 instead: the session is unknown, not invalid, and
    // 401 would sign every browser out for the duration of a worker outage.
    let email = match resolve_cookie_email(&token).await {
        CookieIdentity::Verified(email) => email,
        CookieIdentity::Rejected => {
            return error_response(StatusCode::UNAUTHORIZED, "invalid or expired session");
        }
        CookieIdentity::Unreachable => {
            return error_response(
                StatusCode::SERVICE_UNAVAILABLE,
                "auth server unreachable — retry shortly",
            );
        }
    };
    req.extensions_mut().insert(email);
    next.run(req).await
}

fn error_response(status: StatusCode, msg: &str) -> Response {
    let mut resp = Json(ErrorResponse {
        error: msg.to_string(),
    })
    .into_response();
    *resp.status_mut() = status;
    resp
}

fn extract_cookie<'a>(header_value: &'a str, name: &str) -> Option<&'a str> {
    let prefix = format!("{name}=");
    header_value
        .split(';')
        .map(str::trim)
        .find_map(|pair| pair.strip_prefix(&prefix).map(|v| v.trim()))
}

fn event_to_sse(event: ActivityEvent) -> SseFrame {
    let name = match &event {
        ActivityEvent::Started { .. } => "started",
        ActivityEvent::Progress { .. } => "progress",
        ActivityEvent::Finished => "finished",
        ActivityEvent::Error { .. } => "error",
    };
    let data = serde_json::to_string(&event).unwrap_or_default();
    SseFrame::default().event(name).data(data)
}

/// Build the router. `public` holds ops that don't need auth (and the login
/// endpoints); `protected` sits behind `auth_middleware`.
pub fn router(dist_dir: PathBuf) -> Router {
    let public = Router::new()
        .route("/api/greet", post(greet_handler))
        .route("/api/list_agents", post(list_agents_handler))
        .route("/api/generate_activity", post(generate_activity_handler))
        .route("/api/logout", post(logout_handler))
        .route("/api/check_monad_balance", post(check_monad_balance_handler))
        .route("/api/monad_chain_status", post(monad_chain_status_handler))
        .route("/api/get_token_balance", post(get_token_balance_handler))
        .route("/api/get_token_info", post(get_token_info_handler))
        .route("/api/estimate_gas", post(estimate_gas_handler))
        .route("/api/auth_sign_up", post(auth_sign_up_handler))
        .route("/api/auth_sign_in", post(auth_sign_in_handler))
        .route("/api/auth_send_code", post(auth_send_code_handler))
        .route("/api/auth_verify_code", post(auth_verify_code_handler))
        .route("/api/auth_reset_request", post(auth_reset_request_handler))
        .route("/api/auth_reset_confirm", post(auth_reset_confirm_handler))
        .route("/api/auth_delete_account", post(auth_delete_account_handler));

    let protected = Router::new()
        .route("/api/whoami", post(whoami_handler))
        .route("/api/report_ai_output", post(report_ai_output_handler))
        .route("/api/check_email_exists", post(check_email_exists_handler))
        .route(
            "/api/create_chat_session",
            post(create_chat_session_handler),
        )
        .route("/api/list_chat_sessions", post(list_chat_sessions_handler))
        .route("/api/code_set_workspace", post(code_set_workspace_handler))
        .route("/api/code_get_workspace", post(code_get_workspace_handler))
        .route("/api/list_recent_runs", post(list_recent_runs_handler))
        .route(
            "/api/rename_chat_session",
            post(rename_chat_session_handler),
        )
        .route(
            "/api/set_chat_session_archived",
            post(set_chat_session_archived_handler),
        )
        .route("/api/list_chat_messages", post(list_chat_messages_handler))
        .route(
            "/api/append_chat_message",
            post(append_chat_message_handler),
        )
        .route(
            "/api/update_chat_message",
            post(update_chat_message_handler),
        )
        .route(
            "/api/delete_chat_session",
            post(delete_chat_session_handler),
        )
        .route(
            "/api/archive_stale_sessions",
            post(archive_stale_sessions_handler),
        )
        .route("/api/skill_create", post(skill_create_handler))
        .route("/api/skill_list", post(skill_list_handler))
        .route("/api/skill_get", post(skill_get_handler))
        .route("/api/skill_update", post(skill_update_handler))
        .route("/api/skill_delete", post(skill_delete_handler))
        .route("/api/memory_create", post(memory_create_handler))
        .route("/api/memory_location_sync", post(memory_location_sync_handler))
        .route("/api/memory_list", post(memory_list_handler))
        .route("/api/memory_update", post(memory_update_handler))
        .route("/api/memory_delete", post(memory_delete_handler))
        .route("/api/experience_list", post(experience_list_handler))
        .route("/api/experience_delete", post(experience_delete_handler))
        .route("/api/onboarding_status", post(onboarding_status_handler))
        .route("/api/onboarding_skip", post(onboarding_skip_handler))
        .route("/api/onboarding_reset", post(onboarding_reset_handler))
        .route("/api/onboarding_import_document", post(onboarding_import_document_handler))
        .route("/api/onboarding_run", post(onboarding_run_handler))
        .route("/api/facet_list", post(facet_list_handler))
        .route("/api/facet_pin", post(facet_pin_handler))
        .route("/api/facet_forget", post(facet_forget_handler))
        .route("/api/facet_reset_non_pinned", post(facet_reset_handler))
        .route("/api/memory_extract", post(memory_extract_handler))
        .route("/api/memory_search", post(memory_search_handler))
        .route("/api/memory_consolidate", post(memory_consolidate_handler))
        .route("/api/memory_graph_search", post(memory_graph_search_handler))
        .route("/api/memory_graph_export", post(memory_graph_export_handler))
        .route("/api/memory_scene_extract", post(memory_scene_extract_handler))
        .route("/api/memory_scene_list", post(memory_scene_list_handler))
        .route("/api/memory_persona_generate", post(memory_persona_generate_handler))
        .route("/api/memory_persona_get", post(memory_persona_get_handler))
        // QRIS top-up — op name = path segment,
        // the same 7 ops as the Tauri commands (POST on both transports).
        .route("/api/topup_qris_preview", post(topup_qris_preview_handler))
        .route("/api/topup_qris_claim", post(topup_qris_claim_handler))
        .route("/api/topup_qris_status", post(topup_qris_status_handler))
        .route("/api/topup_qris_active", post(topup_qris_active_handler))
        .route("/api/topup_qris_cancel", post(topup_qris_cancel_handler))
        .route("/api/topup_balance", post(topup_balance_handler))
        .route("/api/topup_history", post(topup_history_handler))

        // Voucher top-up (kode sekali-pakai) — single redeem op (POST on
        // both transports); admin ops CLI-only.
        .route("/api/topup_voucher_redeem", post(topup_voucher_redeem_handler))
        .route("/api/topup_iap_available", post(topup_iap_available_handler))
        .route("/api/topup_iap_products", post(topup_iap_products_handler))
        .route("/api/topup_iap_redeem", post(topup_iap_redeem_handler))
        // App self-update (Android builds): one-op-both-wrappers parity with
        // commands.rs. Protected like everything non-auth-UI.
        .route("/api/update_check", post(update_check_handler))
        .route("/api/update_download_and_install", post(update_download_and_install_handler))
        .route("/api/update_open_store", post(update_open_store_handler))
        // Civitai image generation (Generator panel) — same 2 ops as the
        // Tauri commands (POST on both transports); the API key is
        // vault-baked, no key management surface.
        .route("/api/civitai_api_key_status", post(civitai_api_key_status_handler))
        .route("/api/civitai_prompt_audit", post(civitai_prompt_audit_handler))
        .route("/api/civitai_model_covers", post(civitai_model_covers_handler))
        .route("/api/civitai_template_gallery", post(civitai_template_gallery_handler))
        .route("/api/civitai_music_template_gallery", post(civitai_music_template_gallery_handler))
        .route("/api/civitai_video_template_gallery", post(civitai_video_template_gallery_handler))
        .route("/api/civitai_search_models", post(civitai_search_models_handler))
        .route("/api/civitai_generate", post(civitai_generate_handler))
        .route("/api/civitai_video_cost", post(civitai_video_cost_handler))
        .route("/api/civitai_video_submit", post(civitai_video_submit_handler))
        .route("/api/civitai_video_status", post(civitai_video_status_handler))
        .route("/api/civitai_video_cancel", post(civitai_video_cancel_handler))
        .route("/api/civitai_video_fetch", post(civitai_video_fetch_handler))
        .route("/api/civitai_music_cost", post(civitai_music_cost_handler))
        .route("/api/civitai_music_submit", post(civitai_music_submit_handler))
        .route("/api/civitai_music_status", post(civitai_music_status_handler))
        .route("/api/civitai_music_fetch", post(civitai_music_fetch_handler))
        .route("/api/civitai_model3d_cost", post(civitai_model3d_cost_handler))
        .route("/api/civitai_model3d_submit", post(civitai_model3d_submit_handler))
        .route("/api/civitai_model3d_status", post(civitai_model3d_status_handler))
        .route("/api/civitai_model3d_fetch", post(civitai_model3d_fetch_handler))
        // Generation history (Generator panel) — source of truth for the
        // results strip on every transport.
        .route("/api/generation_history", post(generation_history_handler))
        .route("/api/generation_job_delete", post(generation_job_delete_handler))
        // Connector (third-party OAuth via Composio) — same 4 ops as the
        // Tauri commands (POST on both transports).
        .route("/api/connector_list_connections", post(connector_list_connections_handler))
        .route("/api/connector_connect", post(connector_connect_handler))
        .route("/api/connector_poll", post(connector_poll_handler))
        .route("/api/connector_disconnect", post(connector_disconnect_handler))
        .route("/api/connector_open_url", post(connector_open_url_handler))
        ;

    #[cfg(feature = "litert")]
    let protected = protected
        .route("/api/local_load_model", post(local_load_model_handler))
        .route("/api/local_model_status", post(local_model_status_handler))
        .route("/api/local_chat", post(local_chat_handler))
        .route("/api/local_llm_reset", post(local_llm_reset_handler))
        .route(
            "/api/local_llm_set_thinking",
            post(local_llm_set_thinking_handler),
        )
        .route("/api/local_llm_unload", post(local_llm_unload_handler))
        ;


    #[cfg(feature = "litert")]
    let protected = protected.route(
        "/api/execute_supervisor_plan",
        post(execute_supervisor_plan_handler),
    )
    .route(
        "/api/ask_about_step_result",
        post(ask_about_step_result_handler),
    )
    .route(
        "/api/respond_supervisor_confirmation",
        post(respond_supervisor_confirmation_handler),
    )
    .route(
        "/api/list_pending_approvals",
        post(list_pending_approvals_handler),
    )
    .route("/api/resume_supervisor_run", post(resume_supervisor_run_handler))
    .route("/api/plan_task", post(plan_task_handler))
    .route("/api/run_stock_research", post(run_stock_research_handler))
    .route("/api/supervisor_step_output", post(supervisor_step_output_handler))
    .route("/api/run_youtube_analysis", post(run_youtube_analysis_handler));

    // Futures Risk Audit (fixed pipeline over the user's open positions) +
    // the other fixed pipelines. Each route carries the SAME feature gate as
    // its handler: one shared gate would drop routes that its features don't
    // cover (or reference handlers that were compiled out).
    #[cfg(all(feature = "litert", feature = "binance"))]
    let protected = protected
        .route("/api/run_binance_risk_audit", post(run_binance_risk_audit_handler))
        .route("/api/run_crypto_screener", post(run_crypto_screener_handler));
    #[cfg(all(feature = "litert", feature = "mexc"))]
    let protected = protected.route("/api/run_mexc_risk_audit", post(run_mexc_risk_audit_handler));
    #[cfg(all(feature = "litert", feature = "accounting", feature = "binance"))]
    let protected = protected.route("/api/run_trading_performance", post(run_trading_performance_handler));
    #[cfg(all(feature = "litert", feature = "accounting"))]
    let protected = protected.route("/api/run_monthly_close", post(run_monthly_close_handler));
    #[cfg(all(feature = "litert", feature = "security"))]
    let protected = protected.route("/api/run_security_audit", post(run_security_audit_handler));
    #[cfg(all(feature = "litert", feature = "scout"))]
    let protected = protected.route("/api/run_scout_leads", post(run_scout_leads_handler));
    #[cfg(all(feature = "litert", feature = "neurosploit"))]
    let protected =
        protected.route("/api/run_neurosploit_audit", post(run_neurosploit_audit_handler));

    // Title generation — no LLM feature gate; only needs auth + Cloudflare creds.
    let protected = protected.route(
        "/api/generate_session_title",
        post(generate_session_title_handler),
    );

    // Follow-up composer chips.
    let protected = protected.route("/api/suggest_followups", post(suggest_followups_handler));
    let protected = protected.route("/api/translate_deliverable", post(translate_deliverable_handler));
    let protected = protected.route("/api/deliverable_translations", post(deliverable_translations_handler));

    let protected = protected
        .route("/api/office_import_file", post(office_import_file_handler))
        .route("/api/office_list_files", post(office_list_files_handler))
        .route("/api/export_deliverable", post(export_deliverable_handler))
        .route("/api/office_list_templates", post(office_list_templates_handler))
        .route("/api/office_apply_template", post(office_apply_template_handler))
        .route(
            "/api/office_read_document",
            post(office_read_document_handler),
        )
        .route("/api/office_read_deck", post(office_read_deck_handler))
        .route("/api/office_export_deck_html", post(office_export_deck_html_handler))
        .route("/api/office_export_deck", post(office_export_deck_handler))
        .route("/api/knowledge_context", post(knowledge_context_handler))
        .route("/api/office_index_file", post(office_index_file_handler))
        .route("/api/knowledge_search", post(knowledge_search_handler))
        .route("/api/knowledge_forget", post(knowledge_forget_handler))
        .route("/api/list_session_files", post(list_session_files_handler))
        .route("/api/knowledge_list", post(knowledge_list_handler))
        .route(
            "/api/knowledge_add_to_session",
            post(knowledge_add_to_session_handler),
        )
        .route(
            "/api/knowledge_backfill_media",
            post(knowledge_backfill_media_handler),
        )
        .route(
            "/api/knowledge_import_youtube",
            post(knowledge_import_youtube_handler),
        )
        .route("/api/office_delete_file", post(office_delete_file_handler))
        .route(
            "/api/office_restore_backup",
            post(office_restore_backup_handler),
        )
        .route("/api/office_export_file", post(office_export_file_handler))
        .route(
            "/api/office_export_document",
            post(office_export_document_handler),
        )
        .route("/api/office_read_file", post(office_read_file_handler))
        .route("/api/office_read_thumbnail", post(office_read_thumbnail_handler))
        .route("/api/tauri_open_file", post(tauri_open_file_handler))
        .route(
            "/api/office_capabilities",
            post(office_capabilities_handler),
        );
    let protected = protected
        .route("/api/data_preview", post(data_preview_handler))
        .route("/api/sql_profile_list", post(sql_profile_list_handler))
        .route("/api/sql_profile_save", post(sql_profile_save_handler))
        .route("/api/sql_profile_delete", post(sql_profile_delete_handler))
        .route("/api/sql_profile_test", post(sql_profile_test_handler));

    // CodeGraph bridge: always registered (no-op when feature off) so the
    // URL contract is stable; real work only with --features codegraph.
    let protected = protected
        .route("/api/codegraph_explore", post(codegraph_explore_handler))
        .route("/api/codegraph_status", post(codegraph_status_handler))
        .route("/api/codegraph_is_available", post(codegraph_is_available_handler))
        .route("/api/binance_credentials_set", post(binance_credentials_set_handler))
        .route("/api/binance_credentials_status", post(binance_credentials_status_handler))
        .route("/api/binance_credentials_delete", post(binance_credentials_delete_handler))
        .route("/api/mexc_credentials_set", post(mexc_credentials_set_handler))
        .route("/api/mexc_credentials_status", post(mexc_credentials_status_handler))
        .route("/api/mexc_credentials_delete", post(mexc_credentials_delete_handler))
        .route("/api/git_connect_pat", post(git_connect_pat_handler))
        .route("/api/git_token_status", post(git_token_status_handler))
        .route("/api/git_disconnect", post(git_disconnect_handler))
        .route("/api/binance_trading_status", post(binance_trading_status_handler))
        .route("/api/binance_trading_enable", post(binance_trading_enable_handler))
        .route("/api/binance_trading_disable", post(binance_trading_disable_handler))
        .route("/api/binance_auto_protect_positions", post(binance_auto_protect_positions_handler))
        .route("/api/binance_auto_take_profit_positions", post(binance_auto_take_profit_positions_handler))
        .route("/api/mexc_auto_protect_positions", post(mexc_auto_protect_positions_handler))
        .route("/api/mexc_open_screened_positions", post(mexc_open_screened_positions_handler))
        .route("/api/mexc_screened_stop_preview", post(mexc_screened_stop_preview_handler))
        .route("/api/mexc_auto_take_profit_positions", post(mexc_auto_take_profit_positions_handler))
        // Moves existing stops to the engine's recommended level — same
        // contract as the two placement batches above.
        .route("/api/binance_auto_tighten_stops", post(binance_auto_tighten_stops_handler))
        // Opens positions — protected like every other order-writing route.
        .route("/api/binance_open_screened_positions", post(binance_open_screened_positions_handler))
        // Pre-approval stop preview for the offer panel — read-only public
        // data, auth-gated so it is never an open klines-folding handle.
        .route("/api/binance_screened_stop_preview", post(binance_screened_stop_preview_handler))
        .route("/api/risk_guard_status", post(risk_guard_status_handler))
        .route("/api/risk_guard_set", post(risk_guard_set_handler))
        .route("/api/codegraph_init", post(codegraph_init_handler));

    // GraphRAG: always registered (handler is no-op when feature off) so the
    // URL contract is stable; real work only with --features graph.
    let protected = protected
        .route("/api/graph_index_file", post(graph_index_file_handler))
        .route("/api/graph_index_text", post(graph_index_text_handler))
        .route("/api/graph_search", post(graph_search_handler))
        .route("/api/graph_list", post(graph_list_handler))
        .route("/api/graph_forget", post(graph_forget_handler))
        .route("/api/graph_stats", post(graph_stats_handler));

    // TTS: always registered so the URL contract is stable; real work only
    // with --features tts on a desktop host (returns 501 when unavailable).
    let protected = protected
        .route("/api/synthesize_speech", post(synthesize_speech_handler))
        .route("/api/tts_available", post(tts_available_handler));

    let protected = protected.route_layer(from_fn(auth_middleware));
    let router = Router::new().merge(public).merge(protected);
    // Supervisor confirmation mailbox (litert only — see mod supervisor).
    #[cfg(feature = "litert")]
    let router = router.layer(Extension(crate::supervisor::PendingConfirmations::default()));
    router.fallback_service(ServeDir::new(dist_dir))
}

pub async fn serve(addr: &str, dist_dir: PathBuf) -> Result<(), String> {
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| format!("bind {addr}: {e}"))?;
    axum::serve(listener, router(dist_dir))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
            // Flush the last telemetry batch before the process drops.
            kawai_telemetry::shutdown();
        })
        .await
        .map_err(|e| format!("serve kawai-web: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;

    #[tokio::test]
    async fn every_late_protected_route_requires_authentication() {
        let response = router(PathBuf::from("/nonexistent-static-dir"))
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/synthesize_speech")
                    .body(Body::from("{}"))
                    .expect("valid request"),
            )
            .await
            .expect("router responds");

        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }
}

/// Prologue shared by the supervisor handlers: this identity's session must
/// exist — a missing session is 404, a failed lookup is 500. Handlers whose
/// error type is a bare `StatusCode` drop the message at their `map_err`.
#[cfg(feature = "litert")]
async fn ensure_session(user_id: &str, session_id: i64) -> Result<(), (StatusCode, String)> {
    if !kawai_db::session_exists(user_id, session_id)
        .await
        .map_err(err500)?
    {
        return Err((
            StatusCode::NOT_FOUND,
            format!("session {session_id} not found"),
        ));
    }
    Ok(())
}

/// Authenticated RPC: full body of one persisted supervisor step result.
#[cfg(feature = "litert")]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SupervisorStepOutputRequest {
    session_id: i64,
    plan_key: String,
    step_id: String,
}

#[cfg(feature = "litert")]
async fn supervisor_step_output_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<SupervisorStepOutputRequest>,
) -> Result<Json<String>, (StatusCode, String)> {
    ensure_session(&user_id, req.session_id).await?;
    crate::supervisor::step_output(&user_id, req.session_id, &req.plan_key, &req.step_id)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::NOT_FOUND, e.to_string()))
}

/// Authenticated RPC: plan a task against the agent's tool catalog.
#[cfg(feature = "litert")]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlanTaskRequest {
    goal: String,
    session_id: i64,
    agent_id: Option<String>,
    /// Raw locale tag — template-path output language only.
    #[serde(default)]
    language: Option<String>,
}

/// Authenticated RPC: plan a task against the agent's tool catalog. The
/// planner call rides the user's persona + goal-relevant memories + skills.
#[cfg(feature = "litert")]
async fn plan_task_handler(
    Extension(user_id): Extension<String>,
    headers: HeaderMap,
    Json(req): Json<PlanTaskRequest>,
) -> Result<Json<kawai_router::TaskPlan>, (StatusCode, String)> {
    // Billing bearer (Fase 0a/0b) off the session cookie — the same auth
    // material the edge middleware already validated (AGENTS.md #8). Resolving
    // it here instead of from a local `auth.token` file matters: the cookie can
    // outlive that file, so a file read would false-block a valid web session
    // (or, if treated as "no bearer", let a zero-balance goal run unbilled).
    let bearer = cookie_bearer(&headers)?;
    ensure_session(&user_id, req.session_id).await?;
    let agent_id = req
        .agent_id
        .as_deref()
        .unwrap_or(crate::agent_registry::OFFICE_AGENT_ID);
    let registry = crate::supervisor::build_supervisor_registry(
        &user_id,
        req.session_id,
        agent_id,
        "",
    )
    .await
    .map_err(|e| (StatusCode::SERVICE_UNAVAILABLE, e.to_string()))?;
    // Usage debit (Fase 0b) runs inside supervisor::plan_task — the
    // composition root both transports share; no billing logic here.
    // Web transport has no live planning surface — progress rounds are logged
    // only (the plan still resolves as JSON).
    crate::supervisor::plan_task(
        &user_id,
        req.session_id,
        &req.goal,
        Some(&bearer),
        req.language.as_deref(),
        &registry,
        |event| {
        if let kawai_events::SupervisorEvent::PlanningRound { round, provider, searching } = event {
            tracing::info!(component = "supervisor", transport = "web", round, provider = %provider, searching, "planning round served");
        }
    })
        .await
        .map(|(plan, _usage)| Json(plan))
        .map_err(err500)
}

/// Protected streaming: supervisor plan execution via SSE.
#[cfg(feature = "litert")]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExecuteSupervisorPlanRequest {
    plan: kawai_router::TaskPlan,
    session_id: i64,
    agent_id: Option<String>,
    /// The user's verbatim goal — synthesis answers THIS, not the planner's
    /// rewritten `plan.goal`.
    user_goal: Option<String>,
    /// Raw locale tag — the deliverable's output language. Absent for
    /// older clients; the `Accept-Language` header is the web fallback.
    #[serde(default)]
    language: Option<String>,
        stream_id: String,
}

#[cfg(feature = "litert")]
// NOTE: `Json` must stay the LAST extractor — it is the only FromRequest here;
// an extractor placed after it fails Handler resolution at compile time.
async fn execute_supervisor_plan_handler(
    Extension(pending): Extension<crate::supervisor::PendingConfirmations>,
    Extension(user_id): Extension<String>,
    headers: HeaderMap,
    Json(req): Json<ExecuteSupervisorPlanRequest>,
) -> Result<Sse<impl Stream<Item = Result<SseFrame, Infallible>>>, StatusCode> {
    // Billing bearer off the session cookie — the edge middleware already
    // validated it (AGENTS.md #8). Needed here because Resume streams
    // straight into execution without re-entering plan_task.
    // This handler's error type is a bare StatusCode (unlike plan_task's
    // (StatusCode, String) tuple), so drop the message.
    let bearer = cookie_bearer(&headers).map_err(|(status, _)| status)?;
    ensure_session(&user_id, req.session_id)
        .await
        .map_err(|(status, _)| status)?;

    let mut plan = req.plan;
    // Same edge rebinding as the Tauri twin: a routed deep-audit plan carries
    // shared-root placeholders until this caller resolves them.
    #[cfg(all(feature = "litert", feature = "neurosploit"))]
    crate::supervisor::bind_neurosploit_plan_state(&user_id, &mut plan)
        .await
        .map_err(|_| StatusCode::BAD_REQUEST)?;

    let tool_registry = crate::supervisor::build_registry_for_plan(
        &user_id,
        req.session_id,
        &plan,
    )
    .await
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;

    // Same edge rule as the Tauri command: a client goal carries the output
    // language, or the writer answers in English regardless of the locale.
    let language = crate::supervisor::resolve_user_language(
        req.language.as_deref(),
        headers.get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok()),
    );
    let user_goal = Some(kawai_router::goal_in_language(
        req.user_goal.unwrap_or_else(|| plan.goal.clone()),
        language.as_deref(),
    ));

    Ok(supervisor_sse(
        plan,
        true,
        tool_registry,
        req.stream_id,
        user_id,
        req.session_id,
        user_goal,
        None,
        &bearer,
        pending,
        Arc::new(HashMap::new()),
    ))
}

/// Map one `SupervisorEvent` onto an SSE frame (event name = camelCase op
/// event name, data = the serde JSON body).
#[cfg(feature = "litert")]
fn supervisor_sse_frame(
    event: &kawai_events::SupervisorEvent,
) -> SseFrame {
    let name = match &event {
        kawai_events::SupervisorEvent::PlanStarted { .. } => "planStarted",
        kawai_events::SupervisorEvent::PlanRevising { .. } => "planRevising",
        kawai_events::SupervisorEvent::PlanRevised { .. } => "planRevised",
        kawai_events::SupervisorEvent::StepStarted { .. } => "stepStarted",
        kawai_events::SupervisorEvent::ToolProgress { .. } => "toolProgress",
        kawai_events::SupervisorEvent::StepCompleted { .. } => "stepCompleted",
        kawai_events::SupervisorEvent::StepFailed { .. } => "stepFailed",
        kawai_events::SupervisorEvent::StepSkipped { .. } => "stepSkipped",
        kawai_events::SupervisorEvent::StepUsage { .. } => "stepUsage",
        kawai_events::SupervisorEvent::ConfirmationRequested { .. } => {
            "confirmationRequested"
        }
        kawai_events::SupervisorEvent::PlanCompleted { .. } => "planCompleted",
        kawai_events::SupervisorEvent::PlanFailed { .. } => "planFailed",
        kawai_events::SupervisorEvent::PlanningStarted { .. } => "planningStarted",
        kawai_events::SupervisorEvent::PlanningRound { .. } => "planningRound",
        kawai_events::SupervisorEvent::PlanningToolSearch { .. } => "planningToolSearch",
        kawai_events::SupervisorEvent::PlanningActivity { .. } => "planningActivity",
        kawai_events::SupervisorEvent::PlanningContext { .. } => "planningContext",
    };
    let data = serde_json::to_string(&event).unwrap_or_default();
    SseFrame::default().event(name).data(data)
}

/// Epilogue shared by the supervisor SSE handlers: build the execution stream
/// (fresh cancel token), map its events onto named SSE frames, and wrap the
/// response with a keep-alive.
#[cfg(feature = "litert")]
fn supervisor_sse(
    plan: kawai_router::TaskPlan,
    // Fixed pipelines never let the model rebuild the plan (see
    // `FixedRun::allow_model_revision`); only the planner-driven execute
    // handler revises.
    allow_model_revision: bool,
    tool_registry: kawai_router::ToolRegistry,
    stream_id: String,
    user_id: String,
    session_id: i64,
    user_goal: Option<String>,
    // Source video of a YouTube Video Analysis run — surfaced on `PlanStarted` so
    // the frontend can embed the player. `None` for every other handler.
    video_id: Option<String>,
    bearer: &str,
    pending: crate::supervisor::PendingConfirmations,
    // Steps the user already decided (resume); empty for every fresh run.
    preapproved: Arc<HashMap<String, bool>>,
) -> Sse<impl Stream<Item = Result<SseFrame, Infallible>>> {
    let stream = crate::supervisor::execute_plan_stream_with_cancel(
        plan,
        tool_registry,
        tokio_util::sync::CancellationToken::new(),
        pending,
        stream_id,
        user_id,
        session_id,
        user_goal,
        video_id,
        Some(bearer),
        allow_model_revision,
        preapproved,
    );
    let s = stream.map(|event| Ok::<_, Infallible>(supervisor_sse_frame(&event)));
    Sse::new(s).keep_alive(KeepAlive::default())
}

/// Epilogue shared by every FIXED-pipeline SSE handler: forward the built
/// [`FixedRun`] plus transport identity to [`supervisor_sse`]. The planner
/// handler composes [`supervisor_sse`] directly (its goal and registry come
/// from the request, not a `prepare_*` builder).
#[cfg(feature = "litert")]
fn prepared_sse(
    run: crate::supervisor::FixedRun,
    stream_id: String,
    user_id: String,
    session_id: i64,
    bearer: &str,
    pending: crate::supervisor::PendingConfirmations,
) -> Sse<impl Stream<Item = Result<SseFrame, Infallible>>> {
    supervisor_sse(
        run.plan,
        run.allow_model_revision,
        run.registry,
        stream_id,
        user_id,
        session_id,
        Some(run.user_goal),
        run.video_id,
        bearer,
        pending,
        Arc::new(HashMap::new()),
    )
}

/// Stock Research: run the fixed stock-research pipeline
/// for one ticker and stream the same `SupervisorEvent` lifecycle.
#[cfg(feature = "litert")]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RunStockResearchRequest {
    session_id: i64,
    ticker: String,
    trade_date: Option<String>,
    analysts: Option<Vec<String>>,
    /// Asset class chosen by the user: "stock" (default) | "crypto".
    domain: Option<String>,
    /// Raw locale tag (the app's active language, e.g. "id"); falls back to Accept-Language.
    language: Option<String>,
    stream_id: String,
}

/// Map a fixed-pipeline build failure to its HTTP status: bad input → 400,
/// credential precondition → 412, registry failure → 503.
#[cfg(feature = "litert")]
fn fixed_run_status(e: crate::supervisor::FixedRunError) -> (StatusCode, String) {
    match e {
        crate::supervisor::FixedRunError::BadInput(m) => (StatusCode::BAD_REQUEST, m),
        crate::supervisor::FixedRunError::Precondition(m) => (StatusCode::PRECONDITION_FAILED, m),
        crate::supervisor::FixedRunError::Registry(m) => (StatusCode::SERVICE_UNAVAILABLE, m),
    }
}

#[cfg(feature = "litert")]
async fn run_stock_research_handler(
    Extension(pending): Extension<crate::supervisor::PendingConfirmations>,
    Extension(user_id): Extension<String>,
    headers: HeaderMap,
    Json(req): Json<RunStockResearchRequest>,
) -> Result<Sse<impl Stream<Item = Result<SseFrame, Infallible>>>, (StatusCode, String)> {
    // Billing bearer off the session cookie — the edge middleware already
    // validated it (AGENTS.md #8); fail closed here before the supervisor.
    let bearer = cookie_bearer(&headers)?;
    ensure_session(&user_id, req.session_id).await?;

    let run = crate::supervisor::prepare_desk_run(
        &user_id,
        req.session_id,
        &req.ticker,
        req.trade_date.as_deref().unwrap_or(""),
        req.analysts.unwrap_or_default(),
        req.domain,
        req.language.as_deref(),
        headers.get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok()),
    )
    .await
    .map_err(fixed_run_status)?;

    Ok(prepared_sse(
        run,
        req.stream_id,
        user_id,
        req.session_id,
        &bearer,
        pending,
    ))
}

/// YouTube Video Analysis: fetch the
/// transcript, build the FIXED map→compose→fact-check/analysis plan over it,
/// stream the same `SupervisorEvent` lifecycle. The transcript fetch happens
/// BEFORE the stream opens, so a bad URL or a transcript-less video is a 4xx
/// carrying the reason — never a half-started run. Error body mirrors the
/// Tauri command's `Err(String)`.
#[cfg(feature = "litert")]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RunYoutubeAnalysisRequest {
    session_id: i64,
    url: String,
    /// Raw locale tag (the app's active language, e.g. "id"); falls back to Accept-Language.
    language: Option<String>,
    stream_id: String,
}

#[cfg(feature = "litert")]
async fn run_youtube_analysis_handler(
    Extension(pending): Extension<crate::supervisor::PendingConfirmations>,
    Extension(user_id): Extension<String>,
    headers: HeaderMap,
    Json(req): Json<RunYoutubeAnalysisRequest>,
) -> Result<Sse<impl Stream<Item = Result<SseFrame, Infallible>>>, (StatusCode, String)> {
    // Billing bearer off the session cookie — the edge middleware already
    // validated it (AGENTS.md #8); fail closed here before the supervisor.
    let bearer = cookie_bearer(&headers)?;
    ensure_session(&user_id, req.session_id).await?;

    let run = crate::supervisor::prepare_youtube_run(
        &user_id,
        req.session_id,
        &req.url,
        req.language.as_deref(),
        headers.get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok()),
    )
    .await
    .map_err(fixed_run_status)?;

    Ok(prepared_sse(
        run,
        req.stream_id,
        user_id,
        req.session_id,
        &bearer,
        pending,
    ))
}

/// Futures Risk Audit: the FIXED risk-audit pipeline over the user's open
/// Binance futures positions. Same fixed-plan contract as the desk and the
/// YouTube video analysis — the presets are normalized before the plan exists, so a
/// bad value is a 400, never a half-started run.
/// `market` is Binance-only; the MEXC builder ignores it (serde drops the
/// unknown-to-it value, same as an absent field).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RunRiskAuditRequest {
    session_id: i64,
    interval: Option<String>,
    risk: Option<String>,
    limit: Option<u32>,
    /// Market scope: "all" (default), "usdm", or "coinm".
    market: Option<String>,
    /// Raw locale tag (the app's active language, e.g. "id"); falls back to Accept-Language.
    language: Option<String>,
    stream_id: String,
}

/// Trading Performance (fixed pipeline over the trading-books ledger).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RunTradingPerformanceRequest {
    session_id: i64,
    /// The period to review — "2026-10", "Oktober 2026", or a bare month
    /// (last occurrence). Normalized before the plan exists.
    period: String,
    /// Exchange to review ("binance", "mexc"); absent reviews every venue's
    /// fills. Resolved at this edge, never by the model.
    venue: Option<String>,
    /// Raw locale tag (the app's active language, e.g. "id"); falls back to Accept-Language.
    language: Option<String>,
    stream_id: String,
}

/// Monthly Close (fixed pipeline over the double-entry ledger).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RunMonthlyCloseRequest {
    session_id: i64,
    period: String,
    language: Option<String>,
    stream_id: String,
}

/// Security Audit (fixed pipeline: recon → per-category gated scans).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RunSecurityAuditRequest {
    session_id: i64,
    target: String,
    /// None → the builder's default triad (xss, sqli, ssrf).
    categories: Option<Vec<String>>,
    intensity: Option<String>,
    language: Option<String>,
    stream_id: String,
}

#[cfg(all(feature = "litert", feature = "scout"))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RunScoutLeadsRequest {
    session_id: i64,
    platform: String,
    usernames: Vec<String>,
    /// None → enrich (the default).
    enrich: Option<bool>,
    language: Option<String>,
    stream_id: String,
}

/// NeuroSploit Deep Audit over the SSE transport — same fixed plan as the
/// Tauri command. camelCase: the Web-request landmine.
#[cfg(all(feature = "litert", feature = "neurosploit"))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RunNeurosploitAuditRequest {
    session_id: i64,
    target: String,
    /// eco | balanced | aggressive; None → eco.
    budget: Option<String>,
    /// Continue the previous (timed-out) run instead of a fresh engagement.
    resume: Option<bool>,
    language: Option<String>,
    stream_id: String,
}

/// Crypto Screener: the FIXED multi-screen pipeline over public market data —
/// one parallel `crypto_screener` step per selected screen, then the built-in
/// deliverable writer. Same fixed-plan contract as the audit: the presets are
/// normalized before the plan exists, so a bad value is a 400, never a
/// half-started run. No credential gate — keyless public endpoints only.
#[cfg(all(feature = "litert", feature = "binance"))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RunCryptoScreenerRequest {
    session_id: i64,
    /// One step per screen; normalize rejects unknown names and >4 picks.
    screens: Option<Vec<String>>,
    universe: Option<String>,
    interval: Option<String>,
    /// Exchange the scan reads: "binance" (default) or "mexc" (USDT-margined
    /// futures only).
    venue: Option<String>,
    top_n: Option<u32>,
    scan_size: Option<u32>,
    /// Structural narrowing of the hits (nearest pivot level per symbol);
    /// validated by `normalize_screener_args` before any plan exists.
    structure: Option<::binance::StructureNarrowing>,
    /// Raw locale tag (the app's active language, e.g. "id"); falls back to Accept-Language.
    language: Option<String>,
    stream_id: String,
}

#[cfg(all(feature = "litert", feature = "binance"))]
async fn run_binance_risk_audit_handler(
    Extension(pending): Extension<crate::supervisor::PendingConfirmations>,
    Extension(user_id): Extension<String>,
    headers: HeaderMap,
    Json(req): Json<RunRiskAuditRequest>,
) -> Result<Sse<impl Stream<Item = Result<SseFrame, Infallible>>>, (StatusCode, String)> {
    // Billing bearer off the session cookie — the edge middleware already
    // validated it (AGENTS.md #8); fail closed here before the supervisor.
    let bearer = cookie_bearer(&headers)?;
    ensure_session(&user_id, req.session_id).await?;

    // Same fail-closed credential gate as the Tauri command — enforced inside
    // the shared builder (PRECONDITION_FAILED on a missing user pair).
    let run = crate::supervisor::prepare_binance_audit_run(
        &user_id,
        req.session_id,
        req.interval.as_deref(),
        req.risk.as_deref(),
        req.limit,
        req.market.as_deref(),
        req.language.as_deref(),
        headers.get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok()),
    )
    .await
    .map_err(fixed_run_status)?;

    Ok(prepared_sse(
        run,
        req.stream_id,
        user_id,
        req.session_id,
        &bearer,
        pending,
    ))
}

#[cfg(all(feature = "litert", feature = "mexc"))]
async fn run_mexc_risk_audit_handler(
    Extension(pending): Extension<crate::supervisor::PendingConfirmations>,
    Extension(user_id): Extension<String>,
    headers: HeaderMap,
    Json(req): Json<RunRiskAuditRequest>,
) -> Result<Sse<impl Stream<Item = Result<SseFrame, Infallible>>>, (StatusCode, String)> {
    let bearer = cookie_bearer(&headers)?;
    ensure_session(&user_id, req.session_id).await?;

    let run = crate::supervisor::prepare_mexc_audit_run(
        &user_id,
        req.session_id,
        req.interval.as_deref(),
        req.risk.as_deref(),
        req.limit,
        req.language.as_deref(),
        headers.get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok()),
    )
    .await
    .map_err(fixed_run_status)?;

    Ok(prepared_sse(
        run,
        req.stream_id,
        user_id,
        req.session_id,
        &bearer,
        pending,
    ))
}

/// Trading Performance over the SSE transport — the same fixed plan the Tauri
/// command runs (`accounting_tools::plan::build_trading_performance_plan`).
#[cfg(all(feature = "litert", feature = "accounting", feature = "binance"))]
async fn run_trading_performance_handler(
    Extension(pending): Extension<crate::supervisor::PendingConfirmations>,
    Extension(user_id): Extension<String>,
    headers: HeaderMap,
    Json(req): Json<RunTradingPerformanceRequest>,
) -> Result<Sse<impl Stream<Item = Result<SseFrame, Infallible>>>, (StatusCode, String)> {
    let bearer = cookie_bearer(&headers)?;
    ensure_session(&user_id, req.session_id).await?;
    let run = crate::supervisor::prepare_trading_performance_run(
        &user_id,
        req.session_id,
        &req.period,
        req.venue.as_deref(),
        req.language.as_deref(),
        headers.get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok()),
    )
    .await
    .map_err(fixed_run_status)?;
    Ok(prepared_sse(
        run,
        req.stream_id,
        user_id,
        req.session_id,
        &bearer,
        pending,
    ))
}

/// Monthly Close over the SSE transport — same fixed plan as the Tauri command.
#[cfg(all(feature = "litert", feature = "accounting"))]
async fn run_monthly_close_handler(
    Extension(pending): Extension<crate::supervisor::PendingConfirmations>,
    Extension(user_id): Extension<String>,
    headers: HeaderMap,
    Json(req): Json<RunMonthlyCloseRequest>,
) -> Result<Sse<impl Stream<Item = Result<SseFrame, Infallible>>>, (StatusCode, String)> {
    let bearer = cookie_bearer(&headers)?;
    ensure_session(&user_id, req.session_id).await?;
    let run = crate::supervisor::prepare_monthly_close_run(
        &user_id,
        req.session_id,
        &req.period,
        req.language.as_deref(),
        headers.get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok()),
    )
    .await
    .map_err(fixed_run_status)?;
    Ok(prepared_sse(
        run,
        req.stream_id,
        user_id,
        req.session_id,
        &bearer,
        pending,
    ))
}

/// Security Audit over the SSE transport — same fixed plan as the Tauri
/// command: recon → per-category confirmation-gated scans.
#[cfg(all(feature = "litert", feature = "security"))]
async fn run_security_audit_handler(
    Extension(pending): Extension<crate::supervisor::PendingConfirmations>,
    Extension(user_id): Extension<String>,
    headers: HeaderMap,
    Json(req): Json<RunSecurityAuditRequest>,
) -> Result<Sse<impl Stream<Item = Result<SseFrame, Infallible>>>, (StatusCode, String)> {
    let bearer = cookie_bearer(&headers)?;
    ensure_session(&user_id, req.session_id).await?;
    let run = crate::supervisor::prepare_security_audit_run(
        &user_id,
        req.session_id,
        &req.target,
        req.categories.unwrap_or_else(|| {
            security_tools::plan::DEFAULT_CATEGORIES
                .iter()
                .map(|s| (*s).to_string())
                .collect()
        }),
        req.intensity.as_deref(),
        req.language.as_deref(),
        headers.get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok()),
    )
    .await
    .map_err(fixed_run_status)?;
    Ok(prepared_sse(
        run,
        req.stream_id,
        user_id,
        req.session_id,
        &bearer,
        pending,
    ))
}

/// Scout Lead Generation over the SSE transport — same fixed plan as the
/// Tauri command; the single step is confirmation-gated.
#[cfg(all(feature = "litert", feature = "scout"))]
async fn run_scout_leads_handler(
    Extension(pending): Extension<crate::supervisor::PendingConfirmations>,
    Extension(user_id): Extension<String>,
    headers: HeaderMap,
    Json(req): Json<RunScoutLeadsRequest>,
) -> Result<Sse<impl Stream<Item = Result<SseFrame, Infallible>>>, (StatusCode, String)> {
    let bearer = cookie_bearer(&headers)?;
    ensure_session(&user_id, req.session_id).await?;
    let run = crate::supervisor::prepare_scout_leads_run(
        &user_id,
        req.session_id,
        &req.platform,
        req.usernames,
        req.enrich.unwrap_or(true),
        req.language.as_deref(),
        headers.get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok()),
    )
    .await
    .map_err(fixed_run_status)?;
    Ok(prepared_sse(
        run,
        req.stream_id,
        user_id,
        req.session_id,
        &bearer,
        pending,
    ))
}

/// NeuroSploit Deep Audit over the SSE transport — same fixed plan as the
/// Tauri command: ONE confirmation-gated autonomous engagement.
#[cfg(all(feature = "litert", feature = "neurosploit"))]
async fn run_neurosploit_audit_handler(
    Extension(pending): Extension<crate::supervisor::PendingConfirmations>,
    Extension(user_id): Extension<String>,
    headers: HeaderMap,
    Json(req): Json<RunNeurosploitAuditRequest>,
) -> Result<Sse<impl Stream<Item = Result<SseFrame, Infallible>>>, (StatusCode, String)> {
    let bearer = cookie_bearer(&headers)?;
    ensure_session(&user_id, req.session_id).await?;
    let run = crate::supervisor::prepare_neurosploit_audit_run(
        &user_id,
        req.session_id,
        &req.target,
        req.budget.as_deref(),
        req.resume.unwrap_or(false),
        req.language.as_deref(),
        headers.get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok()),
    )
    .await
    .map_err(fixed_run_status)?;
    Ok(prepared_sse(
        run,
        req.stream_id,
        user_id,
        req.session_id,
        &bearer,
        pending,
    ))
}

#[cfg(all(feature = "litert", feature = "binance"))]
async fn run_crypto_screener_handler(
    Extension(pending): Extension<crate::supervisor::PendingConfirmations>,
    Extension(user_id): Extension<String>,
    headers: HeaderMap,
    Json(req): Json<RunCryptoScreenerRequest>,
) -> Result<Sse<impl Stream<Item = Result<SseFrame, Infallible>>>, (StatusCode, String)> {
    // Billing bearer off the session cookie — the edge middleware already
    // validated it (AGENTS.md #8); fail closed here before the supervisor.
    let bearer = cookie_bearer(&headers)?;
    ensure_session(&user_id, req.session_id).await?;

    // NO credential gate: the screener is public market data and never
    // touches a signed endpoint — anyone signed in may scan the market.
    let run = crate::supervisor::prepare_screener_run(
        &user_id,
        req.session_id,
        req.screens.unwrap_or_default(),
        req.universe.as_deref().unwrap_or_default(),
        req.interval.as_deref().unwrap_or_default(),
        req.venue.as_deref().unwrap_or_default(),
        req.top_n,
        req.scan_size,
        req.structure.as_ref(),
        req.language.as_deref(),
        headers.get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok()),
    )
    .await
    .map_err(fixed_run_status)?;

    Ok(prepared_sse(
        run,
        req.stream_id,
        user_id,
        req.session_id,
        &bearer,
        pending,
    ))
}

#[cfg(feature = "litert")]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RespondSupervisorConfirmationRequest {
    stream_id: String,
    step_id: String,
    approved: bool,
}

#[cfg(feature = "litert")]
async fn respond_supervisor_confirmation_handler(
    Extension(user_id): Extension<String>,
    Extension(pending): Extension<crate::supervisor::PendingConfirmations>,
    Json(req): Json<RespondSupervisorConfirmationRequest>,
) -> Result<StatusCode, StatusCode> {
    // Scoped to the authenticated caller: a foreign stream id answers 404
    // and leaves the parked gate for its owner.
    let sender = crate::supervisor::take_confirmation(&pending, &req.stream_id, &req.step_id, &user_id)
        .ok_or(StatusCode::NOT_FOUND)?;
    let _ = sender.send(req.approved);
    // The in-memory gate is answered; the parked ROW must record the same
    // decision, or a restart would re-ask a question the user just answered.
    // Best-effort: a failed write costs the resume, never the decision.
    if let Err(e) = kawai_db::set_approval_decision_by_stream(
        &user_id,
        &req.stream_id,
        &req.step_id,
        req.approved,
    )
    .await
    {
        tracing::warn!(
            error = %e,
            step_id = %req.step_id,
            "could not persist a supervisor approval decision"
        );
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Protected RPC: the supervisor steps of one session parked at a
/// confirmation gate — the restore surface for a run the process lost.
#[cfg(feature = "litert")]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListPendingApprovalsRequest {
    session_id: i64,
}

#[cfg(feature = "litert")]
async fn list_pending_approvals_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<ListPendingApprovalsRequest>,
) -> Result<Json<Vec<crate::supervisor::PendingApprovalInfo>>, StatusCode> {
    ensure_session(&user_id, req.session_id)
        .await
        .map_err(|(status, _)| status)?;
    let rows = kawai_db::list_pending_approvals(&user_id, req.session_id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(
        rows.into_iter()
            .map(crate::supervisor::PendingApprovalInfo::from)
            .collect(),
    ))
}

/// Protected streaming route: resume a supervisor run parked at a
/// confirmation gate. Same contract as the Tauri twin: the decision being
/// made is recorded FIRST, the stored plan is re-executed (finished steps
/// replay from `supervisor_step_results`), and the decided gates are seeded.
#[cfg(feature = "litert")]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResumeSupervisorRunRequest {
    session_id: i64,
    plan_key: String,
    step_id: String,
    approved: bool,
    stream_id: String,
}

#[cfg(feature = "litert")]
async fn resume_supervisor_run_handler(
    Extension(pending): Extension<crate::supervisor::PendingConfirmations>,
    Extension(user_id): Extension<String>,
    headers: HeaderMap,
    Json(req): Json<ResumeSupervisorRunRequest>,
) -> Result<Sse<impl Stream<Item = Result<SseFrame, Infallible>>>, StatusCode> {
    let bearer = cookie_bearer(&headers).map_err(|(status, _)| status)?;
    ensure_session(&user_id, req.session_id)
        .await
        .map_err(|(status, _)| status)?;
    kawai_db::set_approval_decision(
        &user_id,
        req.session_id,
        &req.plan_key,
        &req.step_id,
        req.approved,
    )
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let decided = kawai_db::list_decided_approvals(&user_id, req.session_id, &req.plan_key)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let record = kawai_db::pending_approval_for_plan(&user_id, req.session_id, &req.plan_key)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::NOT_FOUND)?;
    let mut plan: kawai_router::TaskPlan = serde_json::from_str(&record.plan_json)
        .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;

    #[cfg(all(feature = "litert", feature = "neurosploit"))]
    crate::supervisor::bind_neurosploit_plan_state(&user_id, &mut plan)
        .await
        .map_err(|_| StatusCode::BAD_REQUEST)?;

    let tool_registry = crate::supervisor::build_registry_for_plan(&user_id, req.session_id, &plan)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let preapproved: Arc<HashMap<String, bool>> = Arc::new(decided.into_iter().collect());
    Ok(supervisor_sse(
        plan,
        record.allow_model_revision,
        tool_registry,
        req.stream_id,
        user_id,
        req.session_id,
        record.user_goal,
        record.video_id,
        &bearer,
        pending,
        preapproved,
    ))
}

// ── TTS (supertonic, feature "tts") ────────────────────────────────────────
// Always compiled so the router is static; inner dispatch is cfg-gated.

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SynthesizeSpeechRequest {
    text: String,
    voice: Option<String>,
    length_scale: Option<f32>,
}

/// Protected RPC: whether this build can synthesize speech.
async fn tts_available_handler() -> Json<bool> {
    Json(crate::logic::tts::available())
}

/// Protected RPC: synthesize speech via Supertonic neural TTS.
/// Returns base64-encoded WAV audio. Returns 501 when tts feature is off.
async fn synthesize_speech_handler(
    Json(req): Json<SynthesizeSpeechRequest>,
) -> Result<Json<String>, (StatusCode, String)> {
    let (samples, sample_rate) = crate::logic::tts::synthesize(
        &req.text,
        req.voice.as_deref(),
        req.length_scale,
    )
    .await
    .map_err(|e| (StatusCode::NOT_IMPLEMENTED, e.to_string()))?;

    let wav = crate::logic::tts::pcm_to_wav(&samples, sample_rate);
    // base64 is always available (office deps); synthesis only succeeds when
    // tts is on, so this is always reachable when we get here.
    use base64::Engine;
    Ok(Json(base64::engine::general_purpose::STANDARD.encode(&wav)))
}

// ── Ask About Step Result ────────────────────────────────────────────────────

/// Authenticated streaming: ask a follow-up question about a specific
/// supervisor step result via SSE (1-step mini-plan over the
/// `explain_step_result` tool). Same event lifecycle as
/// `execute_supervisor_plan_handler`.
#[cfg(feature = "litert")]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AskAboutStepResultRequest {
    session_id: i64,
    plan_key: String,
    step_id: String,
    question: String,
}

#[cfg(feature = "litert")]
async fn ask_about_step_result_handler(
    Extension(user_id): Extension<String>,
    headers: HeaderMap,
    Json(req): Json<AskAboutStepResultRequest>,
) -> Result<Sse<impl Stream<Item = Result<SseFrame, Infallible>>>, (StatusCode, String)> {
    use futures_util::StreamExt;
    use tokio::sync::mpsc;
    use tokio_stream::wrappers::UnboundedReceiverStream;

    let bearer = cookie_bearer(&headers)?;
    let logic_stream = logic::ask_about_step_result(
        &user_id,
        req.session_id,
        &req.plan_key,
        &req.step_id,
        &req.question,
        Some(&bearer),
    )
    .await
    .map_err(err500)?;

    let (tx, rx) = mpsc::unbounded_channel();

    tokio::spawn(async move {
        let mut stream = Box::pin(logic_stream);
        while let Some(event) = stream.next().await {
            let frame = supervisor_sse_frame(&event);
            if tx.send(Ok(frame)).is_err() {
                break; // receiver dropped
            }
        }
    });

    Ok(Sse::new(UnboundedReceiverStream::new(rx)))
}

// ── Binance API credentials (Settings → Binance API) ───────────────────────

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BinanceCredentialsRequest {
    api_key: String,
    api_secret: String,
}
async fn binance_credentials_set_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<BinanceCredentialsRequest>,
) -> Result<Json<()>, (StatusCode, String)> {
    logic::binance_credentials::binance_credentials_set(&user_id, &req.api_key, &req.api_secret)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))
}
async fn binance_credentials_status_handler(
    Extension(user_id): Extension<String>,
) -> Json<logic::binance_credentials::BinanceCredentialStatus> {
    Json(logic::binance_credentials::binance_credentials_status(&user_id).await.unwrap_or(
        logic::binance_credentials::BinanceCredentialStatus {
            source: "none".into(),
            key_preview: None,
        },
    ))
}
async fn binance_credentials_delete_handler(
    Extension(user_id): Extension<String>,
) -> Result<Json<()>, (StatusCode, String)> {
    logic::binance_credentials::binance_credentials_delete(&user_id)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))
}

// ── MEXC API credentials (Settings → MEXC API) ─────────────────────────────

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MexcCredentialsRequest {
    api_key: String,
    api_secret: String,
}
async fn mexc_credentials_set_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<MexcCredentialsRequest>,
) -> Result<Json<()>, (StatusCode, String)> {
    logic::mexc_credentials::mexc_credentials_set(&user_id, &req.api_key, &req.api_secret)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))
}
async fn mexc_credentials_status_handler(
    Extension(user_id): Extension<String>,
) -> Json<logic::mexc_credentials::MexcCredentialStatus> {
    Json(logic::mexc_credentials::mexc_credentials_status(&user_id).await)
}
async fn mexc_credentials_delete_handler(
    Extension(user_id): Extension<String>,
) -> Result<Json<()>, (StatusCode, String)> {
    logic::mexc_credentials::mexc_credentials_delete(&user_id)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))
}

// ── Git provider tokens (Settings → Git providers) ─────────────────────────

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GitConnectPatRequest {
    provider: String,
    host: Option<String>,
    account: Option<String>,
    token: String,
    scopes: Option<String>,
}
async fn git_connect_pat_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<GitConnectPatRequest>,
) -> Result<Json<logic::git_provider::GitTokenStatus>, (StatusCode, String)> {
    logic::git_provider::git_connect_pat(
        &user_id,
        &req.provider,
        req.host.as_deref(),
        req.account.as_deref(),
        &req.token,
        req.scopes.as_deref(),
    )
    .await
    .map(Json)
    .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))
}
async fn git_token_status_handler(
    Extension(user_id): Extension<String>,
) -> Result<Json<Vec<logic::git_provider::GitTokenStatus>>, (StatusCode, String)> {
    logic::git_provider::git_token_status(&user_id)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GitDisconnectRequest {
    provider: String,
    host: Option<String>,
    account: Option<String>,
}
async fn git_disconnect_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<GitDisconnectRequest>,
) -> Result<Json<()>, (StatusCode, String)> {
    logic::git_provider::git_disconnect(
        &user_id,
        &req.provider,
        req.host.as_deref(),
        req.account.as_deref(),
    )
    .await
    .map(Json)
    .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))
}

// ── Futures trading consent (Settings → Binance API) ───────────────────────

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BinanceTradingEnableRequest {
    confirm: String,
}
async fn binance_trading_status_handler(
    Extension(user_id): Extension<String>,
) -> Json<logic::binance_credentials::BinanceTradingStatus> {
    Json(logic::binance_credentials::binance_trading_status(&user_id).await.unwrap_or(
        logic::binance_credentials::BinanceTradingStatus {
            has_own_keys: false,
            consented: false,
        },
    ))
}
async fn binance_trading_enable_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<BinanceTradingEnableRequest>,
) -> Result<Json<()>, (StatusCode, String)> {
    // Same typed confirmation as the Tauri command.
    if req.confirm.trim() != "ENABLE" {
        return Err((
            StatusCode::BAD_REQUEST,
            "type ENABLE to confirm futures trading".into(),
        ));
    }
    logic::binance_credentials::binance_trading_enable(&user_id)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))
}
async fn binance_trading_disable_handler(
    Extension(user_id): Extension<String>,
) -> Result<Json<()>, (StatusCode, String)> {
    logic::binance_credentials::binance_trading_disable(&user_id)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))
}

// ── Direct protective-order placement ────────────────────────────────────
// Typed values from the form; the click is the confirmation. Guards live in
// the tools. A failed placement returns the tool's guidance error as-is.

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BinanceAutoProtectRequest {
    limit: Option<usize>,
    interval: Option<String>,
    risk: Option<String>,
    symbols: Option<Vec<String>>,
}
async fn binance_auto_protect_positions_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<BinanceAutoProtectRequest>,
) -> Result<Json<String>, (StatusCode, String)> {
    logic::binance_trade::binance_auto_protect_positions(
        &user_id,
        req.interval.as_deref().unwrap_or("4h"),
        req.risk.as_deref().unwrap_or("standard"),
        req.limit.unwrap_or(25),
        req.symbols,
    )
    .await
    .map(Json)
    .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BinanceAutoTakeProfitRequest {
    limit: Option<usize>,
    interval: Option<String>,
    style: Option<String>,
    symbols: Option<Vec<String>>,
}
async fn binance_auto_take_profit_positions_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<BinanceAutoTakeProfitRequest>,
) -> Result<Json<String>, (StatusCode, String)> {
    logic::binance_trade::binance_auto_take_profit_positions(
        &user_id,
        req.interval.as_deref().unwrap_or("4h"),
        req.style.as_deref().unwrap_or("standard"),
        req.limit.unwrap_or(25),
        req.symbols,
    )
    .await
    .map(Json)
    .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MexcAutoProtectRequest {
    limit: Option<usize>,
    interval: Option<String>,
    risk: Option<String>,
    symbols: Option<Vec<String>>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MexcOpenScreenedRequest {
    picks: Vec<crate::logic::mexc_trade::MexcScreenedPick>,
    interval: Option<String>,
    risk: Option<String>,
    place_tp: Option<bool>,
}
async fn mexc_open_screened_positions_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<MexcOpenScreenedRequest>,
) -> Result<Json<String>, (StatusCode, String)> {
    logic::mexc_trade::mexc_open_screened_positions(
        &user_id,
        req.picks,
        req.interval.as_deref().unwrap_or("4h"),
        req.risk.as_deref().unwrap_or("standard"),
        req.place_tp.unwrap_or(true),
    )
    .await
    .map(Json)
    .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MexcScreenedStopPreviewRequest {
    picks: Vec<crate::logic::mexc_trade::MexcScreenedPreviewPick>,
    interval: Option<String>,
    risk: Option<String>,
}
async fn mexc_screened_stop_preview_handler(
    Json(req): Json<MexcScreenedStopPreviewRequest>,
) -> Result<Json<String>, (StatusCode, String)> {
    logic::mexc_trade::mexc_screened_stop_preview(
        req.picks,
        req.interval.as_deref().unwrap_or("4h"),
        req.risk.as_deref().unwrap_or("standard"),
    )
    .await
    .map(Json)
    .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

async fn mexc_auto_protect_positions_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<MexcAutoProtectRequest>,
) -> Result<Json<String>, (StatusCode, String)> {
    logic::mexc_trade::mexc_auto_protect_positions(
        &user_id,
        req.interval.as_deref().unwrap_or("4h"),
        req.risk.as_deref().unwrap_or("standard"),
        req.limit.unwrap_or(25),
        req.symbols,
    )
    .await
    .map(Json)
    .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MexcAutoTakeProfitRequest {
    limit: Option<usize>,
    interval: Option<String>,
    style: Option<String>,
    symbols: Option<Vec<String>>,
}
async fn mexc_auto_take_profit_positions_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<MexcAutoTakeProfitRequest>,
) -> Result<Json<String>, (StatusCode, String)> {
    logic::mexc_trade::mexc_auto_take_profit_positions(
        &user_id,
        req.interval.as_deref().unwrap_or("4h"),
        req.style.as_deref().unwrap_or("standard"),
        req.limit.unwrap_or(25),
        req.symbols,
    )
    .await
    .map(Json)
    .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BinanceAutoTightenRequest {
    limit: Option<usize>,
    interval: Option<String>,
    risk: Option<String>,
    symbols: Option<Vec<String>>,
}
async fn binance_auto_tighten_stops_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<BinanceAutoTightenRequest>,
) -> Result<Json<String>, (StatusCode, String)> {
    logic::binance_trade::binance_auto_tighten_stops(
        &user_id,
        req.interval.as_deref().unwrap_or("4h"),
        req.risk.as_deref().unwrap_or("standard"),
        req.limit.unwrap_or(25),
        req.symbols,
    )
    .await
    .map(Json)
    .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

/// The screener's post-run offer — the one op that OPENS positions. Same
/// contract as the protective batches above: the approval list IS the
/// selection, the side is derived from the screen server-side, and the armed
/// click is the confirmation.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BinanceOpenScreenedRequest {
    picks: Vec<crate::logic::binance_trade::ScreenedPick>,
    interval: Option<String>,
    risk: Option<String>,
    /// Also place the standard-style take-profit ladder off the just-attached
    /// stop. Default ON: an entry without a target is half a trade.
    take_profit: Option<bool>,
}

async fn binance_open_screened_positions_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<BinanceOpenScreenedRequest>,
) -> Result<Json<String>, (StatusCode, String)> {
    if req.picks.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "no symbols approved — nothing to open".into(),
        ));
    }
    logic::binance_trade::binance_open_screened_positions(
        &user_id,
        req.picks,
        req.interval.as_deref().unwrap_or("4h"),
        req.risk.as_deref().unwrap_or("standard"),
        req.take_profit.unwrap_or(true),
    )
    .await
    .map(Json)
    .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

/// The pre-approval stop preview for the screener offer panel — keyless
/// public-data read, but auth-gated like every other desk op so the endpoint
/// is never an unauthenticated klines-folding handle.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BinanceStopPreviewRequest {
    picks: Vec<crate::logic::binance_trade::ScreenedPreviewPick>,
    interval: Option<String>,
    risk: Option<String>,
}

async fn binance_screened_stop_preview_handler(
    Extension(_user_id): Extension<String>,
    Json(req): Json<BinanceStopPreviewRequest>,
) -> Result<Json<String>, (StatusCode, String)> {
    logic::binance_trade::binance_screened_stop_preview(
        req.picks,
        req.interval.as_deref().unwrap_or("4h"),
        req.risk.as_deref().unwrap_or("standard"),
    )
    .await
    .map(Json)
    .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

// ── Risk guard toggle (Settings → Binance API) ─────────────────────────────

async fn risk_guard_status_handler(
    Extension(user_id): Extension<String>,
) -> Json<logic::risk_guard::RiskGuardStatus> {
    Json(logic::risk_guard::risk_guard_get(&user_id).await.unwrap_or(
        logic::risk_guard::RiskGuardStatus { enabled: false },
    ))
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RiskGuardSetRequest {
    enabled: bool,
}
async fn risk_guard_set_handler(
    Extension(user_id): Extension<String>,
    Json(req): Json<RiskGuardSetRequest>,
) -> Result<Json<()>, (StatusCode, String)> {
    logic::risk_guard::risk_guard_set(&user_id, req.enabled)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))
}
