//! Diff gate: the tool-catalog sqld (the shared `catalog.kawai.pro`; a local
//! `http://127.0.0.1:8084` when `scripts/sqld/run-local.sh` is running) must
//! contain EXACTLY the supervisor's merged toolset (same composition the
//! planner's `auto` mode validates against). Reports three kinds of drift:
//!
//!   added   — a tool this tree can dispatch that the catalog lacks (the
//!             planner can never discover it)
//!   changed — same name, different description / input schema / kind (the
//!             stored embedding was built from the OLD text, so search matches
//!             the old wording forever)
//!   stale   — a row for a tool this tree no longer has (planner emits steps
//!             that fail plan validation)
//!
//! Comparison is per row on [`kawai_tool_catalog::content_hash`] — the same
//! fingerprint the partial seeder uses to decide what needs re-embedding, so
//! "no diff" here means "a seed would write identical rows".
//!
//! Read-only end to end: credentials resolve via `RemoteConfig::from_env()` —
//! env override first (`KAWAI_TURSO_DB_URL` + `KAWAI_TURSO_AUTH_TOKEN`, which
//! must be set together), then the baked constants in `kawai-vault/constants`.
//! sqld has no per-token permissions, so the admin token the seeder uses reads
//! the same tables; the client token works too.
//!
//! Toolset composition lives in `catalog_composition.rs` (shared with
//! `seed_tool_catalog.rs` — exactly one copy).
//!
//! Usage:
//!   cargo run --example tool_catalog_drift_check --features catalog-seed
//!     → exit 1 on ANY diff (the coverage gate; this is what runs after a seed)
//!   … -- --probe
//!     → exit 0 whenever the comparison could be made, and print
//!       `DIFF: none` / `DIFF: N added, N changed, N stale` as the verdict.
//!       .github/workflows/catalog-seed.yml uses this to decide whether to seed
//!       at all: a tree whose definitions already match the catalog is not
//!       re-written (no embed, no upload, no per-device replica churn).
//!
//! Locally it is read-only: it never writes to the catalog.

#[path = "catalog_composition.rs"]
mod composition;
#[path = "common/mod.rs"]
mod common;

fn main() {
    #[cfg(feature = "litert")]
    common::run_async("drift_check", run());
    #[cfg(not(feature = "litert"))]
    {
        eprintln!("[drift_check] FAIL: rebuild with --features catalog-seed (the domain tool builders are feature-gated)");
        std::process::exit(1);
    }
}

#[cfg(feature = "litert")]
async fn run() -> Result<(), String> {
    use std::collections::BTreeMap;

    let probe = std::env::args().any(|a| a == "--probe");

    let cfg = kawai_tool_catalog::RemoteConfig::from_env()
        .ok_or("tool catalog config unresolvable (no KAWAI_TURSO_* env and no baked constants)")?;
    // The replica, not a direct remote read: it is what the planner searches,
    // and `sync` gives a clear failure when the host is unreachable.
    let catalog = kawai_tool_catalog::Catalog::open_default(&cfg).await?;
    match catalog.sync().await {
        Ok(n) => println!("[drift_check] sync: {n} frames"),
        Err(e) => return Err(format!("catalog unreachable — cannot verify drift: {e}")),
    }

    let mut local: BTreeMap<String, kawai_tool_catalog::CatalogTool> = BTreeMap::new();
    for def in composition::merged_definitions().await? {
        let name = def.name;
        let tool = kawai_tool_catalog::CatalogTool {
            description: def.description,
            input_schema: def.parameters.to_string(),
            kind: composition::catalog_kind(&name).to_string(),
            name: name.clone(),
        };
        local.insert(name, tool);
    }
    let remote: BTreeMap<String, kawai_tool_catalog::CatalogTool> = catalog
        .list_all()
        .await?
        .into_iter()
        .map(|t| (t.name.clone(), t))
        .collect();

    let added: Vec<&String> = local.keys().filter(|n| !remote.contains_key(*n)).collect();
    let stale: Vec<&String> = remote.keys().filter(|n| !local.contains_key(*n)).collect();
    let changed: Vec<&String> = local
        .iter()
        .filter_map(|(name, tool)| match remote.get(name) {
            Some(remote_tool)
                if kawai_tool_catalog::content_hash(tool)
                    != kawai_tool_catalog::content_hash(remote_tool) =>
            {
                Some(name)
            }
            _ => None,
        })
        .collect();

    println!(
        "[drift_check] local merged toolset: {} tools; catalog: {} tools",
        local.len(),
        remote.len()
    );
    if added.is_empty() && changed.is_empty() && stale.is_empty() {
        println!("[drift_check] DIFF: none");
        println!("[drift_check] OK — the catalog holds exactly this tree's merged toolset");
        return Ok(());
    }

    println!(
        "[drift_check] DIFF: {} added, {} changed, {} stale",
        added.len(),
        changed.len(),
        stale.len()
    );
    if !added.is_empty() {
        println!("[drift_check] added (absent from catalog): {added:?}");
    }
    if !changed.is_empty() {
        println!("[drift_check] changed (description/schema/kind differ, embedding stale): {changed:?}");
    }
    if !stale.is_empty() {
        println!("[drift_check] stale (no such tool in this tree): {stale:?}");
    }

    if probe {
        // A diff is an ANSWER here, not a failure — the caller decides.
        return Ok(());
    }
    Err(format!(
        "tool catalog drifted: {} added, {} changed, {} stale. Fix: dispatch \
         .github/workflows/catalog-seed.yml (Actions → catalog-seed → Run workflow on main; \
         check `prune` for the stale entries), or run `seed_tool_catalog` against a local sqld \
         with KAWAI_TURSO_WRITE_TOKEN",
        added.len(),
        changed.len(),
        stale.len()
    ))
}
