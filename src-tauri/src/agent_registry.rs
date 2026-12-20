//! Application composition root for the built-in agent registry.
//!
//! Domain definitions live in their own crates (kawai_office, binance,
//! kawai_analytics). Cross-cutting runtime tools and per-agent toolset
//! overrides are composed here, not inside kawai-agent. The runtime crate
//! provides the loop and the contract types, but does NOT own the catalog.

use kawai_agent_contract::{
    no_capability, no_confirmation, AgentCapabilities, AgentContext, AgentDefinition, AgentRegistry,
};

#[cfg(all(feature = "codegraph", feature = "litert"))]
use codegraph::{CodegraphExploreTool, CodegraphStatusTool};

// Re-export contract types used by transport wrappers.
pub use kawai_agent_contract::AgentInfo;

/// Fallback persona for agents whose domain feature is not compiled in.
const FALLBACK_PERSONA: &str = "You are kawai, a helpful, concise personal assistant.";

// ── Agent IDs ───────────────────────────────────────────────────────────────

pub const OFFICE_AGENT_ID: &str = "builtin.office";
pub const PRESENTATION_AGENT_ID: &str = "builtin.presentation";
pub const BINANCE_AGENT_ID: &str = "builtin.binance";
pub const ANALYTICS_AGENT_ID: &str = "builtin.analytics";
pub const ENTERTAINMENT_AGENT_ID: &str = "builtin.entertainment";
/// Read-only Monad EVM chain reporter (wallet snapshot, token reads, tx
/// status, transfer history). Feature "monad".
pub const MONAD_AGENT_ID: &str = "builtin.monad";
/// Local double-entry ledger + Indian GST accounting agent. Feature
/// "accounting".
pub const ACCOUNTING_AGENT_ID: &str = "builtin.accounting";
pub const SECURITY_AGENT_ID: &str = "builtin.security";
/// Computer use on the user's desktop (feature "computer"): the vendored
/// agent-desktop accessibility engines in-process. Desktop-only — the adapter
/// crates do not exist for mobile and the web shape never compiles the lane.
/// Literal so the default build still registers the agent id (same shape as
/// `CODER_AGENT_ID`).
pub const COMPUTER_AGENT_ID: &str = "builtin.computer";

/// Media generation (image / video / music / 3D) on Civitai. No cargo feature:
/// the tools are present only when a session bearer and the baked API key are
/// both configured. Single source: the tools module owns the id.
pub const GENERATOR_AGENT_ID: &str = crate::logic::civitai_tools::ID;
/// Vibe coding in the user's project workspace (feature "code"). The tools
/// bind to the active workspace root carried on `AgentContext`. Literal (not
/// `code_tools::agent::ID`) so the default build — where the optional
/// `code-tools` crate is absent — still registers the agent id; the equality
/// is pinned by `coder_id_matches_tools_crate` under the feature.
pub const CODER_AGENT_ID: &str = "builtin.coder";

/// Build the agent catalog list from the built-in registry.
pub fn list_agents() -> Vec<AgentInfo> {
    builtin().list()
}

// ── Tool builders ───────────────────────────────────────────────────────────

/// Office gets knowledge_search, graph tools, and cloud subagent tools.
#[cfg(feature = "litert")]
pub fn office_tools(
    context: &AgentContext<'_>,
    remote_configured: bool,
) -> Option<kawai_tools::ToolSet> {
    let mut set = (kawai_office::agent::definition().build_tools)(context, remote_configured)?;
    set.add_tool(kawai_knowledge::tools::KnowledgeSearchTool(
        context.user_id.to_string(),
        context.session_id,
    ));
    kawai_knowledge::graph::extend_toolset(&mut set, context.user_id);
    // Speech synthesis: on-device, free, desktop + Android at runtime — the
    // slice is `None` wherever the engine cannot run, so the tool is never
    // offered on a device that can only fail it.
    #[cfg(all(feature = "tts", feature = "office"))]
    if let Some(mut speech) = crate::logic::tts_tools::toolset(context.user_id) {
        set.merge(&mut speech);
    }
    Some(add_runtime_tools(set, context, remote_configured, true))
}

/// Presentation gets deck authoring, source reading, knowledge search, and
/// cloud synthesis — but not document editing or PDF mutation tools.
#[cfg(feature = "litert")]
pub fn presentation_tools_for_supervisor(
    context: &AgentContext<'_>,
    remote_configured: bool,
) -> Option<kawai_tools::ToolSet> {
    let mut set = (kawai_office::agent::presentation_definition().build_tools)(
        context,
        remote_configured,
    )?;
    set.add_tool(kawai_knowledge::tools::KnowledgeSearchTool(
        context.user_id.to_string(),
        context.session_id,
    ));
    Some(add_runtime_tools(set, context, remote_configured, false))
}

/// Binance gets web read/search (cross-cutting) and cloud subagent tools.
#[cfg(feature = "litert")]
pub fn binance_tools_for_supervisor(
    context: &AgentContext<'_>,
    remote_configured: bool,
) -> Option<kawai_tools::ToolSet> {
    #[cfg(feature = "binance")]
    {
        let mut set = (::binance::agent::definition().build_tools)(context, remote_configured)?;
        if webread::any_engine() {
            set.add_tool(webread::WebReadTool(context.user_id.to_string()));
            set.add_tool(webread::WebSearchTool(context.user_id.to_string()));
        }
        return Some(add_runtime_tools(set, context, remote_configured, false));
    }
    #[cfg(not(feature = "binance"))]
    {
        let _ = (context, remote_configured);
        None
    }
}

/// Analytics: delegates entirely to its own tool builder + cloud subagent tools.
#[cfg(feature = "litert")]
pub fn analytics_tools_for_supervisor(
    context: &AgentContext<'_>,
    remote_configured: bool,
) -> Option<kawai_tools::ToolSet> {
    let set = (kawai_analytics::agent::definition().build_tools)(context, remote_configured)?;
    Some(add_runtime_tools(set, context, remote_configured, false))
}

