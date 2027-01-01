use crate::auth::Session;
use crate::logic::{self, ActivityEvent, ActivityInput, ChatMessage, ChatSession, DeliverableTranslations, RecentRun, UserInfo};
use futures_util::{Stream, StreamExt};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tauri::ipc::Channel;
use tauri::State;
use tauri_plugin_opener::OpenerExt;
use tokio_util::sync::CancellationToken;

/// Shared registry: active stream id -> cancellation token.
/// Managed as Tauri state so `generate_activity` and `cancel_stream` share it.
pub type StreamRegistry = Arc<Mutex<HashMap<String, CancellationToken>>>;

pub fn new_registry() -> StreamRegistry {
    Arc::new(Mutex::new(HashMap::new()))
}

/// RAII guard that removes a stream entry from the registry on drop.
/// Prevents stale cancellation tokens after early returns (e.g. channel send errors).
struct StreamGuard {
    registry: StreamRegistry,
    stream_id: String,
}

impl Drop for StreamGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = self.registry.lock() {
            map.remove(&self.stream_id);
        }
    }
}

/// Drive a stream to completion, racing each event against cancellation.
/// Encapsulates token registration, the select! loop, and RAII cleanup.
/// When `token` is `Some`, the caller provides the cancellation token (used
/// when the stream itself needs the same token for internal cancellation).
async fn run_streaming<E: serde::Serialize>(
    stream_id: String,
    on_event: Channel<E>,
    registry: &StreamRegistry,
    stream: impl Stream<Item = E> + 'static,
    token: Option<CancellationToken>,
    label: &'static str,
) -> Result<(), String> {
    let token = token.unwrap_or_else(CancellationToken::new);
    // Hold the process out of Android's cached-app freezer for the whole
    // stream: a frozen process stalls the on-device generation mid-token and
    // has its sockets torn down under the remote tier. The label names the
    // task in the foreground-service notification. No-op off Android.
    let _run = crate::android_foreground::RunGuard::acquire(label);
    let _guard = register_stream(registry, &stream_id, token.clone())?;
    // `async_stream` streams are not `Unpin` — pin before polling.
    let mut stream = Box::pin(stream);
    loop {
        tokio::select! {
            _ = token.cancelled() => break,
            Some(event) = stream.next() => {
                on_event.send(event).map_err(|e| e.to_string())?;
            }
            else => break,
        }
    }
    Ok(())
}

/// Register a stream's cancellation token. `Err` instead of panic: a poisoned
/// registry lock must fail THIS command, not take down the whole process —
/// every stream command shares this registry for the app's lifetime.
fn register_stream(
    registry: &StreamRegistry,
    stream_id: &str,
    token: CancellationToken,
) -> Result<StreamGuard, String> {
    registry
        .lock()
        .map_err(|_| "stream registry unavailable (lock poisoned)".to_string())?
        .insert(stream_id.to_string(), token);
    Ok(StreamGuard {
        registry: Arc::clone(registry),
        stream_id: stream_id.to_string(),
    })
}

#[tauri::command]
pub fn greet(name: String) -> String {
    logic::greet(&name)
}

/// Public RPC: the agent catalog (id, name, description, tools) in UI order.
/// Static data — no user scope, so no auth state.
#[tauri::command]
pub fn list_agents() -> Vec<crate::agent_registry::AgentInfo> {
    crate::agent_registry::builtin().list()
}

/// Public RPC: native MON balance for an EVM address on Monad (`monad`
/// feature). Chain data is public — no auth scope. Always registered; the
/// logic shim serves a guidance error when the feature is off.
#[tauri::command]
pub async fn check_monad_balance(
    wallet_address: String,
    rpc_url: Option<String>,
) -> Result<logic::monad::BalanceInfo, String> {
    logic::monad::check_balance(rpc_url.as_deref(), &wallet_address).await
}

/// Public RPC: Monad chain status probe (block height + chain id).
#[tauri::command]
pub async fn monad_chain_status(rpc_url: Option<String>) -> Result<logic::monad::ChainStatus, String> {
    logic::monad::chain_status(rpc_url.as_deref()).await
}

/// Public RPC: ERC-20 balance for a (token, wallet) pair on Monad.
#[tauri::command]
pub async fn get_token_balance(
    token_address: String,
    wallet_address: String,
    rpc_url: Option<String>,
) -> Result<logic::monad::TokenBalance, String> {
    logic::monad::erc20_balance(rpc_url.as_deref(), &token_address, &wallet_address).await
}

/// Public RPC: ERC-20 metadata (symbol + decimals) for a token on Monad.
#[tauri::command]
pub async fn get_token_info(
    token_address: String,
    rpc_url: Option<String>,
) -> Result<logic::monad::TokenInfo, String> {
    logic::monad::erc20_info(rpc_url.as_deref(), &token_address).await
}

/// Public RPC: current Monad gas price (display only).
#[tauri::command]
pub async fn estimate_gas(rpc_url: Option<String>) -> Result<logic::monad::GasEstimate, String> {
    logic::monad::gas_estimate(rpc_url.as_deref()).await
}

// ── Device-scoped Monad hot wallet — one wallet per installation. Key lives
//    in the OS keychain, never crosses to the frontend. The kawai-web routes
//    for these ops sit on the PROTECTED router: there the key is server-side,
//    so signing or deleting it requires a session. ──

/// Load the device wallet's address, if one exists.
#[tauri::command]
pub async fn monad_wallet_address() -> Result<Option<logic::monad_wallet::WalletAddress>, String> {
    logic::monad_wallet::address().map_err(|e| e.to_string())
}

/// Device tx history — the local JSON log of fund-moving sends/deposits
/// (newest first; missing log = empty list).
#[tauri::command]
pub async fn monad_wallet_history() -> Result<Vec<logic::monad_wallet::TxRecord>, String> {
    logic::monad_wallet::history().map_err(|e| e.to_string())
}

/// Create the device hot wallet (idempotent). Returns ONLY the address —
/// the private key stays in the OS keychain inside the backend process.
#[tauri::command]
pub async fn monad_wallet_create() -> Result<logic::monad_wallet::WalletAddress, String> {
    logic::monad_wallet::create().map_err(|e| e.to_string())
}

/// EIP-191 personal-sign `message` with the device wallet's stored key.
#[tauri::command]
pub async fn monad_wallet_sign_message(message: String) -> Result<String, String> {
    logic::monad_wallet::sign_message(&message).await.map_err(|e| e.to_string())
}

/// Permanently delete the stored key (address + funds unrecoverable locally).
#[tauri::command]
pub async fn monad_wallet_delete() -> Result<(), String> {
    logic::monad_wallet::delete().map_err(|e| e.to_string())
}

/// Sign + broadcast a native MON transfer from the device hot wallet.
/// `amount` is a decimal string — parsed in integer math in the Rust layer.
#[tauri::command]
pub async fn transfer_native(to: String, amount: String) -> Result<logic::monad_wallet::TxResult, String> {
    logic::monad_wallet::transfer_native(&to, &amount).await.map_err(|e| e.to_string())
}

/// Sign + broadcast an ERC-20 `transfer` from the device hot wallet.
/// `decimals` should come from `get_token_info`.
#[tauri::command]
pub async fn transfer_token(
    token_address: String,
    to: String,
    amount: String,
    decimals: u8,
) -> Result<logic::monad_wallet::TxResult, String> {
    logic::monad_wallet::transfer_token(&token_address, &to, &amount, decimals)
        .await
        .map_err(|e| e.to_string())
}

/// Sign + broadcast a USDT transfer (hardcoded stablecoin, 6 decimals).
#[tauri::command]
pub async fn transfer_usdt(to: String, amount: String) -> Result<logic::monad_wallet::TxResult, String> {
    logic::monad_wallet::transfer_usdt(&to, &amount).await.map_err(|e| e.to_string())
}

/// Approve + deposit USDT into the payment vault. Returns the deposit tx.
#[tauri::command]
pub async fn deposit_to_vault(amount: String) -> Result<logic::monad_wallet::TxResult, String> {
    logic::monad_wallet::deposit_to_vault(&amount).await.map_err(|e| e.to_string())
}

/// Receipt probe for a previously-broadcast tx (`Ok(None)` = still pending).
#[tauri::command]
pub async fn get_transaction_receipt(
    tx_hash: String,
) -> Result<Option<logic::monad_wallet::ReceiptInfo>, String> {
    logic::monad_wallet::transaction_receipt(&tx_hash)
        .await
        .map_err(|e| e.to_string())
}

/// Streaming command. The `stream_id` lets the client request early
/// cancellation via `cancel_stream`. Business args arrive as individual
/// camelCase fields (Tauri default arg mapping); the `Channel` carries events
/// back; `select!` races the next event against the cancellation token.
#[tauri::command]
pub async fn generate_activity(
    events: u64,
    interval_ms: u64,
    stream_id: String,
    on_event: Channel<ActivityEvent>,
    registry: State<'_, StreamRegistry>,
) -> Result<(), String> {
    let registry = Arc::clone(&registry);
    let input = ActivityInput {
        events,
        interval_ms,
    };
    run_streaming(stream_id, on_event, &registry, logic::generate_activity(input), None, "suggesting activities").await
}

#[tauri::command]
pub fn cancel_stream(stream_id: String, registry: State<'_, StreamRegistry>) {
    if let Ok(map) = registry.lock() {
        if let Some(token) = map.get(&stream_id) {
            token.cancel();
        }
    }
}

/// Frontend error sink: JS error/rejection/console hooks land here and are
/// appended to the kawai log file (see `logging.rs` for the location).
#[tauri::command]
pub fn frontend_log(level: String, message: String) {
    crate::logging::write(&level, &message);
}

/// Public RPC: register a new local account. Fails when the email is already
/// in the user directory (or its per-user data dir exists). Sends a welcome
/// email (best-effort). On success the session is established immediately —
/// in-memory only, so a signed-in user must sign in again after a restart.
#[tauri::command]
pub async fn auth_sign_up(
    email: String,
    password: String,
    session: State<'_, Session>,
) -> Result<UserInfo, String> {
    let user = logic::local_auth::auth_sign_up(&email, &password).await?;
    establish_local_session(&user.email, session)
}

/// Public RPC: email a 6-digit sign-up verification code to `email`.
#[tauri::command]
pub async fn auth_send_code(email: String) -> Result<(), String> {
    logic::email::send_sign_up_code(&email).await.map_err(|e| e.to_string())
}

/// Public RPC: check the sign-up code the user received by email.
#[tauri::command]
pub fn auth_verify_code(email: String, code: String) -> Result<(), String> {
    if logic::email::verify_sign_up_code(&email, &code) {
        Ok(())
    } else {
        Err("verification code is invalid or expired".into())
    }
}

/// Public RPC: sign in with email+password (local user directory) and
/// establish the session directly.
#[tauri::command]
pub async fn auth_sign_in(
    email: String,
    password: String,
    session: State<'_, Session>,
) -> Result<UserInfo, String> {
    let user = logic::local_auth::auth_sign_in(&email, &password).await?;
    establish_local_session(&user.email, session)
}

/// Public RPC: ask the worker to email a password-reset code. The code is
/// generated and verified worker-side — the client never sees it.
#[tauri::command]
pub async fn auth_reset_request(email: String) -> Result<(), String> {
    logic::local_auth::auth_reset_request(&email)
        .await
        .map_err(|e| e.to_string())
}

/// Public RPC: complete the password reset with the emailed code. The reset
/// revokes every outstanding bearer at the worker, so a locally signed-in
/// session for this email is dropped as well.
#[tauri::command]
pub async fn auth_reset_confirm(
    email: String,
    code: String,
    new_password: String,
    session: State<'_, Session>,
) -> Result<(), String> {
    let email = email.trim().to_lowercase();
    logic::local_auth::auth_reset_confirm(&email, &code, &new_password).await?;
    // If this device was signed in as the reset user, its session is already
    // dead server-side — clear the local state so the UI shows sign-in.
    let signed_in = session.read().ok().and_then(|g| g.clone());
    if signed_in.as_deref() == Some(email.as_str()) {
        clear_local_session(&session, &email);
    }
    Ok(())
}

/// Public RPC: permanently delete the account at the worker. Proof = the
/// password (the client derives the credential exactly like sign-in; the
/// password itself never travels). Success purges the account server-side
/// and revokes every bearer via the session epoch — the signed-in session
/// for this email is dropped as well.
#[tauri::command]
pub async fn auth_delete_account(
    email: String,
    password: String,
    session: State<'_, Session>,
) -> Result<(), String> {
    let email = email.trim().to_lowercase();
    logic::local_auth::auth_delete_account(&email, &password).await?;
    let signed_in = session.read().ok().and_then(|g| g.clone());
    if signed_in.as_deref() == Some(email.as_str()) {
        clear_local_session(&session, &email);
    }
    Ok(())
}

/// Set the in-memory session to a signed-in email (the identity).
fn establish_local_session(email: &str, session: State<'_, Session>) -> Result<UserInfo, String> {
    *session
        .write()
        .map_err(|_| "session state unavailable (lock poisoned)".to_string())? =
        Some(email.to_string());
    // Single-user desktop process: attribute every generation — including
    // tool one-shots with no user in scope — to this email via telemetry's
    // process-wide current user (the billing recap reads that metric label).
    kawai_telemetry::set_current_user(Some(email));
    // The freshly minted bearer also unlocks the worker's model-routed LLM
    // gateway. Published HERE (not in `persist_token`, which the multi-user
    // web server also runs) so the ambient credential never crosses accounts.
    if let Some(token) = logic::local_auth::stored_token(email) {
        remote_llm::set_gateway_bearer(Some(token.clone()));
        // The NeuroSploit harness calls the SAME OpenAI-compatible gateway
        // (`/v1` passthrough) as remote-llm's gateway tier — same worker URL
        // source, same bearer. Without this injection a deep audit would run
        // its own model pool keyless and fail on the first generation call.
        #[cfg(feature = "neurosploit")]
        {
            harness::set_gateway_endpoint(Some(format!(
                "{}/v1",
                logic::local_auth::worker_base_url()
            )));
            harness::set_gateway_bearer(Some(token));
        }
    }
    Ok(logic::whoami(email))
}

/// Sign out: revoke the worker bearer, then clear the in-memory session, the
/// persisted token and the restore pointer.
///
/// The revocation comes FIRST — once the token file is gone the bearer is
/// unrecoverable, and the worker would keep honouring it for its full 7-day
/// TTL (it is a self-contained signed value, not a server-side session).
/// Network failure is logged and swallowed: a sign-out must always succeed
/// locally.
#[tauri::command]
pub async fn logout(session: State<'_, Session>) -> Result<(), String> {
    let email = session.read().ok().and_then(|guard| guard.clone());
    if let Some(email) = email.as_deref() {
        if let Some(token) = logic::local_auth::stored_token(email) {
            if let Err(e) = logic::local_auth::revoke_token(&token).await {
                tracing::warn!(component = "auth", "session revocation failed: {e}");
            }
        }
    }
    if let Some(email) = email.as_deref() {
        clear_local_session(&session, email);
    }
    Ok(())
}

/// Drop the local side of a session: in-memory state, the stored token file,
/// the restore pointer, and the process-wide attribution user. Shared by
/// logout and the whoami-time rejection path (a bearer the worker refuses
/// must not survive to the next launch).
fn clear_local_session(session: &Session, email: &str) {
    if let Ok(mut guard) = session.write() {
        guard.take();
    }
    let _ = std::fs::remove_file(kawai_paths::auth_token(email));
    let _ = std::fs::remove_file(kawai_paths::last_session());
    kawai_telemetry::set_current_user(None);
    // Same funnel for the gateway tier: a torn-down session must not keep
    // funding remote-llm's gateway candidates — or the harness's deep-audit
    // pool, which would otherwise carry a revoked bearer into the next
    // account's run.
    remote_llm::set_gateway_bearer(None);
    #[cfg(feature = "neurosploit")]
    {
        harness::set_gateway_endpoint(None);
        harness::set_gateway_bearer(None);
    }
}

/// Authenticated RPC: report a problematic AI-generated output (Play's
/// Generative AI policy). The report is stored in the user's local DB and
/// surfaced to ops as a content-free telemetry event; nothing leaves the
/// device but that event.
#[tauri::command]
pub async fn report_ai_output(
    session: State<'_, Session>,
    session_id: Option<i64>,
    reason: String,
    note: String,
    excerpt: String,
) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    logic::ai_report::report_ai_output(&user_id, session_id, &reason, &note, &excerpt).await
}

/// Requires an active session. Demonstrates the auth-required pattern: the
/// wrapper resolves identity, `logic.rs` receives `user_id`.
///
/// Unlike the web twin (whose identity the middleware already verified
/// against the worker), the desktop session is local state — so this op
/// re-verifies the stored bearer on every call. A rejection (revoked,
/// expired, or a pre-`jti` mint) drops the local session and sends the UI
/// back to the login screen; an unreachable worker does NOT — offline use is
/// a supported mode, and the next online call re-checks.
#[tauri::command]
pub async fn whoami(session: State<'_, Session>) -> Result<UserInfo, String> {
    let email = session_user_id(&session)?;
    match logic::local_auth::verify_stored_bearer(&email).await {
        logic::local_auth::BearerCheck::Rejected(reason) => {
            tracing::warn!(component = "auth", "session rejected: {reason}");
            clear_local_session(&session, &email);
            Err("session expired — sign in again".to_string())
        }
        logic::local_auth::BearerCheck::Unreachable(e) => {
            tracing::warn!(component = "auth", "worker unreachable; serving local identity: {e}");
            Ok(logic::whoami(&email))
        }
        logic::local_auth::BearerCheck::Verified(_) => Ok(logic::whoami(&email)),
    }
}

/// Authenticated RPC: check whether an email address exists (syntax + MX +
/// SMTP probe, no mail sent). The identity gate is abuse control — outbound
/// SMTP probing is never offered signed-out — but the check itself is
/// identity-free. See `logic::email_check` for the crypto-provider startup
/// contract.
#[tauri::command]
pub async fn check_email_exists(
    session: State<'_, Session>,
    email: String,
) -> Result<logic::email_check::EmailCheckResult, String> {
    session_user_id(&session)?;
    logic::email_check::check_email_exists(&email).await
}

/// Pull the authenticated user id from the in-process session (desktop/mobile).
/// The web twin reads identity from the `Extension<String>` the middleware injects.
fn session_user_id(session: &Session) -> Result<String, String> {
    let guard = session
        .read()
        .map_err(|_| "session state unavailable (lock poisoned)".to_string())?;
    guard
        .clone()
        .ok_or_else(|| "not authenticated".to_string())
}

/// Session email → its stored worker bearer token (written at sign-in by
/// `local_auth::persist_token`, read exactly like the `worker_post` flow).
/// Desktop twin of the web handlers' raw `kawai_session` cookie read.
fn session_bearer(session: &Session) -> Result<String, String> {
    let email = session_user_id(session)?;
    logic::local_auth::stored_token(&email)
        .ok_or_else(|| "not authenticated (no token — sign in first)".to_string())
}

