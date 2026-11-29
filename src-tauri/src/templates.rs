//! The template registry — the composition root's instance of the template
//! contract in [`kawai_router::template`].
//!
//! It lives here, not in `kawai-router`, because every template's `build` fn
//! calls into a domain crate (`kawai-desk`, `kawai-youtube`, the Binance
//! toolsets) and all of those depend on `kawai-router` — the reverse edge does
//! not exist. Same split as `agent_registry.rs`: the runtime crate supplies the
//! contract, the application supplies the catalog.
//!
//! Registering a template here changes **nothing** at runtime until the router
//! is wired into `plan_task` (Fase 5). The fixed-pipeline commands keep calling
//! their `build_*_plan` functions directly; [`TEMPLATES`] is a second, parallel
//! view of the same pipeline shapes, and the completeness test below is what
//! keeps the two from drifting.


use kawai_router::template::{
    PlanRegistryKind, PlanTemplate, ResolvedSlots, Slot, TemplateRegistry,
};
use kawai_router::TaskPlan;

/// The Stock Research desk: analysts → bull/bear debate → research manager →
/// trader → three-persona risk debate → risk manager → portfolio manager.
///
/// Keyword set is deliberately narrow. "Analisis" alone appears in most
/// research-ish goals, so the match is anchored on terms that only a *market*
/// request carries, and [`PlanTemplate::requires_literal`] additionally demands
/// a ticker — keywords alone never claim this pipeline.
static DESK_SLOT_TICKER: Slot = Slot {
    name: "ticker",
    required: true,
    hint: "the ticker/symbol being analysed, e.g. NVDA, BTC, EURUSD",
};
static DESK_SLOT_ANALYSTS: Slot = Slot {
    name: "analysts",
    required: false,
    hint: "optional subset of market,social,news,fundamentals",
};
static DESK_SLOT_DOMAIN: Slot = Slot {
    name: "domain",
    required: false,
    hint: "\"stock\" | \"crypto\" — the claim paths derive it from the goal's \
           equity intent (kawai_router::domain_from_facts); the build refuses \
           a missing value rather than default one",
};

/// Wrap the desk's own builder so both entry points (the fixed-pipeline
/// command and the router) produce the identical plan. Inputs are validated
/// by `normalize_desk_args` BEFORE the plan exists — a bad slot value is a
/// plain router error the planner can recover from, never a silently wrong
/// run and never a panic on the planning path.
fn build_desk(slots: &ResolvedSlots) -> Result<TaskPlan, String> {
    let Some(ticker) = slots.get("ticker") else {
        return Err("desk template requires a ticker".into());
    };
    // "BTC" is the coin on Binance and Grayscale's ETF on yfinance — a
    // defaulted domain silently researches the wrong asset. The claim paths
    // derive the slot (kawai_router::domain_from_facts); a missing value is
    // a recoverable router error, never a stock-shaped run of a coin.
    let Some(domain) = slots.get("domain") else {
        return Err(
            "desk template requires a domain slot (\"stock\"|\"crypto\") — \
             derive it from the goal's equity intent"
                .into(),
        );
    };
    let analysts: Vec<&str> = slots.list("analysts");
    let args = kawai_desk::normalize_desk_args(
        ticker,
        slots.get_or("tradeDate", ""),
        &analysts,
        domain,
        slots.get_or("language", ""),
    )?;
    let analysts_ref: Vec<&str> = args.analysts.iter().map(String::as_str).collect();
    Ok(kawai_desk::build_desk_plan(
        &args.ticker,
        &args.trade_date,
        &analysts_ref,
        &args.domain,
        &args.language,
    )?)
}

