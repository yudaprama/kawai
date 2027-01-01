/// Android process-lifetime guard for in-flight runs (no-op elsewhere).
#[cfg(feature = "desktop")]
pub mod android_foreground;

// Android app self-update: system package installer + Play store intents
// (transport edge for logic::update — the download side is pure).
#[cfg(feature = "desktop")]
pub mod update_installer;

pub mod agent_registry;
pub mod auth;
#[cfg(feature = "desktop")]
mod commands;
pub mod logging;
// Consumed by the Monad hot-wallet logic, which compiles under the `monad`
// feature; standalone it would be dead weight.
#[cfg_attr(not(feature = "monad"), allow(dead_code))]
#[cfg(feature = "desktop")]
mod keychain;
pub mod logic;
/// Inline source citations: the writer's token resolution (supervisor) and the
/// translate path's link protection (logic) both live here.
pub mod citations;
#[cfg(feature = "litert")]
pub mod supervisor;
pub mod templates;

#[cfg(all(feature = "litert", feature = "desktop"))]
fn supervisor_pending_state() -> crate::supervisor::PendingConfirmations {
    crate::supervisor::PendingConfirmations::default()
}

#[cfg(all(not(feature = "litert"), feature = "desktop"))]
fn supervisor_pending_state() -> () {
    ()
}

#[cfg(feature = "desktop")]
pub mod webview_engine;

#[cfg(feature = "web")]
pub mod web;