/// Authenticated RPC: start a new chat session. Sessions are created lazily
/// on the first message; no agent identity — supervisor runs in `auto` mode.
#[tauri::command]
pub async fn create_chat_session(session: State<'_, Session>) -> Result<ChatSession, String> {
    let user_id = session_user_id(&session)?;
    logic::create_chat_session(&user_id).await.map_err(|e| e.to_string())
}

/// Authenticated RPC: list the user's chat sessions, newest first. Defaults to
/// the active (non-archived) sidebar list; pass `archived: true` for the
/// archive view. An optional `query` filters by title or message content.
#[tauri::command]
pub async fn list_chat_sessions(
    archived: Option<bool>,
    query: Option<String>,
    session: State<'_, Session>,
) -> Result<Vec<ChatSession>, String> {
    let user_id = session_user_id(&session)?;
    logic::list_chat_sessions(&user_id, archived.unwrap_or(false), query.as_deref())
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: rename a session (sidebar inline rename).
#[tauri::command]
pub async fn rename_chat_session(
    session_id: i64,
    title: String,
    session: State<'_, Session>,
) -> Result<ChatSession, String> {
    let user_id = session_user_id(&session)?;
    logic::rename_chat_session(&user_id, session_id, &title)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: archive or restore a session.
#[tauri::command]
pub async fn set_chat_session_archived(
    session_id: i64,
    archived: bool,
    session: State<'_, Session>,
) -> Result<ChatSession, String> {
    let user_id = session_user_id(&session)?;
    logic::set_chat_session_archived(&user_id, session_id, archived)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: list the most recent supervisor runs across sessions
/// (landing hero's cross-session recents), newest first.
#[tauri::command]
pub async fn list_recent_runs(
    limit: Option<i64>,
    session: State<'_, Session>,
) -> Result<Vec<RecentRun>, String> {
    let user_id = session_user_id(&session)?;
    logic::list_recent_runs(&user_id, limit.unwrap_or(20))
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: list a session's messages, oldest first.
#[tauri::command]
pub async fn list_chat_messages(
    session_id: i64,
    session: State<'_, Session>,
) -> Result<Vec<ChatMessage>, String> {
    let user_id = session_user_id(&session)?;
    logic::list_chat_messages(&user_id, session_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: append a message to a session. The first user message
/// seeds the session title.
#[tauri::command]
pub async fn append_chat_message(
    session_id: i64,
    role: String,
    content: String,
    session: State<'_, Session>,
) -> Result<ChatMessage, String> {
    let user_id = session_user_id(&session)?;
    logic::append_chat_message(&user_id, session_id, &role, &content)
        .await
        .map_err(|e| {
            // History writes are best-effort on the caller side (fire-and-
            // forget persist) — without this log a rejection is invisible.
            tracing::warn!(component = "chat", user = %user_id, session = session_id, role = %role, len = content.len(), error = %e, "chat message persistence failed");
            e.to_string()
        })
}

/// Authenticated RPC: overwrite one message's content in place (the
/// supervisor's partial-plan snapshots — appended once, updated per step).
#[tauri::command]
pub async fn update_chat_message(
    session_id: i64,
    message_id: i64,
    content: String,
    session: State<'_, Session>,
) -> Result<ChatMessage, String> {
    let user_id = session_user_id(&session)?;
    logic::update_chat_message(&user_id, session_id, message_id, &content)
        .await
        .map(|msg| {
            // Success breadcrumb — the supervisor's terminal plan-record write
            // was observed to vanish SILENTLY (frontend swallows the error,
            // backend never sees the call). This line makes every record
            // write visible in app.log, so the next occurrence shows exactly
            // which writes arrived and which never did.
            tracing::info!(
                component = "chat",
                user = %user_id,
                session = session_id,
                message = message_id,
                len = content.len(),
                terminal_record = content.contains("\"type\":\"supervisor-plan\"") && !content.contains("\"partial\""),
                "chat message updated"
            );
            msg
        })
        .map_err(|e| {
            // History writes are best-effort on the caller side (fire-and-
            // forget persist) — without this log a rejection is invisible.
            tracing::warn!(component = "chat", user = %user_id, session = session_id, message = message_id, len = content.len(), error = %e, "chat message update failed");
            e.to_string()
        })
}

/// Authenticated RPC: delete a chat session and its messages.
#[tauri::command]
pub async fn delete_chat_session(
    session_id: i64,
    session: State<'_, Session>,
) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    logic::delete_chat_session(&user_id, session_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: archive every session idle past the auto-archive
/// window; returns how many sessions were archived.
#[tauri::command]
pub async fn archive_stale_sessions(session: State<'_, Session>) -> Result<i64, String> {
    let user_id = session_user_id(&session)?;
    logic::archive_stale_sessions(&user_id).await.map_err(|e| e.to_string())
}

// ── Skills (ungated; plain libsql CRUD) ────────────────────────────────────

/// Authenticated RPC: create a skill (SKILL.md body stored verbatim).
#[tauri::command]
pub async fn skill_create(
    name: String,
    description: Option<String>,
    content: String,
    session: State<'_, Session>,
) -> Result<logic::skills::Skill, String> {
    let user_id = session_user_id(&session)?;
    logic::skills::skill_create(
        &user_id,
        &name,
        description.as_deref().unwrap_or(""),
        &content,
    )
    .await
    .map_err(|e| e.to_string())
}

/// Authenticated RPC: list skills (summaries, newest-updated first).
#[tauri::command]
pub async fn skill_list(
    session: State<'_, Session>,
) -> Result<Vec<logic::skills::SkillSummary>, String> {
    let user_id = session_user_id(&session)?;
    logic::skills::skill_list(&user_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: suggest short follow-up requests for a just-finished
/// deliverable. Never fails — logic degrades to an empty vec, the frontend
/// keeps its static chips. The `Result`
/// is a Tauri requirement for async commands holding `State`; it is always
/// `Ok`.
#[tauri::command]
pub async fn suggest_followups(
    excerpt: String,
    session_id: Option<i64>,
    session: State<'_, Session>,
) -> Result<Vec<String>, String> {
    let user_id = session_user_id(&session)?;
    Ok(logic::suggest_followups(&user_id, session_id, excerpt).await)
}

/// Authenticated RPC: translate a finished deliverable into another
/// language — one remote-llm one-shot returning the translated markdown.
#[tauri::command]
pub async fn translate_deliverable(
    markdown: String,
    language: String,
    session_id: Option<i64>,
    session: State<'_, Session>,
) -> Result<String, String> {
    let user_id = session_user_id(&session)?;
    logic::translate_deliverable(&user_id, session_id, &markdown, &language)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: saved translations (language chips) for this exact
/// deliverable text plus its detected source language — metadata only;
/// restoring a chip rides the translate op's cache hit, so no stored body
/// ships and no LLM call happens.
#[tauri::command]
pub async fn deliverable_translations(
    markdown: String,
    session: State<'_, Session>,
) -> Result<DeliverableTranslations, String> {
    let user_id = session_user_id(&session)?;
    logic::deliverable_translations(&user_id, &markdown)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: Generator panel history (all Civitai lanes), newest
/// first — the results strip's source of truth.
#[tauri::command]
pub async fn generation_history(
    lane: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
    session: State<'_, Session>,
) -> Result<Vec<logic::generation_jobs::GenerationJob>, String> {
    let user_id = session_user_id(&session)?;
    logic::generation_history(&user_id, lane, limit, offset)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: remove one history row — failed/abandoned running job
/// or the panel's "remove from history" (office-store files are NOT touched).
#[tauri::command]
pub async fn generation_job_delete(
    job_id: String,
    session: State<'_, Session>,
) -> Result<bool, String> {
    let user_id = session_user_id(&session)?;
    logic::generation_job_delete(&user_id, &job_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: fetch one skill including its body; None → null.
#[tauri::command]
pub async fn skill_get(
    skill_id: String,
    session: State<'_, Session>,
) -> Result<Option<logic::skills::Skill>, String> {
    let user_id = session_user_id(&session)?;
    logic::skills::skill_get(&user_id, &skill_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: update any subset of name/description/content;
/// bumps the version. None for unknown ids.
#[tauri::command]
pub async fn skill_update(
    skill_id: String,
    name: Option<String>,
    description: Option<String>,
    content: Option<String>,
    session: State<'_, Session>,
) -> Result<Option<logic::skills::Skill>, String> {
    let user_id = session_user_id(&session)?;
    logic::skills::skill_update(
        &user_id,
        &skill_id,
        name.as_deref(),
        description.as_deref(),
        content.as_deref(),
    )
    .await
    .map_err(|e| e.to_string())
}

/// Authenticated RPC: delete a skill; returns whether a row was removed.
#[tauri::command]
pub async fn skill_delete(skill_id: String, session: State<'_, Session>) -> Result<bool, String> {
    let user_id = session_user_id(&session)?;
    logic::skills::skill_delete(&user_id, &skill_id)
        .await
        .map_err(|e| e.to_string())
}

// ── L1 memories (ungated CRUD; extraction uses the hybrid cloud tier) ──────

/// Authenticated RPC: create a memory item manually.
#[tauri::command]
pub async fn memory_create(
    kind: String,
    title: String,
    content: String,
    session: State<'_, Session>,
) -> Result<logic::memory::MemoryItem, String> {
    let user_id = session_user_id(&session)?;
    logic::memory::memory_create(&user_id, &kind, &title, &content)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: best-effort startup location sync — one keyless ipwho
/// lookup of the device's public IP, upserted as a single low-confidence
/// `inferred` memory (`Ok(None)` when offline/unchanged). Also spawned
/// automatically at desktop startup after session restore.
#[tauri::command]
pub async fn memory_location_sync(
    session: State<'_, Session>,
) -> Result<Option<logic::memory::MemoryItem>, String> {
    let user_id = session_user_id(&session)?;
    tokio::spawn(async move { crate::agent_registry::location_sync_via_tool(&user_id).await });
    Ok(None)
}

/// Authenticated RPC: list all memories, newest-updated first.
#[tauri::command]
pub async fn memory_list(
    session: State<'_, Session>,
) -> Result<Vec<logic::memory::MemoryItem>, String> {
    let user_id = session_user_id(&session)?;
    logic::memory::memory_list(&user_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: update a memory's kind/title/content (any subset).
#[tauri::command]
pub async fn memory_update(
    memory_id: String,
    kind: Option<String>,
    title: Option<String>,
    content: Option<String>,
    session: State<'_, Session>,
) -> Result<Option<logic::memory::MemoryItem>, String> {
    let user_id = session_user_id(&session)?;
    logic::memory::memory_update(
        &user_id,
        &memory_id,
        kind.as_deref(),
        title.as_deref(),
        content.as_deref(),
    )
    .await
    .map_err(|e| e.to_string())
}

/// Authenticated RPC: delete a memory; returns whether a row was removed.
#[tauri::command]
pub async fn memory_delete(memory_id: String, session: State<'_, Session>) -> Result<bool, String> {
    let user_id = session_user_id(&session)?;
    logic::memory::memory_delete(&user_id, &memory_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: list agent experiences, newest first (optional
/// agent/session filters).
#[tauri::command]
pub async fn experience_list(
    agent_id: Option<String>,
    session_id: Option<i64>,
    session: State<'_, Session>,
) -> Result<Vec<logic::experience::ExperienceItem>, String> {
    let user_id = session_user_id(&session)?;
    logic::experience::experience_list(
        &user_id,
        agent_id.as_deref(),
        session_id,
        None,
    )
    .await
    .map_err(|e| e.to_string())
}

/// Authenticated RPC: delete one agent experience.
#[tauri::command]
pub async fn experience_delete(
    experience_id: String,
    session: State<'_, Session>,
) -> Result<bool, String> {
    let user_id = session_user_id(&session)?;
    logic::experience::experience_delete(&user_id, &experience_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: read the onboarding gate state.
#[tauri::command]
pub async fn onboarding_status(
    session: State<'_, Session>,
) -> Result<logic::onboarding::OnboardingStatus, String> {
    let user_id = session_user_id(&session)?;
    logic::onboarding::onboarding_status(&user_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated streaming RPC: run the context-gathering pipeline.
#[tauri::command]
pub async fn onboarding_run(
    stream_id: String,
    sources: logic::onboarding::OnboardingSources,
    on_event: Channel<kawai_events::OnboardingEvent>,
    session: State<'_, Session>,
    registry: State<'_, StreamRegistry>,
) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    let stream = logic::onboarding::onboarding_run_stream(user_id, sources);
    run_streaming(stream_id, on_event, &registry, stream, None, "running onboarding").await
}

/// Authenticated RPC: mark onboarding done with zero sources.
#[tauri::command]
pub async fn onboarding_skip(session: State<'_, Session>) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    logic::onboarding::onboarding_skip(&user_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: clear onboarding state + profile memories (dev/re-run).
#[tauri::command]
pub async fn onboarding_reset(session: State<'_, Session>) -> Result<usize, String> {
    let user_id = session_user_id(&session)?;
    logic::onboarding::onboarding_reset(&user_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: import an uploaded document (LinkedIn data export /
/// resume / bio, already in the office store) as an onboarding source.
#[tauri::command]
pub async fn onboarding_import_document(
    file_id: String,
    session: State<'_, Session>,
) -> Result<u32, String> {
    let user_id = session_user_id(&session)?;
    logic::onboarding::onboarding_import_document(&user_id, &file_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: list profile facets (dropped rows behind a flag).
#[tauri::command]
pub async fn facet_list(
    include_dropped: Option<bool>,
    session: State<'_, Session>,
) -> Result<Vec<logic::memory::ProfileFacet>, String> {
    let user_id = session_user_id(&session)?;
    logic::memory::facet_list(&user_id, include_dropped.unwrap_or(false))
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: pin or unpin a facet.
#[tauri::command]
pub async fn facet_pin(
    key: String,
    pinned: bool,
    session: State<'_, Session>,
) -> Result<bool, String> {
    let user_id = session_user_id(&session)?;
    logic::memory::facet_pin(&user_id, &key, pinned)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: drop one facet (user veto).
#[tauri::command]
pub async fn facet_forget(key: String, session: State<'_, Session>) -> Result<bool, String> {
    let user_id = session_user_id(&session)?;
    logic::memory::facet_forget(&user_id, &key)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: delete all non-pinned facets (openhuman reset
/// semantics). Returns how many rows were removed.
#[tauri::command]
pub async fn facet_reset_non_pinned(session: State<'_, Session>) -> Result<usize, String> {
    let user_id = session_user_id(&session)?;
    logic::memory::facet_reset_non_pinned(&user_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: extract memories from a session's transcript via the
/// cloud tier (needs the hybrid vault); dedups and stores the results.
#[tauri::command]
pub async fn memory_extract(
    session_id: i64,
    session: State<'_, Session>,
) -> Result<Vec<logic::memory::MemoryItem>, String> {
    let user_id = session_user_id(&session)?;
    logic::memory::memory_extract(&user_id, session_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: search memories by semantic similarity (hybrid:
/// vector cosine + BM25 via RRF fusion). Falls back to newest-first
/// when the embedding provider is unavailable.
#[tauri::command]
pub async fn memory_search(
    query: String,
    limit: Option<usize>,
    session: State<'_, Session>,
) -> Result<Vec<logic::memory::MemoryItem>, String> {
    let user_id = session_user_id(&session)?;
    logic::memory::memory_search(&user_id, &query, limit)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: merge redundant memories (embedding clustering +
/// cloud LLM merge; needs the hybrid vault).
#[tauri::command]
pub async fn memory_consolidate(
    session: State<'_, Session>,
) -> Result<logic::memory::ConsolidationReport, String> {
    let user_id = session_user_id(&session)?;
    logic::memory::memory_consolidate(&user_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: entity-graph lookup — extract entities from the query,
/// match stored memory entities, return each with its mentioning memories.
#[tauri::command]
pub async fn memory_graph_search(
    query: String,
    limit: Option<usize>,
    session: State<'_, Session>,
) -> Result<Vec<logic::memory::MemoryGraphHit>, String> {
    let user_id = session_user_id(&session)?;
    logic::memory::memory_graph_search(&user_id, &query, limit)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: export the whole entity-memory graph for the UI
/// visualization (memories newest-first + their entities + mention edges).
#[tauri::command]
pub async fn memory_graph_export(
    limit: Option<usize>,
    session: State<'_, Session>,
) -> Result<logic::memory::MemoryGraphExport, String> {
    let user_id = session_user_id(&session)?;
    logic::memory::memory_graph_export(&user_id, limit)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: regenerate ALL L2 scenes (embedding clustering + cloud
/// LLM naming; needs the hybrid vault). Replace-all semantics.
#[tauri::command]
pub async fn memory_scene_extract(
    session: State<'_, Session>,
) -> Result<Vec<logic::memory::SceneHit>, String> {
    let user_id = session_user_id(&session)?;
    logic::memory::memory_scene_extract(&user_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: list stored L2 scenes with their member memories.
#[tauri::command]
pub async fn memory_scene_list(
    session: State<'_, Session>,
) -> Result<Vec<logic::memory::SceneHit>, String> {
    let user_id = session_user_id(&session)?;
    logic::memory::memory_scene_list(&user_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: (re)generate the L3 persona from all memories via the
/// cloud tier; returns the persona text.
#[tauri::command]
pub async fn memory_persona_generate(
    session: State<'_, Session>,
) -> Result<String, String> {
    let user_id = session_user_id(&session)?;
    logic::memory::memory_persona_generate(&user_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: the stored L3 persona text, if any.
#[tauri::command]
pub async fn memory_persona_get(session: State<'_, Session>) -> Result<Option<String>, String> {
    let user_id = session_user_id(&session)?;
    logic::memory::memory_persona_get(&user_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: regenerate a session title via Cloudflare Workers AI
/// (3-6 words from the session's goal + final output). Fire-and-forget on the
/// client; the offline substr title stays on failure.
#[tauri::command]
pub async fn generate_session_title(
    session_id: i64,
    session: State<'_, Session>,
) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    logic::generate_session_title(&user_id, session_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: load an on-device model (`.litertlm`). Identity is
/// resolved at the edge as usual; the engine lives in `logic.rs`. When
/// `model_path` is omitted the backend resolves it via `logic::resolve_model_path`.
#[cfg(feature = "litert")]
#[tauri::command]
pub async fn local_load_model(
    model_path: Option<String>,
    gpu: Option<bool>,
    speculative_decoding: Option<bool>,
    max_num_images: Option<i32>,
    tools_json: Option<String>,
    session: State<'_, Session>,
) -> Result<logic::local_llm::LocalModelInfo, String> {
    let user_id = session_user_id(&session)?;
    let model_path = match model_path {
        Some(p) if !p.is_empty() => p,
        _ => {
            // Try local candidates first, then download from HuggingFace Hub.
            match logic::resolve_model_path() {
                Ok(p) => p,
                Err(_) => logic::ensure_model().await.map_err(|e| e.to_string())?,
            }
        }
    };
    let result = logic::local_llm::load_model(
        &user_id,
        &model_path,
        gpu.unwrap_or(default_gpu()),
        speculative_decoding.unwrap_or(false),
        max_num_images.unwrap_or(1),
        tools_json,
    )
    .await;
    if let Err(e) = &result {
        tracing::warn!(component = "local_llm", error = %e, "model load failed");
    }
    result
}

/// Whether an omitted `gpu` flag means GPU. Desktop keeps the GPU default so
/// a file that DECLARES GPU support uses its GPU halving ladder; for a
/// constraint-less bundle (the plain E4B) `load_attempts` gates the GPU rungs
/// off anyway — its desktop mixed-GPU path generates corrupted tokens (see
/// the Landmines GPU-rung entry) — so the default costs nothing today. On
/// Android the flag still defaults to CPU — but `load_model` treats a
/// CPU-default load as GPU-FIRST with CPU fallback (`load_attempts`): phones
/// with a working OpenCL stack (Adreno/Mali) load on the GPU either way, and
/// the flag only selects between the GPU-only halving ladder and the
/// GPU→CPU fallback ladder.
#[cfg(feature = "litert")]
pub(crate) fn default_gpu() -> bool {
    !cfg!(target_os = "android")
}

/// Authenticated RPC: return the current on-device model status.
#[cfg(feature = "litert")]
#[tauri::command]
pub async fn local_model_status(
    session: State<'_, Session>,
) -> Result<logic::local_llm::LocalModelStatus, String> {
    let _user_id = session_user_id(&session)?;
    Ok(logic::local_model_status())
}

/// Authenticated streaming: on-device chat. Same stream_id + Channel +
/// cancellation registry pattern as `generate_activity`; tokens come from the
/// LiteRT-LM C callback running on the blocking pool.
#[cfg(feature = "litert")]
#[tauri::command]
pub async fn local_chat(
    prompt: String,
    image: Option<String>,
    audio: Option<String>,
    stream_id: String,
    on_event: Channel<logic::local_llm::LocalChatEvent>,
    registry: State<'_, StreamRegistry>,
    session: State<'_, Session>,
) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    let registry = Arc::clone(&registry);
    let stream = logic::local_llm::local_chat(user_id, prompt, image, audio, true);
    run_streaming(stream_id, on_event, &registry, stream, None, "generating a reply").await
}

/// Authenticated RPC: reset the conversation history (fresh chat, same model).
#[cfg(feature = "litert")]
#[tauri::command]
pub async fn local_llm_reset(session: State<'_, Session>) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    logic::local_llm::reset_conversation(&user_id).await
}

/// Authenticated RPC: enable or disable thinking mode for subsequent chats.
#[cfg(feature = "litert")]
#[tauri::command]
pub fn local_llm_set_thinking(session: State<'_, Session>, enabled: bool) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    logic::local_llm::set_thinking(&user_id, enabled);
    Ok(())
}

/// Authenticated RPC: unload the model and free all resources.
#[cfg(feature = "litert")]
#[tauri::command]
pub async fn local_llm_unload(session: State<'_, Session>) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    logic::local_llm::unload_model(&user_id).await
}

/// Authenticated RPC: get test tool definitions for native function calling.
#[cfg(feature = "litert")]
#[tauri::command]
pub fn local_llm_get_test_tools() -> Result<String, String> {
    Ok(logic::local_llm::get_test_tools_json())
}

/// Authenticated RPC: get crates tool definitions for native function calling.
#[cfg(feature = "litert")]
#[tauri::command]
#[allow(dead_code)]
pub fn local_llm_get_agent_tools(tool_names: Vec<String>) -> Result<String, String> {
    let names: Vec<&str> = tool_names.iter().map(|s| s.as_str()).collect();
    Ok(logic::local_llm::get_agent_tools_json(&names))
}

// ── Office document ops (feature "office") ──────────────────────────────────
//
// Thin wrappers over logic::office; identity resolved at the edge as always.
// File content addresses are opaque ids — never paths (except import's
// sourcePath, the one sanctioned way in).

/// Authenticated RPC: import a file into the office store — either from an
/// absolute path (desktop picker/drag-drop) or as base64 (webview blob).
#[tauri::command]
pub fn office_import_file(
    source_path: Option<String>,
    name: Option<String>,
    data_base64: Option<String>,
    session: State<'_, Session>,
) -> Result<logic::office::OfficeFile, String> {
    let user_id = session_user_id(&session)?;
    logic::import_office_file(
        &user_id,
        source_path.as_deref(),
        name.as_deref(),
        data_base64.as_deref(),
    )
    .map_err(|e| e.to_string())
}

/// ── QRIS top-up — 5 auth-required thin ────────
/// proxies to the worker. The bearer is the session's stored Ed25519 token;
/// the frontend only sends op args (camelCase → snake_case params), never a
/// token or user id.
///
/// Public preview of the static QRIS payload + pay-as-you-go range config.
#[tauri::command]
pub async fn topup_qris_preview(
    session: State<'_, Session>,
) -> Result<logic::topup::Preview, String> {
    let token = session_bearer(&session)?;
    logic::topup::topup_qris_preview(&token).await
}

/// Claim a unique-nominal bill for `amount` (base IDR, kelipatan 1000,
/// 10000–99000). Idempotent per email — an existing active pending row is
/// returned unchanged.
#[tauri::command]
pub async fn topup_qris_claim(
    amount: i64,
    session: State<'_, Session>,
) -> Result<logic::topup::Claim, String> {
    let token = session_bearer(&session)?;
    logic::topup::topup_qris_claim(&token, amount).await
}

/// Poll a claimed top-up's status (owner-scoped on the worker).
#[tauri::command]
pub async fn topup_qris_status(
    tx_id: String,
    session: State<'_, Session>,
) -> Result<Option<logic::topup::Status>, String> {
    let token = session_bearer(&session)?;
    logic::topup::topup_qris_status(&token, &tx_id).await
}

/// The owner's active pending QRIS claim, if any (recovery on page mount).
#[tauri::command]
pub async fn topup_qris_active(
    session: State<'_, Session>,
) -> Result<Option<logic::topup::Claim>, String> {
    let token = session_bearer(&session)?;
    logic::topup::topup_qris_active(&token).await
}

/// Cancel the owner's pending QRIS claim — frees the unique nominal.
#[tauri::command]
pub async fn topup_qris_cancel(
    tx_id: String,
    session: State<'_, Session>,
) -> Result<(), String> {
    let token = session_bearer(&session)?;
    logic::topup::topup_qris_cancel(&token, &tx_id).await
}

/// Current token balance (0 for an account that never topped up).
#[tauri::command]
pub async fn topup_balance(session: State<'_, Session>) -> Result<logic::topup::Balance, String> {
    let user_id = session_user_id(&session)?;
    let token = session_bearer(&session)?;
    // Cached variant: every real worker read refreshes the offline snapshot,
    // so a top-up followed by an immediate network loss still gates on the
    // new balance. Same fn the gate uses — one writer shape, one table.
    logic::topup::topup_balance_cached(&user_id, &token).await
}

/// Balance ledger history, newest first — top-ups positive, usage debits
/// negative (the Top Up page's Riwayat section).
#[tauri::command]
pub async fn topup_history(
    session: State<'_, Session>,
) -> Result<logic::topup::History, String> {
    let token = session_bearer(&session)?;
    logic::topup::topup_history(&token).await
}

/// Redeem a single-use voucher code for tokens (Top Up page card).
#[tauri::command]
pub async fn topup_voucher_redeem(
    session: State<'_, Session>,
    code: String,
) -> Result<logic::topup::VoucherRedeem, String> {
    let token = session_bearer(&session)?;
    logic::topup::topup_voucher_redeem(&token, &code).await
}

/// ── IAP top-up (Google Play Billing — `release-android-play` build) ────────
/// Auth-required thin proxies sharing `logic::topup` with the web routes.
/// The purchase itself happens in the webview via the tauri-plugin-iap JS
/// API; these ops only surface the build flag and the worker's verify +
/// credit round-trip.

/// Whether this build ships the IAP channel (compile-time `iap` feature) +
/// the Play `obfuscatedAccountId` (sha256 of the session identity).
#[tauri::command]
pub fn topup_iap_available(session: State<'_, Session>) -> Result<logic::topup::IapAvailable, String> {
    let user_id = session_user_id(&session)?;
    Ok(logic::topup::iap_available(&user_id))
}

/// The server-owned Play catalog (productId → tokens).
#[tauri::command]
pub async fn topup_iap_products(
    session: State<'_, Session>,
) -> Result<logic::topup::IapProducts, String> {
    let token = session_bearer(&session)?;
    logic::topup::topup_iap_products(&token).await
}

/// Verify a completed Play purchase against the worker (Google Play
/// Developer API server-side), credit the ledger idempotently per orderId
/// and return the new balance. The frontend consumes the purchase after this
/// succeeds.
#[tauri::command]
pub async fn topup_iap_redeem(
    product_id: String,
    purchase_token: String,
    order_id: String,
    session: State<'_, Session>,
) -> Result<logic::topup::IapRedeem, String> {
    let token = session_bearer(&session)?;
    logic::topup::topup_iap_redeem(&token, &product_id, &purchase_token, &order_id).await
}

// ── Computer-use lane (builtin.computer) ────────────────────────────────────
// Desktop-only: the vendored agent-desktop engines run in-process on a
// dedicated adapter thread (logic/computer.rs). No web route — the lane has
// no web surface, the same deliberate break of the two-wrappers invariant as
// the other local lanes. Every op returns a flat `kind`-tagged envelope;
// op-level failures ride `ok:false` + the agent-desktop error code, never a
// bare error.

/// Runtime + permission state for the lane.
#[cfg(feature = "computer")]
#[tauri::command]
pub async fn computer_status() -> Result<serde_json::Value, String> {
    logic::computer::status().await
}

/// Accessibility permission state; `request` triggers the system grant
/// dialog, `guide` opens the guided pane.
#[cfg(feature = "computer")]
#[tauri::command]
pub async fn computer_permissions(
    request: logic::computer::PermissionsRequest,
) -> Result<serde_json::Value, String> {
    logic::computer::permissions(request).await
}

/// One accessibility-tree snapshot with actionable refs.
#[cfg(feature = "computer")]
#[tauri::command]
pub async fn computer_snapshot(
    request: logic::computer::SnapshotRequest,
) -> Result<serde_json::Value, String> {
    logic::computer::snapshot(request).await
}

/// Find elements by identity/state filters without taking a whole tree.
#[cfg(feature = "computer")]
#[tauri::command]
pub async fn computer_find(
    request: logic::computer::FindRequest,
) -> Result<serde_json::Value, String> {
    logic::computer::find(request).await
}

/// Launch an app (or attach to a running instance).
#[cfg(feature = "computer")]
#[tauri::command]
pub async fn computer_launch(
    request: logic::computer::LaunchRequest,
) -> Result<serde_json::Value, String> {
    logic::computer::launch(request).await
}

/// Close one app (graceful by default; `force` terminates).
#[cfg(feature = "computer")]
#[tauri::command]
pub async fn computer_close_app(
    request: logic::computer::CloseAppRequest,
) -> Result<serde_json::Value, String> {
    logic::computer::close_app(request).await
}

/// Wait for a desktop condition (sleep, element, window, text, menu,
/// notification, surface, or event).
#[cfg(feature = "computer")]
#[tauri::command]
pub async fn computer_wait(
    request: logic::computer::WaitRequest,
) -> Result<serde_json::Value, String> {
    logic::computer::wait(request).await
}

/// Click / double-click / right-click one ref from a live snapshot.
#[cfg(feature = "computer")]
#[tauri::command]
pub async fn computer_click(
    request: logic::computer::ClickRequest,
) -> Result<serde_json::Value, String> {
    logic::computer::click(request).await
}

/// Type text into one ref.
#[cfg(feature = "computer")]
#[tauri::command]
pub async fn computer_type(
    request: logic::computer::TypeRequest,
) -> Result<serde_json::Value, String> {
    logic::computer::type_text(request).await
}

/// Replace a field's value in one ref.
#[cfg(feature = "computer")]
#[tauri::command]
pub async fn computer_set_value(
    request: logic::computer::SetValueRequest,
) -> Result<serde_json::Value, String> {
    logic::computer::set_value(request).await
}

/// Run a semantic form action on one ref.
#[cfg(feature = "computer")]
#[tauri::command]
pub async fn computer_form_action(
    request: logic::computer::FormActionRequest,
) -> Result<serde_json::Value, String> {
    logic::computer::form_action(request).await
}

/// Press a key combo on the frontmost app or a named target.
#[cfg(feature = "computer")]
#[tauri::command]
pub async fn computer_key(
    request: logic::computer::KeyRequest,
) -> Result<serde_json::Value, String> {
    logic::computer::key(request).await
}

/// Scroll inside one ref.
#[cfg(feature = "computer")]
#[tauri::command]
pub async fn computer_scroll(
    request: logic::computer::ScrollRequest,
) -> Result<serde_json::Value, String> {
    logic::computer::scroll(request).await
}

/// Running apps the accessibility tree can address.
#[cfg(feature = "computer")]
#[tauri::command]
pub async fn computer_list_apps(
    request: logic::computer::AppsRequest,
) -> Result<serde_json::Value, String> {
    logic::computer::list_apps(request).await
}

/// Windows of one app (or all apps).
#[cfg(feature = "computer")]
#[tauri::command]
pub async fn computer_list_windows(
    request: logic::computer::WindowsRequest,
) -> Result<serde_json::Value, String> {
    logic::computer::list_windows(request).await
}

/// Bring one window forward.
#[cfg(feature = "computer")]
#[tauri::command]
pub async fn computer_focus_window(
    request: logic::computer::FocusRequest,
) -> Result<serde_json::Value, String> {
    logic::computer::focus_window(request).await
}

/// Read the system clipboard (text, file URLs, or an image).
#[cfg(feature = "computer")]
#[tauri::command]
pub async fn computer_clipboard_get(
    request: logic::computer::ClipboardGetRequest,
) -> Result<serde_json::Value, String> {
    logic::computer::clipboard_get(request).await
}

/// Replace the system clipboard (text, PNG image, or file URLs).
#[cfg(feature = "computer")]
#[tauri::command]
pub async fn computer_clipboard_set(
    request: logic::computer::ClipboardSetRequest,
) -> Result<serde_json::Value, String> {
    logic::computer::clipboard_set(request).await
}

/// Empty the system clipboard.
#[cfg(feature = "computer")]
#[tauri::command]
pub async fn computer_clipboard_clear(
    request: logic::computer::ClipboardClearRequest,
) -> Result<serde_json::Value, String> {
    logic::computer::clipboard_clear(request).await
}

/// Minimize / maximize / restore / move / resize one window.
#[cfg(feature = "computer")]
#[tauri::command]
pub async fn computer_window(
    request: logic::computer::WindowOpRequest,
) -> Result<serde_json::Value, String> {
    logic::computer::window_op(request).await
}

/// Attached displays (the coordinate space window placement uses).
#[cfg(feature = "computer")]
#[tauri::command]
pub async fn computer_list_displays(
    request: logic::computer::DisplaysRequest,
) -> Result<serde_json::Value, String> {
    logic::computer::list_displays(request).await
}

/// Move the pointer over a ref (or point) to reveal hover-only UI.
#[cfg(feature = "computer")]
#[tauri::command]
pub async fn computer_hover(
    request: logic::computer::HoverRequest,
) -> Result<serde_json::Value, String> {
    logic::computer::hover(request).await
}

/// The user's visible notifications.
#[cfg(feature = "computer")]
#[tauri::command]
pub async fn computer_list_notifications(
    request: logic::computer::NotificationsRequest,
) -> Result<serde_json::Value, String> {
    logic::computer::list_notifications(request).await
}

/// Dismiss one notification by index.
#[cfg(feature = "computer")]
#[tauri::command]
pub async fn computer_dismiss_notification(
    request: logic::computer::DismissNotificationRequest,
) -> Result<serde_json::Value, String> {
    logic::computer::dismiss_notification(request).await
}

/// Dismiss every visible notification.
#[cfg(feature = "computer")]
#[tauri::command]
pub async fn computer_dismiss_all_notifications(
    request: logic::computer::DismissAllNotificationsRequest,
) -> Result<serde_json::Value, String> {
    logic::computer::dismiss_all_notifications(request).await
}

/// ── ManimGX animation lane (Generator panel) ────────────────────────────────
/// Desktop-only (runtime-gated in `logic::manimgx`, never cfg-gated): first
/// use provisions `uv` + managed CPython + ManimGX into the app data dir.
/// Renders land in the per-user office Library. No web route — the lane has no
/// web surface, a deliberate break of the two-wrappers invariant.

/// Public RPC: device runtime state for the lane's setup card (`supported` is
/// the desktop gate; `ready` is a file read, never a subprocess probe).
#[tauri::command]
pub fn manimgx_status() -> logic::manimgx::ManimgxStatus {
    logic::manimgx::status()
}

/// Public streaming op: provision the runtime (uv → managed Python → ManimGX →
/// verify). Idempotent — `ready` answers at once. `cancel_stream` aborts the
/// download and any in-flight child.
#[tauri::command]
pub async fn manimgx_setup(
    stream_id: String,
    on_event: Channel<logic::manimgx::SetupEvent>,
    registry: State<'_, StreamRegistry>,
) -> Result<(), String> {
    run_streaming(stream_id, on_event, &registry, logic::manimgx::setup_stream(), None, "provisioning the animation runtime").await
}

/// Load a saved AI Shorts Studio project from the user's Library.
#[tauri::command]
pub fn ai_shorts_project_load(
    file_id: String,
    session: State<'_, Session>,
) -> Result<logic::ai_shorts::ProjectFile, String> {
    let user_id = session_user_id(&session)?;
    logic::ai_shorts::load(&user_id, &file_id)
}

/// Validate and save an editable project in the user's Library.
#[tauri::command]
pub fn ai_shorts_project_save(
    project: logic::ai_shorts::StudioProject,
    file_id: Option<String>,
    session: State<'_, Session>,
) -> Result<logic::ai_shorts::ProjectFile, String> {
    let user_id = session_user_id(&session)?;
    logic::ai_shorts::save(&user_id, project, file_id.as_deref())
}

/// Build the canonical storyboard input and frame-budget summary for a project.
#[tauri::command]
pub fn ai_shorts_project_build(
    project: logic::ai_shorts::StudioProject,
    session: State<'_, Session>,
) -> Result<logic::ai_shorts::BuiltProject, String> {
    let user_id = session_user_id(&session)?;
    logic::ai_shorts::build(&user_id, &project)
}

/// Render one AI Shorts project: validate → storyboard (narration + stills +
/// motion) → video encode → MP4 in the Library. No web route — the AI Shorts
/// surface is Tauri-only like the other studio ops.
#[tauri::command]
pub async fn ai_shorts_project_render(
    session: State<'_, Session>,
    stream_id: String,
    on_event: Channel<logic::ai_shorts::RenderEvent>,
    registry: State<'_, StreamRegistry>,
    project: logic::ai_shorts::StudioProject,
) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    let token = CancellationToken::new();
    run_streaming(
        stream_id,
        on_event,
        &registry,
        logic::ai_shorts::render_stream(&user_id, project, token.clone()),
        Some(token),
        "rendering an AI Short",
    )
    .await
}

/// Encode a storyboard manifest into one MP4. No web route — the lane
/// composes Library artifacts and runs in-process through `media_codec` on
/// desktop; on Android the MediaCodec encoder slots in behind the same seam.
/// `cancel_stream` stops a motion frame sweep between frames and cancels the
/// in-process encode.
#[tauri::command]
pub async fn video_render(
    session: State<'_, Session>,
    stream_id: String,
    on_event: Channel<logic::video::VideoEvent>,
    registry: State<'_, StreamRegistry>,
    manifest_file_id: String,
    fps: Option<u32>,
) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    let request = logic::video::VideoRequest {
        manifest_file_id,
        fps,
    };
    let token = tokio_util::sync::CancellationToken::new();
    run_streaming(
        stream_id,
        on_event,
        &registry,
        logic::video::render_stream(&user_id, request, token.clone()),
        Some(token),
        "rendering a video",
    )
    .await
}

/// Auth streaming op: render one scene into the Library. Flat invoke args
/// (the frontend's `streamOperation` spreads input at the top level).
#[tauri::command]
pub async fn manimgx_render(
    session: State<'_, Session>,
    stream_id: String,
    on_event: Channel<logic::manimgx::RenderEvent>,
    registry: State<'_, StreamRegistry>,
    script: String,
    scene: Option<String>,
    resolution: Option<String>,
    fps: Option<u32>,
    preset: Option<String>,
    crf: Option<u8>,
) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    let request = logic::manimgx::RenderRequest {
        script,
        scene,
        resolution,
        fps,
        preset,
        crf,
    };
    run_streaming(
        stream_id,
        on_event,
        &registry,
        logic::manimgx::render_stream(user_id, request),
        None,
        "rendering an animation",
    )
    .await
}

/// Auth streaming op: one prompt → the scene writer (with its inspect/repair
/// loop) → the normal render. Desktop-only, like `manimgx_render`: no web
/// route (the lane has no web surface). The writer is the app's shared one-shot
/// LLM seam (`remote_llm::reason`) — cloud when configured, on-device
/// otherwise — and emits each written `script` so the panel can show the code
/// and the layout problems before the render starts.
#[tauri::command]
pub async fn manimgx_generate(
    session: State<'_, Session>,
    stream_id: String,
    on_event: Channel<logic::manimgx::RenderEvent>,
    registry: State<'_, StreamRegistry>,
    prompt: String,
    scene: Option<String>,
    resolution: Option<String>,
    fps: Option<u32>,
    preset: Option<String>,
    crf: Option<u8>,
) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    let request = logic::manimgx::RenderRequest {
        script: String::new(),
        scene,
        resolution,
        fps,
        preset,
        crf,
    };
    run_streaming(
        stream_id,
        on_event,
        &registry,
        logic::manimgx::generate_stream(user_id, prompt, request),
        None,
        "writing an animation",
    )
    .await
}

/// ── Local media engines (vector, mesh, level, world, rig) ─────────────────
/// The desktop RPC faces of the Generator's local lanes. Each command is the
/// same `logic::<engine>` call the matching agent tool makes, so a panel and the
/// supervisor can never disagree about what a lane does. No web route on
/// purpose: the shipped `kawai-web` shape compiles none of these crates (they
/// ride `release-desktop` only), so a route would be dead code — the same
/// deliberate two-wrappers break as `manimgx_*`.

/// Auth RPC: the vector-drafting lane — a Clipen-Pipe script (or a stored
/// `.svg`/`.ai`/`.png` base document) to an exported drawing in the Library.
#[cfg(feature = "clipen")]
#[tauri::command]
pub async fn clipen_render(
    session: State<'_, Session>,
    request: logic::clipen::DrawRequest,
) -> Result<logic::clipen::DrawOutcome, String> {
    let user_id = session_user_id(&session)?;
    logic::clipen::draw(&user_id, request).await
}

/// Auth RPC: the level-architecture lane — a Caulker-Pipe script (or a stored
/// `.map` base level) to a verified, exported level in the Library.
#[cfg(feature = "caulker")]
#[tauri::command]
pub async fn caulker_build(
    session: State<'_, Session>,
    request: logic::caulker::LevelRequest,
) -> Result<logic::caulker::LevelOutcome, String> {
    let user_id = session_user_id(&session)?;
    logic::caulker::build(&user_id, request).await
}

/// Auth RPC: the mesh-conditioning lane — a stored mesh (or a scripted fixture)
/// through repair/retopo/UV/LOD/hull steps to an exported asset in the Library.
#[cfg(feature = "hullyeah")]
#[tauri::command]
pub async fn hullyeah_optimize(
    session: State<'_, Session>,
    request: logic::hullyeah::MeshRequest,
) -> Result<logic::hullyeah::MeshOutcome, String> {
    let user_id = session_user_id(&session)?;
    logic::hullyeah::condition(&user_id, request).await
}

/// Auth RPC: the procedural-world lane — a Rootcause-Pipe script to one exported
/// world asset (terrain, flora, geology, atmosphere) in the Library.
#[cfg(feature = "rootcause")]
#[tauri::command]
pub async fn rootcause_generate(
    session: State<'_, Session>,
    request: logic::rootcause::WorldRequest,
) -> Result<logic::rootcause::WorldOutcome, String> {
    let user_id = session_user_id(&session)?;
    logic::rootcause::generate(&user_id, request).await
}

/// Auth RPC: the rigging-and-animation lane — a BoneDry-Pipe script (optionally
/// over a mounted stored mesh) to a rigged, animated, linted export in the
/// Library.
#[cfg(feature = "bonedry")]
#[tauri::command]
pub async fn bonedry_animate(
    session: State<'_, Session>,
    request: logic::bonedry::RigRequest,
) -> Result<logic::bonedry::RigOutcome, String> {
    let user_id = session_user_id(&session)?;
    logic::bonedry::animate(&user_id, request).await
}

/// Auth RPC: the video-editing lane — Library clips (stills held, video
/// trimmed) composed into one MP4 with optional audio overlays, through the
/// in-process FFmpeg seam (`media-codec`).
///
/// No web route on purpose: the shipped `kawai-web` shape compiles no FFmpeg
/// (`media-edit` is absent from its feature set), so a route would be dead
/// code — the same deliberate two-wrappers break as `clipen_render`.
#[cfg(feature = "media-edit")]
#[tauri::command]
pub async fn media_edit(
    session: State<'_, Session>,
    request: logic::media_edit::EditRequest,
) -> Result<logic::media_edit::EditOutcome, String> {
    let user_id = session_user_id(&session)?;
    logic::media_edit::edit(&user_id, request).await
}

/// Auth RPC: the chroma-key lane — a Library still becomes a transparent PNG
/// using `concat.chroma-key`'s parameters on CPU pixels. No web route on
/// purpose: the shipped `kawai-web` shape links no `media-fx` graph, the same
/// deliberate two-wrappers break as `media_edit`.
#[cfg(feature = "media-fx")]
#[tauri::command]
pub async fn media_chroma_key(
    session: State<'_, Session>,
    request: logic::media_fx::ChromaRequest,
) -> Result<logic::media_fx::ChromaOutcome, String> {
    let user_id = session_user_id(&session)?;
    logic::media_fx::chroma_key(&user_id, request).await
}

/// Auth RPC: the audio-denoise lane — a Library clip's hum and hiss are
/// cleaned through `concat.denoise`'s FFmpeg chain in-process.
#[cfg(feature = "media-fx")]
#[tauri::command]
pub async fn media_denoise(
    session: State<'_, Session>,
    request: logic::media_fx::DenoiseRequest,
) -> Result<logic::media_fx::DenoiseOutcome, String> {
    let user_id = session_user_id(&session)?;
    logic::media_fx::denoise(&user_id, request).await
}

/// Auth RPC: the still-image cutout lane — a Library still becomes a
/// transparent PNG through on-device MNN segmentation (ocr-rs seam).
///
/// No web route on purpose: the shipped `kawai-web` shape compiles no MNN
/// vision graph (`vision-ai` is absent from its feature set), so a route
/// would be dead code — the same deliberate two-wrappers break as
/// `media_edit`.
#[cfg(feature = "vision-ai")]
#[tauri::command]
pub async fn media_cutout(
    session: State<'_, Session>,
    request: logic::media_cutout::CutoutRequest,
) -> Result<logic::media_cutout::CutoutOutcome, String> {
    let user_id = session_user_id(&session)?;
    logic::media_cutout::cutout(&user_id, request).await
}

/// Auth RPC: the still-image enhance lane — a Library still is restored and
/// enlarged (Real-ESRGAN tiled windows) through on-device MNN inference.
///
/// No web route on purpose: the shipped `kawai-web` shape compiles no MNN
/// vision graph (`vision-ai` is absent from its feature set), so a route
/// would be dead code — the same deliberate two-wrappers break as
/// `media_edit`.
#[cfg(feature = "vision-ai")]
#[tauri::command]
pub async fn media_enhance(
    session: State<'_, Session>,
    request: logic::media_enhance::EnhanceRequest,
) -> Result<logic::media_enhance::EnhanceOutcome, String> {
    let user_id = session_user_id(&session)?;
    logic::media_enhance::enhance(&user_id, request).await
}

/// Auth RPC: the voice-isolation lane — a Library clip splits into vocals and
/// accompaniment (two WAVs) through the Spleeter MNN U-Nets. Needs the
/// media-edit FFmpeg seam for the decode, hence the second feature.
///
/// No web route on purpose: the shipped `kawai-web` shape compiles no MNN
/// vision graph and no FFmpeg, so a route would be dead code — the same
/// deliberate two-wrappers break as `media_edit`.
#[cfg(all(feature = "vision-ai", feature = "media-edit"))]
#[tauri::command]
pub async fn media_isolate(
    session: State<'_, Session>,
    request: logic::media_isolate::IsolateRequest,
) -> Result<logic::media_isolate::IsolateOutcome, String> {
    let user_id = session_user_id(&session)?;
    logic::media_isolate::isolate(&user_id, request).await
}

/// Auth RPC: the title lane — words become a transparent PNG through the
/// vendored concat-text engine (pure-Rust shaping and rasterising).
///
/// No web route on purpose: the shipped `kawai-web` shape links no Generator
/// media lane (`title` is absent from its feature set), so a route would be
/// dead code — the same deliberate two-wrappers break as `media_edit`.
#[cfg(feature = "title")]
#[tauri::command]
pub async fn media_title(
    session: State<'_, Session>,
    request: logic::media_title::TitleOpRequest,
) -> Result<logic::media_title::TitleOutcome, String> {
    let user_id = session_user_id(&session)?;
    logic::media_title::title(&user_id, request).await
}

/// Public RPC: the voiceover lane's gates (build support, input devices).
#[cfg(feature = "voiceover")]
#[tauri::command]
pub fn media_voiceover_status() -> logic::voiceover::VoiceoverStatus {
    logic::voiceover::status()
}

/// Auth streaming op: record microphone input to a mono WAV in the Library.
/// `cancel_stream` stops capture at the next poll and saves what was captured.
#[cfg(feature = "voiceover")]
#[tauri::command]
pub async fn media_voiceover(
    stream_id: String,
    session: State<'_, Session>,
    request: logic::voiceover::VoiceoverRequest,
    on_event: Channel<logic::voiceover::VoiceoverEvent>,
    registry: State<'_, StreamRegistry>,
) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    let token = CancellationToken::new();
    let stream = logic::voiceover::record_stream(user_id, request, token.clone());
    run_streaming(stream_id, on_event, &registry, stream, Some(token), "recording voiceover").await
}

/// ── NLE compose lane (timeline editor) ─────────────────────────────────────
/// A project is the concat-doc JOSS document text; the frontend owns it and
/// every op is text-in/text-out. No web routes on purpose: the shipped
/// `kawai-web` shape compiles no `media-compose` (wgpu graph), so routes
/// would be dead code — the same deliberate two-wrappers break as
/// `media_edit`.

/// Auth RPC: the compose lane's gates in one answer (build support, export
/// codecs, CPU-preview fallback).
#[cfg(feature = "media-compose")]
#[tauri::command]
pub fn media_compose_status() -> logic::media_compose::ComposeStatus {
    logic::media_compose::status()
}

/// Public RPC: the built-in `concat-effects` packages (visual effects,
/// transitions, audio filters) with their knobs. Static catalogue — no user scope.
#[cfg(feature = "media-compose")]
#[tauri::command]
pub fn media_compose_effects() -> Vec<logic::media_compose::EffectPackageInfo> {
    logic::media_compose::effect_catalog()
}

/// Public RPC: a fresh one-timeline project. Static data — no user scope.
/// Answers the document text the caller stores plus its inspection.
#[cfg(feature = "media-compose")]
#[tauri::command]
pub fn media_compose_create(
    options: logic::media_compose::CreateOptions,
) -> Result<logic::media_compose::CreateOutcome, String> {
    logic::media_compose::create(&options)
}

/// Public RPC: inspect a project's document text. Static data — no user
/// scope, the document carries no identity.
#[cfg(feature = "media-compose")]
#[tauri::command]
pub fn media_compose_inspect(document: String) -> Result<logic::media_compose::ProjectInfo, String> {
    logic::media_compose::inspect(&document)
}

/// Public RPC: apply a batch of edits, answering the new document text.
/// Static data — no user scope; media paths were resolved when added.
#[cfg(feature = "media-compose")]
#[tauri::command]
pub fn media_compose_apply(
    request: logic::media_compose::ApplyRequest,
) -> Result<logic::media_compose::ApplyOutcome, String> {
    logic::media_compose::apply(request)
}

/// Auth RPC: add a Library file as timeline media — the fileId resolves to
/// its stored path server-side, so the browser never sees the filesystem.
#[cfg(feature = "media-compose")]
#[tauri::command]
pub async fn media_compose_add_media(
    session: State<'_, Session>,
    request: logic::media_compose::AddMediaRequest,
) -> Result<logic::media_compose::ApplyOutcome, String> {
    let user_id = session_user_id(&session)?;
    tokio::task::spawn_blocking(move || logic::media_compose::add_media(&user_id, request))
        .await
        .map_err(|e| format!("add media failed: {e}"))?
}

/// Auth RPC: one preview frame of the showing timeline, RGBA base64. The
/// caller sizes the canvas; blocking compositor work runs off the tokio
/// workers.
#[cfg(feature = "media-compose")]
#[tauri::command]
pub async fn media_compose_preview_frame(
    request: logic::media_compose::PreviewRequest,
) -> Result<logic::media_compose::PreviewFrame, String> {
    logic::media_compose::preview_frame(request).await
}

/// Auth streaming op: export the showing timeline to one MP4 through the
/// concat compositor, streaming progress; `cancel_stream` stops the encode at
/// the next frame boundary.
#[cfg(feature = "media-compose")]
#[tauri::command]
pub async fn media_compose_render(
    stream_id: String,
    session: State<'_, Session>,
    document: String,
    request: logic::media_compose::RenderRequest,
    on_event: Channel<logic::media_compose::ComposeEvent>,
    registry: State<'_, StreamRegistry>,
) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    let token = CancellationToken::new();
    let stream = logic::media_compose::render_stream(&user_id, document, request, token.clone());
    run_streaming(stream_id, on_event, &registry, stream, Some(token), "rendering timeline").await
}

/// Auth streaming op: the captions lane — a Library audio/video file decoded
/// to 16 kHz mono by the media-edit seam and transcribed on-device by
/// LiteRT-LM Omni (qwen3-asr) through the `liblitert-omni` C shim. Streams
/// model-download progress and live partials; `cancel_stream` stops it at the
/// next window boundary (the engine has no mid-window interrupt).
///
/// No web route on purpose: the shipped `kawai-web` shape compiles no
/// captions (the feature is absent from its feature set), so a route would be
/// dead code — the same deliberate two-wrappers break as `media_edit`.
#[cfg(feature = "captions")]
#[tauri::command]
pub async fn media_caption(
    stream_id: String,
    session: State<'_, Session>,
    request: logic::media_caption::CaptionRequest,
    on_event: Channel<logic::media_caption::MediaCaptionEvent>,
    registry: State<'_, StreamRegistry>,
) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    let token = CancellationToken::new();
    let stream = logic::media_caption::caption_stream(&user_id, request, token.clone());
    run_streaming(stream_id, on_event, &registry, stream, Some(token), "captioning audio").await
}

/// Auth RPC: captions-lane gates in one answer — whether this build captions
/// at all and whether the ASR model bundle is already on disk.
#[cfg(feature = "captions")]
#[tauri::command]
pub fn media_caption_model_status() -> logic::media_caption::ModelStatus {
    logic::media_caption::model_status()
}

/// ── App self-update (Android builds; sideload + Play channels) ─────────────
/// Public ops — the check runs at launch, possibly before sign-in (same as
/// the desktop updater plugin). `logic::update` owns manifest + download;
/// this edge owns the version source (`tauri.conf.json`, the one the release
/// bump writes — NOT the stale Cargo version) and, on Android, the installer
/// intents.

/// Public RPC: the latest published Android release, `Some` only when newer
/// than this build. `channel` picks the UI flow (`apk` download+install /
/// `play` open the store listing).
#[tauri::command]
pub async fn update_check(app: tauri::AppHandle) -> Result<Option<logic::update::UpdateInfo>, String> {
    let current = app.package_info().version.to_string();
    logic::update::check_update(&current).await
}

/// Public streaming op: re-check, download the APK (progress events,
/// sha256-verified) and — Android only — hand it to the system installer as
/// the final step. `cancel_stream` aborts the HTTP body. On the play build
/// the frontend never calls this (channel = `play` ⇒ store listing); if it
/// ever does, the download still verifies before any installer runs.
#[tauri::command]
pub async fn update_download_and_install(
    stream_id: String,
    on_event: Channel<logic::update::UpdateEvent>,
    registry: State<'_, StreamRegistry>,
    app: tauri::AppHandle,
) -> Result<(), String> {
    let current = app.package_info().version.to_string();
    let info = logic::update::check_update(&current)
        .await?
        .ok_or_else(|| "already up to date".to_string())?;
    // The play build has no install permission (stripped at build time) and
    // Play policy forbids self-updating APKs — the store listing is its only
    // update path, so a stray call can never reach the download.
    if info.channel == "play" {
        return Err("this build updates through the Play Store".to_string());
    }
    let dest = logic::update::apk_path(&info.version);
    let installed_path = Arc::new(parking_lot::Mutex::new(None::<String>));
    let path_ref = Arc::clone(&installed_path);
    let stream = logic::update::download_stream(info, dest).map(move |event| {
        if let logic::update::UpdateEvent::Finished { path } = &event {
            *path_ref.lock() = Some(path.clone());
        }
        event
    });
    let token = tokio_util::sync::CancellationToken::new();
    run_streaming(stream_id, on_event, &registry, stream, Some(token.clone()), "downloading an update").await?;
    if token.is_cancelled() {
        return Ok(());
    }
    if let Some(path) = installed_path.lock().take() {
        // Android: launch the system installer — the last step of the sideload
        // flow. Elsewhere (desktop/web route parity) the download alone is the
        // contract; there is nothing to install.
        crate::update_installer::install_apk(std::path::Path::new(&path))?;
    }
    Ok(())
}

/// Public RPC: open the Play store listing (play channel). Fires the
/// `market://` intent on Android and returns the URL everywhere (the web
/// wrapper's caller can window.open it).
#[tauri::command]
pub fn update_open_store() -> Result<String, String> {
    crate::update_installer::open_play_store()?;
    Ok(logic::update::STORE_URL.to_string())
}

/// ── Civitai image generation (Generator panel) ─────────────────────────────
/// The API key is product-baked (`kawai-vault/constants::civitai::get_civitai`)
/// — no user-facing key management. `civitai_generate` spends Buzz and lands
/// the images in the user's office store. `params` is the shared
/// `civitai::ImageGenParams` (camelCase JSON on both transports).

#[tauri::command]
pub fn civitai_api_key_status() -> logic::civitai::ApiKeyStatus {
    logic::civitai::civitai_api_key_status()
}

/// Live maturity/refusal verdict over a generation prompt (pure, sync).
#[tauri::command]
pub fn civitai_prompt_audit(
    prompt: String,
    negative_prompt: Option<String>,
) -> logic::civitai::CivitaiPromptAudit {
    logic::civitai::civitai_prompt_audit(prompt, negative_prompt)
}

/// Cover art per panel ecosystem (v1 top-checkpoint card images, 1h cache).
#[tauri::command]
pub async fn civitai_model_covers() -> Result<Vec<logic::civitai::ModelCover>, String> {
    logic::civitai::civitai_model_covers().await
}

/// Resource-browser search behind the model-picker modal (v1 read, covers +
/// constructed AIR URNs for diffuser/LoRA wiring). FLAT params — Tauri maps
/// the frontend's camelCase keys onto them (a struct param would require an
/// `{ args: … }` wrapper the web transport doesn't send).
#[tauri::command]
pub async fn civitai_search_models(
    ecosystem: String,
    query: Option<String>,
    model_type: Option<String>,
    sort: Option<String>,
    limit: Option<i64>,
    cursor: Option<String>,
) -> Result<logic::civitai::SearchModelPage, String> {
    logic::civitai::civitai_search_models(logic::civitai::SearchModelsArgs {
        ecosystem,
        query,
        model_type,
        sort,
        limit,
        cursor,
    })
    .await
}

/// Empty-state template presets for the image lane (public v1 read like
/// covers — top checkpoint's showcase, meta-carrying images only).
#[tauri::command]
pub async fn civitai_video_template_gallery() -> Result<Vec<logic::civitai::VideoTemplatePreset>, String> {
    logic::civitai::civitai_video_template_gallery().await
}

#[tauri::command]
pub async fn civitai_music_template_gallery() -> Result<Vec<logic::civitai::MusicTemplatePreset>, String> {
    logic::civitai::civitai_music_template_gallery().await
}

#[tauri::command]
pub async fn civitai_template_gallery() -> Result<Vec<logic::civitai::TemplatePreset>, String> {
    logic::civitai::civitai_template_gallery().await
}

#[tauri::command]
pub async fn civitai_generate(
    session: State<'_, Session>,
    params: civitai::ImageGenParams,
) -> Result<Vec<logic::civitai::SavedImage>, String> {
    let user_id = session_user_id(&session)?;
    let token = session_bearer(&session)?;
    logic::civitai::civitai_generate(&user_id, &token, params).await
}

/// ── Civitai VIDEO generation (workflows API) — 4 auth-required ops ────────
/// Submit spends Buzz (whatif cost is the pre-flight); status long-polls the
/// workflow; fetch downloads the signed mp4 once into the office store.

#[tauri::command]
pub async fn civitai_video_cost(
    req: logic::civitai::VideoGenRequest,
) -> Result<logic::civitai::VideoCostView, String> {
    logic::civitai::civitai_video_cost(req).await
}

#[tauri::command]
pub async fn civitai_video_submit(
    session: State<'_, Session>,
    req: logic::civitai::VideoGenRequest,
) -> Result<logic::civitai::VideoSubmitView, String> {
    let user_id = session_user_id(&session)?;
    let token = session_bearer(&session)?;
    logic::civitai::civitai_video_submit(&user_id, &token, req).await
}

#[tauri::command]
pub async fn civitai_video_status(
    workflow_id: String,
    wait_secs: Option<u64>,
) -> Result<logic::civitai::VideoStatusView, String> {
    logic::civitai::civitai_video_status(workflow_id, wait_secs).await
}

#[tauri::command]
pub async fn civitai_video_cancel(workflow_id: String) -> Result<(), String> {
    logic::civitai::civitai_video_cancel(workflow_id).await
}

#[tauri::command]
pub async fn civitai_video_fetch(
    session: State<'_, Session>,
    workflow_id: String,
    video_url: String,
    thumbnail_url: Option<String>,
    additional_urls: Option<Vec<String>>,
) -> Result<logic::civitai::SavedVideo, String> {
    let user_id = session_user_id(&session)?;
    logic::civitai::civitai_video_fetch(
        &user_id,
        workflow_id,
        video_url,
        thumbnail_url,
        additional_urls.unwrap_or_default(),
    )
    .await
}

/// ── Civitai MUSIC generation (txt2music — workflows API) — 4 auth-required
/// ops. Same shape as the video lane; cancel reuses `civitai_video_cancel`
/// (workflow-generic PUT on the workflow id). Simple mode drafts
/// caption/lyrics server-side via the remote-llm pool.

#[tauri::command]
pub async fn civitai_music_cost(
    session: State<'_, Session>,
    req: logic::civitai::MusicGenRequest,
) -> Result<logic::civitai::VideoCostView, String> {
    let user_id = session_user_id(&session)?;
    logic::civitai::civitai_music_cost(&user_id, req).await
}

#[tauri::command]
pub async fn civitai_music_submit(
    session: State<'_, Session>,
    req: logic::civitai::MusicGenRequest,
) -> Result<logic::civitai::MusicSubmitView, String> {
    let user_id = session_user_id(&session)?;
    let token = session_bearer(&session)?;
    logic::civitai::civitai_music_submit(&user_id, &token, req).await
}

#[tauri::command]
pub async fn civitai_music_status(
    workflow_id: String,
    wait_secs: Option<u64>,
) -> Result<logic::civitai::MusicStatusView, String> {
    logic::civitai::civitai_music_status(workflow_id, wait_secs).await
}

#[tauri::command]
pub async fn civitai_music_fetch(
    session: State<'_, Session>,
    workflow_id: String,
    audio_url: String,
) -> Result<logic::civitai::SavedAudio, String> {
    let user_id = session_user_id(&session)?;
    logic::civitai::civitai_music_fetch(&user_id, workflow_id, audio_url).await
}

/// ── Civitai 3D MODEL generation (polyGen — workflows API) — 4
/// auth-required ops. Same shape as the video/music lanes; cancel reuses
/// `civitai_video_cancel` (workflow-generic PUT on the workflow id).

#[tauri::command]
pub async fn civitai_model3d_cost(
    req: logic::civitai::Model3dGenRequest,
) -> Result<logic::civitai::VideoCostView, String> {
    logic::civitai::civitai_model3d_cost(req).await
}

#[tauri::command]
pub async fn civitai_model3d_submit(
    session: State<'_, Session>,
    req: logic::civitai::Model3dGenRequest,
) -> Result<logic::civitai::VideoSubmitView, String> {
    let user_id = session_user_id(&session)?;
    let token = session_bearer(&session)?;
    logic::civitai::civitai_model3d_submit(&user_id, &token, req).await
}

#[tauri::command]
pub async fn civitai_model3d_status(
    workflow_id: String,
    wait_secs: Option<u64>,
) -> Result<logic::civitai::Model3dStatusView, String> {
    logic::civitai::civitai_model3d_status(workflow_id, wait_secs).await
}

#[tauri::command]
pub async fn civitai_model3d_fetch(
    session: State<'_, Session>,
    workflow_id: String,
    model_url: String,
    model_format: Option<String>,
    fbx_url: Option<String>,
    fbx_format: Option<String>,
    preview_url: Option<String>,
    extra_urls: Option<Vec<logic::civitai::Model3dVariantView>>,
) -> Result<logic::civitai::SavedModel3d, String> {
    let user_id = session_user_id(&session)?;
    logic::civitai::civitai_model3d_fetch(
        &user_id,
        workflow_id,
        model_url,
        model_format,
        fbx_url,
        fbx_format,
        preview_url,
        extra_urls.unwrap_or_default(),
    )
    .await
}

/// ── Connector (third-party OAuth via Composio) — 4 auth-required ops ───────
/// Thin proxies to `logic::connector`; the user id comes from the session
/// (edge-resolved), the frontend never sends it.

#[tauri::command]
pub async fn connector_list_connections(
    session: State<'_, Session>,
) -> Result<Vec<logic::connector::Connection>, String> {
    let user_id = session_user_id(&session)?;
    logic::connector::list_connections(&user_id).await
}

#[tauri::command]
pub async fn connector_connect(
    toolkit: String,
    session: State<'_, Session>,
) -> Result<logic::connector::ConnectStart, String> {
    let user_id = session_user_id(&session)?;
    logic::connector::connect(&user_id, &toolkit).await
}

#[tauri::command]
pub async fn connector_poll(
    connection_id: String,
    session: State<'_, Session>,
) -> Result<logic::connector::Connection, String> {
    let user_id = session_user_id(&session)?;
    logic::connector::poll(&user_id, &connection_id).await
}

#[tauri::command]
pub async fn connector_disconnect(
    connection_id: String,
    session: State<'_, Session>,
) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    logic::connector::disconnect(&user_id, &connection_id).await
}

/// Authenticated: open the OAuth redirect URL in the OS default browser
/// (desktop has no real `window.open` popup — the provider page must open
/// externally while the app keeps polling the connection status).
#[tauri::command]
pub fn connector_open_url(
    app: tauri::AppHandle,
    url: String,
    session: State<'_, Session>,
) -> Result<(), String> {
    let _ = session_user_id(&session)?;
    if !url.starts_with("https://") {
        return Err("refused non-https url".to_string());
    }
    app.opener()
        .open_url(&url, None::<&str>)
        .map_err(|e| format!("open url: {e}"))
}

/// Authenticated RPC: create and validate a deterministic supervisor plan.
#[cfg(feature = "litert")]
#[tauri::command]
pub async fn plan_task(
    goal: String,
    session_id: i64,
    agent_id: String,
    // Raw locale tag (the app's active language, e.g. "id") — feeds ONLY the template path's
    // output language (resolve_user_language), so a composer-routed desk run
    // renders in the user's language like the fixed-pipeline form. The
    // planner itself is language-agnostic.
    language: Option<String>,
    on_event: tauri::ipc::Channel<kawai_events::SupervisorEvent>,
    session: State<'_, Session>,
) -> Result<kawai_router::TaskPlan, String> {
    let user_id = session_user_id(&session)?;
    // Billing bearer (Fase 0a/0b): resolved at the transport edge like the
    // identity above (AGENTS.md #8) — fail closed here, never inside
    // supervisor::plan_task where the web transport cannot be checked.
    let bearer = session_bearer(&session)?;
    if !kawai_db::session_exists(&user_id, session_id).await.map_err(|e| e.to_string())? {
        return Err(format!("session {session_id} not found"));
    }
    let registry = crate::supervisor::build_supervisor_registry(
        &user_id, session_id, &agent_id, "",
    )
    .await
    .map_err(|e| e.to_string())?;
    // Planning-progress events ride the same channel pattern as execution:
    // the planner loop can take a minute+, and a silent UI during it was the
    // worst-rated part of the flow. The command still resolves with the plan.
    let on_event = on_event.clone();
    // Usage accounting is consumed inside supervisor::plan_task (the Fase 0b
    // debit runs at the composition root before this returns).
    let (plan, _usage) = crate::supervisor::plan_task(
        &user_id,
        session_id,
        &goal,
        Some(&bearer),
        language.as_deref(),
        &registry,
        move |event| {
        let _ = on_event.send(event);
    })
        .await
        .map_err(|e| {
            // Planner failures are otherwise invisible — the loop's only log
            // line is the per-round `served by` (see supervisor.rs).
            tracing::warn!(component = "supervisor", user = %user_id, error = %e, "planning failed");
            e
        })?;

    Ok(plan)
}

/// Authenticated RPC: full body of one persisted supervisor step result —
/// the read path for the 2000-char wire preview (see supervisor::step_output).
#[cfg(feature = "litert")]
#[tauri::command]
pub async fn supervisor_step_output(
    session: State<'_, Session>,
    session_id: i64,
    plan_key: String,
    step_id: String,
) -> Result<String, String> {
    let user_id = session_user_id(&session)?;
    if !kawai_db::session_exists(&user_id, session_id)
        .await
        .map_err(|e| e.to_string())?
    {
        return Err(format!("session {session_id} not found"));
    }
    crate::supervisor::step_output(&user_id, session_id, &plan_key, &step_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: respond to a pending supervisor confirmation gate.
/// The gate is claimed for the signed-in user only — a stream id from
/// another account must not approve (or consume) it.
#[cfg(feature = "litert")]
#[tauri::command]
pub async fn respond_supervisor_confirmation(
    stream_id: String,
    step_id: String,
    approved: bool,
    session: State<'_, Session>,
    registry: State<'_, crate::supervisor::PendingConfirmations>,
) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    let sender = crate::supervisor::take_confirmation(&registry, &stream_id, &step_id, &user_id)
        .ok_or_else(|| format!("no pending confirmation for step '{step_id}'"))?;
    let _ = sender.send(approved);
    // The in-memory gate is answered; the parked ROW must record the same
    // decision, or a restart would re-ask a question the user just answered.
    // Best-effort: a failed write costs the resume, never the decision.
    if let Err(e) =
        kawai_db::set_approval_decision_by_stream(&user_id, &stream_id, &step_id, approved).await
    {
        tracing::warn!(
            error = %e,
            step_id = %step_id,
            "could not persist a supervisor approval decision"
        );
    }
    Ok(())
}

/// Authenticated RPC: the supervisor steps of one session parked at a
/// confirmation gate — what a reopen restores so the user can resume a run
/// the process lost. The decisions themselves ride `resume_supervisor_run`.
#[cfg(feature = "litert")]
#[tauri::command]
pub async fn list_pending_approvals(
    session_id: i64,
    session: State<'_, Session>,
) -> Result<Vec<crate::supervisor::PendingApprovalInfo>, String> {
    let user_id = session_user_id(&session)?;
    if !kawai_db::session_exists(&user_id, session_id)
        .await
        .map_err(|e| e.to_string())?
    {
        return Err(format!("session {session_id} not found"));
    }
    let rows = kawai_db::list_pending_approvals(&user_id, session_id)
        .await
        .map_err(|e| e.to_string())?;
    Ok(rows
        .into_iter()
        .map(crate::supervisor::PendingApprovalInfo::from)
        .collect())
}

/// Authenticated streaming op: resume a supervisor run parked at a
/// confirmation gate. The parked row carries the plan and its run settings;
/// re-executing the SAME plan replays the finished steps from
/// `supervisor_step_results` (same `plan_key`) and runs the undecided ones —
/// with the steps the user already decided seeded in, so those gates never
/// park again. The decision being made here is recorded FIRST, or the resumed
/// run would park on the very gate that just got answered.
#[cfg(feature = "litert")]
#[tauri::command]
pub async fn resume_supervisor_run(
    session_id: i64,
    plan_key: String,
    step_id: String,
    approved: bool,
    stream_id: String,
    on_event: Channel<kawai_events::SupervisorEvent>,
    registry: State<'_, StreamRegistry>,
    session: State<'_, Session>,
    pending: State<'_, crate::supervisor::PendingConfirmations>,
) -> Result<(), String> {
    let ctx = SupervisorStreamCtx::open(&session, &registry, session_id).await?;
    kawai_db::set_approval_decision(&ctx.user_id, session_id, &plan_key, &step_id, approved)
        .await
        .map_err(|e| e.to_string())?;
    let decided = kawai_db::list_decided_approvals(&ctx.user_id, session_id, &plan_key)
        .await
        .map_err(|e| e.to_string())?;
    let record = kawai_db::pending_approval_for_plan(&ctx.user_id, session_id, &plan_key)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("no parked run for plan {plan_key}"))?;
    let mut plan: kawai_router::TaskPlan =
        serde_json::from_str(&record.plan_json).map_err(|e| e.to_string())?;

    // Same edge rebinding as execute_supervisor_plan: a stored deep-audit plan
    // carries shared-root placeholders only if it was parked before binding.
    #[cfg(all(feature = "litert", feature = "neurosploit"))]
    crate::supervisor::bind_neurosploit_plan_state(&ctx.user_id, &mut plan)
        .await
        .map_err(|e| e.to_string())?;

    let tool_registry = crate::supervisor::build_registry_for_plan(&ctx.user_id, session_id, &plan)
        .await
        .map_err(|e| e.to_string())?;
    let preapproved: Arc<HashMap<String, bool>> = Arc::new(decided.into_iter().collect());
    ctx.run(
        plan,
        tool_registry,
        record.user_goal,
        record.video_id,
        stream_id,
        on_event,
        &pending,
        record.allow_model_revision,
        preapproved,
    )
    .await
}

/// Authenticated RPC: list the user's stored office files.
#[tauri::command]
pub fn office_list_files(
    session: State<'_, Session>,
) -> Result<Vec<logic::office::OfficeFile>, String> {
    let user_id = session_user_id(&session)?;
    logic::office::list_files(&user_id)
}

/// Authenticated RPC: export markdown content (e.g. a workbench deliverable)
/// as a stored .pdf, .docx, or .md file — a first-class store member.
#[tauri::command]
pub async fn export_deliverable(
    session: State<'_, Session>,
    markdown: String,
    filename: String,
) -> Result<logic::office::OfficeFile, String> {
    let user_id = session_user_id(&session)?;
    logic::office::export_deliverable(&user_id, &markdown, &filename).await
}

/// Authenticated RPC: list deck template packs (bundled + cached catalogue; no network).
#[tauri::command]
pub fn office_list_templates() -> Vec<logic::office::TemplateListing> {
    logic::office::list_templates()
}

/// Authenticated RPC: re-theme a stored deck (.html) with another template
/// pack in place — the deck viewer's template switcher. Deterministic: the
/// slides never change, only the theme; no LLM call.
#[tauri::command]
pub async fn office_apply_template(
    file_id: String,
    template_id: String,
    session: State<'_, Session>,
) -> Result<logic::office::ApplyTemplateResult, String> {
    let user_id = session_user_id(&session)?;
    logic::office::apply_template(&user_id, &file_id, &template_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: read a stored document as markdown (in-process via office_oxide).
#[tauri::command]
pub async fn office_read_document(
    file_id: String,
    session: State<'_, Session>,
) -> Result<logic::office::ReadDocumentResult, String> {
    let user_id = session_user_id(&session)?;
    let markdown = logic::office::read_document(&user_id, &file_id).await?;
    Ok(logic::office::ReadDocumentResult { markdown })
}

/// Authenticated RPC: render a deck's markdown into a shareable reveal.js
/// HTML artifact stored in Documents.
#[tauri::command]
pub async fn office_export_deck_html(
    file_id: String,
    session: State<'_, Session>,
) -> Result<logic::office::OfficeFile, String> {
    let user_id = session_user_id(&session)?;
    logic::office::render_deck_html(&user_id, &file_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: convert a stored deck (.html) into a real .pptx file.
#[tauri::command]
pub async fn office_export_deck(
    file_id: String,
    session: State<'_, Session>,
) -> Result<logic::office::OfficeFile, String> {
    let user_id = session_user_id(&session)?;
    logic::office::export_deck_pptx(&user_id, &file_id).map_err(|e| e.to_string())
}

/// Authenticated RPC: read a stored deck split into lightweight preview
/// fragments (theme CSS + sanitized section HTML — no reveal runtime).
#[tauri::command]
pub async fn office_read_deck(
    file_id: String,
    session: State<'_, Session>,
) -> Result<logic::office::ReadDeckResult, String> {
    let user_id = session_user_id(&session)?;
    logic::office::read_deck(&user_id, &file_id).map_err(|e| e.to_string())
}

/// Authenticated RPC: extract stored documents into a prompt-injectable
/// context block (composer @-mention knowledge). Registered under `litert`
/// (rides the local agent-tool path); web wrapper always exposes it.
#[cfg_attr(not(feature = "litert"), allow(dead_code))]
#[tauri::command]
pub async fn knowledge_context(
    file_ids: Vec<String>,
    session: State<'_, Session>,
) -> Result<logic::rag::KnowledgeContext, String> {
    let user_id = session_user_id(&session)?;
    logic::rag::knowledge_context(&user_id, &file_ids)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: index a stored office file into the user's vector store
/// (upload-time RAG preprocessing) and associate it with the uploading
/// session. Fire-and-forget from the files panel.
#[tauri::command]
pub async fn office_index_file(
    session_id: Option<i64>,
    file_id: String,
    session: State<'_, Session>,
) -> Result<usize, String> {
    let user_id = session_user_id(&session)?;
    logic::rag::office_index_file(user_id, session_id, file_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: hybrid vector+BM25 search over the documents a session
/// uploaded. Kept for the web transport / debugging; the agent reaches the
/// same logic through its `knowledge_search` tool (session bound server-side).
#[tauri::command]
pub async fn knowledge_search(
    session_id: i64,
    query: String,
    mode: Option<logic::rag::SearchMode>,
    session: State<'_, Session>,
) -> Result<Vec<logic::rag::RagHit>, String> {
    let user_id = session_user_id(&session)?;
    logic::rag::knowledge_search(user_id, session_id, query, mode)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: remove the session's association with the given files
/// and purge chunks of files no session references anymore.
#[tauri::command]
pub async fn knowledge_forget(
    session_id: Option<i64>,
    file_ids: Vec<String>,
    session: State<'_, Session>,
) -> Result<usize, String> {
    let user_id = session_user_id(&session)?;
    logic::rag::forget_file(user_id, session_id, file_ids)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: list the files associated with a session (the files
/// panel's "In this session" section).
#[tauri::command]
pub async fn list_session_files(
    session_id: i64,
    session: State<'_, Session>,
) -> Result<Vec<logic::office::OfficeFile>, String> {
    let user_id = session_user_id(&session)?;
    logic::rag::list_session_files(&user_id, session_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: the knowledge panel's single list — office files with
/// RAG index status and active-session association.
#[tauri::command]
pub async fn knowledge_list(
    session_id: Option<i64>,
    session: State<'_, Session>,
) -> Result<Vec<logic::rag::KnowledgeFileInfo>, String> {
    let user_id = session_user_id(&session)?;
    logic::rag::knowledge_list(&user_id, session_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: add library documents to the active session so the
/// agent can search them (indexing any file that has no chunks yet).
#[tauri::command]
pub async fn knowledge_add_to_session(
    session_id: i64,
    file_ids: Vec<String>,
    session: State<'_, Session>,
) -> Result<usize, String> {
    let user_id = session_user_id(&session)?;
    logic::rag::knowledge_add_to_session(&user_id, session_id, &file_ids)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: re-index legacy media files whose index row claims
/// `ready` with 0 chunks (indexed before media support — they were never
/// actually read). Bounded batch; idempotent, safe to call on panel load.
#[tauri::command]
pub async fn knowledge_backfill_media(
    session: State<'_, Session>,
) -> Result<Vec<logic::rag::BackfillOutcome>, String> {
    let user_id = session_user_id(&session)?;
    logic::rag::knowledge_backfill_media(&user_id)
        .await
        .map_err(|e| e.to_string())
}

// ── SQL data-source profiles (analytics agent) ──────────────────────────────

/// Authenticated RPC: schema preview of a stored tabular file (csv/tsv/
/// parquet/xlsx) for the Knowledge panel — columns, dtypes, samples.
#[tauri::command]
pub async fn data_preview(
    file_id: String,
    session: State<'_, Session>,
) -> Result<logic::analytics::SchemaInfo, String> {
    let user_id = session_user_id(&session)?;
    logic::analytics::data_preview(&user_id, &file_id).await
}

/// Authenticated RPC: list the user's saved SQL data sources.
#[tauri::command]
pub async fn sql_profile_list(
    session: State<'_, Session>,
) -> Result<Vec<logic::analytics::SqlProfile>, String> {
    let user_id = session_user_id(&session)?;
    logic::analytics::sql_profile_list(&user_id).await
}

/// Authenticated RPC: save (insert or update) a named SQLite source.
#[tauri::command]
pub async fn sql_profile_save(
    name: String,
    source: String,
    session: State<'_, Session>,
) -> Result<logic::analytics::SqlProfile, String> {
    let user_id = session_user_id(&session)?;
    logic::analytics::sql_profile_save(&user_id, &name, &source).await
}

/// Authenticated RPC: delete a named SQL data source (idempotent).
#[tauri::command]
pub async fn sql_profile_delete(name: String, session: State<'_, Session>) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    logic::analytics::sql_profile_delete(&user_id, &name).await
}

/// Authenticated RPC: probe one saved SQL data source (open + list tables).
#[tauri::command]
pub async fn sql_profile_test(
    name: String,
    session: State<'_, Session>,
) -> Result<logic::analytics::SqlProfileTest, String> {
    let user_id = session_user_id(&session)?;
    logic::analytics::sql_profile_test(&user_id, &name).await
}

/// Authenticated RPC: ingest a YouTube video into the knowledge base
/// (transcript → markdown document → indexed; deduped per video).
#[tauri::command]
pub async fn knowledge_import_youtube(
    url: String,
    session_id: Option<i64>,
    session: State<'_, Session>,
) -> Result<logic::office::OfficeFile, String> {
    let user_id = session_user_id(&session)?;
    logic::rag::knowledge_import_youtube(&user_id, session_id, &url)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: delete a stored document plus everything indexed from
/// it (chunks, vectors, session associations).
#[tauri::command]
pub async fn office_delete_file(
    file_id: String,
    session: State<'_, Session>,
) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    logic::rag::office_delete_file(&user_id, &file_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: undo the last edit — swap the stored file with its
/// pre-edit snapshot (second call swaps back).
#[tauri::command]
pub fn office_restore_backup(
    file_id: String,
    session: State<'_, Session>,
) -> Result<logic::office::OfficeFile, String> {
    let user_id = session_user_id(&session)?;
    logic::office::store::restore_backup(&user_id, &file_id).map_err(|e| e.to_string())
}

/// Authenticated RPC: export a stored file to the filesystem.
#[tauri::command]
pub fn office_export_file(
    file_id: String,
    dest_path: Option<String>,
    session: State<'_, Session>,
) -> Result<String, String> {
    let user_id = session_user_id(&session)?;
    logic::office::export_file(&user_id, &file_id, dest_path.as_deref())
}

/// Authenticated RPC: render markdown to an office document (docx/xlsx/pptx)
/// and return the raw file bytes for download (no intermediate store file).
#[tauri::command]
pub fn office_export_document(
    markdown: String,
    format: String,
    session: State<'_, Session>,
) -> Result<Vec<u8>, String> {
    session_user_id(&session)?;
    logic::office::export_markdown(&markdown, &format)
}

/// Authenticated RPC: read a stored document's raw bytes (for in-app preview
/// — image/video/pdf embeds or text/markdown rendering). Returns base64 plus
/// a best-effort MIME type so the frontend can build a `data:` URL.
#[tauri::command]
pub fn office_read_file(
    file_id: String,
    session: State<'_, Session>,
) -> Result<logic::office::ReadFileResult, String> {
    let user_id = session_user_id(&session)?;
    logic::office::read_file_b64(&user_id, &file_id)
}

/// Authenticated RPC: read a stored IMAGE as a downscaled JPEG preview. Result
/// grids render one tile per file, and the full bytes of a 4K PNG would be
/// megabytes of base64 per tile; the encoded thumbnail is cached beside the
/// original. Same response shape as `office_read_file` — documents that aren't
/// thumbnailable error so the caller falls back to the full read.
#[tauri::command]
pub fn office_read_thumbnail(
    file_id: String,
    session: State<'_, Session>,
) -> Result<logic::office::ReadFileResult, String> {
    let user_id = session_user_id(&session)?;
    logic::office::read_thumbnail_b64(&user_id, &file_id)
}

/// Authenticated RPC: open a stored file in the OS default viewer. The backend
/// resolves the file id to a path (already scoped to the user's data dir) and
/// opens it directly — no webview-side path scope needed.
#[tauri::command]
pub fn tauri_open_file(
    app: tauri::AppHandle,
    file_id: String,
    session: State<'_, Session>,
) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    let path = logic::office::file_path(&user_id, &file_id)?;
    app.opener()
        .open_path(&path, None::<&str>)
        .map_err(|e| format!("open {}: {e}", path))
}

/// Authenticated RPC: which office engines are available on this host.
#[tauri::command]
pub fn office_capabilities(
    session: State<'_, Session>,
) -> Result<logic::office::OfficeCapabilities, String> {
    let _ = session_user_id(&session)?;
    Ok(logic::office::capabilities())
}

// ── GraphRAG ops (feature "graph") ────────────────────────────────────────
// Always compiled (so lib.rs generate_handler is static); inner dispatch is
// cfg-gated so the binary is zero-cost when the feature is off.

#[tauri::command]
pub async fn graph_index_file(
    file_id: String,
    session: State<'_, Session>,
) -> Result<serde_json::Value, String> {
    let user_id = session_user_id(&session)?;
    let (nodes, edges) = logic::graph::graph_index_file(user_id, file_id).await?;
    Ok(serde_json::json!({"nodes": nodes, "edges": edges}))
}

#[tauri::command]
pub async fn graph_index_text(
    file_id: String,
    text: String,
    session: State<'_, Session>,
) -> Result<serde_json::Value, String> {
    let user_id = session_user_id(&session)?;
    let (nodes, edges) = logic::graph::graph_index_text(&user_id, &file_id, &text).await?;
    Ok(serde_json::json!({"nodes": nodes, "edges": edges}))
}

#[tauri::command]
pub async fn graph_search(
    query: String,
    mode: Option<String>,
    limit: Option<usize>,
    session: State<'_, Session>,
) -> Result<serde_json::Value, String> {
    let user_id = session_user_id(&session)?;
    let m = logic::graph::GraphSearchMode::parse(mode.as_deref());
    let hits = logic::graph::graph_search(user_id, query, Some(m), limit).await?;
    Ok(serde_json::to_value(hits).unwrap_or(serde_json::Value::Array(vec![])))
}

#[tauri::command]
pub async fn graph_list(
    limit: Option<usize>,
    session: State<'_, Session>,
) -> Result<serde_json::Value, String> {
    let user_id = session_user_id(&session)?;
    let (nodes, edges) = logic::graph::graph_list(&user_id, limit).await?;
    Ok(serde_json::json!({"nodes": nodes, "edges": edges}))
}

#[tauri::command]
pub async fn graph_forget(
    file_ids: Vec<String>,
    session: State<'_, Session>,
) -> Result<usize, String> {
    let user_id = session_user_id(&session)?;
    logic::graph::graph_forget(&user_id, file_ids).await
}

#[tauri::command]
pub async fn graph_stats(session: State<'_, Session>) -> Result<serde_json::Value, String> {
    let user_id = session_user_id(&session)?;
    let stats = logic::graph::graph_stats(&user_id).await?;
    Ok(serde_json::to_value(stats).unwrap_or(serde_json::json!({})))
}

// ── CodeGraph bridge (feature `codegraph` → sidecar, `codegraph-native` → native) ─
// Always compiled (like graph ops) so `generate_handler!` stays stable; inner
// dispatch checks the feature and returns a guidance error when off.

#[tauri::command]
pub async fn codegraph_explore(
    query: String,
    project_path: Option<String>,
    session: State<'_, Session>,
) -> Result<logic::codegraph::CodegraphExploreResult, String> {
    let user_id = session_user_id(&session)?;
    logic::codegraph::codegraph_explore(&user_id, query, project_path)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn codegraph_status(
    project_path: Option<String>,
    session: State<'_, Session>,
) -> Result<logic::codegraph::CodegraphStatusResult, String> {
    let user_id = session_user_id(&session)?;
    logic::codegraph::codegraph_status(&user_id, project_path)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn code_set_workspace(
    path: String,
    session: State<'_, Session>,
) -> Result<logic::code::CodeWorkspaceState, String> {
    let user_id = session_user_id(&session)?;
    logic::code::code_set_workspace(&user_id, &path)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn code_get_workspace(
    session: State<'_, Session>,
) -> Result<logic::code::CodeWorkspaceState, String> {
    let user_id = session_user_id(&session)?;
    logic::code::code_get_workspace(&user_id)
        .await
        .map_err(|e| e.to_string())
}

/// Authenticated RPC: undo one code-tier change (restore the pre-image, or
/// delete a created file). Tauri only — see `logic::code::code_revert` for
/// why there is no web route. Inner dispatch is cfg-gated like the graph ops
/// so `generate_handler!` stays static.
#[tauri::command]
pub async fn code_revert(
    path: String,
    remove: bool,
    session: State<'_, Session>,
) -> Result<logic::code::CodeRevertOutcome, String> {
    let user_id = session_user_id(&session)?;
    logic::code::code_revert(&user_id, &path, remove).await
}

/// Authenticated RPC: git checkpoint facility for the ACTIVE workspace —
/// status (is the facility usable here), the checkpoint chain, a diff
/// against a checkpoint, a manual checkpoint, and the restore. Tauri only —
/// the same deliberate two-wrappers break as `code_revert` (the shipped web
/// shape does not compile the `code` feature at all).
#[cfg(feature = "code")]
#[tauri::command]
pub async fn code_git_status(
    session: State<'_, Session>,
) -> Result<logic::code_git::CodeGitStatus, String> {
    let user_id = session_user_id(&session)?;
    logic::code_git::status(&user_id).await
}

#[cfg(feature = "code")]
#[tauri::command]
pub async fn code_git_checkpoints(
    session: State<'_, Session>,
) -> Result<logic::code_git::CodeCheckpointList, String> {
    let user_id = session_user_id(&session)?;
    logic::code_git::checkpoints(&user_id).await
}

#[cfg(feature = "code")]
#[tauri::command]
pub async fn code_git_diff(
    from: Option<String>,
    session: State<'_, Session>,
) -> Result<logic::code_git::CodeGitDiff, String> {
    let user_id = session_user_id(&session)?;
    logic::code_git::diff(&user_id, from).await
}

#[cfg(feature = "code")]
#[tauri::command]
pub async fn code_git_commit(
    message: String,
    session: State<'_, Session>,
) -> Result<logic::code_git::CodeGitCheckpoint, String> {
    let user_id = session_user_id(&session)?;
    logic::code_git::commit(&user_id, &message).await
}

#[cfg(feature = "code")]
#[tauri::command]
pub async fn code_git_restore(
    id: String,
    session: State<'_, Session>,
) -> Result<logic::code_git::CodeGitRestore, String> {
    let user_id = session_user_id(&session)?;
    logic::code_git::restore(&user_id, &id).await
}

/// Authenticated RPC: the live Vibe worker roster for the ACTIVE workspace
/// (the Coding dock's HUD). Hydrates the persisted roster first, so workers
/// spawned before an app restart are still listed. Tauri only — the same
/// deliberate two-wrappers break as `code_revert`/`code_git_*`.
#[cfg(all(feature = "code", feature = "litert"))]
#[tauri::command]
pub async fn vibe_status(session: State<'_, Session>) -> Result<serde_json::Value, String> {
    let user_id = session_user_id(&session)?;
    logic::code_vibe::status(&user_id).await
}

/// Authenticated RPC: omp's vibe exit — kill every worker in the ACTIVE
/// workspace's scope and drop their persisted rows (`/vibe` again). Tauri
/// only, the same deliberate two-wrappers break as `vibe_status`.
#[cfg(all(feature = "code", feature = "litert"))]
#[tauri::command]
pub async fn vibe_kill_all(session: State<'_, Session>) -> Result<serde_json::Value, String> {
    let user_id = session_user_id(&session)?;
    logic::code_vibe::kill_all(&user_id).await
}

/// Authenticated streaming: the coder's open loop — model → tool call(s) →
/// results → repeat, until the model answers or a limit stops it. Tauri only:
/// the shipped web shape carries neither `code` nor `litert`, the same
/// deliberate two-wrappers break as `code_revert`. `maxRounds` overrides the
/// tier's default round cap; `runId` continues the persisted turns of that
/// run (omit it to start a fresh session — see `logic::code_run`).
#[cfg(all(feature = "code", feature = "litert"))]
#[tauri::command]
pub async fn code_run(
    goal: String,
    max_rounds: Option<usize>,
    run_id: Option<String>,
    mode: Option<String>,
    stream_id: String,
    on_event: Channel<logic::code_run::CodeRunEvent>,
    registry: State<'_, StreamRegistry>,
    session: State<'_, Session>,
) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    let token = CancellationToken::new();
    run_streaming(
        stream_id,
        on_event,
        &registry,
        logic::code_run::run_stream(&user_id, goal, max_rounds, run_id, mode, token.clone()),
        Some(token),
        "coding",
    )
    .await
}

/// Resolve a pending `code_ask` question card. Returns `false` when the ask
/// is gone (already answered, timed out, or its run was cancelled) — the UI
/// then disables the card. Tauri-only, same coding surface as `code_run`.
#[cfg(all(feature = "code", feature = "litert"))]
#[tauri::command]
pub async fn code_answer_ask(ask_id: String, answer: String) -> Result<bool, String> {
    Ok(logic::code_ask::global_broker().answer(&ask_id, answer))
}

/// Authenticated RPC: the newest persisted coding run for a workspace (the
/// active one when `workspaceRoot` is omitted) — the Coding page reloads its
/// transcript from this on open. Tauri only (same deliberate two-wrappers
/// break as `code_run`).
#[cfg(all(feature = "code", feature = "litert"))]
#[tauri::command]
pub async fn code_get_latest_run(
    session: State<'_, Session>,
    workspace_root: Option<String>,
) -> Result<Option<logic::code_run::CodeRunSnapshot>, String> {
    let user_id = session_user_id(&session)?;
    logic::code_run::latest_run(&user_id, workspace_root).await
}

/// Authenticated RPC: generate (or return the journaled) idle recap of the
/// newest persisted turn for a workspace — the Coding page's idle timer calls
/// it once the user has stepped away. Tauri only (same deliberate
/// two-wrappers break as `code_run`).
#[cfg(all(feature = "code", feature = "litert"))]
#[tauri::command]
pub async fn code_recap(
    session: State<'_, Session>,
    workspace_root: Option<String>,
) -> Result<Option<String>, String> {
    let user_id = session_user_id(&session)?;
    logic::code_run::recap(&user_id, workspace_root).await
}
/// Authenticated RPC: the newest runs for a workspace (the active one when
/// `workspaceRoot` is omitted), newest first — the Coding page's session
/// browser list. Tauri only (same deliberate two-wrappers break as
/// `code_run`).
#[cfg(all(feature = "code", feature = "litert"))]
#[tauri::command]
pub async fn code_list_runs(
    session: State<'_, Session>,
    workspace_root: Option<String>,
    limit: Option<u32>,
) -> Result<Vec<logic::code_run::CodeRunSummary>, String> {
    let user_id = session_user_id(&session)?;
    logic::code_run::list_runs(&user_id, workspace_root, limit).await
}

/// Authenticated RPC: one persisted run by id for a workspace (the active one
/// when `workspaceRoot` is omitted) — the session browser's detail view; a
/// missing or cross-workspace id reads as None. Tauri only (same deliberate
/// two-wrappers break as `code_run`).
#[cfg(all(feature = "code", feature = "litert"))]
#[tauri::command]
pub async fn code_get_run(
    session: State<'_, Session>,
    run_id: String,
    workspace_root: Option<String>,
) -> Result<Option<logic::code_run::CodeRunSnapshot>, String> {
    let user_id = session_user_id(&session)?;
    logic::code_run::get_run(&user_id, &run_id, workspace_root).await
}

/// Authenticated RPC: gitignore-aware workspace file paths for the Coding
/// composer's @-mention autocomplete (`query` is a literal fragment; empty
/// lists the top level). Tauri only (same deliberate two-wrappers break as
/// `code_run`).
#[cfg(feature = "code")]
#[tauri::command]
pub async fn code_files(
    session: State<'_, Session>,
    query: Option<String>,
) -> Result<logic::code::CodeFileList, String> {
    let user_id = session_user_id(&session)?;
    logic::code::code_files(&user_id, query.as_deref().unwrap_or("")).await
}

#[tauri::command]
pub async fn codegraph_is_available() -> bool {
    logic::codegraph::codegraph_is_available().await
}

#[tauri::command]
pub async fn codegraph_init(
    project_path: Option<String>,
    session: State<'_, Session>,
) -> Result<logic::codegraph::CodegraphStatusResult, String> {
    let user_id = session_user_id(&session)?;
    logic::codegraph::codegraph_init(&user_id, project_path)
        .await
        .map_err(|e| e.to_string())
}



// ── Supervisor (router + litert) ────────────────────────────────────────────

/// Identity + billing bearer + stream-registry handle that every supervisor
/// streaming command carries from prologue to epilogue.
#[cfg(feature = "litert")]
struct SupervisorStreamCtx {
    user_id: String,
    bearer: String,
    session_id: i64,
    registry: StreamRegistry,
}

#[cfg(feature = "litert")]
impl SupervisorStreamCtx {
    /// Prologue shared by every supervisor streaming command: identity plus
    /// billing bearer off the desktop session — both fail closed (AGENTS.md
    /// #8) — then the session must exist.
    async fn open(
        session: &Session,
        registry: &State<'_, StreamRegistry>,
        session_id: i64,
    ) -> Result<Self, String> {
        let user_id = session_user_id(session)?;
        let bearer = session_bearer(session)?;
        if !kawai_db::session_exists(&user_id, session_id)
            .await
            .map_err(|e| e.to_string())?
        {
            return Err(format!("session {session_id} not found"));
        }
        Ok(Self {
            user_id,
            bearer,
            session_id,
            registry: Arc::clone(registry),
        })
    }

    /// Epilogue shared by every supervisor streaming command: open the cancel
    /// token, build the execution stream, and pump its events into the
    /// channel. The run's `tracing::info!` stays at the call site — component
    /// label and message are per-command.
    async fn run(
        &self,
        plan: kawai_router::TaskPlan,
        tool_registry: kawai_router::ToolRegistry,
        user_goal: Option<String>,
        // Source video of a YouTube Video Analysis run — surfaced on `PlanStarted`
        // so the frontend can embed the player. `None` everywhere else.
        video_id: Option<String>,
        stream_id: String,
        on_event: Channel<kawai_events::SupervisorEvent>,
        pending: &crate::supervisor::PendingConfirmations,
        // Fixed pipelines never let the model rebuild the plan; only the
        // planner-driven execute_supervisor_plan revises.
        allow_model_revision: bool,
        // Steps the user already decided (resume): those gates never park
        // again. Empty for every fresh run.
        preapproved: Arc<HashMap<String, bool>>,
    ) -> Result<(), String> {
        let token = CancellationToken::new();
        let stream = crate::supervisor::execute_plan_stream_with_cancel(
            plan,
            tool_registry,
            token.clone(),
            pending.clone(),
            stream_id.clone(),
            self.user_id.clone(),
            self.session_id,
            user_goal,
            video_id,
            Some(&self.bearer),
            allow_model_revision,
            preapproved,
        );
        run_streaming(stream_id, on_event, &self.registry, stream, Some(token), "indexing the workspace").await
    }

    /// Epilogue for the fixed pipelines: forward a fully built
    /// [`crate::supervisor::FixedRun`] to [`Self::run`]. Fixed pipelines never
    /// let the model rebuild the plan, so `allow_model_revision` is
    /// `FixedRun::allow_model_revision` and the goal always rides the run.
    async fn run_prepared(
        &self,
        run: crate::supervisor::FixedRun,
        stream_id: String,
        on_event: Channel<kawai_events::SupervisorEvent>,
        pending: &crate::supervisor::PendingConfirmations,
    ) -> Result<(), String> {
        self.run(
            run.plan,
            run.registry,
            Some(run.user_goal),
            run.video_id,
            stream_id,
            on_event,
            pending,
            run.allow_model_revision,
            Arc::new(HashMap::new()),
        )
        .await
    }
}

/// Streaming supervisor execution: build the tool registry for the user's
/// session, run the plan deterministically, and stream progress events.
#[cfg(feature = "litert")]
#[tauri::command]
pub async fn execute_supervisor_plan(
    mut plan: kawai_router::TaskPlan,
    session_id: i64,
    user_goal: Option<String>,
    // Raw locale tag (the app's active language, e.g. "id"). A planner-driven or template-routed
    // goal is the CLIENT's text, so — unlike the fixed pipelines, whose domain
    // builders compose their own rule — the output language has to ride the
    // goal here or the deliverable ignores the locale (see `goal_in_language`).
    language: Option<String>,
        stream_id: String,
    on_event: Channel<kawai_events::SupervisorEvent>,
    registry: State<'_, StreamRegistry>,
    session: State<'_, Session>,
    pending: State<'_, crate::supervisor::PendingConfirmations>,
) -> Result<(), String> {
    let ctx = SupervisorStreamCtx::open(&session, &registry, session_id).await?;

    // Router-built deep-audit plans carry shared-root placeholders. Resolve
    // them against this caller BEFORE the registry/plan key are built, so the
    // harness can never read another user's library or run directory.
    #[cfg(all(feature = "litert", feature = "neurosploit"))]
    crate::supervisor::bind_neurosploit_plan_state(&ctx.user_id, &mut plan)
        .await
        .map_err(|e| e.to_string())?;

    let tool_registry = crate::supervisor::build_registry_for_plan(
        &ctx.user_id,
        session_id,
        &plan,
    )
    .await
    .map_err(|e| e.to_string())?;

    let language = crate::supervisor::resolve_user_language(language.as_deref(), None);
    let user_goal = Some(kawai_router::goal_in_language(
        user_goal.unwrap_or_else(|| plan.goal.clone()),
        language.as_deref(),
    ));
    tracing::info!(component = "supervisor", steps = plan.steps.len(), user = %ctx.user_id, session = session_id, "executing plan");
    ctx.run(
        plan,
        tool_registry,
        user_goal,
        None,
        stream_id,
        on_event,
        &pending,
        true,
        Arc::new(HashMap::new()),
    )
    .await
}

/// Stock Research: run the fixed stock-research pipeline
/// (selected analysts → bull/bear debate → research manager → trader → risk
/// debate → risk manager → portfolio manager) and stream the same
/// `SupervisorEvent` lifecycle the planner-driven runs emit.
#[cfg(feature = "litert")]
#[tauri::command]
pub async fn run_stock_research(
    session_id: i64,
    ticker: String,
    trade_date: Option<String>,
    analysts: Option<Vec<String>>,
    domain: Option<String>,
    // Raw locale tag (the app's active language, e.g. "id") — resolved into the pipelines'
    // output language at this edge (see `supervisor::resolve_user_language`).
    language: Option<String>,
    stream_id: String,
    on_event: Channel<kawai_events::SupervisorEvent>,
    registry: State<'_, StreamRegistry>,
    session: State<'_, Session>,
    pending: State<'_, crate::supervisor::PendingConfirmations>,
) -> Result<(), String> {
    let ctx = SupervisorStreamCtx::open(&session, &registry, session_id).await?;

    let run = crate::supervisor::prepare_desk_run(
        &ctx.user_id,
        session_id,
        &ticker,
        trade_date.as_deref().unwrap_or(""),
        analysts.unwrap_or_default(),
        domain,
        language.as_deref(),
        None,
    )
    .await
    .map_err(|e| e.message().to_string())?;
    ctx.run_prepared(run, stream_id, on_event, &pending)
        .await
}

/// Futures Risk Audit: run the FIXED risk-audit pipeline over the user's open
/// Binance futures positions and stream the same `SupervisorEvent` lifecycle
/// the planner-driven runs emit. One step (`binance_futures_risk_audit` — the
/// mirror sync, the stop grading, the take-profit coverage) plus the built-in
/// deliverable writer; no planning round, because the audit is already
/// deterministic Rust.
///
/// `interval` / `risk` / `limit` are normalized BEFORE the plan exists, so a
/// bad preset is a plain op error rather than a half-started run.
#[cfg(all(feature = "litert", feature = "binance"))]
#[tauri::command]
pub async fn run_binance_risk_audit(
    session_id: i64,
    interval: Option<String>,
    risk: Option<String>,
    limit: Option<u32>,
    // Market scope: "all" (default), "usdm", or "coinm".
    market: Option<String>,
    // Raw locale tag (the app's active language, e.g. "id") — resolved into the report's
    // output language at this edge (see `supervisor::resolve_user_language`).
    language: Option<String>,
    stream_id: String,
    on_event: Channel<kawai_events::SupervisorEvent>,
    registry: State<'_, StreamRegistry>,
    session: State<'_, Session>,
    pending: State<'_, crate::supervisor::PendingConfirmations>,
) -> Result<(), String> {
    let ctx = SupervisorStreamCtx::open(&session, &registry, session_id).await?;

    let run = crate::supervisor::prepare_binance_audit_run(
        &ctx.user_id,
        session_id,
        interval.as_deref(),
        risk.as_deref(),
        limit,
        market.as_deref(),
        language.as_deref(),
        None,
    )
    .await
    .map_err(|e| e.message().to_string())?;
    ctx.run_prepared(run, stream_id, on_event, &pending)
        .await
}

/// Futures Risk Audit (MEXC): run the FIXED risk-audit pipeline over the
/// user's open MEXC futures positions.
#[cfg(all(feature = "litert", feature = "mexc"))]
#[tauri::command]
pub async fn run_mexc_risk_audit(
    session_id: i64,
    interval: Option<String>,
    risk: Option<String>,
    limit: Option<u32>,
    language: Option<String>,
    stream_id: String,
    on_event: Channel<kawai_events::SupervisorEvent>,
    registry: State<'_, StreamRegistry>,
    session: State<'_, Session>,
    pending: State<'_, crate::supervisor::PendingConfirmations>,
) -> Result<(), String> {
    let ctx = SupervisorStreamCtx::open(&session, &registry, session_id).await?;

    let run = crate::supervisor::prepare_mexc_audit_run(
        &ctx.user_id,
        session_id,
        interval.as_deref(),
        risk.as_deref(),
        limit,
        language.as_deref(),
        None,
    )
    .await
    .map_err(|e| e.message().to_string())?;
    ctx.run_prepared(run, stream_id, on_event, &pending)
        .await
}

/// Trading Performance: run the FIXED performance pipeline — sync Binance
/// futures fills into the ledger, then read the books back as a period review
/// (win rate/expectancy, per-pair realized PnL, fee summary, ledger integrity
/// gate).
///
/// Deterministic Rust plan: `accounting_tools::plan::build_trading_performance_plan`
/// is the SAME builder the `trading_performance` router template calls, so the
/// chip and free text produce an identical plan (the `kawaii_desk` pattern).
/// Registry is the merged catalog; no planning round happens. The review gate
/// still applies — the import step is a write, and the executor forces the
/// registry's confirmation policy before dispatch.
///
/// The period is normalized BEFORE the plan exists, so an unreadable period is
/// a plain op error the form can show — never a half-started run, never a
/// silent planner fallback.
#[cfg(all(feature = "litert", feature = "accounting", feature = "binance"))]
#[tauri::command]
pub async fn run_trading_performance(
    session_id: i64,
    period: String,
    // Exchange to review (`binance`, `mexc`); absent reviews every venue's
    // fills. Bound here at the transport edge and passed to the plan builder —
    // the model never chooses the scope.
    venue: Option<String>,
    // Raw locale tag (the app's active language, e.g. "id") — resolved into the report's
    // output language at this edge (see `supervisor::resolve_user_language`).
    language: Option<String>,
    stream_id: String,
    on_event: Channel<kawai_events::SupervisorEvent>,
    registry: State<'_, StreamRegistry>,
    session: State<'_, Session>,
    pending: State<'_, crate::supervisor::PendingConfirmations>,
) -> Result<(), String> {
    let ctx = SupervisorStreamCtx::open(&session, &registry, session_id).await?;
    let run = crate::supervisor::prepare_trading_performance_run(
        &ctx.user_id,
        session_id,
        &period,
        venue.as_deref(),
        language.as_deref(),
        None,
    )
    .await
    .map_err(|e| e.message().to_string())?;
    ctx.run_prepared(run, stream_id, on_event, &pending)
        .await
}

/// Monthly Close: the accounting close over one period — collect the period's
/// transactions, build the four statements, gate on the integrity check,
/// export GSTR-1. Same fixed-pipeline lifecycle and the same domain builder
/// the `accounting_monthly_close` router template calls.
#[cfg(all(feature = "litert", feature = "accounting"))]
#[tauri::command]
pub async fn run_monthly_close(
    session_id: i64,
    period: String,
    language: Option<String>,
    stream_id: String,
    on_event: Channel<kawai_events::SupervisorEvent>,
    registry: State<'_, StreamRegistry>,
    session: State<'_, Session>,
    pending: State<'_, crate::supervisor::PendingConfirmations>,
) -> Result<(), String> {
    let ctx = SupervisorStreamCtx::open(&session, &registry, session_id).await?;
    let run = crate::supervisor::prepare_monthly_close_run(
        &ctx.user_id,
        session_id,
        &period,
        language.as_deref(),
        None,
    )
    .await
    .map_err(|e| e.message().to_string())?;
    ctx.run_prepared(run, stream_id, on_event, &pending)
        .await
}

/// Security Audit: the FIXED pipeline — passive recon, then ONE
/// confirmation-gated active scan per selected category, strictly
/// sequential. Categories default to the classic triad (xss, sqli, ssrf)
/// when the form sends none; the builder validates everything before any
/// step exists.
#[cfg(all(feature = "litert", feature = "security"))]
#[tauri::command]
pub async fn run_security_audit(
    session_id: i64,
    target: String,
    categories: Option<Vec<String>>,
    intensity: Option<String>,
    // Raw locale tag (the app's active language, e.g. "id") — resolved into the report's
    // output language at this edge.
    language: Option<String>,
    stream_id: String,
    on_event: Channel<kawai_events::SupervisorEvent>,
    registry: State<'_, StreamRegistry>,
    session: State<'_, Session>,
    pending: State<'_, crate::supervisor::PendingConfirmations>,
) -> Result<(), String> {
    let ctx = SupervisorStreamCtx::open(&session, &registry, session_id).await?;
    let categories = categories
        .unwrap_or_else(|| security_tools::plan::DEFAULT_CATEGORIES.iter().map(|s| s.to_string()).collect());
    let run = crate::supervisor::prepare_security_audit_run(
        &ctx.user_id,
        session_id,
        &target,
        categories,
        intensity.as_deref(),
        language.as_deref(),
        None,
    )
    .await
    .map_err(|e| e.message().to_string())?;
    ctx.run_prepared(run, stream_id, on_event, &pending)
        .await
}

/// Scout Lead Generation: scrape one platform for a username list, enrich
/// contact details, verify email deliverability. The single step is
/// confirmation-gated — the executor pauses for approval before the first
/// outbound call, and one approval covers exactly that one call.
#[cfg(all(feature = "litert", feature = "scout"))]
#[tauri::command]
pub async fn run_scout_leads(
    session_id: i64,
    platform: String,
    usernames: Vec<String>,
    enrich: Option<bool>,
    // Raw locale tag (the app's active language, e.g. "id") — resolved into the report's
    // output language at this edge.
    language: Option<String>,
    stream_id: String,
    on_event: Channel<kawai_events::SupervisorEvent>,
    registry: State<'_, StreamRegistry>,
    session: State<'_, Session>,
    pending: State<'_, crate::supervisor::PendingConfirmations>,
) -> Result<(), String> {
    let ctx = SupervisorStreamCtx::open(&session, &registry, session_id).await?;
    let run = crate::supervisor::prepare_scout_leads_run(
        &ctx.user_id,
        session_id,
        &platform,
        usernames,
        enrich.unwrap_or(true),
        language.as_deref(),
        None,
    )
    .await
    .map_err(|e| e.message().to_string())?;
    ctx.run_prepared(run, stream_id, on_event, &pending)
        .await
}

/// NeuroSploit Deep Audit: ONE confirmation-gated autonomous engagement
/// (recon → specialist agents → wire-validated exploitation → cross-model
/// voting) through the vendored harness, in-process. Every run is
/// remote-gateway spend (eco budget ≈120k tokens) — the confirmation gate
/// the executor forces before dispatch IS the price path. The plan builder
/// carries the server-supplied workdir + verified agent-library root; the
/// model can supply neither.
#[cfg(all(feature = "litert", feature = "neurosploit"))]
#[tauri::command]
pub async fn run_neurosploit_audit(
    session_id: i64,
    target: String,
    budget: Option<String>,
    // Continue the previous (timed-out) run for this user instead of
    // re-spending: the supervisor reuses the newest run dir, and the harness
    // resumes from its incremental snapshot.
    resume: Option<bool>,
    // Raw locale tag (the app's active language, e.g. "id") — resolved into the
    // report's output language at this edge.
    language: Option<String>,
    stream_id: String,
    on_event: Channel<kawai_events::SupervisorEvent>,
    registry: State<'_, StreamRegistry>,
    session: State<'_, Session>,
    pending: State<'_, crate::supervisor::PendingConfirmations>,
) -> Result<(), String> {
    let ctx = SupervisorStreamCtx::open(&session, &registry, session_id).await?;
    let run = crate::supervisor::prepare_neurosploit_audit_run(
        &ctx.user_id,
        session_id,
        &target,
        budget.as_deref(),
        resume.unwrap_or(false),
        language.as_deref(),
        None,
    )
    .await
    .map_err(|e| e.message().to_string())?;
    ctx.run_prepared(run, stream_id, on_event, &pending)
        .await
}

/// Crypto Screener: run the FIXED screener pipeline — one `crypto_screener`
/// scan per selected screen, all in ONE parallel wave — and stream the same
/// `SupervisorEvent` lifecycle the planner-driven runs emit. No planning
/// round: the scan is deterministic Rust (`binance::screener`), the fan-out
/// is the whole point of the fixed plan.
///
/// Strictly public market data: unlike the risk audit there is NO credential
/// gate — the pipeline never touches a signed endpoint.
#[cfg(all(feature = "litert", feature = "binance"))]
#[tauri::command]
pub async fn run_crypto_screener(
    session_id: i64,
    screens: Option<Vec<String>>,
    universe: Option<String>,
    interval: Option<String>,
    // Exchange the scan reads: "binance" (default) or "mexc" (USDT-margined
    // futures only).
    venue: Option<String>,
    top_n: Option<u32>,
    scan_size: Option<u32>,
    // Structural narrowing of the hits (nearest pivot level per symbol);
    // validated by `normalize_screener_args` before any plan exists.
    structure: Option<::binance::StructureNarrowing>,
    // Raw locale tag (the app's active language, e.g. "id") — resolved into the report's
    // output language at this edge (see `supervisor::resolve_user_language`).
    language: Option<String>,
    stream_id: String,
    on_event: Channel<kawai_events::SupervisorEvent>,
    registry: State<'_, StreamRegistry>,
    session: State<'_, Session>,
    pending: State<'_, crate::supervisor::PendingConfirmations>,
) -> Result<(), String> {
    let ctx = SupervisorStreamCtx::open(&session, &registry, session_id).await?;

    let run = crate::supervisor::prepare_screener_run(
        &ctx.user_id,
        session_id,
        screens.unwrap_or_default(),
        universe.as_deref().unwrap_or_default(),
        interval.as_deref().unwrap_or_default(),
        venue.as_deref().unwrap_or_default(),
        top_n,
        scan_size,
        structure.as_ref(),
        language.as_deref(),
        None,
    )
    .await
    .map_err(|e| e.message().to_string())?;
    ctx.run_prepared(run, stream_id, on_event, &pending)
        .await
}

/// YouTube Video Analysis: fetch the
/// transcript, build the FIXED map→compose→fact-check/analysis plan over it,
/// and stream the same `SupervisorEvent` lifecycle the planner-driven runs
/// emit. The fetch happens BEFORE the stream opens, so a bad URL or a
/// transcript-less video rejects the op cleanly — no plan, no steps, no run
/// record.
#[cfg(feature = "litert")]
#[tauri::command]
pub async fn run_youtube_analysis(
    session_id: i64,
    url: String,
    // Raw locale tag (the app's active language, e.g. "id") — resolved into the pipelines'
    // output language at this edge (see `supervisor::resolve_user_language`).
    language: Option<String>,
    stream_id: String,
    on_event: Channel<kawai_events::SupervisorEvent>,
    registry: State<'_, StreamRegistry>,
    session: State<'_, Session>,
    pending: State<'_, crate::supervisor::PendingConfirmations>,
) -> Result<(), String> {
    let ctx = SupervisorStreamCtx::open(&session, &registry, session_id).await?;

    let run = crate::supervisor::prepare_youtube_run(
        &ctx.user_id,
        session_id,
        &url,
        language.as_deref(),
        None,
    )
    .await
    .map_err(|e| e.message().to_string())?;
    ctx.run_prepared(run, stream_id, on_event, &pending)
        .await
}

// ── TTS (supertonic, feature "tts") ─────────────────────────────────────

/// Whether this build can synthesize speech. Desktop and Android releases ship
/// the engine; iOS and web builds answer `false` so the UI never offers a
/// control that can only fail.
#[tauri::command]
pub fn tts_available() -> bool {
    logic::tts::available()
}

/// Synthesize speech from text using the Supertonic neural TTS engine
/// (on-device MNN, language auto-detected).
/// Returns base64-encoded WAV audio for playback in the frontend.
/// When the `tts` feature is off, returns an error immediately.
#[tauri::command]
pub async fn synthesize_speech(
    text: String,
    voice: Option<String>,
    length_scale: Option<f32>,
) -> Result<String, String> {
    // Hold Android out of the cached-app freezer for the download + inference
    // (the first call fetches ~191 MB of model). No-op off Android.
    let _run = crate::android_foreground::RunGuard::acquire("reading text aloud");

    let (samples, sample_rate) = logic::tts::synthesize(
        &text,
        voice.as_deref(),
        length_scale,
    )
    .await
    .map_err(|e| e.to_string())?;

    let wav = logic::tts::pcm_to_wav(&samples, sample_rate);

    // base64 is always available (office deps); synthesis only succeeds when
    // tts is on, so this is always reachable when we get here.
    use base64::Engine;
    Ok(base64::engine::general_purpose::STANDARD.encode(&wav))
}

// ── Ask About Step Result ────────────────────────────────────────────────────

/// Authenticated streaming RPC: ask a follow-up question about a specific
/// supervisor step result. Loads the step result from `supervisor_step_results`
/// and executes a 1-step mini-plan with the `explain_step_result` tool.
#[cfg(feature = "litert")]
#[tauri::command]
pub async fn ask_about_step_result(
    session_id: i64,
    plan_key: String,
    step_id: String,
    question: String,
    stream_id: String,
    on_event: Channel<kawai_events::SupervisorEvent>,
    registry: State<'_, StreamRegistry>,
    session: State<'_, Session>,
) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    let bearer = session_bearer(&session)?;
    let stream = logic::ask_about_step_result(
        &user_id,
        session_id,
        &plan_key,
        &step_id,
        &question,
        Some(&bearer),
    )
    .await
    .map_err(|e| e.to_string())?;
    run_streaming(stream_id, on_event, &registry, stream, None, "summarizing a step").await
}

// ── Binance API credentials (Settings → Binance API) ───────────────────────
// Per-user keys live in the user's local SQLite; the secret never crosses
// this boundary — status returns the source + masked key preview only.

#[tauri::command]
pub async fn binance_credentials_set(
    api_key: String,
    api_secret: String,
    session: State<'_, Session>,
) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    logic::binance_credentials::binance_credentials_set(&user_id, &api_key, &api_secret)
        .await
}

#[tauri::command]
pub async fn binance_credentials_status(
    session: State<'_, Session>,
) -> Result<logic::binance_credentials::BinanceCredentialStatus, String> {
    let user_id = session_user_id(&session)?;
    logic::binance_credentials::binance_credentials_status(&user_id).await
}

#[tauri::command]
pub async fn binance_credentials_delete(
    session: State<'_, Session>,
) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    logic::binance_credentials::binance_credentials_delete(&user_id).await
}

// ── MEXC API credentials (Settings → MEXC API) ─────────────────────────────
// Same contract as Binance: the secret never crosses this boundary — status
// returns the source ("user" | "none") + a masked key preview only. MEXC has
// no product-baked pair, so there is nothing to fall back to.

#[tauri::command]
pub async fn mexc_credentials_set(
    api_key: String,
    api_secret: String,
    session: State<'_, Session>,
) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    logic::mexc_credentials::mexc_credentials_set(&user_id, &api_key, &api_secret).await
}

#[tauri::command]
pub async fn mexc_credentials_status(
    session: State<'_, Session>,
) -> Result<logic::mexc_credentials::MexcCredentialStatus, String> {
    let user_id = session_user_id(&session)?;
    Ok(logic::mexc_credentials::mexc_credentials_status(&user_id).await)
}

#[tauri::command]
pub async fn mexc_credentials_delete(
    session: State<'_, Session>,
) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    logic::mexc_credentials::mexc_credentials_delete(&user_id).await
}

// ── Git provider tokens (Settings → Git providers) ─────────────────────────

/// Authenticated RPC: connect (or re-key) a Git provider with a PAT. The token
/// is written to the per-user DB and never returned — the reply is the masked
/// status row. `host` defaults to the provider's public API host, `account` to
/// `"default"`.
#[tauri::command]
pub async fn git_connect_pat(
    provider: String,
    host: Option<String>,
    account: Option<String>,
    token: String,
    scopes: Option<String>,
    session: State<'_, Session>,
) -> Result<logic::git_provider::GitTokenStatus, String> {
    let user_id = session_user_id(&session)?;
    logic::git_provider::git_connect_pat(
        &user_id,
        &provider,
        host.as_deref(),
        account.as_deref(),
        &token,
        scopes.as_deref(),
    )
    .await
}

/// Authenticated RPC: every stored connection, masked. Empty means nothing is
/// connected yet — not an error.
#[tauri::command]
pub async fn git_token_status(
    session: State<'_, Session>,
) -> Result<Vec<logic::git_provider::GitTokenStatus>, String> {
    let user_id = session_user_id(&session)?;
    logic::git_provider::git_token_status(&user_id).await
}

/// Authenticated RPC: forget one stored connection. Revoke at the provider
/// first — this only deletes the local row.
#[tauri::command]
pub async fn git_disconnect(
    provider: String,
    host: Option<String>,
    account: Option<String>,
    session: State<'_, Session>,
) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    logic::git_provider::git_disconnect(&user_id, &provider, host.as_deref(), account.as_deref())
        .await
}

// ── Futures trading consent (Settings → Binance API) ───────────────────────

#[tauri::command]
pub async fn binance_trading_status(
    session: State<'_, Session>,
) -> Result<logic::binance_credentials::BinanceTradingStatus, String> {
    let user_id = session_user_id(&session)?;
    logic::binance_credentials::binance_trading_status(&user_id).await
}

#[tauri::command]
pub async fn binance_trading_enable(
    confirm: String,
    session: State<'_, Session>,
) -> Result<(), String> {
    // The typed confirmation lives here, not only in the UI: the enable op
    // refuses anything but the exact word, so an accidental click can never
    // arm order placement.
    if confirm.trim() != "ENABLE" {
        return Err("type ENABLE to confirm futures trading".into());
    }
    let user_id = session_user_id(&session)?;
    logic::binance_credentials::binance_trading_enable(&user_id).await
}

#[tauri::command]
pub async fn binance_trading_disable(
    session: State<'_, Session>,
) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    logic::binance_credentials::binance_trading_disable(&user_id).await
}

// ── Direct protective-order placement (post-audit offer) ─────────────────
// The audit's offer buttons forward the audit's OWN presets — the click IS
// the confirmation, so no planner round and no extra gate. Every guard
// (reduce-only, trigger side/distance/liquidation, idempotent client id)
// lives inside the engines; levels are engine-computed, never typed.

/// One click, whole book: the engine grades every naked USDⓈ-M position
/// (same policy as the audit) and places the recommended reduce-only stop.
#[tauri::command]
pub async fn binance_auto_protect_positions(
    limit: Option<usize>,
    interval: Option<String>,
    risk: Option<String>,
    // Explicit approval scope: the offer table passes the symbols the user
    // approved. Absent = the whole naked book (the old whole-book action).
    symbols: Option<Vec<String>>,
    session: State<'_, Session>,
) -> Result<String, String> {
    let user_id = session_user_id(&session)?;
    logic::binance_trade::binance_auto_protect_positions(
        &user_id,
        interval.as_deref().unwrap_or("4h"),
        risk.as_deref().unwrap_or("standard"),
        limit.unwrap_or(25),
        symbols,
    )
    .await
}

/// One click, whole book: the engine computes the advised take-profit ladder
/// for every USDⓈ-M position without one and places the rungs as reduce-only
/// orders.
#[tauri::command]
pub async fn binance_auto_take_profit_positions(
    limit: Option<usize>,
    interval: Option<String>,
    style: Option<String>,
    // Explicit approval scope — same contract as the stop batch.
    symbols: Option<Vec<String>>,
    session: State<'_, Session>,
) -> Result<String, String> {
    let user_id = session_user_id(&session)?;
    logic::binance_trade::binance_auto_take_profit_positions(
        &user_id,
        interval.as_deref().unwrap_or("4h"),
        style.as_deref().unwrap_or("standard"),
        limit.unwrap_or(25),
        symbols,
    )
    .await
}

/// One click, approved set: the MEXC twin of the pair above. Places the
/// recommended protective stop as a reduce-only PLAN order (MEXC keeps
/// conditional orders outside the resting book), sized and ticked to the
/// contract's own granularity. Coverage is read from BOTH the book and the
/// untriggered plan orders, so a position already protected is skipped rather
/// than double-stopped.
#[tauri::command]
pub async fn mexc_auto_protect_positions(
    limit: Option<usize>,
    interval: Option<String>,
    risk: Option<String>,
    // Explicit approval scope — the offer passes the symbols the user approved.
    symbols: Option<Vec<String>>,
    session: State<'_, Session>,
) -> Result<String, String> {
    let user_id = session_user_id(&session)?;
    logic::mexc_trade::mexc_auto_protect_positions(
        &user_id,
        interval.as_deref().unwrap_or("4h"),
        risk.as_deref().unwrap_or("standard"),
        limit.unwrap_or(25),
        symbols,
    )
    .await
}

/// One click, approved set: the advised take-profit ladder for MEXC positions
/// without a resting target, placed as reduce-only plan orders.
#[tauri::command]
pub async fn mexc_auto_take_profit_positions(
    limit: Option<usize>,
    interval: Option<String>,
    style: Option<String>,
    symbols: Option<Vec<String>>,
    session: State<'_, Session>,
) -> Result<String, String> {
    let user_id = session_user_id(&session)?;
    logic::mexc_trade::mexc_auto_take_profit_positions(
        &user_id,
        interval.as_deref().unwrap_or("4h"),
        style.as_deref().unwrap_or("standard"),
        limit.unwrap_or(25),
        symbols,
    )
    .await
}

/// One click, whole book: the engine grades every USDⓈ-M position that
/// already HAS a stop, and where the verdict is `tighten` — the resting stop
/// is looser than the policy recommends, which is what a position in profit
/// past 1×ATR looks like — the stop is moved to the recommended level.
/// Positions with no stop belong to `binance_auto_protect_positions`; a stop
/// that is already optimal, or already locked in profit, is left alone.
#[tauri::command]
pub async fn binance_auto_tighten_stops(
    limit: Option<usize>,
    interval: Option<String>,
    risk: Option<String>,
    // Explicit approval scope — same contract as the two placement batches.
    symbols: Option<Vec<String>>,
    session: State<'_, Session>,
) -> Result<String, String> {
    let user_id = session_user_id(&session)?;
    logic::binance_trade::binance_auto_tighten_stops(
        &user_id,
        interval.as_deref().unwrap_or("4h"),
        risk.as_deref().unwrap_or("standard"),
        limit.unwrap_or(25),
        symbols,
    )
    .await
}

/// The screener's post-run offer: open the approved hits as real positions,
/// each with the engine's stop already resting.
///
/// The ONLY command that can increase exposure, and — like the protective
/// pair above — it carries no planner round: the run view's offer passes the
/// hits the run itself produced, each with the notional the user approved, and
/// the armed click IS the confirmation. The side is derived from the screen
/// name (never sent by the client), and `picks` is the whole approval — the
/// engine never widens it.
#[tauri::command]
pub async fn binance_open_screened_positions(
    picks: Vec<logic::binance_trade::ScreenedPick>,
    interval: Option<String>,
    risk: Option<String>,
    take_profit: Option<bool>,
    session: State<'_, Session>,
) -> Result<String, String> {
    let user_id = session_user_id(&session)?;
    logic::binance_trade::binance_open_screened_positions(
        &user_id,
        picks,
        interval.as_deref().unwrap_or("4h"),
        risk.as_deref().unwrap_or("standard"),
        take_profit.unwrap_or(true),
    )
    .await
}

/// The pre-approval stop preview for the screener offer panel: per approved
/// (symbol, screen), the stop level the engine's guard policy computes over
/// fresh public candles and its distance in % (= 1R). Keyless and read-only
/// — no signed call, no order, no history write; what the user sees before
/// approving is the fold execution runs.
#[tauri::command]
pub async fn binance_screened_stop_preview(
    picks: Vec<logic::binance_trade::ScreenedPreviewPick>,
    interval: Option<String>,
    risk: Option<String>,
) -> Result<String, String> {
    logic::binance_trade::binance_screened_stop_preview(
        picks,
        interval.as_deref().unwrap_or("4h"),
        risk.as_deref().unwrap_or("standard"),
    )
    .await
}


#[tauri::command]
pub async fn risk_guard_status(
    session: State<'_, Session>,
) -> Result<logic::risk_guard::RiskGuardStatus, String> {
    let user_id = session_user_id(&session)?;
    logic::risk_guard::risk_guard_get(&user_id).await
}

#[tauri::command]
pub async fn risk_guard_set(
    enabled: bool,
    session: State<'_, Session>,
) -> Result<(), String> {
    let user_id = session_user_id(&session)?;
    logic::risk_guard::risk_guard_set(&user_id, enabled).await
}

/// Open the user-approved screener hits on MEXC, each with its protective
/// stop (plan order) and, when requested, the take-profit ladder.
#[tauri::command]
pub async fn mexc_open_screened_positions(
    picks: Vec<logic::mexc_trade::MexcScreenedPick>,
    interval: Option<String>,
    risk: Option<String>,
    place_tp: Option<bool>,
    session: State<'_, Session>,
) -> Result<String, String> {
    let user_id = session_user_id(&session)?;
    logic::mexc_trade::mexc_open_screened_positions(
        &user_id,
        picks,
        interval.as_deref().unwrap_or("4h"),
        risk.as_deref().unwrap_or("standard"),
        place_tp.unwrap_or(true),
    )
    .await
}

/// Pre-approval stop preview for MEXC screener hits — keyless fold over
/// public candles.
#[tauri::command]
pub async fn mexc_screened_stop_preview(
    picks: Vec<logic::mexc_trade::MexcScreenedPreviewPick>,
    interval: Option<String>,
    risk: Option<String>,
) -> Result<String, String> {
    logic::mexc_trade::mexc_screened_stop_preview(
        picks,
        interval.as_deref().unwrap_or("4h"),
        risk.as_deref().unwrap_or("standard"),
    )
    .await
}