static DESK: PlanTemplate = PlanTemplate {
    id: "desk",
    purpose: "multi-analyst stock/crypto research with bull-bear and risk debate",
    keywords: &[
        "saham",
        "stock research",
        "trading plan",
        "rekomendasi",
        "analisis teknikal",
        "analisis fundamental",
        "bullish",
        "bearish",
        "risk review",
        "candle",
        "swing",
        "screener",
    ],
    requires_literal: true,
    // The desk trades Binance USDM futures — its subject must be a MEMBER of
    // the exchange's own listing (binance::usdm_symbols). "analisis saham
    // Bank BRI" hits the keyword and carries an uppercase literal, and BRI is
    // an IDX bank: without this membership check the router shipped it into a
    // 13-step futures pipeline that could not fetch a single candle.
    market_bound: true,
    slots: &[DESK_SLOT_TICKER, DESK_SLOT_ANALYSTS, DESK_SLOT_DOMAIN],
    // The desk's stage tools (`desk_data`/`desk_role`) exist ONLY in
    // `build_desk_registry`, never in the planner catalog.
    registry_kind: PlanRegistryKind::Template,
    build: build_desk,
};

/// The Accounting monthly close: collect the period's transactions, build the
/// four statements, gate on the integrity check, then export GSTR-1.
///
/// Unlike the desk, every step dispatches a tool that rides the MERGED
/// supervisor catalog (`ledger_*` / `gstr1_export`) —
/// `registry_kind_for_plan` already maps any non-desk template id to the
/// `Auto` registry for exactly this reason. The template is only registered
/// under the `accounting` cargo feature: with the feature off the router can
/// never claim it (fail closed; the planner is the always-valid fallback).
#[cfg(feature = "accounting")]
static ACCOUNTING_SLOT_PERIOD: Slot = Slot {
    name: "period",
    required: true,
    hint: "the book period to close, e.g. 'Oktober 2026', '2026-10', 'Oct 2026'",
};

/// Build the monthly-close plan for one resolved period — thin wrapper over
/// the domain builder the fixed `run_monthly_close` command also calls, so
/// chip and free-text produce the IDENTICAL plan (the `kawaii_desk` pattern).
#[cfg(feature = "accounting")]
fn build_accounting_close(slots: &ResolvedSlots) -> Result<TaskPlan, String> {
    accounting_tools::plan::build_monthly_close_plan(
        slots.get("period").unwrap_or_default(),
        chrono::Local::now().date_naive(),
        // The reported locale rides the plan: it is the writer's brief, so a
        // routed close is delivered in the user's language.
        slots.get("language"),
    )
}

#[cfg(feature = "accounting")]
static ACCOUNTING_MONTHLY_CLOSE: PlanTemplate = PlanTemplate {
    id: "accounting_monthly_close",
    purpose: "monthly book close: collect the period's transactions, build the four statements, gate on the integrity check, then export GSTR-1",
    // Fixed bookkeeping idioms only — generic report words ("laporan bulanan")
    // would hijack analytics requests. The required `period` slot is the real
    // claim gate; requires_literal stays off because every alphanumeric goal
    // token trivially satisfies it.
    keywords: &["tutup buku", "penutupan buku", "monthly close", "close the books", "book closing"],
    requires_literal: false,
    market_bound: false,
    slots: &[ACCOUNTING_SLOT_PERIOD],
    // Every step dispatches a merged-catalog tool (`ledger_*`/`gstr1_export`).
    registry_kind: PlanRegistryKind::Auto,
    build: build_accounting_close,
};

/// Trading Performance — the accounting wedge's flagship: sync fills, then
/// read the books back as a per-period performance review (win rate, PnL per
/// pair, fees, integrity gate). Period-driven like the monthly close; unlike
/// the audit it is not state-driven, so it is a router template with a
/// review gate rather than a fixed pipeline. Needs BOTH features — the stats
/// step dispatches a binance tool, the reads dispatch accounting tools — and
/// rides the merged `Auto` registry, which carries both.
#[cfg(all(feature = "accounting", feature = "binance"))]
static TRADING_PERFORMANCE: PlanTemplate = PlanTemplate {
    id: "trading_performance",
    purpose: "trading performance review: sync fills, read win rate and per-pair PnL and fees from the books, gate on ledger integrity",
    keywords: &["performa trading", "trading performance", "review pnl", "pnl review", "trading review"],
    requires_literal: false,
    market_bound: false,
    // `venue` is optional: absent reviews every exchange's fills, which is the
    // right default for a trader who runs more than one account.
    slots: &[ACCOUNTING_SLOT_PERIOD, ACCOUNTING_SLOT_VENUE],
    // The stats step dispatches a binance tool, the reads dispatch
    // accounting tools — both ride the merged catalog.
    registry_kind: PlanRegistryKind::Auto,
    build: build_trading_performance,
};