#[cfg(feature = "desktop")]
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    auth::load_dotenv();
    logging::init();
    kawai_telemetry::init();
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init());
    // IAP top-up channel (Play-distributed Android build only): Google
    // Play Billing via tauri-plugin-iap. The webview calls the plugin's
    // JS API directly (purchase/consume); verification + crediting stay
    // server-side (`logic::topup::topup_iap_redeem` → worker). A #[cfg]
    // attribute cannot sit mid-chain, so the plugin joins on its own
    // statement; builds without the `iap` feature never parse the plugin's
    // capability either (capabilities/iap.json is only listed by the play
    // build's config merge), so the permission never dangles.
    #[cfg(feature = "iap")]
    let builder = builder.plugin(tauri_plugin_iap::init());
    let builder = builder
        .manage(commands::new_registry())
        .manage(auth::new_session())
        .manage(supervisor_pending_state())
        .setup(|app| {
            // FIRST: install the *ring* rustls crypto provider as the process
            // default, before any TLS can run (session restore, Loki, remote
            // LLM). check-if-email-exists re-runs its own
            // install_default().unwrap() on every first `check_email` — a
            // no-op once this ran, but a panic if anything installed a
            // default earlier. Contract details: logic::email_check.
            logic::email_check::init_crypto_provider();
            // Android: rustls-platform-verifier (reqwest's `rustls` TLS
            // verifier) needs the app's JNI context before ANY TLS call, or
            // it panics ("Expect rustls-platform-verifier to be
            // initialized") — Loki push, remote LLM, JWKS fetch all die.
            // The Kotlin CertificateVerifier component comes from the
            // org.rustls:rustls-platform-verifier Maven artifact declared in
            // gen/android/app/build.gradle.kts (org.rustls.platformverifier).
            #[cfg(target_os = "android")]
            {
                let ctx = ndk_context::android_context();
                let vm = unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) };
                vm.attach_current_thread(|env| {
                    let activity =
                        unsafe { jni::objects::JObject::from_raw(env, ctx.context().cast()) };
                    rustls_platform_verifier::android::init_with_env(env, activity)
                })
                .expect("init rustls-platform-verifier on Android");
            }
            // Stamp the release version (tauri.conf.json) onto remote telemetry
            // labels before any WARN/ERROR can ship.
            kawai_telemetry::set_app_version(
                app.config().version.clone().unwrap_or_else(|| "unknown".into()),
            );
            // Inject office engine directories from the Tauri app paths
            // (env overrides still win — see logic::office). Resolution:
            // resource dir first, exe-dir sibling as dev fallback.
            {
                use tauri::Manager;
                if let Ok(data) = app.path().app_data_dir() {
                    // One per-user data root: <app_data>/<user_id>/ holds
                    // kawai.db + docs/ (office store defaults into it).
                    // On-device models (LiteRT embedder, OCR, TTS) live in
                    // the app data dir — the home-derived ~/.kawai/models
                    // is unwritable in mobile sandboxes.
                    kawai_paths::set_models_dir(data.join("models"));
                    // Logs: `<app_data>/logs`. MUST be injected on mobile —
                    // the platform default (`<temp>/kawai`) is not writable in
                    // an app sandbox, so without this the whole logging layer
                    // (stderr tee, tracing, frontend_log) is dead on the
                    // device and every failure is invisible. Pull it with
                    // `adb exec-out run-as pro.kawai.app cat files/logs/app.log`.
                    kawai_paths::set_log_dir(data.join("logs"));
                    // Deck template packs + registry cache: `<app_data>/templates`.
                    // Same root as models/logs/per-user data — the home-derived
                    // `~/.kawai/templates` fallback is for headless binaries only.
                    kawai_paths::set_template_packs_dir(data.join("templates"));
                    logic::db::set_data_root(data);
                // Auto-restore the previous session from the persisted worker
                // token (no password prompt after a restart, until it expires).
                if let Some(email) = logic::local_auth::restore_session() {
                    if let Ok(mut guard) = app.state::<crate::auth::Session>().write() {
                        *guard = Some(email.clone());
                    }
                    // Same attribution as sign-in: the restored session owns
                    // this process's generation metrics.
                    kawai_telemetry::set_current_user(Some(&email));
                    // Seamless location inference: execute the same
                    // get_ip_location tool the LLM uses, upsert one
                    // low-confidence `inferred` memory. Silent on
                    // failure/offline; never blocks startup.
                    tauri::async_runtime::spawn(async move {
                        crate::agent_registry::location_sync_via_tool(&email).await;
                    });
                }
                }
                // Warm the deck-template registry cache in the background
                // (best-effort; offline silently degrades to bundled packs).
                tauri::async_runtime::spawn(async {
                    kawai_office::templates::prefetch_registry().await;
                });
                // Sync the tool catalog NOW, not lazily at the first
                // plan_task: a cold sync contending with engine startup timed
                // out at the 15 s plan-time budget repeatedly, leaving the
                // planner searching a stale replica frozen at an old catalog
                // (83 tools vs 144 — the specialist tools it needed were not
                // in the corpus at all). Shared instance + serialized syncs
                // live in supervisor (the plan-time path uses the same one).
                #[cfg(feature = "litert")]
                crate::supervisor::prefetch_tool_catalog();
                // Warm the device cli-catalog in the background too (no-op
                // without the on-device embedder): scan → reconcile → embed
                // lands before the first plan_task instead of racing it.
                kawai_cli::ensure_catalog_init();
                // In-process futures risk guard: 15-minute timer that audits
                // the active user's positions when the toggle is ON
                // (Settings → Binance API). The setup hook runs OUTSIDE any
                // tokio reactor, so the spawn MUST go through
                // tauri::async_runtime (a bare `tokio::spawn` here panics and
                // aborts the app). Desktop-only: the cron binary
                // (kawai-riskguard) is the headless scheduler for closed
                // periods, sharing the same cycle function.
                #[cfg(feature = "binance")]
                tauri::async_runtime::spawn(logic::risk_guard::run_loop());
            }
            // Tier-0 web read engine: hidden webview owned by the shell.
            // kawai-web never registers one (Cloudflare-only there).
            let engine: std::sync::Arc<dyn webread::scrape::WebViewFetch> = std::sync::Arc::new(
                webview_engine::TauriWebViewFetch::new(app.handle().clone()),
            );
            webread::set_webview_engine(Some(engine.clone()));
            // StockTwits: direct reqwest first (HTTP/2 fingerprint, then
            // HTTP/1.1 — one of the two usually passes Cloudflare), and the
            // webview render as the last resort (real browser fingerprint).
            finance::stocktwits::set_fetcher(std::sync::Arc::new(move |url| {
                let engine = engine.clone();
                Box::pin(async move {
                    // The extractor returns the page's raw body text — for a
                    // JSON endpoint Safari renders exactly the JSON payload.
                    engine
                        .eval_page(&url, "JSON.stringify(document.body.innerText)")
                        .await
                        .map_err(|e| e.0)
                })
            }));
            Ok(())
        });

    // Single generate_handler! — per-entry #[cfg] replaces the five
    // nearly-identical blocks that were here before.
    let builder = builder.invoke_handler(tauri::generate_handler![
        // ── base (always registered) ───────────────────────────────────
        commands::greet,
        commands::list_agents,
        commands::generate_activity,
        commands::auth_sign_up,
        commands::auth_send_code,
        commands::auth_verify_code,
        commands::auth_sign_in,
        commands::auth_reset_request,
        commands::auth_reset_confirm,
        commands::auth_delete_account,
        commands::report_ai_output,
        commands::cancel_stream,
        commands::update_check,
        commands::update_download_and_install,
        commands::update_open_store,
        // ManimGX animation lane — desktop-only at RUNTIME (see logic/manimgx.rs),
        // so the commands stay registered on every target.
        commands::manimgx_status,
        commands::manimgx_setup,
        commands::manimgx_render,
        // The video chain — compiles everywhere like the tts ops; the runtime
        // gate answers per process, like every local lane.
        commands::video_render,
        commands::ai_shorts_project_load,
        commands::ai_shorts_project_save,
        commands::ai_shorts_project_build,
        commands::ai_shorts_project_render,

        commands::manimgx_generate,
        // Local media engines (vector / mesh / level / world / rig) — the panel
        // faces of the Generator's local lanes. Compile-gated with their crate;
        // each lane's own runtime gate (`supported()`) answers for the process.
        #[cfg(feature = "clipen")]
        commands::clipen_render,
        #[cfg(feature = "caulker")]
        commands::caulker_build,
        #[cfg(feature = "hullyeah")]
        commands::hullyeah_optimize,
        #[cfg(feature = "rootcause")]
        commands::rootcause_generate,
        #[cfg(feature = "bonedry")]
        commands::bonedry_animate,
        #[cfg(feature = "media-edit")]
        commands::media_edit,
        #[cfg(feature = "captions")]
        commands::media_caption,
        #[cfg(feature = "captions")]
        commands::media_caption_model_status,
        // The vision lanes — desktop-only at RUNTIME (see logic/media_cutout.rs);
        // the feature is what links ocr-rs. Isolation additionally rides the
        // media-edit FFmpeg seam for the decode.
        #[cfg(feature = "vision-ai")]
        commands::media_cutout,
        #[cfg(feature = "vision-ai")]
        commands::media_enhance,
        #[cfg(all(feature = "vision-ai", feature = "media-edit"))]
        commands::media_isolate,
        // The title lane — words to a transparent PNG, pure Rust; the
        // feature is what links the engine.
        #[cfg(feature = "title")]
        commands::media_title,
        // Chroma-key and audio-denoise lanes — desktop-only at RUNTIME, both
        // reusing concat-effects package definitions.
        #[cfg(feature = "media-fx")]
        commands::media_chroma_key,
        #[cfg(feature = "media-fx")]
        commands::media_denoise,
        // Voiceover recording: cpal microphone input → mono WAV in the
        // Library. Desktop-only at RUNTIME (see logic/voiceover.rs).
        #[cfg(feature = "voiceover")]
        commands::media_voiceover_status,
        #[cfg(feature = "voiceover")]
        commands::media_voiceover,
        // The NLE compose lane — timeline project + GPU compositor preview
        // and MP4 export. Desktop-only at RUNTIME (see logic/media_compose.rs);
        // the feature is what links the wgpu graph.
        #[cfg(feature = "media-compose")]
        commands::media_compose_status,
        #[cfg(feature = "media-compose")]
        commands::media_compose_effects,
        #[cfg(feature = "media-compose")]
        commands::media_compose_create,
        #[cfg(feature = "media-compose")]
        commands::media_compose_inspect,
        #[cfg(feature = "media-compose")]
        commands::media_compose_apply,
        #[cfg(feature = "media-compose")]
        commands::media_compose_add_media,
        #[cfg(feature = "media-compose")]
        commands::media_compose_preview_frame,
        #[cfg(feature = "media-compose")]
        commands::media_compose_render,
        commands::logout,
        commands::whoami,
        commands::check_email_exists,
        commands::create_chat_session,
        commands::list_chat_sessions,
        commands::list_recent_runs,
        commands::rename_chat_session,
        commands::set_chat_session_archived,
        commands::list_chat_messages,
        commands::append_chat_message,
        commands::update_chat_message,
        commands::delete_chat_session,
        commands::archive_stale_sessions,
        commands::generate_session_title,
        commands::skill_create,
        commands::skill_list,
        commands::suggest_followups,
        commands::translate_deliverable,
        commands::deliverable_translations,
        commands::skill_get,
        commands::skill_update,
        commands::skill_delete,
        commands::memory_create,
        commands::memory_location_sync,
        commands::memory_list,
        commands::memory_update,
        commands::memory_delete,
        commands::experience_list,
        commands::experience_delete,
        commands::onboarding_status,
        commands::onboarding_run,
        commands::onboarding_skip,
        commands::onboarding_reset,
        commands::onboarding_import_document,
        commands::facet_list,
        commands::facet_pin,
        commands::facet_forget,
        commands::facet_reset_non_pinned,
        commands::memory_extract,
        commands::memory_search,
        commands::memory_consolidate,
        commands::memory_graph_search,
        commands::memory_graph_export,
        commands::memory_scene_extract,
        commands::memory_scene_list,
        commands::memory_persona_generate,
        commands::memory_persona_get,
        commands::codegraph_explore,
        commands::codegraph_status,
        commands::code_set_workspace,
        commands::code_get_workspace,
        commands::code_revert,
        #[cfg(feature = "code")]
        commands::code_git_status,
        #[cfg(feature = "code")]
        commands::code_git_checkpoints,
        #[cfg(feature = "code")]
        commands::code_git_diff,
        #[cfg(feature = "code")]
        commands::code_git_commit,
        #[cfg(feature = "code")]
        commands::code_git_restore,
        #[cfg(all(feature = "code", feature = "litert"))]
        commands::code_run,
        #[cfg(all(feature = "code", feature = "litert"))]
        commands::code_answer_ask,
        #[cfg(all(feature = "code", feature = "litert"))]
        commands::code_get_latest_run,
        #[cfg(all(feature = "code", feature = "litert"))]
        commands::code_list_runs,
        #[cfg(all(feature = "code", feature = "litert"))]
        commands::code_get_run,
        #[cfg(all(feature = "code", feature = "litert"))]
        commands::code_recap,
        #[cfg(all(feature = "code", feature = "litert"))]
        commands::vibe_status,
        #[cfg(all(feature = "code", feature = "litert"))]
        commands::vibe_kill_all,
        #[cfg(feature = "code")]
        commands::code_files,
        #[cfg(feature = "computer")]
        commands::computer_status,
        #[cfg(feature = "computer")]
        commands::computer_permissions,
        #[cfg(feature = "computer")]
        commands::computer_snapshot,
        #[cfg(feature = "computer")]
        commands::computer_find,
        #[cfg(feature = "computer")]
        commands::computer_launch,
        #[cfg(feature = "computer")]
        commands::computer_close_app,
        #[cfg(feature = "computer")]
        commands::computer_wait,
        #[cfg(feature = "computer")]
        commands::computer_click,
        #[cfg(feature = "computer")]
        commands::computer_type,
        #[cfg(feature = "computer")]
        commands::computer_set_value,
        #[cfg(feature = "computer")]
        commands::computer_form_action,
        #[cfg(feature = "computer")]
        commands::computer_key,
        #[cfg(feature = "computer")]
        commands::computer_scroll,
        #[cfg(feature = "computer")]
        commands::computer_list_apps,
        #[cfg(feature = "computer")]
        commands::computer_list_windows,
        #[cfg(feature = "computer")]
        commands::computer_focus_window,
        #[cfg(feature = "computer")]
        commands::computer_clipboard_get,
        #[cfg(feature = "computer")]
        commands::computer_clipboard_set,
        #[cfg(feature = "computer")]
        commands::computer_clipboard_clear,
        #[cfg(feature = "computer")]
        commands::computer_window,
        #[cfg(feature = "computer")]
        commands::computer_list_displays,
        #[cfg(feature = "computer")]
        commands::computer_hover,
        #[cfg(feature = "computer")]
        commands::computer_list_notifications,
        #[cfg(feature = "computer")]
        commands::computer_dismiss_notification,
        #[cfg(feature = "computer")]
        commands::computer_dismiss_all_notifications,
        commands::binance_credentials_set,
        commands::binance_credentials_status,
        commands::binance_credentials_delete,
        commands::mexc_credentials_set,
        commands::mexc_credentials_status,
        commands::mexc_credentials_delete,
        commands::git_connect_pat,
        commands::git_token_status,
        commands::git_disconnect,
        commands::binance_trading_status,
        commands::binance_trading_enable,
        commands::binance_trading_disable,
        commands::binance_auto_protect_positions,
        commands::binance_auto_take_profit_positions,
        commands::mexc_auto_protect_positions,
        commands::mexc_open_screened_positions,
        commands::mexc_screened_stop_preview,
        commands::mexc_auto_take_profit_positions,
        commands::binance_auto_tighten_stops,
        commands::binance_open_screened_positions,
        commands::binance_screened_stop_preview,
        commands::risk_guard_status,
        commands::risk_guard_set,
        commands::codegraph_is_available,
        commands::codegraph_init,
        commands::check_monad_balance,
        commands::monad_chain_status,
        commands::get_token_balance,
        commands::get_token_info,
        commands::estimate_gas,
        commands::monad_wallet_address,
        commands::monad_wallet_history,
        commands::monad_wallet_create,
        commands::monad_wallet_sign_message,
        commands::monad_wallet_delete,
        commands::transfer_native,
        commands::transfer_token,
        commands::transfer_usdt,
        commands::deposit_to_vault,
        commands::get_transaction_receipt,
        commands::graph_index_file,
        commands::graph_index_text,
        commands::graph_search,
        commands::graph_list,
        commands::graph_forget,
        commands::graph_stats,
        commands::frontend_log,
        commands::synthesize_speech,
        commands::tts_available,

        // ── QRIS top-up ─────────────────────
        commands::topup_qris_preview,
        commands::topup_qris_claim,
        commands::topup_qris_status,
        commands::topup_qris_active,
        commands::topup_qris_cancel,
        commands::topup_balance,
        commands::topup_history,

        // Voucher top-up (kode sekali-pakai) — single redeem op; admin ops
        // CLI-only.
        commands::topup_voucher_redeem,
        commands::topup_iap_available,
        commands::topup_iap_products,
        commands::topup_iap_redeem,
        // Civitai image generation (Generator panel) — key is vault-baked,
        // generate is user-bound (Buzz spend + office store writes).
        commands::civitai_api_key_status,
        commands::civitai_prompt_audit,
        commands::civitai_model_covers,
        commands::civitai_template_gallery,
        commands::civitai_music_template_gallery,
        commands::civitai_video_template_gallery,
        commands::civitai_search_models,
        commands::civitai_generate,
        commands::civitai_video_cost,
        commands::civitai_video_submit,
        commands::civitai_video_status,
        commands::civitai_video_cancel,
        commands::civitai_video_fetch,
        commands::civitai_music_cost,
        commands::civitai_music_submit,
        commands::civitai_music_status,
        commands::civitai_music_fetch,
        commands::civitai_model3d_cost,
        commands::civitai_model3d_submit,
        commands::civitai_model3d_status,
        commands::civitai_model3d_fetch,
        commands::generation_history,
        commands::generation_job_delete,
        commands::connector_list_connections,
        commands::connector_connect,
        commands::connector_poll,
        commands::connector_disconnect,
        commands::connector_open_url,

        // ── litert (local LLM + supervisor) ────────────────────────────
        #[cfg(feature = "litert")]
        commands::local_load_model,
        #[cfg(feature = "litert")]
        commands::local_model_status,
        #[cfg(feature = "litert")]
        commands::local_chat,
        #[cfg(feature = "litert")]
        commands::local_llm_reset,
        #[cfg(feature = "litert")]
        commands::local_llm_set_thinking,
        #[cfg(feature = "litert")]
        commands::local_llm_unload,
        #[cfg(feature = "litert")]
        commands::local_llm_get_test_tools,
        #[cfg(feature = "litert")]
        commands::execute_supervisor_plan,
        #[cfg(feature = "litert")]
        commands::run_stock_research,
        #[cfg(feature = "litert")]
        commands::run_youtube_analysis,
        #[cfg(all(feature = "litert", feature = "binance"))]
        commands::run_binance_risk_audit,
        #[cfg(all(feature = "litert", feature = "mexc"))]
        commands::run_mexc_risk_audit,
        #[cfg(all(feature = "litert", feature = "accounting", feature = "binance"))]
        commands::run_trading_performance,
        #[cfg(all(feature = "litert", feature = "accounting"))]
        commands::run_monthly_close,
        #[cfg(all(feature = "litert", feature = "security"))]
        commands::run_security_audit,
        #[cfg(all(feature = "litert", feature = "scout"))]
        commands::run_scout_leads,
        #[cfg(all(feature = "litert", feature = "neurosploit"))]
        commands::run_neurosploit_audit,
        #[cfg(all(feature = "litert", feature = "binance"))]
        commands::run_crypto_screener,
        #[cfg(feature = "litert")]
        commands::respond_supervisor_confirmation,
        #[cfg(feature = "litert")]
        commands::list_pending_approvals,
        #[cfg(feature = "litert")]
        commands::resume_supervisor_run,
        #[cfg(feature = "litert")]
        commands::plan_task,
        #[cfg(feature = "litert")]
        commands::supervisor_step_output,
        #[cfg(feature = "litert")]
        commands::ask_about_step_result,

        // ── litert + office (knowledge context + agent tools) ───────────
        #[cfg(feature = "litert")]
        commands::local_llm_get_agent_tools,
        #[cfg(feature = "litert")]
        commands::knowledge_context,

        // ── office ─────────────────────────────────────────────────────
        commands::office_import_file,
        commands::office_list_files,
        commands::export_deliverable,
        commands::office_list_templates,
        commands::office_apply_template,
        commands::office_read_document,
        commands::office_read_deck,
        commands::office_export_deck_html,
        commands::office_export_deck,
        commands::office_export_file,
        commands::office_capabilities,
        commands::office_index_file,
        commands::knowledge_search,
        commands::knowledge_forget,
        commands::list_session_files,
        commands::knowledge_list,
        commands::knowledge_add_to_session,
        commands::knowledge_backfill_media,
        commands::knowledge_import_youtube,
        commands::office_delete_file,
        commands::office_restore_backup,
        commands::office_read_file,
        commands::office_read_thumbnail,
        commands::office_export_document,
        commands::tauri_open_file,

        // ── analytics (implies office) ─────────────────────────────────
        commands::data_preview,
        commands::sql_profile_list,
        commands::sql_profile_save,
        commands::sql_profile_delete,
        commands::sql_profile_test,
    ]);

    builder
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run(|_app, event| {
            // Flush the last telemetry batch (generations queue + OTel
            // providers) before the process drops.
            if let tauri::RunEvent::Exit = event {
                kawai_telemetry::shutdown();
            }
        });
}
