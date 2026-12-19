//! The computer-use lane (`builtin.computer`): the vendored agent-desktop
//! accessibility engines, IN-PROCESS. The OS accessibility tree becomes JSON
//! snapshots whose elements carry actionable `@<snapshot>:<ref>` ids; the
//! agent clicks/types/scrolls on those refs and re-observes to verify — no
//! screenshots, no pixel matching.
//!
//! ## One dedicated adapter thread
//!
//! `NativeHandle` (the resolved live element behind a ref) is deliberately
//! `!Send`: the resolve → act → observe chain for one ref must stay on ONE
//! thread. Every op therefore posts a closure to a dedicated worker thread
//! that owns the platform adapter for the whole process (the same embedding
//! shape the upstream `ffi` crate uses). A wedged native call backstops into
//! a worker replacement — refs survive because identity lives in the on-disk
//! RefMap keyed by the process's stable session id, not in the adapter.
//!
//! ## Desktop-only, runtime-gated
//!
//! The adapter crates exist only for macOS/Windows/Linux (target-gated in
//! `Cargo.toml`), so Android and web never compile this module — the
//! `computer` feature is not in `release-android`, `web`, or the default
//! set. `supported()` is the runtime gate every surface reads; there is no
//! web route (the same deliberate two-wrappers break as the other local
//! lanes: the shipped kawai-web shape compiles none of this).
//!
//! ## State on disk
//!
//! `AGENT_DESKTOP_HOME` is pointed at `<data_root>/agent-desktop` BEFORE any
//! core call, so snapshots, ref maps and traces never land in
//! `~/.agent-desktop`. Tracing is disabled (sessions are never started; the
//! ref store works from the session id alone) — one less private-content
//! footprint to sweep.
//!
//! ## Envelopes
//!
//! Every op returns a flat `kind`-tagged JSON value. An op-level failure is
//! a SUCCESS-shaped envelope with `ok:false` + the agent-desktop error code
//! (`STALE_REF`, `PERM_DENIED`, `APP_UNRESPONSIVE`, …) plus its suggestion
//! and recovery hint — the repair contract the model needs ("take a new
//! snapshot and retry"). A bare `Err(String)` means the lane itself is
//! unusable (worker join, unsupported platform), never a desktop-op result.

use agent_desktop_core::response::output::ErrorPayload;
use agent_desktop_core::{
    commands, AppError, CommandContext, Deadline, Direction, InteractionPolicy, PlatformAdapter,
    SnapshotSurface,
};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::LazyLock;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

/// The backstop for one op. Core ops carry their own deadlines (5 s default,
/// snapshot callers can raise it), so this only fires when a native call
/// wedges past every internal deadline — the case where the worker is
/// replaced on the next call.
const OP_BACKSTOP: Duration = Duration::from_secs(90);

/// The lane's runtime gate: compiled in (feature `computer`), and no web
/// server in this process. Android and iOS never compile the module at all;
/// a build that carries `desktop` AND `web` at once must answer false here.
pub fn supported() -> bool {
    !cfg!(feature = "web")
}

// ── Worker ──────────────────────────────────────────────────────────────────

type Job = Box<dyn FnOnce(&dyn PlatformAdapter) -> Result<Value, AppError> + Send>;
type Reply = mpsc::Sender<Result<Value, AppError>>;

struct Worker {
    sender: mpsc::Sender<(Job, Reply)>,
}

static WORKER: Mutex<Option<Arc<Worker>>> = Mutex::new(None);

/// The process-stable agent-desktop session id. Ref maps live on disk under
/// this id, so a replaced worker (and even a restart of the process) finds
/// the refs a previous snapshot produced.
static SESSION_ID: LazyLock<String> = LazyLock::new(|| {
    let boot_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("kawai-{}-{}", std::process::id(), boot_ms)
});

fn session_id() -> &'static str {
    &SESSION_ID
}

fn ensure_home() -> Result<(), String> {
    let home = kawai_paths::data_root().join("agent-desktop");
    std::fs::create_dir_all(&home).map_err(|e| format!("gagal menyiapkan {home:?}: {e}"))?;
    // Must precede the first core call: the state root is resolved per call.
    std::env::set_var("AGENT_DESKTOP_HOME", &home);
    Ok(())
}