/// Optional exchange scope for the performance review — read from the goal
/// when the user names one ("review MEXC performance"), otherwise every venue.
#[cfg(all(feature = "accounting", feature = "binance"))]
static ACCOUNTING_SLOT_VENUE: Slot = Slot {
    name: "venue",
    required: false,
    hint: "the exchange to review — 'binance' or 'mexc'; omit for every exchange",
};

/// Exchanges this build can FETCH fills for: Binance's stats tool (compiled in
/// whenever this template exists), plus MEXC's standalone sync when that
/// toolset is. An "every exchange" review must sync every entry — reading a
/// venue whose fills were never fetched silently reports a partial book.
#[cfg(all(feature = "accounting", feature = "binance", feature = "mexc"))]
pub const TRADING_SYNC_VENUES: &[&str] = &["binance", "mexc"];

#[cfg(all(feature = "accounting", feature = "binance", not(feature = "mexc")))]
pub const TRADING_SYNC_VENUES: &[&str] = &["binance"];

/// Build the performance plan for one resolved period (and optional venue) —
/// thin wrapper over the domain builder the fixed `run_trading_performance`
/// command also calls.
#[cfg(all(feature = "accounting", feature = "binance"))]
fn build_trading_performance(slots: &ResolvedSlots) -> Result<TaskPlan, String> {
    accounting_tools::plan::build_trading_performance_plan(
        slots.get("period").unwrap_or_default(),
        chrono::Local::now().date_naive(),
        slots.get("venue").map(str::trim).filter(|v| !v.is_empty()),
        TRADING_SYNC_VENUES,
        slots.get("language"),
    )
}

/// Every template the router may claim. Add new pipelines here.
pub static TEMPLATES: &[&PlanTemplate] = &[
    &DESK,
    #[cfg(feature = "accounting")]
    &ACCOUNTING_MONTHLY_CLOSE,
    #[cfg(all(feature = "accounting", feature = "binance"))]
    &TRADING_PERFORMANCE,
    #[cfg(feature = "security")]
    &SECURITY_AUDIT,
    #[cfg(feature = "neurosploit")]
    &NEUROSPLOIT_AUDIT,
    #[cfg(feature = "scout")]
    &SCOUT_LEADS,
];

/// Security Audit — the fixed pipeline over one target: passive recon, then
/// one confirmation-gated active scan per category (sequential). The URL is
/// the claim gate: keywords alone ("pentest", "audit keamanan") never claim
/// the pipeline without a literal target to aim at, and `requires_literal`
/// plus the required `url` slot enforce exactly that.
#[cfg(feature = "security")]
static SECURITY_SLOT_URL: Slot = Slot {
    name: "url",
    required: true,
    hint: "the target to audit, e.g. https://example.com",
};

#[cfg(feature = "security")]
fn build_security_audit(slots: &ResolvedSlots) -> Result<TaskPlan, String> {
    security_tools::plan::build_security_audit_plan(
        slots.get("url").unwrap_or_default(),
        // Routed runs (free text) carry no category selection — the bounded
        // default triad; the audit form lets the user pick more.
        security_tools::plan::DEFAULT_CATEGORIES
            .iter()
            .map(|s| (*s).to_string())
            .collect::<Vec<String>>()
            .as_slice(),
        None,
        slots.get("language"),
    )
}