/// Append the runtime-owned cross-cutting tools: memory recall (always),
/// artifact_recall (always), deep_write (when remote is configured), and
/// draft_document (only for agents whose definition says they support it).
#[cfg(feature = "litert")]
fn add_runtime_tools(
    mut set: kawai_tools::ToolSet,
    context: &AgentContext<'_>,
    remote_configured: bool,
    supports_draft_document: bool,
) -> kawai_tools::ToolSet {
    set.add_tool(kawai_memory::tools::MemorySearchTool(
        context.user_id.to_string(),
    ));
    set.add_tool(kawai_memory::tools::MemoryGraphSearchTool(
        context.user_id.to_string(),
    ));
    // Write side of the memory tier: explicit save/forget. Bound to the same
    // user; `memory_forget` is confirmation-gated at the tool itself.
    set.add_tool(kawai_memory::tools::MemorySaveTool(
        context.user_id.to_string(),
    ));
    set.add_tool(kawai_memory::tools::MemoryForgetTool(
        context.user_id.to_string(),
    ));
    set.add_tool(kawai_agent::ArtifactRecall);
    // Cross-run memory: lets a run read earlier runs' step outputs (the
    // deliverable chain — "enhance the previous analysis"). Identity is
    // bound here; the model can never supply user/session.
    set.add_tool(kawai_agent::SessionStepResultsTool(
        context.user_id.to_string(),
        context.session_id,
    ));
    // Per-device CLI executor: cross-cutting like
    // memory_search, but only when this machine actually has CLIs. The
    // inventory snapshot is taken here so registry, prompt block, and
    // dispatch see one consistent view. NEVER seeded into the Turso tool
    // catalog — catalog_composition::PER_DEVICE_TOOLS excludes it.
    if !kawai_cli::inventory().is_empty() {
        let mut tool = kawai_cli::CliRunTool::from_cached_inventory(
            context.user_id,
            context.session_id,
        );
        // Attachments become addressable by filename: materialize every file
        // attached to this session into a per-session CLI workspace and make
        // it cli_run's default CWD. Best-effort — on any failure the tool
        // stays on the process CWD (previous behavior).
        if let Some(dir) = session_cli_workspace(context.user_id, context.session_id) {
            tool = tool.with_work_dir(dir);
        }
        set.add_tool(tool);
    }
    #[cfg(feature = "codegraph")]
    {
        // Hot-path agent tools — LRU-cached sidecar (phase0), native (phase1) when available.
        // Added to every agent so explore is always one call away.
        set.add_tool(CodegraphExploreTool);
        set.add_tool(CodegraphStatusTool);
    }
    if remote_configured {
        set.add_tool(kawai_agent::DeepWrite);
        set.add_tool(kawai_agent::PlanTask);
        set.add_tool(kawai_agent::PlanRevise);
        if supports_draft_document {
            set.add_tool(kawai_agent::DraftDocument);
        }
    }
    set
}

/// Tool builder for disabled/unavailable agents.
/// Session CLI workspace: `<user_data_dir>/cli_workspace/session-<id>/`.
/// Every file attached to the session is copied in under its original name
/// (via the office store), and `cli_run` defaults its CWD here — so a
/// command like `sips thumbnail_image.png …` addresses an attachment by
/// filename without any export step. Copying is fire-and-forget (the path is
/// deterministic; the first command runs seconds later); any failure is
/// non-fatal — the tool just keeps the process CWD.
#[cfg(feature = "litert")]
fn session_cli_workspace(user_id: &str, session_id: i64) -> Option<std::path::PathBuf> {
    let dir = kawai_paths::user_data_dir(user_id)
        .join("cli_workspace")
        .join(format!("session-{session_id}"));
    if let Err(e) = std::fs::create_dir_all(&dir) {
        tracing::warn!(component = "agent_registry", path = %dir.display(), error = %e, "mkdir failed");
        return None;
    }
    // Materialize off the synchronous toolset-build path. Inside a tokio
    // runtime (agent turn) we spawn; headless contexts without a runtime
    // materialize inline via a scratch single-thread runtime.
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => {
            handle.spawn(materialize_session_files(user_id.to_string(), session_id, dir.clone()));
        }
        Err(_) => {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .ok()?;
            rt.block_on(materialize_session_files(user_id.to_string(), session_id, dir.clone()));
        }
    }
    Some(dir)
}

#[cfg(feature = "litert")]
async fn materialize_session_files(user_id: String, session_id: i64, dir: std::path::PathBuf) {
    let Ok(conn) = crate::logic::db_connection(&user_id).await else {
        tracing::warn!(user_id = %user_id, component = "cli_workspace", "db_connection failed");
        return;
    };
    let Ok(mut rows) = conn
        .query(
            "SELECT file_id FROM session_files WHERE session_id = ?",
            vec![session_id],
        )
        .await
    else {
        tracing::warn!(user_id = %user_id, component = "cli_workspace", "session_files query failed");
        return;
    };
    let mut want: std::collections::HashSet<String> = std::collections::HashSet::new();
    loop {
        match rows.next().await {
            Ok(Some(row)) => {
                if let Ok(id) = row.get::<String>(0) {
                    want.insert(id);
                }
            }
            _ => break,
        }
    }
    let files = match kawai_office::list_files(&user_id) {
        Ok(f) => f,
        Err(e) => {
            tracing::warn!(user_id = %user_id, component = "cli_workspace", "list_files: {e}");
            return;
        }
    };
    for f in &files {
        if !want.contains(&f.id) {
            continue;
        }
        let dest = dir.join(kawai_office::store::sanitize_component(&f.original_name));
        if dest.exists() {
            continue; // already materialized
        }
        if let Err(e) = kawai_office::export_file(&user_id, &f.id, Some(&dest.to_string_lossy())) {
            tracing::warn!(user_id = %user_id, component = "cli_workspace", "export {}: {e}", f.id);
        }
    }
}

fn unavailable_tools(_: &AgentContext<'_>, _: bool) -> Option<kawai_tools::ToolSet> {
    None
}

/// Create a disabled placeholder definition for agents whose domain
/// feature is not compiled in.
fn unavailable_definition(
    id: &'static str,
    name: &'static str,
    description: &'static str,
    enabled: bool,
) -> AgentDefinition {
    AgentDefinition {
        id,
        name,
        description,
        tools: false,
        enabled,
        persona: FALLBACK_PERSONA,
        build_tools: unavailable_tools,
        capabilities: AgentCapabilities::default(),
        capability_for_tool: no_capability,
        confirmation_for_tool: no_confirmation,
        summary_directive: None,
    }
}

// ── Registry construction ───────────────────────────────────────────────────

