//! Email deliverability check — thin re-export over the shared
//! `kawai-email-verify` crate, the ONE source of truth for the reacher probe
//! config (identity, port, timeouts) and the crypto-provider startup
//! contract: nothing in this process may call `CryptoProvider::install_default`;
//! the shells call [`init_crypto_provider`] as their first TLS-relevant
//! statement (tauri `setup` + kawai-web `main`). Full contract:
//! `crates/foundation/email-verify` docs.

pub use kawai_email_verify::{check_email_exists, init_crypto_provider, EmailCheckResult};
