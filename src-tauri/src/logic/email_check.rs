//! Email deliverability check (crates.io `check-if-email-exists`, MIT):
//! syntax validation, MX lookup, disposable/role metadata, and a live SMTP
//! `RCPT TO` probe — no mail is ever sent (the connection drops before
//! `DATA`). Results for the big providers (Gmail/Outlook/Yahoo) often come
//! back `unknown` — they accept-then-bounce — and the SMTP step needs
//! outbound port 25, which many networks block; syntax/MX/disposable checks
//! always work.
//!
//! Crypto-provider contract: reacher's `check_email` runs
//! `ring::default_provider().install_default().unwrap()` internally, which
//! PANICS if a process-default rustls provider is already installed. The
//! shells call [`init_crypto_provider`] as their first TLS-relevant
//! statement (tauri `setup` + kawai-web `main`), so the process default is
//! ours and the internal init becomes a no-op. Nothing else in this process
//! may call `CryptoProvider::install_default` — all first-party rustls
//! users (reqwest, lettre, ureq, sqlx) pass explicit providers.

use check_if_email_exists::smtp::verif_method::VerifMethod;
use check_if_email_exists::CheckEmailInput;
use serde::Serialize;
use std::time::Duration;

/// Install the *ring* rustls crypto provider as the process default. Must be
/// the first installer in the process lifetime — see the module docs.
pub fn init_crypto_provider() {
    check_if_email_exists::initialize_crypto_provider();
}

/// Per-SMTP-connection timeout passed to reacher (`retries: 1`, so the SMTP
/// step costs at most this once).
const SMTP_TIMEOUT: Duration = Duration::from_secs(15);
/// Outer wall-clock bound for one check (DNS + misc + SMTP); reacher's
/// headless-provider hand-offs are not all internally bounded, so the op
/// always terminates.
const CHECK_TIMEOUT: Duration = Duration::from_secs(60);

/// Flat result of one email-existence check. `Option` fields are `None` when
/// the SMTP step did not complete (unknown, not false — the distinction is
/// the point of the check).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmailCheckResult {
    pub input: String,
    /// `safe` | `risky` | `invalid` | `unknown`.
    pub is_reachable: String,
    pub syntax_valid: bool,
    pub domain: String,
    pub username: String,
    pub normalized_email: Option<String>,
    /// Similar mail provider when the domain looks misspelled.
    pub suggestion: Option<String>,
    pub accepts_mail: bool,
    pub mx_hosts: Vec<String>,
    pub mx_error: Option<String>,
    pub is_disposable: bool,
    pub is_role_account: bool,
    pub can_connect_smtp: Option<bool>,
    pub is_deliverable: Option<bool>,
    pub is_catch_all: Option<bool>,
    pub is_disabled: Option<bool>,
    pub has_full_inbox: Option<bool>,
    pub smtp_error: Option<String>,
    pub duration_ms: u64,
}

/// Check whether one email address exists. Read-only; bounded by
/// [`CHECK_TIMEOUT`]. No user identity involved — the auth gate lives at the
/// transport wrappers (outbound SMTP probing is abuse-prone, so the op is
/// never offered signed-out).
pub async fn check_email_exists(email: &str) -> Result<EmailCheckResult, String> {
    // EHLO/MAIL FROM identity for the probe (envelope only — no DATA is sent).
    // One connection per provider family, 15 s each.
    let verif_method = VerifMethod::new_with_same_config_for_all(
        None,
        "kawai.pro".to_string(),
        "noreply@kawai.pro".to_string(),
        25,
        Some(SMTP_TIMEOUT),
        1,
    );
    let input = CheckEmailInput {
        to_email: email.to_string(),
        verif_method,
        backend_name: "kawai".to_string(),
        ..Default::default()
    };

    let out = tokio::time::timeout(
        CHECK_TIMEOUT,
        check_if_email_exists::check_email(&input),
    )
    .await
    .map_err(|_| format!("email check timed out after {}s", CHECK_TIMEOUT.as_secs()))?;

    let (can_connect_smtp, is_deliverable, is_catch_all, is_disabled, has_full_inbox, smtp_error) =
        match &out.smtp {
            Ok(s) => (
                Some(s.can_connect_smtp),
                Some(s.is_deliverable),
                Some(s.is_catch_all),
                Some(s.is_disabled),
                Some(s.has_full_inbox),
                None,
            ),
            Err(e) => (None, None, None, None, None, Some(e.to_string())),
        };
    let (accepts_mail, mx_hosts, mx_error) = match &out.mx {
        Ok(mx) => (
            mx.accepts_mail,
            mx.lookup
                .as_ref()
                .map(|l| l.iter().map(|r| r.exchange().to_string()).collect())
                .unwrap_or_default(),
            mx.lookup.as_ref().err().map(|e| e.to_string()),
        ),
        Err(e) => (false, Vec::new(), Some(e.to_string())),
    };
    // MiscError currently has no variants; ok() keeps the mapping total.
    let misc = out.misc.as_ref().ok();

    tracing::debug!(
        target: "email_check",
        domain = %out.syntax.domain,
        reachable = ?out.is_reachable,
        "email deliverability checked"
    );

    Ok(EmailCheckResult {
        input: out.input,
        is_reachable: match out.is_reachable {
            check_if_email_exists::Reachable::Safe => "safe",
            check_if_email_exists::Reachable::Risky => "risky",
            check_if_email_exists::Reachable::Invalid => "invalid",
            check_if_email_exists::Reachable::Unknown => "unknown",
        }
        .to_string(),
        syntax_valid: out.syntax.is_valid_syntax,
        domain: out.syntax.domain,
        username: out.syntax.username,
        normalized_email: out.syntax.normalized_email,
        suggestion: out.syntax.suggestion,
        accepts_mail,
        mx_hosts,
        mx_error,
        is_disposable: misc.map(|m| m.is_disposable).unwrap_or(false),
        is_role_account: misc.map(|m| m.is_role_account).unwrap_or(false),
        can_connect_smtp,
        is_deliverable,
        is_catch_all,
        is_disabled,
        has_full_inbox,
        smtp_error,
        duration_ms: out.debug.duration.as_millis() as u64,
    })
}