/// Entertainment tools: anime/manga, books, TV, music, poetry, and photos.
/// Jikan (MyAnimeList) tools carry a Wikipedia fallback for upstream MAL
/// outages; the rest are plain HTTP tools.
#[cfg(feature = "litert")]
pub fn entertainment_tools_for_supervisor(
    context: &AgentContext<'_>,
    remote_configured: bool,
) -> Option<kawai_tools::ToolSet> {
    let _ = (context, remote_configured);
    Some(entertainment::all_tools())
}

/// Monad: strictly read-only chain tools (wallet snapshot via Multicall3,
/// ERC-20 balance/info, gas, chain status, tx receipts, bounded Transfer log
/// scans, allowance). RPC + contracts come from `logic::monad_contracts`
/// (NETWORKS.md mirror) and are pinned here — the model never supplies an
/// RPC URL. The device wallet address rides as the zero-arg default on
/// desktop (keychain is desktop-only); web builds pass explicit addresses.
/// Web read/search ride along when an engine exists. No cloud-writer tools:
/// the agent is a pure reporter.
#[cfg(feature = "litert")]
pub fn monad_tools_for_supervisor(
    context: &AgentContext<'_>,
    remote_configured: bool,
) -> Option<kawai_tools::ToolSet> {
    #[cfg(all(feature = "monad", not(target_os = "android")))]
    {
        // Keychain resolution is desktop-only; other builds take explicit
        // addresses.
        #[cfg(feature = "desktop")]
        let device_wallet = crate::logic::monad_wallet::address()
            .ok()
            .flatten()
            .map(|w| w.address);
        #[cfg(not(feature = "desktop"))]
        let device_wallet: Option<String> = None;
        monad_tools_inner(device_wallet, context, remote_configured)
    }
    #[cfg(not(all(feature = "monad", not(target_os = "android"))))]
    {
        let _ = (context, remote_configured);
        None
    }
}

/// Accounting: the local-ledger toolset, bound to the requesting user. No
/// credentials, no network — the whole surface is the user's own database.
#[cfg(feature = "litert")]
pub fn accounting_tools_for_supervisor(
    context: &AgentContext<'_>,
    remote_configured: bool,
) -> Option<kawai_tools::ToolSet> {
    #[cfg(feature = "accounting")]
    {
        let mut set = accounting_tools::registry::toolset(context.user_id);
        // The venue fill syncs ride the ACCOUNTING agent's toolset, not a venue
        // agent: the books are the accounting agent's job, and MEXC's only
        // tool is one that fills them. Without the merge the fills import has
        // nothing to import.
        #[cfg(feature = "mexc")]
        set.merge(&mut mexc::registry::all_tools(context.user_id));
        return Some(add_runtime_tools(set, context, remote_configured, false));
    }
    #[cfg(not(feature = "accounting"))]
    {
        let _ = (context, remote_configured);
        None
    }
}

/// Security: the vendored lonkero engine as recon/scan/catalog/subdomain
/// tools, plus the runtime cross-cutting set (deep_write serves pentest
/// report writing when a remote LLM is configured).
///
/// With the `neurosploit` feature AND a configured remote tier, the
/// NeuroSploit deep-audit tool joins the SAME agent's toolset: it is remote-
/// gateway spend by construction, so no bearer ⇒ no tool — agents can't
/// discover a run that would fail anyway (the deep_write rule).
#[cfg(feature = "litert")]
pub fn security_tools_for_supervisor(
    context: &AgentContext<'_>,
    remote_configured: bool,
) -> Option<kawai_tools::ToolSet> {
    #[cfg(feature = "security")]
    {
        let mut set = security_tools::registry::all_tools();
        // Android: compile surface only (aarch64 proof via release-android),
        // zero runtime — hours-long gateway-metered engagements are a
        // desktop-only lane for now (PLAN-neurosploit §9).
        #[cfg(all(feature = "neurosploit", not(target_os = "android")))]
        if remote_configured {
            // Identity-bound variant: the harness spends gateway tokens, so
            // the tool must know whose ledger to bill and which session to
            // attribute. The catalog uses the identity-free `all_tools()`.
            let mut deep =
                neurosploit_tools::registry::toolset(context.user_id, context.session_id);
            set.merge(&mut deep);
        }
        return Some(add_runtime_tools(set, context, remote_configured, false));
    }
    #[cfg(not(feature = "security"))]
    {
        let _ = (context, remote_configured);
        None
    }
}

/// Catalog-seed/drift variant of [`security_tools_for_supervisor`]: the SAME
/// toolset with the NeuroSploit deep-audit tool ALWAYS included when the
/// feature is on — the gateway bearer is a per-device runtime fact (the
/// civitai stub-identity precedent); the Turso catalog only curates
/// discoverability, and a dev machine without remote env must not drift the
/// shared catalog out of coverage.
#[cfg(feature = "litert")]
pub fn security_tools_for_catalog(
    context: &AgentContext<'_>,
    remote_configured: bool,
) -> Option<kawai_tools::ToolSet> {
    // The catalog variant is gated on `security`: without the fast lane the
    // security agent has no toolset to extend, and `neurosploit` alone must
    // still compile (the narrow feature-matrix check in ci.yml).
    #[cfg(all(
        feature = "security",
        feature = "neurosploit",
        not(target_os = "android")
    ))]
    {
        let mut set = security_tools::registry::all_tools();
        // Stub identity: the Turso catalog only curates discoverability; the
        // spend is billed by the per-user toolset at dispatch time.
        set.merge(&mut neurosploit_tools::registry::all_tools());
        return Some(add_runtime_tools(set, context, remote_configured, false));
    }
    security_tools_for_supervisor(context, remote_configured)
}

/// Scout: lead-generation tools (platform scraping + contact enrichment,
/// single-email deliverability). Identity-free — no gateway spend, no
/// per-user state; platform credentials (LINKEDIN_COOKIE, HUNTER_API_KEY)
/// are device-level .env values.
#[cfg(feature = "litert")]
pub fn scout_tools_for_supervisor(
    context: &AgentContext<'_>,
    remote_configured: bool,
) -> Option<kawai_tools::ToolSet> {
    #[cfg(feature = "scout")]
    {
        Some(add_runtime_tools(
            scout_tools::registry::all_tools(),
            context,
            remote_configured,
            false,
        ))
    }
    #[cfg(not(feature = "scout"))]
    {
        let _ = (context, remote_configured);
        None
    }
}