#[cfg(feature = "security")]
static SECURITY_AUDIT: PlanTemplate = PlanTemplate {
    id: "security_audit",
    purpose: "security audit of one target: passive recon, then per-category active scans (confirmation-gated)",
    // Security-specific idioms only. "audit" alone is accounting's word —
    // the risk audit and monthly close must never lose it to this template.
    keywords: &[
        "security audit",
        "pentest",
        "penetration test",
        "audit keamanan",
        "uji keamanan",
        "vulnerability scan",
        "scan keamanan",
        "cek keamanan website",
    ],
    requires_literal: true,
    market_bound: false,
    slots: &[SECURITY_SLOT_URL],
    // `security_recon`/`security_scan` ride the merged catalog.
    registry_kind: PlanRegistryKind::Auto,
    build: build_security_audit,
};

/// Scout Lead Generation — the fixed pipeline over one platform + username
/// list: scrape → contact enrichment → SMTP-verified deliverability. The
/// username list is the claim gate: keywords alone ("carikan leads") never
/// claim the pipeline without literal handles to aim at, and
/// `requires_literal` plus the required `usernames` slot enforce exactly
/// that. The single step is confirmation-gated (`scout_leads`).
#[cfg(feature = "scout")]
static SCOUT_SLOT_PLATFORM: Slot = Slot {
    name: "platform",
    required: true,
    hint: "the platform id: instagram, tiktok, linkedin, github, youtube, twitch, linktree, or pinterest",
};

#[cfg(feature = "scout")]
static SCOUT_SLOT_USERNAMES: Slot = Slot {
    name: "usernames",
    required: true,
    hint: "the usernames/handles to scout on that platform, comma-separated, e.g. janedoe, johndoe",
};

#[cfg(feature = "scout")]
fn build_scout_leads(slots: &ResolvedSlots) -> Result<TaskPlan, String> {
    let raw = slots.get("usernames").unwrap_or_default();
    let usernames = raw
        .split([',', ';', ' '])
        .map(|s| s.trim_start_matches('@').trim())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect::<Vec<String>>();
    scout_tools::plan::build_scout_plan(
        slots.get("platform").unwrap_or_default(),
        &usernames,
        // Routed runs always enrich — contact discovery IS the point.
        true,
        slots.get("language"),
    )
}

#[cfg(feature = "scout")]
static SCOUT_LEADS: PlanTemplate = PlanTemplate {
    id: "scout_leads",
    purpose: "lead generation on one platform: scrape profiles for a username list, enrich contact emails, verify deliverability (confirmation-gated)",
    // Scout-specific idioms only — "leads" alone is too generic to claim a
    // scraping pipeline.
    keywords: &[
        "scout leads",
        "lead generation",
        "generate leads",
        "carikan leads",
        "cari leads",
        "carikan prospek",
        "cari prospek",
        "scout prospek",
    ],
    requires_literal: true,
    market_bound: false,
    slots: &[SCOUT_SLOT_PLATFORM, SCOUT_SLOT_USERNAMES],
    // `scout_leads`/`scout_verify_email` ride the merged catalog.
    registry_kind: PlanRegistryKind::Auto,
    build: build_scout_leads,
};

/// NeuroSploit Deep Audit — the HEAVY lane beside the fast `security_audit`
/// template: ONE autonomous multi-model engagement per target instead of the
/// deterministic triad. Claimed by deep-audit idioms only ("pentest" stays
/// with the fast lane — a routed "pentest" without the word "deep" must not
/// silently price a 45-minute engagement). Routed runs carry no user-scoped
/// state, so the build binds the SHARED agent-library root and a fresh run
/// workdir; the streaming ops re-resolve both per user.
#[cfg(feature = "neurosploit")]
static NEUROSPLOIT_SLOT_URL: Slot = Slot {
    name: "url",
    required: true,
    hint: "the origin to deep-audit, e.g. https://example.com",
};