fn build_adapter() -> Result<Box<dyn PlatformAdapter>, String> {
    #[cfg(target_os = "macos")]
    {
        // Cocoa wants a multithreaded runtime before any AppKit/AX touch from
        // a non-main thread; idempotent, cheap after the first call.
        agent_desktop_macos::ensure_cocoa_multithreaded()
            .map_err(|e| format!("cocoa runtime: {e}"))?;
        Ok(Box::new(agent_desktop_macos::MacOSAdapter::new()))
    }
    #[cfg(target_os = "windows")]
    {
        Ok(Box::new(agent_desktop_windows::WindowsAdapter::new()))
    }
    #[cfg(target_os = "linux")]
    {
        Ok(Box::new(agent_desktop_linux::LinuxAdapter::new()))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        Err("computer use tidak tersedia di proses ini — butuh build desktop \
             (macOS/Windows/Linux)"
            .to_string())
    }
}

fn spawn_worker() -> Result<Arc<Worker>, String> {
    ensure_home()?;
    let (sender, receiver) = mpsc::channel::<(Job, Reply)>();
    std::thread::Builder::new()
        .name("kawai-computer".into())
        .spawn(move || {
            // The adapter is built once and held forever (unit struct — all
            // state lives in core's on-disk ref store). A build failure is
            // sticky for THIS thread: every job still gets an answer, and a
            // worker replacement gets a fresh build attempt.
            let adapter: Result<Box<dyn PlatformAdapter>, String> = build_adapter();
            for (job, reply) in receiver {
                let result = match adapter.as_deref() {
                    Ok(a) => job(a),
                    Err(message) => Err(AppError::Internal(message.clone())),
                };
                let _ = reply.send(result);
            }
        })
        .map_err(|e| format!("gagal memulai thread adapter desktop: {e}"))?;
    Ok(Arc::new(Worker { sender }))
}

fn worker() -> Result<Arc<Worker>, String> {
    let mut guard = WORKER.lock();
    if let Some(existing) = guard.as_ref() {
        return Ok(Arc::clone(existing));
    }
    let worker = spawn_worker()?;
    *guard = Some(Arc::clone(&worker));
    Ok(worker)
}

fn context() -> Result<CommandContext, AppError> {
    CommandContext::new(Some(session_id().to_string()), None, false)
}

/// Post one job to the adapter thread and fold the outcome into a flat
/// envelope. Never `Err` for an op-level failure — the envelope carries it.
fn dispatch(kind: &'static str, command: &'static str, job: Job) -> Value {
    let worker = match worker() {
        Ok(worker) => worker,
        Err(message) => return err_envelope(kind, command, &AppError::Internal(message)),
    };
    let (tx, rx) = mpsc::channel();
    if worker.sender.send((job, tx)).is_err() {
        WORKER.lock().take();
        return err_envelope(
            kind,
            command,
            &AppError::Internal("thread adapter desktop hilang".to_string()),
        );
    }
    match rx.recv_timeout(OP_BACKSTOP) {
        Ok(result) => match result {
            Ok(data) => ok_envelope(kind, command, data),
            Err(error) => err_envelope(kind, command, &error),
        },
        // Wedged inside a native call past every internal deadline: drop the
        // worker so the next op rebuilds a fresh thread + adapter. Refs
        // survive (same session id, on-disk ref map).
        Err(_) => {
            WORKER.lock().take();
            err_envelope(
                kind,
                command,
                &AppError::Adapter(agent_desktop_core::AdapterError::timeout(format!(
                    "operasi desktop melewati batas {:?}",
                    OP_BACKSTOP
                ))),
            )
        }
    }
}

fn ok_envelope(kind: &'static str, command: &'static str, mut data: Value) -> Value {
    let mut envelope = json!({ "kind": kind, "ok": true, "command": command });
    if let (Some(into), Some(from)) = (envelope.as_object_mut(), data.as_object_mut()) {
        for (key, value) in from {
            into.insert(key.clone(), value.clone());
        }
    }
    envelope
}

fn err_envelope(kind: &'static str, command: &'static str, error: &AppError) -> Value {
    let payload = ErrorPayload::from_app_error(error);
    let mut envelope = json!({
        "kind": kind,
        "ok": false,
        "command": command,
    });
    if let (Some(into), Some(from)) = (
        envelope.as_object_mut(),
        serde_json::to_value(&payload).ok().and_then(|v| v.as_object().cloned()),
    ) {
        for (key, value) in from {
            into.insert(key, value);
        }
    }
    envelope
}

async fn dispatch_async(
    kind: &'static str,
    command: &'static str,
    job: Job,
) -> Result<Value, String> {
    tokio::task::spawn_blocking(move || dispatch(kind, command, job))
        .await
        .map_err(|e| format!("thread adapter desktop: {e}"))
}