/// Catalog variant — identical to the supervisor variant: the scout tools
/// carry no per-user identity or remote spend.
#[cfg(feature = "litert")]
pub fn scout_tools_for_catalog(
    context: &AgentContext<'_>,
    remote_configured: bool,
) -> Option<kawai_tools::ToolSet> {
    scout_tools_for_supervisor(context, remote_configured)
}
/// Computer: the computer-use tools over the vendored agent-desktop engines
/// (in-process, one dedicated adapter thread). Desktop-only: the `computer`
/// feature is absent from `release-android`/`web`, so `None` there costs
/// nothing — the agent then serves without computer tools.
#[cfg(feature = "litert")]
pub fn computer_tools_for_supervisor(
    context: &AgentContext<'_>,
    remote_configured: bool,
) -> Option<kawai_tools::ToolSet> {
    #[cfg(feature = "computer")]
    {
        let set = crate::logic::computer_tools::toolset(context.user_id)?;
        Some(add_runtime_tools(set, context, remote_configured, false))
    }
    #[cfg(not(feature = "computer"))]
    {
        let _ = (context, remote_configured);
        None
    }
}

/// Catalog variant — identical: the computer tools carry no per-user identity
/// and no remote spend; every mutating action confirms at dispatch time.
#[cfg(feature = "litert")]
pub fn computer_tools_for_catalog(
    context: &AgentContext<'_>,
    remote_configured: bool,
) -> Option<kawai_tools::ToolSet> {
    #[cfg(feature = "computer")]
    {
        Some(add_runtime_tools(
            crate::logic::computer_tools::catalog_toolset(),
            context,
            remote_configured,
            false,
        ))
    }
    #[cfg(not(feature = "computer"))]
    {
        let _ = (context, remote_configured);
        None
    }
}

/// Generator: the Civitai generation tools (image / video / music / 3D), plus
/// the runtime cross-cutting set — `session_step_results` is what lets the
/// agent read back a `workflowId` a previous step produced when the two-phase
/// lanes span turns.
///
/// `None` when generation cannot run at all: no baked Civitai API key, or no
/// session bearer to gate the spend with (`kawai-web` has no per-user token
/// file). The agent then serves without generation tools instead of offering
/// calls that can only fail.
#[cfg(feature = "litert")]
pub fn generator_tools_for_supervisor(
    context: &AgentContext<'_>,
    remote_configured: bool,
) -> Option<kawai_tools::ToolSet> {
    let set = crate::logic::civitai_tools::toolset(context.user_id)?;
    Some(add_runtime_tools(set, context, remote_configured, false))
}

/// Coder: the seven code tools bound to the user's active project workspace
/// (root resolved at the supervisor edge, carried on `AgentContext`) plus the
/// runtime cross-cutting set.
///
/// No workspace bound ⇒ an EMPTY code set + runtime tools: the agent serves
/// and its persona directs the user to the Coding tab — dispatchable tools
/// that could only fail are never advertised (the deep_write rule).
#[cfg(feature = "litert")]
pub fn coder_tools_for_supervisor(
    context: &AgentContext<'_>,
    remote_configured: bool,
) -> Option<kawai_tools::ToolSet> {
    #[cfg(feature = "code")]
    {
        let set = match context.code_workspace_root {
            Some(root) => code_tools::code_toolset(
                // SHARED, not fresh: one store per root for the process keeps
                // read → edit provenance AND the undo pre-images alive across
                // runs (the catalog stub below deliberately stays fresh).
                code_tools::CodeWorkspace::shared(root.into()).ok()?,
            ),
            None => kawai_tools::ToolSet::new(),
        };
        Some(add_runtime_tools(set, context, remote_configured, true))
    }
    #[cfg(not(feature = "code"))]
    {
        let _ = (context, remote_configured);
        None
    }
}

/// Catalog-seed/drift variant: the SAME seven tools with a STUB workspace
/// (tool descriptions and schemas do not depend on the root; dispatch binds
/// the real one per turn). Keeps the shared Turso catalog in coverage on a
/// dev machine that has not picked a workspace — the PER_DEVICE_TOOLS
/// principle (civitai bearer / neurosploit gateway precedents).
#[cfg(feature = "litert")]
pub fn coder_tools_for_catalog(
    context: &AgentContext<'_>,
    remote_configured: bool,
) -> Option<kawai_tools::ToolSet> {
    #[cfg(feature = "code")]
    {
        // Stub root: descriptions and schemas do not depend on it; dispatch
        // binds the real active workspace per turn.
        let set = code_tools::code_toolset(code_tools::CodeWorkspace::new(std::env::temp_dir()).ok()?);
        return Some(add_runtime_tools(set, context, remote_configured, true));
    }
    #[cfg(not(feature = "code"))]
    {
        let _ = (context, remote_configured);
        coder_tools_for_supervisor(context, remote_configured)
    }
}

/// Catalog-seed/drift variant: builds the same toolset with NO device wallet
/// bound. The Turso catalog is global curation — one dev machine's keychain
/// state must never leak into it (the `PER_DEVICE_TOOLS` principle), and
/// seeding/drift-checking must never touch the OS keychain (a test or CLI
/// binary has no keychain ACL and would hang on a securityd prompt).
#[cfg(feature = "litert")]
pub fn monad_tools_for_catalog(
    context: &AgentContext<'_>,
    remote_configured: bool,
) -> Option<kawai_tools::ToolSet> {
    monad_tools_inner(None, context, remote_configured)
}

#[cfg(feature = "litert")]
fn monad_tools_inner(
    device_wallet: Option<String>,
    context: &AgentContext<'_>,
    remote_configured: bool,
) -> Option<kawai_tools::ToolSet> {
    #[cfg(all(feature = "monad", not(target_os = "android")))]
    {
        use monad_tools::{ChainConfig, TokenPreset};
        use crate::logic::monad_contracts as contracts;
        let config = ChainConfig {
            rpc_url: contracts::rpc().to_string(),
            chain_label: if contracts::TESTNET { "Monad Testnet" } else { "Monad Mainnet" },
            explorer_tx_base: if contracts::TESTNET {
                "https://testnet.monadexplorer.com/tx/"
            } else {
                "https://monadexplorer.com/tx/"
            },
            stablecoin: TokenPreset {
                label: contracts::stablecoin_symbol(),
                address: contracts::stablecoin().to_string(),
                decimals: contracts::stablecoin_decimals(),
            },
            kawai: TokenPreset {
                label: "KAWAI",
                address: contracts::kawai_token().to_string(),
                decimals: contracts::KAWAI_DECIMALS,
            },
            vault: contracts::vault().to_string(),
            multicall3: contracts::multicall3().to_string(),
        };
        let mut set = monad_tools::toolset(config, device_wallet);
        if webread::any_engine() {
            set.add_tool(webread::WebReadTool(context.user_id.to_string()));
            set.add_tool(webread::WebSearchTool(context.user_id.to_string()));
        }
        let _ = remote_configured;
        return Some(set);
    }
    #[cfg(not(all(feature = "monad", not(target_os = "android"))))]
    {
        let _ = (device_wallet, context, remote_configured);
        None
    }
}

