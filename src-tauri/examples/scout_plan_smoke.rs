//! Scout plan probe — the merged-registry structural check for the
//! `scout_leads` pipeline (run: `cargo run --example scout_plan_smoke
//! --features litert,scout`). NO network, NO model calls: the step is
//! confirmation-gated, so this probe validates everything up to dispatch and
//! stops —
//!
//! 1. the real plan builder (same fn the fixed op and the router template
//!    call),
//! 2. the REAL merged supervisor registry (`build_registry_for_plan`),
//! 3. the executor's confirmation policy pass, BEFORE validation — the gate
//!    the runtime scheduler enforces,
//! 4. `registry.validate_plan` — an undispatchable plan fails here.
//!
//! Structural assertions: the scout step must be marked
//! `requires_confirmation` after the policy pass (fail-closed gate — the
//! opposite contract of `security_scan`'s auto-approve), must carry a
//! budget-exceeding `timeout_ms`, and its args must deserialize into the
//! tool's own arg struct.

use tempfile::tempdir;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    kawai_lib::auth::load_dotenv();
    // Headless scratch data root (same model as security_plan_smoke).
    let dir = tempdir()?;
    kawai_lib::logic::db::set_data_root(dir.path().to_path_buf());

    let plan = scout_tools::plan::build_scout_plan(
        "github",
        &["torvalds".to_string()],
        true,
        Some("Bahasa Indonesia"),
    )?;
    assert_eq!(plan.steps.len(), 1);
    assert_eq!(plan.steps[0].tool.as_deref(), Some("scout_leads"));
    kawai_router::check_plan_conventions(&plan, Some("Bahasa Indonesia"))
        .expect("scout plan conforms to the router plan conventions");

    // The REAL merged supervisor registry — same entry point every fixed op
    // and routed run uses.
    let user = format!("probe-{}", std::process::id());
    let session = 1i64;
    let mut registry = kawai_lib::supervisor::build_registry_for_plan(&user, session, &plan).await?;

    // Policy pass BEFORE validation (security_plan_smoke order): the
    // registry is authoritative over the confirmation flag.
    let mut policy_plan = plan.clone();
    registry.enforce_confirmation_policy(&mut policy_plan);
    registry.validate_plan(&policy_plan).expect("plan must be dispatchable from the merged registry");

    let step = policy_plan
        .steps
        .first()
        .expect("scout plan has exactly one step");
    assert_eq!(
        step.requires_confirmation,
        Some(true),
        "scout_leads must be confirmation-gated after the policy pass (fail-closed)"
    );
    let timeout = step.timeout_ms.expect("step must carry a budget-exceeding timeout");
    assert!(
        timeout > 60_000,
        "timeout {timeout}ms would be killed by the scheduler's 60s default"
    );

    // camelCase contract: plan args must deserialize into the tool's struct.
    let args: scout_tools::tools::ScoutLeadsArgs =
        serde_json::from_value(step.arguments.clone()).expect("plan args must fit the tool's args");
    assert_eq!(args.platform, "github");
    assert_eq!(args.enrich, Some(true));

    println!("scout plan probe OK: 1 step, dispatchable from the merged registry, confirmation-gated, timeout {timeout}ms");
    Ok(())
}