#[cfg(feature = "neurosploit")]
fn build_neurosploit_audit(slots: &ResolvedSlots) -> Result<TaskPlan, String> {
    let base = kawai_paths::data_root();
    // Routed runs have no ensure step, and the builder refuses a missing
    // library root. Materialize the (empty) directory so the plan BUILDS:
    // an empty library makes the harness fail fast with guidance at dispatch
    // time instead of failing the route — and the first streaming op run
    // fetches the real library via `ensure_agents_md`.
    let _ = std::fs::create_dir_all(base.join("agents_md"));
    let url = slots.get("url").unwrap_or_default();
    let workdir =
        neurosploit_tools::paths::run_workdir(&base.join("neurosploit").join("runs"), &url, false)?;
    neurosploit_tools::plan::build_neurosploit_audit_plan(
        slots.get("url").unwrap_or_default(),
        // Routed runs stay on the eco budget: budget escalation happens in
        // the workbench form, never from free text.
        None,
        workdir,
        base,
        slots.get("language"),
    )
}

#[cfg(feature = "neurosploit")]
static NEUROSPLOIT_AUDIT: PlanTemplate = PlanTemplate {
    id: "neurosploit_audit",
    purpose: "deep autonomous security audit of one target: multi-agent engagement with validated exploitation (confirmation-gated, up to ~120k gateway tokens)",
    // "deep audit" idioms only — every plain "audit"/"pentest" phrase stays
    // with the fast security_audit template (or accounting).
    keywords: &[
        "deep audit",
        "deep security audit",
        "deep pentest",
        "neurosploit",
        "audit mendalam",
        "pengujian keamanan mendalam",
    ],
    requires_literal: true,
    market_bound: false,
    slots: &[NEUROSPLOIT_SLOT_URL],
    // `neurosploit_audit` rides the merged catalog.
    registry_kind: PlanRegistryKind::Auto,
    build: build_neurosploit_audit,
};