macro_rules! generated_http_tools {
    ($name:ident, $crate_name:ident) => {
        #[cfg(feature = "litert")]
        pub fn $name(
            context: &AgentContext<'_>,
            remote_configured: bool,
        ) -> Option<kawai_tools::ToolSet> {
            let _ = (context, remote_configured);
            Some($crate_name::all_tools())
        }
    };
}

generated_http_tools!(weather_geo_tools_for_supervisor, weather_geo);
/// News-media: generated HTTP tools + the two user-bound squawk tools
/// (per-user local SQLite cache; identity bound here — the model can never
/// supply it).
#[cfg(feature = "litert")]
pub fn news_media_tools_for_supervisor(
    context: &AgentContext<'_>,
    remote_configured: bool,
) -> Option<kawai_tools::ToolSet> {
    let _ = remote_configured;
    let mut set = news_media::all_tools();
    set.add_tool(news_media::NewsSquawkTool(context.user_id.to_string()));
    set.add_tool(news_media::NewsSquawkSearchTool(context.user_id.to_string()));
    Some(set)
}
generated_http_tools!(sports_tools_for_supervisor, sports);
generated_http_tools!(food_drink_tools_for_supervisor, food_drink);
generated_http_tools!(geospace_tools_for_supervisor, geospace);
generated_http_tools!(knowledge_tools_for_supervisor, knowledge);
generated_http_tools!(religion_tools_for_supervisor, religion);
generated_http_tools!(utility_tools_for_supervisor, utility);
generated_http_tools!(coinmarketcap_tools_for_supervisor, coinmarketcap);

/// Composio: third-party toolkit discovery, OAuth authorize, and action
/// execution (Gmail, GitHub, Notion, …) via the baked API key. Returns None
/// when no key is configured — empty vault = off, no kill-switch env.
#[cfg(feature = "litert")]
pub fn composio_tools_for_supervisor(
    context: &AgentContext<'_>,
    remote_configured: bool,
) -> Option<kawai_tools::ToolSet> {
    let _ = (context, remote_configured);
    if kawai_constants::composio::get_composio_api_key()
        .trim()
        .is_empty()
    {
        return None;
    }
    Some(composio::supervisor_toolset(context.user_id))
}

/// Stock/social finance tools: keyed stock providers (TwelveData/AlphaVantage/
/// Tiingo, each with a keyless StockTwits fallback) plus the StockTwits-only
/// social tools (sentiment/messages/trending). yfinance provides extended
/// financial statements (balance sheet, cash flow, income statement) and
/// insider transactions. Crypto is intentionally excluded — the Binance
/// toolset already covers it. Always available (pure HTTP, no native deps),
/// so not feature-gated beyond `litert`.
#[cfg(feature = "litert")]
pub fn finance_tools_for_supervisor(
    context: &AgentContext<'_>,
    remote_configured: bool,
) -> Option<kawai_tools::ToolSet> {
    let _ = (context, remote_configured);
    Some(finance::toolset_for(&[
        // Price/quote tools (TwelveData/AlphaVantage + StockTwits fallback)
        "get_stock_price",
        "get_stock_quote",
        "get_stock_detail",
        "get_stock_history",
        "get_stock_fundamentals",
        "get_stock_financials",
        "search_stock",
        // Social tools (StockTwits)
        "stock_sentiment",
        "stock_social_feed",
        "trending_stocks",
        // Extended financial statements (yfinance)
        "get_balance_sheet",
        "get_cashflow",
        "get_income_statement",
        "get_insider_transactions",
        // News tools (yfinance)
        "get_stock_news",
        // Market intelligence tools
        "get_macro_indicators",
        "get_prediction_markets",
        "get_verified_market_snapshot",
        // Reddit and sector tools
        "get_reddit_posts",
        "get_sector_performance",
        // Earnings and news sentiment (Alpha Vantage)
        "get_earnings_data",
        "get_news_sentiment",
        // On-chain DEX data (GeckoTerminal, keyless)
        "get_onchain_networks",
        "get_onchain_trending_pools",
        "get_onchain_new_pools",
        "get_onchain_top_pools",
        "get_onchain_pool",
        "get_onchain_pool_ohlcv",
        "get_onchain_pool_trades",
        "get_onchain_token_info",
        "get_onchain_token_pools",
        "search_onchain_pools",
    ]))
}