// ── Requests ────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotRequest {
    pub app: Option<String>,
    pub window_id: Option<String>,
    pub interactive_only: Option<bool>,
    pub compact: Option<bool>,
    pub max_depth: Option<u8>,
    pub root_ref: Option<String>,
    pub timeout_ms: Option<u64>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClickRequest {
    pub ref_id: String,
    /// "click" (default) | "double" | "right".
    pub action: Option<String>,
    pub timeout_ms: Option<u64>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TypeRequest {
    pub ref_id: String,
    pub text: String,
    pub interval_ms: Option<u64>,
    pub timeout_ms: Option<u64>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetValueRequest {
    pub ref_id: String,
    pub value: String,
    pub timeout_ms: Option<u64>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyRequest {
    pub combo: String,
    pub app: Option<String>,
    pub window_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScrollRequest {
    pub ref_id: String,
    /// "up" | "down" | "left" | "right".
    pub direction: String,
    pub amount: Option<u32>,
    pub timeout_ms: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AppsRequest {
    pub app: Option<String>,
    pub timeout_ms: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WindowsRequest {
    pub app: Option<String>,
    pub timeout_ms: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FocusRequest {
    pub app: Option<String>,
    pub window_id: Option<String>,
    pub title: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PermissionsRequest {
    pub request: Option<bool>,
    pub guide: Option<bool>,
}

// ── Ops ─────────────────────────────────────────────────────────────────────

/// Runtime + permission state for the lane. Answers even when the adapter
/// thread cannot start (then `supported` stays true but the reason rides
/// `error`) so a UI can render the permission/setup state.
pub async fn status() -> Result<Value, String> {
    dispatch_async(
        "computer_status",
        "status",
        Box::new(|adapter| {
            let report = adapter.permission_report(Deadline::standard()?)?;
            Ok(json!({
                "supported": supported(),
                "platform": std::env::consts::OS,
                "session": session_id(),
                "accessibility": report.accessibility,
                "screenRecording": report.screen_recording,
                "automation": report.automation,
            }))
        }),
    )
    .await
}

/// Accessibility permission state, optionally requesting the grant (the
/// system dialog) and/or opening the guided pane.
pub async fn permissions(request: PermissionsRequest) -> Result<Value, String> {
    dispatch_async(
        "computer_permissions",
        "permissions",
        Box::new(move |adapter| {
            let report = adapter.permission_report(Deadline::standard()?)?;
            let args = commands::permissions::PermissionsArgs {
                request: request.request.unwrap_or(false),
                guide: request.guide.unwrap_or(false),
            };
            commands::permissions::execute_with_report(args, adapter, &report)
        }),
    )
    .await
}

/// One accessibility-tree snapshot; every actionable element carries a
/// snapshot-qualified ref the action ops consume.
pub async fn snapshot(request: SnapshotRequest) -> Result<Value, String> {
    dispatch_async(
        "computer_snapshot",
        "snapshot",
        Box::new(move |adapter| {
            let args = commands::snapshot::SnapshotArgs {
                app: request.app,
                window_id: request.window_id,
                max_depth: request.max_depth.unwrap_or(0),
                include_bounds: false,
                interactive_only: request.interactive_only.unwrap_or(true),
                compact: request.compact.unwrap_or(false),
                surface: SnapshotSurface::default(),
                skeleton: false,
                root_ref: request.root_ref,
                timeout_ms: request.timeout_ms,
                force_electron_a11y: false,
                since: None,
            };
            commands::snapshot::execute(args, adapter, &context()?)
        }),
    )
    .await
}

/// Click / double-click / right-click one ref from a live snapshot.
pub async fn click(request: ClickRequest) -> Result<Value, String> {
    dispatch_async(
        "computer_action",
        "click",
        Box::new(move |adapter| {
            let action = match request.action.as_deref() {
                None | Some("click") => agent_desktop_core::Action::Click,
                Some("double") => agent_desktop_core::Action::DoubleClick,
                Some("right") => agent_desktop_core::Action::RightClick,
                Some(other) => {
                    return Err(AppError::invalid_input(format!(
                        "aksi klik tidak dikenal: {other} (pakai click | double | right)"
                    )))
                }
            };
            let args = commands::helpers::RefArgs {
                ref_id: request.ref_id,
                timeout_ms: request.timeout_ms,
            };
            commands::ref_action_command::execute(args, action, adapter, &context()?)
        }),
    )
    .await
}

/// Type text into one ref (≤10 000 chars, enforced by core).
pub async fn type_text(request: TypeRequest) -> Result<Value, String> {
    dispatch_async(
        "computer_action",
        "type",
        Box::new(move |adapter| {
            let args = commands::type_text::TypeArgs {
                ref_id: request.ref_id,
                text: request.text,
                timeout_ms: request.timeout_ms,
                interval_ms: request.interval_ms,
            };
            commands::type_text::execute(args, adapter, &context()?)
        }),
    )
    .await
}

/// Replace a field's value in one ref — the fast path for forms.
pub async fn set_value(request: SetValueRequest) -> Result<Value, String> {
    dispatch_async(
        "computer_action",
        "set_value",
        Box::new(move |adapter| {
            let args = commands::set_value::SetValueArgs {
                ref_id: request.ref_id,
                value: request.value,
                timeout_ms: request.timeout_ms,
            };
            commands::set_value::execute(args, adapter, &context()?)
        }),
    )
    .await
}

/// Press a key combo (`cmd+s`, `ctrl+shift+t`, …) on the frontmost app or a
/// named target.
pub async fn key(request: KeyRequest) -> Result<Value, String> {
    dispatch_async(
        "computer_action",
        "key",
        Box::new(move |adapter| {
            let args = commands::press::PressArgs {
                combo: request.combo,
                app: request.app,
                window_id: request.window_id,
                force: false,
            };
            commands::press::execute(args, adapter, &context()?)
        }),
    )
    .await
}

/// Scroll inside one ref (a pane, a list, a page).
pub async fn scroll(request: ScrollRequest) -> Result<Value, String> {
    let direction = match request.direction.as_str() {
        "up" => Direction::Up,
        "down" => Direction::Down,
        "left" => Direction::Left,
        "right" => Direction::Right,
        other => {
            return Ok(err_envelope(
                "computer_action",
                "scroll",
                &AppError::invalid_input(format!(
                    "arah scroll tidak dikenal: {other} (pakai up | down | left | right)"
                )),
            ))
        }
    };
    dispatch_async(
        "computer_action",
        "scroll",
        Box::new(move |adapter| {
            let args = commands::scroll::ScrollArgs {
                ref_id: request.ref_id,
                direction,
                amount: request.amount.unwrap_or(3),
                timeout_ms: request.timeout_ms,
            };
            commands::scroll::execute(args, adapter, &context()?)
        }),
    )
    .await
}

/// Running apps the accessibility tree can address.
pub async fn list_apps(request: AppsRequest) -> Result<Value, String> {
    dispatch_async(
        "computer_apps",
        "list_apps",
        Box::new(move |adapter| {
            let args = commands::list_apps::ListAppsArgs {
                app: request.app,
                timeout_ms: request.timeout_ms,
            };
            commands::list_apps::execute(args, adapter)
        }),
    )
    .await
}

/// Windows of one app (or all apps).
pub async fn list_windows(request: WindowsRequest) -> Result<Value, String> {
    dispatch_async(
        "computer_windows",
        "list_windows",
        Box::new(move |adapter| {
            let args = commands::list_windows::ListWindowsArgs {
                app: request.app,
                timeout_ms: request.timeout_ms,
            };
            commands::list_windows::execute(args, adapter)
        }),
    )
    .await
}

/// Bring one window forward — steals focus, hence confirmation-gated.
pub async fn focus_window(request: FocusRequest) -> Result<Value, String> {
    dispatch_async(
        "computer_action",
        "focus_window",
        Box::new(move |adapter| {
            let args = commands::focus_window::FocusWindowArgs {
                window_id: request.window_id,
                app: request.app,
                title: request.title,
            };
            commands::focus_window::execute(args, adapter, InteractionPolicy::headless())
        }),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supported_follows_the_web_gate() {
        // Desktop-only lane: a web-bearing process must answer no.
        assert_eq!(supported(), !cfg!(feature = "web"));
    }

    #[test]
    fn session_id_is_valid_and_stable() {
        let id = session_id();
        assert!(id.starts_with("kawai-"));
        assert!(
            id.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
            "session id must satisfy agent-desktop's charset rule"
        );
        assert_eq!(session_id(), id, "session id is process-stable");
    }

    #[test]
    fn error_envelope_carries_the_repair_contract() {
        let error = AppError::Internal("boom".to_string());
        let envelope = err_envelope("computer_action", "click", &error);
        assert_eq!(envelope["kind"], "computer_action");
        assert_eq!(envelope["ok"], false);
        assert_eq!(envelope["code"], "INTERNAL");
        assert!(envelope["message"].is_string());
    }

    #[test]
    fn ok_envelope_flattens_core_data() {
        let envelope = ok_envelope("computer_snapshot", "snapshot", json!({
            "snapshot_id": "abc", "ref_count": 3, "tree": {"role": "window"},
        }));
        assert_eq!(envelope["kind"], "computer_snapshot");
        assert_eq!(envelope["ok"], true);
        assert_eq!(envelope["snapshot_id"], "abc");
        assert_eq!(envelope["ref_count"], 3);
    }
}