pub fn registry() -> TemplateRegistry<'static> {
    TemplateRegistry::new(TEMPLATES)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_template_id_is_unique() {
        let mut ids: Vec<&str> = TEMPLATES.iter().map(|t| t.id).collect();
        ids.sort_unstable();
        let before = ids.len();
        ids.dedup();
        assert_eq!(before, ids.len(), "duplicate template id in the registry");
    }

    #[test]
    fn every_template_declares_a_purpose_and_keywords() {
        for t in registry().iter() {
            assert!(!t.purpose.trim().is_empty(), "{} has no purpose", t.id);
            assert!(
                !t.keywords.is_empty(),
                "{} has no keywords — it can never be claimed",
                t.id
            );
            assert!(
                !t.slots.iter().any(|s| s.name.trim().is_empty()),
                "{} has an unnamed slot",
                t.id
            );
        }
    }

    /// The desk refuses to run on a defaulted domain: "BTC" is the coin on
    /// Binance and Grayscale's ETF on yfinance, so a missing domain slot is
    /// a recoverable router error — never a stock-shaped run of a coin.
    #[test]
    fn desk_build_refuses_a_missing_domain_slot() {
        let slots = ResolvedSlots::new().with("ticker", "BTC");
        let err = build_desk(&slots).unwrap_err();
        assert!(err.contains("domain"), "{err}");
    }

    /// The layer-2 claim shape for "What do you think of bitcoin today?"
    /// (route_log 2026-10-31: ticker from the resolver, domain defaulted to
    /// stock — the run priced BTC off the Grayscale ETF). The derived domain
    /// must reach the built plan's steps.
    #[test]
    fn bitcoin_claim_builds_a_crypto_desk_plan() {
        let facts = kawai_router::extract_facts("What do you think of bitcoin today?");
        let slots = ResolvedSlots::new()
            .with("ticker", "BTC")
            .with("domain", kawai_router::domain_from_facts(&facts))
            .with("language", "id-ID");
        let template = registry().get("desk").expect("desk template registered");
        let plan = (template.build)(&slots).expect("bitcoin goal builds a desk plan");
        let data = plan
            .steps
            .iter()
            .find(|s| s.id == "d_data")
            .expect("desk plan fetches data");
        assert_eq!(data.arguments["domain"], "crypto");
    }

    #[test]
    fn registry_lookup_resolves_every_declared_template() {
        for t in registry().iter() {
            assert!(registry().get(t.id).is_some(), "{} unreachable", t.id);
        }
    }

    /// The completeness property: a template's `build` output must be a plan
    /// the scheduler can actually run. A template whose steps name a tool the
    /// registry does not carry fails at execute time with `UnknownTool`, long
    /// after the user waited for routing — so it is checked here instead.
    #[test]
    fn every_template_builds_a_structurally_valid_plan() {
        use kawai_router::plan::check_plan_conventions;
        use kawai_router::plan::validate_structure;
        for t in registry().iter() {
            let slots = sample_slots(t);
            let plan = (t.build)(&slots).expect("build must succeed on a valid sample");
            validate_structure(&plan)
                .unwrap_or_else(|e| panic!("template {} built an invalid plan: {e}", t.id));
            // The fixed-pipeline conventions: tool-dispatched steps, one
            // string run nonce, no stray language rule (routed builds carry
            // no locale — the reported locale rides at run time).
            check_plan_conventions(&plan, None)
                .unwrap_or_else(|e| panic!("template {} violates plan conventions: {e}", t.id));
        }
    }

    /// The desk's steps dispatch exactly TWO tools: `desk_data` (the data
    /// phase — exactly one, and first) and `desk_role` (every role) — both
    /// exist ONLY in `build_desk_registry`, never in the planner catalog.
    /// This test is the guard that the desk plan and the desk registry stay
    /// aligned.
    #[test]
    fn desk_plan_dispatches_only_desk_tools() {
        let plan = build_desk(&sample_slots(&DESK)).unwrap();
        assert!(!plan.steps.is_empty());
        for step in &plan.steps {
            assert!(
                step.dispatch_key() == "desk_role" || step.dispatch_key() == "desk_data",
                "step {} dispatches {}",
                step.id,
                step.dispatch_key()
            );
        }
        assert_eq!(
            plan.steps.first().expect("data step").dispatch_key(),
            "desk_data",
            "the data phase runs first"
        );
        assert_eq!(
            plan.steps
                .iter()
                .filter(|s| s.dispatch_key() == "desk_data")
                .count(),
            1,
            "exactly one data step"
        );
    }

    #[test]
    fn desk_template_refuses_to_build_without_a_ticker() {
        // The required-slot contract: no ticker means this template does not
        // apply, and `route_goal` has already routed the goal to `Plan`.
        // `build` must not be reached with it, and must not panic if it is.
        assert!(build_desk(&ResolvedSlots::new()).is_err());
    }

    #[test]
    fn desk_template_accepts_a_ticker_and_a_derived_domain() {
        // The domain is no longer defaulted: the claim paths derive it from
        // the goal's equity intent (kawai_router::domain_from_facts) and the
        // build refuses a missing value.
        let facts = kawai_router::extract_facts("analisis saham NVDA");
        let plan = build_desk(
            &ResolvedSlots::new()
                .with("ticker", "nvda")
                .with("domain", kawai_router::domain_from_facts(&facts)),
        )
        .unwrap();
        assert!(plan.goal.contains("NVDA"), "goal: {}", plan.goal);
        assert_eq!(plan.final_writer, None, "deliverable writer synthesizes");
    }

    /// A slot sample that satisfies every required slot of `template`, so the
    /// completeness test builds real plans rather than skipping.
    fn sample_slots(template: &PlanTemplate) -> ResolvedSlots {
        let mut slots = ResolvedSlots::new();
        for slot in template.slots {
            match slot.name {
                // Optional-by-declaration but required by the desk's build:
                // the claim paths always derive it, so a sample must too.
                "domain" => slots.set("domain", "stock"),
                _ if !slot.required => continue,
                "ticker" => slots.set("ticker", "NVDA"),
                "url" => slots.set("url", "https://youtu.be/dQw4w9WgXcQ"),
                "period" => slots.set("period", "2026-10"),
                other => panic!("template {} has no sample for required slot {other}", template.id),
            }
        }
        slots
    }
}