/// Build the built-in agent registry by composing domain definitions with
/// cross-cutting tools and capability overrides.
#[cfg(feature = "litert")]
pub fn builtin() -> AgentRegistry {
    let office = {
        let mut d = kawai_office::agent::definition();
        d.build_tools = office_tools;
        d
    };

    let presentation = {
        let mut d = kawai_office::agent::presentation_definition();
        d.build_tools = presentation_tools_for_supervisor;
        d
    };

    let binance = {
        #[cfg(feature = "binance")]
        {
            let mut d = ::binance::agent::definition();
            d.build_tools = binance_tools_for_supervisor;
            d
        }
        #[cfg(not(feature = "binance"))]
        unavailable_definition(
            BINANCE_AGENT_ID,
            "Binance",
            "Crypto market data and technical analysis on Binance spot.",
            false,
        )
    };

    let analytics = {
        let mut d = kawai_analytics::agent::definition();
        d.build_tools = analytics_tools_for_supervisor;
        d
    };

    let entertainment = AgentDefinition {
        id: ENTERTAINMENT_AGENT_ID,
        name: "Entertainment",
        description: "Anime, manga, books, television, music, poetry, and photos.",
        tools: true,
        enabled: true,
        persona: FALLBACK_PERSONA,
        build_tools: entertainment_tools_for_supervisor,
        capabilities: AgentCapabilities::default(),
        capability_for_tool: no_capability,
        confirmation_for_tool: no_confirmation,
        summary_directive: None,
    };

    let monad = {
        #[cfg(all(feature = "monad", not(target_os = "android")))]
        {
            let mut d = monad_tools::agent::definition();
            d.build_tools = monad_tools_for_supervisor;
            d
        }
        #[cfg(not(all(feature = "monad", not(target_os = "android"))))]
        unavailable_definition(
            MONAD_AGENT_ID,
            "Monad",
            "Read-only Monad EVM wallet and chain data.",
            false,
        )
    };

    let accounting = {
        #[cfg(feature = "accounting")]
        {
            AgentDefinition {
                id: ACCOUNTING_AGENT_ID,
                name: "Accounting",
                description: "Double-entry bookkeeping, GST invoices, financial reports, and GSTR-1 exports on your local ledger.",
                tools: true,
                enabled: true,
                persona: FALLBACK_PERSONA,
                build_tools: accounting_tools_for_supervisor,
                capabilities: AgentCapabilities::default(),
                capability_for_tool: no_capability,
                confirmation_for_tool: no_confirmation,
                summary_directive: None,
            }
        }
        #[cfg(not(feature = "accounting"))]
        unavailable_definition(
            ACCOUNTING_AGENT_ID,
            "Accounting",
            "Double-entry bookkeeping, GST invoices, financial reports, and GSTR-1 exports on your local ledger.",
            false,
        )
    };

    let security = {
        #[cfg(feature = "security")]
        {
            let mut d = security_tools::agent::definition();
            d.build_tools = security_tools_for_supervisor;
            d
        }
        #[cfg(not(feature = "security"))]
        unavailable_definition(
            SECURITY_AGENT_ID,
            "Security",
            "Web security testing: recon, targeted vulnerability scans, and pentest reporting.",
            false,
        )
    };

    // Generator: Civitai needs no cargo feature (the client and its ops are
    // unconditional) — the tools appear only when a session bearer and the
    // baked API key are both present.
    let generator = {
        let mut d = crate::logic::civitai_tools::definition();
        d.build_tools = generator_tools_for_supervisor;
        d
    };

    let coder = {
        #[cfg(feature = "code")]
        {
            let mut d = code_tools::agent::definition();
            d.build_tools = coder_tools_for_supervisor;
            d
        }
        #[cfg(not(feature = "code"))]
        unavailable_definition(
            CODER_AGENT_ID,
            "Coding",
            "Vibe coding in a project workspace: read, search, and edit code with reviewed diffs.",
            false,
        )
    };

    let computer = {
        #[cfg(feature = "computer")]
        {
            let mut d = crate::logic::computer_tools::definition();
            d.build_tools = computer_tools_for_supervisor;
            d
        }
        #[cfg(not(feature = "computer"))]
        unavailable_definition(
            COMPUTER_AGENT_ID,
            "Computer",
            "Operate desktop apps through the accessibility tree: read, click, type, verify.",
            false,
        )
    };

    AgentRegistry::new(vec![
        office,
        presentation,
        binance,
        analytics,
        entertainment,
        monad,
        accounting,
        security,
        generator,
        coder,
        computer,
    ])
}

/// Non-litert build: all agents are disabled placeholders.
#[cfg(not(feature = "litert"))]
pub fn builtin() -> AgentRegistry {
    AgentRegistry::new(vec![
        unavailable_definition(
            OFFICE_AGENT_ID,
            "Office",
            "Your on-device assistant for documents, PDFs, spreadsheets, and chat.",
            false,
        ),
        unavailable_definition(
            PRESENTATION_AGENT_ID,
            "Presentation",
            "Create clear presentation decks from your documents, data, and research.",
            false,
        ),
        unavailable_definition(
            BINANCE_AGENT_ID,
            "Binance",
            "Crypto market data and technical analysis on Binance spot.",
            false,
        ),
        unavailable_definition(
            ANALYTICS_AGENT_ID,
            "Analytics",
            "Structured queries over your data files: filter, aggregate, rank.",
            false,
        ),
        unavailable_definition(
            ENTERTAINMENT_AGENT_ID,
            "Entertainment",
            "Anime, manga, books, television, music, poetry, and photos.",
            false,
        ),
        unavailable_definition(
            MONAD_AGENT_ID,
            "Monad",
            "Read-only Monad EVM wallet and chain data.",
            false,
        ),
        unavailable_definition(
            ACCOUNTING_AGENT_ID,
            "Accounting",
            "Double-entry bookkeeping, GST invoices, financial reports, and GSTR-1 exports on your local ledger.",
            false,
        ),
        unavailable_definition(
            SECURITY_AGENT_ID,
            "Security",
            "Web security testing: recon, targeted vulnerability scans, and pentest reporting.",
            false,
        ),
        unavailable_definition(
            GENERATOR_AGENT_ID,
            "Generator",
            "Generate images, video, music and 3D models from a description, and render 3D stills.",
            false,
        ),
        unavailable_definition(
            CODER_AGENT_ID,
            "Coding",
            "Vibe coding in a project workspace: read, search, and edit code with reviewed diffs.",
            false,
        ),
        unavailable_definition(
            COMPUTER_AGENT_ID,
            "Computer",
            "Operate desktop apps through the accessibility tree: read, click, type, verify.",
            false,
        ),
    ])
}

/// Best-effort startup location sync: execute the SAME `get_ip_location`
/// AgentTool the LLM uses (the one shared ipwho path — no second HTTP client)
/// and feed the raw result to `kawai-memory`'s location rules (single
/// low-confidence `inferred` memory). Silent on any failure.
pub async fn location_sync_via_tool(user_id: &str) {
    use kawai_tools::AgentTool;
    let tool = weather_geo::generated::GetIpLocationTool::new(Default::default());
    match tool
        .call(weather_geo::generated::GetIpLocationArgs { ip_address: None })
        .await
    {
        Ok(json) => {
            if let Err(e) = kawai_memory::location::memory_location_sync(user_id, &json).await {
                tracing::warn!(user_id = %user_id, component = "location_sync", "location sync skipped: {e}");
            }
        }
        Err(e) => tracing::warn!(user_id = %user_id, component = "location_sync", "location sync skipped: {e}"),
    }
}

// ── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_have_stable_order_and_ids() {
        let registry = builtin();
        assert_eq!(
            registry
                .list()
                .iter()
                .map(|a| a.id.as_str())
                .collect::<Vec<_>>(),
            [
                OFFICE_AGENT_ID,
                PRESENTATION_AGENT_ID,
                BINANCE_AGENT_ID,
                ANALYTICS_AGENT_ID,
                ENTERTAINMENT_AGENT_ID,
                MONAD_AGENT_ID,
                ACCOUNTING_AGENT_ID,
                SECURITY_AGENT_ID,
                GENERATOR_AGENT_ID,
                CODER_AGENT_ID,
                COMPUTER_AGENT_ID,
            ]
        );
    }

    #[cfg(all(feature = "litert", feature = "monad", not(target_os = "android")))]
    #[test]
    fn monad_definition_registers_read_only() {
        // Deliberately does NOT call build_tools: the real builder resolves
        // the device wallet from the OS keychain, and a test binary has no
        // keychain ACL (it would hang on a securityd prompt). Toolset shape
        // is pinned by monad-tools' own tests; here we pin the wiring.
        let registry = builtin();
        let def = registry
            .resolve(MONAD_AGENT_ID)
            .expect("monad definition registered");
        assert_eq!(def.id, MONAD_AGENT_ID);
        assert!(def.tools, "monad agent carries tools");
        // Read-only agent: no confirmation path, no cloud writer.
        assert!(
            def.confirmation_for_tool("monad_send", &serde_json::json!({}))
                .is_none()
        );
    }

    #[test]
    fn office_is_resolvable_when_litert_is_available() {
        let registry = builtin();
        #[cfg(feature = "litert")]
        assert!(registry.resolve(OFFICE_AGENT_ID).is_some());
        #[cfg(not(feature = "litert"))]
        assert!(registry.resolve(OFFICE_AGENT_ID).is_none());
    }

    #[test]
    fn presentation_is_enabled_with_office_tools() {
        let registry = builtin();
        #[cfg(feature = "litert")]
        assert!(registry.resolve(PRESENTATION_AGENT_ID).is_some());
        #[cfg(not(feature = "litert"))]
        assert!(registry.resolve(PRESENTATION_AGENT_ID).is_none());
    }

    #[test]
    fn optional_agents_are_enabled_only_with_their_capability() {
        let registry = builtin();

        #[cfg(all(feature = "litert", feature = "binance"))]
        assert!(registry.resolve(BINANCE_AGENT_ID).is_some());
        #[cfg(any(not(feature = "litert"), not(feature = "binance")))]
        assert!(registry.resolve(BINANCE_AGENT_ID).is_none());

        #[cfg(feature = "litert")]
        assert!(registry.resolve(ANALYTICS_AGENT_ID).is_some());
        #[cfg(not(feature = "litert"))]
        assert!(registry.resolve(ANALYTICS_AGENT_ID).is_none());
    }

    #[test]
    fn unknown_agent_is_not_resolvable() {
        assert!(builtin().resolve("builtin.missing").is_none());
    }

    // ── tool-manifest regression tests ───────────────────────────────────────

    #[cfg(feature = "litert")]
    #[test]
    fn office_toolset_includes_knowledge_and_runtime_tools() {
        let ctx = AgentContext {
            user_id: "u",
            session_id: 1,
            sql_profiles: None,
            code_workspace_root: None,
        };
        let registry = builtin();
        let set = registry
            .build_tools(OFFICE_AGENT_ID, &ctx, false)
            .expect("office tools");
        let names: Vec<&str> = set
            .get_tool_definitions()
            .iter()
            .map(|d| d.name.as_str())
            .collect();
        assert!(names.contains(&"knowledge_search"), "{names:?}");
        assert!(names.contains(&"artifact_recall"), "{names:?}");
        assert!(
            !names.contains(&"deep_write"),
            "remote off must not add deep_write: {names:?}"
        );
    }

    #[cfg(feature = "litert")]
    #[test]
    fn presentation_toolset_is_focused_on_decks_and_sources() {
        let ctx = AgentContext {
            user_id: "u",
            session_id: 1,
            sql_profiles: None,
            code_workspace_root: None,
        };
        let set = builtin()
            .build_tools(PRESENTATION_AGENT_ID, &ctx, false)
            .expect("presentation tools");
        let names: Vec<&str> = set
            .get_tool_definitions()
            .iter()
            .map(|d| d.name.as_str())
            .collect();
        assert!(names.contains(&"office_create_deck"), "{names:?}");
        assert!(names.contains(&"office_export_deck"), "{names:?}");
        assert!(names.contains(&"office_read_document"), "{names:?}");
        assert!(names.contains(&"knowledge_search"), "{names:?}");
        assert!(!names.contains(&"office_edit_document"), "{names:?}");
        assert!(!names.contains(&"pdf_merge"), "{names:?}");
        assert!(!names.contains(&"draft_document"), "{names:?}");
    }

    #[cfg(feature = "litert")]
    #[test]
    fn office_remote_toolset_adds_deep_write_and_draft() {
        let ctx = AgentContext {
            user_id: "u",
            session_id: 1,
            sql_profiles: None,
            code_workspace_root: None,
        };
        let set = builtin()
            .build_tools(OFFICE_AGENT_ID, &ctx, true)
            .expect("office remote tools");
        let names: Vec<&str> = set
            .get_tool_definitions()
            .iter()
            .map(|d| d.name.as_str())
            .collect();
        assert!(names.contains(&"deep_write"), "{names:?}");
        assert!(names.contains(&"draft_document"), "{names:?}");
        assert!(names.contains(&"artifact_recall"), "{names:?}");
    }

    #[cfg(all(feature = "litert", feature = "binance"))]
    #[test]
    fn binance_toolset_includes_market_and_runtime_tools() {
        let ctx = AgentContext {
            user_id: "u",
            session_id: 1,
            sql_profiles: None,
            code_workspace_root: None,
        };
        let registry = builtin();
        let set = registry
            .build_tools(BINANCE_AGENT_ID, &ctx, false)
            .expect("binance tools");
        let names: Vec<&str> = set
            .get_tool_definitions()
            .iter()
            .map(|d| d.name.as_str())
            .collect();
        assert!(names.contains(&"crypto_price"), "{names:?}");
        assert!(names.contains(&"artifact_recall"), "{names:?}");
        assert!(
            !names.contains(&"deep_write"),
            "remote off must not add deep_write: {names:?}"
        );
        assert!(
            !names.contains(&"draft_document"),
            "binance never carries draft_document: {names:?}"
        );
    }

    #[cfg(all(feature = "litert", feature = "binance"))]
    #[test]
    fn binance_remote_adds_deep_write_no_draft() {
        let ctx = AgentContext {
            user_id: "u",
            session_id: 1,
            sql_profiles: None,
            code_workspace_root: None,
        };
        let set = builtin()
            .build_tools(BINANCE_AGENT_ID, &ctx, true)
            .expect("binance remote tools");
        let names: Vec<&str> = set
            .get_tool_definitions()
            .iter()
            .map(|d| d.name.as_str())
            .collect();
        assert!(names.contains(&"deep_write"), "{names:?}");
        assert!(
            !names.contains(&"draft_document"),
            "binance never carries draft_document: {names:?}"
        );
    }

    #[cfg(feature = "litert")]
    #[test]
    fn analytics_toolset_respects_sql_profiles_and_remote() {
        use kawai_agent_contract::SqlProfile;
        let ctx_no_profiles = AgentContext {
            user_id: "u",
            session_id: 1,
            sql_profiles: None,
            code_workspace_root: None,
        };
        let ctx_with_profiles = AgentContext {
            user_id: "u",
            session_id: 1,
            sql_profiles: Some(&[SqlProfile {
                name: "prod".into(),
                source: "postgresql://...".into(),
            }]),
            code_workspace_root: None,
        };
        let registry = builtin();

        let no_profiles = registry
            .build_tools(ANALYTICS_AGENT_ID, &ctx_no_profiles, false)
            .expect("analytics tools");
        let names: Vec<&str> = no_profiles
            .get_tool_definitions()
            .iter()
            .map(|d| d.name.as_str())
            .collect();
        assert!(!names.contains(&"data_tables"), "{names:?}");
        assert!(names.contains(&"data_schema"), "{names:?}");
        assert!(names.contains(&"artifact_recall"), "{names:?}");

        let with_profiles = registry
            .build_tools(ANALYTICS_AGENT_ID, &ctx_with_profiles, false)
            .expect("analytics tools with profiles");
        let names_prof: Vec<&str> = with_profiles
            .get_tool_definitions()
            .iter()
            .map(|d| d.name.as_str())
            .collect();
        assert!(names_prof.contains(&"data_tables"), "{names_prof:?}");
        assert!(
            !names_prof.contains(&"deep_write"),
            "remote off must not add deep_write: {names_prof:?}"
        );

        let remote = registry
            .build_tools(ANALYTICS_AGENT_ID, &ctx_with_profiles, true)
            .expect("analytics remote tools");
        let remote_names: Vec<&str> = remote
            .get_tool_definitions()
            .iter()
            .map(|d| d.name.as_str())
            .collect();
        assert!(remote_names.contains(&"deep_write"), "{remote_names:?}");
        assert!(
            !remote_names.contains(&"draft_document"),
            "analytics never carries draft_document: {remote_names:?}"
        );
    }

    // Binance-only: without the feature the agent has no toolset at all
    // (build_tools returns None), so the assertions below are meaningless.
    #[cfg(all(feature = "litert", feature = "binance"))]
    #[test]
    fn binance_webread_tools_present_when_engine_available() {
        let ctx = AgentContext {
            user_id: "u",
            session_id: 1,
            sql_profiles: None,
            code_workspace_root: None,
        };
        let set = builtin()
            .build_tools(BINANCE_AGENT_ID, &ctx, false)
            .expect("binance tools");
        #[cfg(feature = "binance")]
        if webread::any_engine() {
            let names: Vec<&str> = set
                .get_tool_definitions()
                .iter()
                .map(|d| d.name.as_str())
                .collect();
            assert!(
                names.contains(&"web_read"),
                "engine available, expected web_read: {names:?}"
            );
        }
    }

    /// The literal `CODER_AGENT_ID` must never drift from the tools crate's
    /// id (the literal exists so default builds register the agent without
    /// the optional crate).
    #[cfg(all(feature = "litert", feature = "code"))]
    #[test]
    fn coder_id_matches_tools_crate() {
        assert_eq!(CODER_AGENT_ID, code_tools::agent::ID);
    }

    /// With a workspace bound, the coder carries the eight code tools + the
    /// runtime cross-cutting set; edits and writes are autonomous (the
    /// changed-file rail is the review surface, not a confirmation prompt).
    /// With no workspace, the code tools are absent (the persona redirects to
    /// the Coding tab) but the agent still serves.
    #[cfg(all(feature = "litert", feature = "code"))]
    #[test]
    fn coder_toolset_binds_workspace_and_gates_writes() {
        let workspace_root = std::env::temp_dir().to_string_lossy().into_owned();
        let bound = AgentContext {
            user_id: "u",
            session_id: 1,
            sql_profiles: None,
            code_workspace_root: Some(workspace_root.as_str()),
        };
        let set = builtin()
            .build_tools(CODER_AGENT_ID, &bound, false)
            .expect("coder tools");
        let names: Vec<&str> = set
            .get_tool_definitions()
            .iter()
            .map(|d| d.name.as_str())
            .collect();
        for tool in [
            "code_read",
            "code_outline",
            "code_grep",
            "code_ast_grep",
            "code_ast_edit",
            "code_glob",
            "code_edit",
            "code_write",
        ] {
            assert!(names.contains(&tool), "missing {tool}: {names:?}");
        }
        assert!(
            builtin()
                .resolve(CODER_AGENT_ID)
                .expect("coder definition")
                .confirmation_for_tool("code_edit", &serde_json::json!({ "path": "src/a.rs" }))
                .is_none(),
            "edits are autonomous"
        );
        assert!(
            builtin()
                .resolve(CODER_AGENT_ID)
                .expect("coder definition")
                .confirmation_for_tool("code_read", &serde_json::json!({}))
                .is_none(),
            "reads are auto-approved"
        );

        let unbound = AgentContext {
            user_id: "u",
            session_id: 1,
            sql_profiles: None,
            code_workspace_root: None,
        };
        let set = builtin()
            .build_tools(CODER_AGENT_ID, &unbound, false)
            .expect("coder serves without a workspace");
        let names: Vec<&str> = set
            .get_tool_definitions()
            .iter()
            .map(|d| d.name.as_str())
            .collect();
        assert!(
            !names.contains(&"code_read"),
            "no workspace ⇒ no code tools: {names:?}"
        );
    }
}
