//! Throwaway smoke: exercise `logic::email_check::check_email_exists` end to
//! end, including the crypto-provider init contract. Delete after use.
use kawai_lib::logic::email_check::{check_email_exists, init_crypto_provider};

#[tokio::main]
async fn main() {
    init_crypto_provider();
    for email in [
        "no-at-sign",                               // syntax-invalid → instant invalid
        "probe@nonexistent-kawai-domain-test.com",  // NXDOMAIN → invalid, no SMTP
        "test@kawai.pro",                           // real MX → SMTP probe (15 s cap)
    ] {
        match check_email_exists(email).await {
            Ok(r) => println!("{email} -> {r:?}"),
            Err(e) => println!("{email} -> ERR {e}"),
        }
    }
    // Second pass proves the once-init stays a no-op (no double-install panic).
    match check_email_exists("probe@nonexistent-kawai-domain-test.com").await {
        Ok(r) => println!("second pass OK, reachable={}", r.is_reachable),
        Err(e) => println!("second pass ERR {e}"),
    }
}
