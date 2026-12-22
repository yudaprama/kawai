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
use agent_desktop_core::system::launch_options::LaunchOptions;
use agent_desktop_core::{
    commands, Action, AppError, ClipboardFormat, CommandContext, Deadline, Direction,
    InteractionPolicy, PlatformAdapter, RefEntry, RefStore, SnapshotSurface, WindowOp,
};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

/// The backstop for one op. Core ops carry their own deadlines (5 s default,
/// snapshot callers can raise it), so this only fires when a native call
/// wedges past every internal deadline — the case where the worker is
/// replaced on the next call.
const OP_BACKSTOP: Duration = Duration::from_secs(90);

/// Upper bound for a caller-supplied wait/launch timeout, kept below
/// [`OP_BACKSTOP`] so a long-but-valid wait still answers its own timeout
/// envelope instead of tripping the worker backstop.
const MAX_OP_TIMEOUT_MS: u64 = 80_000;

/// The CLI's default wait budget (`wait` without an explicit timeout).
const DEFAULT_WAIT_TIMEOUT_MS: u64 = 30_000;

/// The CLI's default launch budget (`launch` without an explicit timeout).
const DEFAULT_LAUNCH_TIMEOUT_MS: u64 = 30_000;

/// Parse a snapshot/find surface name, accepting snake_case, kebab-case and
/// camelCase spellings (the CLI's kebab names, the enum's serde names, and
/// the JS-side names all land on the same enum).
fn parse_surface(raw: Option<&str>) -> Result<SnapshotSurface, AppError> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(SnapshotSurface::Window);
    };
    let key: String = raw
        .chars()
        .filter(|c| *c != '-' && *c != '_' && !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    let surface = match key.as_str() {
        "window" => SnapshotSurface::Window,
        "focused" => SnapshotSurface::Focused,
        "menu" => SnapshotSurface::Menu,
        "menubar" => SnapshotSurface::Menubar,
        "sheet" => SnapshotSurface::Sheet,
        "popover" => SnapshotSurface::Popover,
        "alert" => SnapshotSurface::Alert,
        "desktop" => SnapshotSurface::Desktop,
        "taskbar" => SnapshotSurface::Taskbar,
        "systemtray" => SnapshotSurface::SystemTray,
        "quicksettings" => SnapshotSurface::QuickSettings,
        "notificationcenter" => SnapshotSurface::NotificationCenter,
        "toolbar" => SnapshotSurface::Toolbar,
        "dock" => SnapshotSurface::Dock,
        "spotlight" => SnapshotSurface::Spotlight,
        "menubarextras" => SnapshotSurface::MenuBarExtras,
        "systemtrayoverflow" => SnapshotSurface::SystemTrayOverflow,
        "startmenu" => SnapshotSurface::StartMenu,
        "actioncenter" => SnapshotSurface::ActionCenter,
        _ => {
            return Err(AppError::invalid_input_with_suggestion(
                format!("surface tidak dikenal: {raw}"),
                "Pakai salah satu: window, focused, menu, menubar, sheet, popover, alert, \
                 desktop, taskbar, system_tray, quick_settings, notification_center, toolbar, \
                 dock, spotlight, menu_bar_extras, system_tray_overflow, start_menu, action_center.",
            ))
        }
    };
    Ok(surface)
}

/// Parse a clipboard format name, accepting the CLI's flag spellings
/// (`file-urls`, `plain_text`, `png`, …) alongside the canonical serde names.
fn parse_clipboard_format(raw: Option<&str>) -> Result<ClipboardFormat, AppError> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(ClipboardFormat::Text);
    };
    let key: String = raw
        .chars()
        .filter(|c| *c != '-' && *c != '_' && !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    let format = match key.as_str() {
        "auto" => ClipboardFormat::Auto,
        "text" | "plaintext" => ClipboardFormat::Text,
        "image" | "png" => ClipboardFormat::Image,
        "fileurls" | "files" => ClipboardFormat::FileUrls,
        _ => {
            return Err(AppError::invalid_input_with_suggestion(
                format!("format clipboard tidak dikenal: {raw}"),
                "Pakai salah satu: auto, text, image, file_urls.",
            ))
        }
    };
    Ok(format)
}

fn check_timeout(timeout_ms: Option<u64>, what: &str) -> Result<(), AppError> {
    if let Some(ms) = timeout_ms {
        if ms > MAX_OP_TIMEOUT_MS {
            return Err(AppError::invalid_input_with_suggestion(
                format!("{what} timeout {ms}ms melebihi batas {MAX_OP_TIMEOUT_MS}ms"),
                format!("Pakai timeoutMs ≤ {MAX_OP_TIMEOUT_MS}."),
            ));
        }
    }
    Ok(())
}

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

/// A context that may take focus and move the pointer. Notification Center
/// sessions and hover need it; the tool layer's confirmation is what the
/// user approved, so the policy is the ceiling, not the permission.
fn context_headed() -> Result<CommandContext, AppError> {
    Ok(context()?.with_headed(true))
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

// ── Reliability fallbacks ───────────────────────────────────────────────────

/// A snapshot that found zero actionable refs on a Chromium/Electron app is
/// usually the renderer-accessibility gate, not an empty window. Retry ONCE
/// with `force_electron_a11y` when the caller did not ask for it and this is
/// not a `--since` delta. Pure so the decision is unit-testable.
fn snapshot_needs_forced_retry(response: &Value, request: &SnapshotRequest) -> bool {
    if request.force_electron_a11y.unwrap_or(false) || request.since.is_some() {
        return false;
    }
    response.get("ref_count").and_then(Value::as_u64) == Some(0)
}

fn snapshot_args(
    request: &SnapshotRequest,
    force_electron_a11y: bool,
) -> Result<commands::snapshot::SnapshotArgs, AppError> {
    Ok(commands::snapshot::SnapshotArgs {
        app: request.app.clone(),
        window_id: request.window_id.clone(),
        max_depth: request.max_depth.unwrap_or(0),
        include_bounds: request.include_bounds.unwrap_or(false),
        interactive_only: request.interactive_only.unwrap_or(true),
        compact: request.compact.unwrap_or(false),
        surface: parse_surface(request.surface.as_deref())?,
        skeleton: request.skeleton.unwrap_or(false),
        root_ref: request.root_ref.clone(),
        timeout_ms: request.timeout_ms,
        force_electron_a11y,
        since: request.since.clone(),
    })
}

/// Pull the single qualified ref out of a `find --limit 2` response. More
/// than one match is ambiguous and must NOT be guessed at.
fn unique_ref_from_find_response(response: &Value) -> Option<String> {
    if response.get("total_matches").and_then(Value::as_u64) != Some(1) {
        return None;
    }
    let matches = response.get("matches")?.as_array()?;
    if matches.len() != 1 {
        return None;
    }
    matches[0]
        .get("ref_id")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
}

fn identity_filter(entry: &RefEntry, include_value: bool) -> commands::find::FindFilterArgs {
    commands::find::FindFilterArgs {
        role: (!entry.identity.role.is_empty()).then(|| entry.identity.role.clone()),
        name: entry.identity.name.clone(),
        description: entry.identity.description.clone(),
        native_id: entry.identity.native_id.as_ref().map(|id| id.value.clone()),
        value: include_value
            .then(|| entry.identity.value.clone())
            .flatten(),
        text: None,
        exact: true,
    }
}

fn find_unique_ref(
    adapter: &dyn PlatformAdapter,
    entry: &RefEntry,
    filter: commands::find::FindFilterArgs,
) -> Option<String> {
    let ctx = context().ok()?;
    let args = commands::find::FindArgs {
        app: entry.source.source_app.clone(),
        window_id: entry.source.source_window_id.clone(),
        root: None,
        surface: entry.source.source_surface,
        filter,
        states: Vec::new(),
        selection: commands::find::FindSelectionArgs {
            count: false,
            first: false,
            last: false,
            nth: None,
            limit: Some(2),
        },
        timeout_ms: None,
    };
    let response = commands::find::execute(args, adapter, &ctx).ok()?;
    unique_ref_from_find_response(&response)
}

/// Re-locate a stale ref's element by its recorded identity in the same app /
/// window / surface. A fresh observation produces a new snapshot id and a
/// qualified ref; the action is retried on that ref only when exactly ONE
/// element matches. The recorded value is tried first, then dropped (a typed
/// field may have changed value) while keeping role/name/native id.
fn relocate_ref(adapter: &dyn PlatformAdapter, old_ref: &str) -> Option<String> {
    let store = RefStore::for_session(Some(session_id())).ok()?;
    let entry = store.load_ref(old_ref).ok()?;
    if let Some(found) = find_unique_ref(adapter, &entry, identity_filter(&entry, true)) {
        return Some(found);
    }
    if entry.identity.value.is_some() {
        if let Some(found) = find_unique_ref(adapter, &entry, identity_filter(&entry, false)) {
            return Some(found);
        }
    }
    None
}

fn is_stale_ref_error(error: &AppError) -> bool {
    error.code() == "STALE_REF"
}

/// One automatic retry for a ref-based action whose ref went stale: relocate
/// the element in a fresh observation and run the action once more. The
/// original `STALE_REF` (with its suggestion) survives when the element can no
/// longer be identified uniquely. A successful retry marks the envelope
/// `auto_retried: true` so traces can tell it apart from a clean first try.
fn with_stale_ref_retry<F>(
    ref_id: &str,
    adapter: &dyn PlatformAdapter,
    mut run: F,
) -> Result<Value, AppError>
where
    F: FnMut(&dyn PlatformAdapter, &str) -> Result<Value, AppError>,
{
    match run(adapter, ref_id) {
        Err(original) if is_stale_ref_error(&original) => {
            let Some(fresh) = relocate_ref(adapter, ref_id) else {
                return Err(original);
            };
            match run(adapter, &fresh) {
                Ok(mut value) => {
                    if let Some(object) = value.as_object_mut() {
                        object.insert("auto_retried".into(), json!(true));
                        object.insert("retried_from_ref".into(), json!(ref_id));
                    }
                    Ok(value)
                }
                Err(error) => Err(error),
            }
        }
        other => other,
    }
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
    /// Surface to snapshot (window default; menu, menubar, sheet, popover,
    /// alert, …). Same spellings as the CLI `--surface`.
    pub surface: Option<String>,
    /// Bounded topology skeleton (depth ≤ 3) for mapping a large app first.
    pub skeleton: Option<bool>,
    /// Assume Chromium renderer accessibility is already forced.
    pub force_electron_a11y: Option<bool>,
    /// Return only what changed since this snapshot id of the same target.
    pub since: Option<String>,
    /// Include element bounds in the tree. Off by default (the CLI default).
    pub include_bounds: Option<bool>,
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

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchRequest {
    /// App name, alias, bundle id or pid to launch/attach to.
    pub app: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: Option<BTreeMap<String, String>>,
    pub cwd: Option<String>,
    pub timeout_ms: Option<u64>,
    /// Attach to an already-running instance instead of failing (default true).
    pub attach_if_running: Option<bool>,
    /// Bring the app forward so it presents a window (steals focus; off by
    /// default — headless lane).
    pub activate: Option<bool>,
    /// Expose the app's DevTools endpoint on this port (0 = pick a free port).
    pub cdp_port: Option<u16>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloseAppRequest {
    pub app: String,
    /// Close the one instance that owns this window when several run.
    pub window_id: Option<String>,
    /// Terminate instead of quitting gracefully (discards unsaved work).
    pub force: Option<bool>,
}

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WaitRequest {
    pub app: Option<String>,
    /// Sleep mode: wait this many milliseconds.
    pub ms: Option<u64>,
    /// Element mode: ref from a live snapshot.
    pub element: Option<String>,
    /// Window mode: wait for a window whose title contains this text.
    pub window: Option<String>,
    /// Text mode: wait for this text to appear.
    pub text: Option<String>,
    /// Wait for a menu to be open (`menu`) / closed (`menuClosed`) / for a
    /// new notification (`notification`).
    pub menu: Option<bool>,
    pub menu_closed: Option<bool>,
    pub notification: Option<bool>,
    /// Surface mode: any | popover | sheet | alert | menu.
    pub surface: Option<String>,
    /// Event mode: window-opened | window-closed | app-launched |
    /// app-terminated | focus-changed | surface-appeared | surface-dismissed.
    pub event: Option<String>,
    pub window_id: Option<String>,
    /// Element predicate: exists | enabled | visible | actionable | value.
    pub predicate: Option<String>,
    pub value: Option<String>,
    pub action: Option<String>,
    /// Text mode: expected occurrence count.
    pub count: Option<usize>,
    pub timeout_ms: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FindRequest {
    pub app: Option<String>,
    pub window_id: Option<String>,
    pub root: Option<String>,
    pub surface: Option<String>,
    pub role: Option<String>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub native_id: Option<String>,
    pub value: Option<String>,
    pub text: Option<String>,
    pub exact: Option<bool>,
    /// State filters, e.g. ["checked=true", "enabled"].
    pub states: Option<Vec<String>>,
    /// Result shaping (at most one mode): count | first | last | nth | limit.
    pub count: Option<bool>,
    pub first: Option<bool>,
    pub last: Option<bool>,
    pub nth: Option<usize>,
    pub limit: Option<usize>,
    pub timeout_ms: Option<u64>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormActionRequest {
    pub ref_id: String,
    /// select | check | uncheck | clear | toggle | expand | collapse | focus.
    pub action: String,
    /// Required for `select` (the option value to pick).
    pub value: Option<String>,
    pub timeout_ms: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardGetRequest {
    /// auto | text (default) | image | file_urls.
    pub format: Option<String>,
    /// Where an image result is written (omit for the lane's private temp path).
    pub out: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardSetRequest {
    /// Plain text to put on the clipboard. Used when neither `image` nor
    /// `file_urls` is set (an empty string when all three are omitted).
    pub text: Option<String>,
    /// Local PNG path to put on the clipboard.
    pub image: Option<String>,
    /// Local file paths to put on the clipboard as file URLs (highest
    /// precedence).
    #[serde(default)]
    pub file_urls: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardClearRequest {}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowOpRequest {
    pub app: Option<String>,
    pub window_id: Option<String>,
    /// minimize | maximize | restore | move | resize.
    pub op: String,
    /// `move`: target left edge in screen points.
    pub x: Option<f64>,
    /// `move`: target top edge in screen points.
    pub y: Option<f64>,
    /// `resize`: target width in points.
    pub width: Option<f64>,
    /// `resize`: target height in points.
    pub height: Option<f64>,
}

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DisplaysRequest {}

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct HoverRequest {
    /// Snapshot-qualified ref to hover.
    pub ref_id: Option<String>,
    /// Absolute screen x (with `y`) when no ref is given.
    pub x: Option<f64>,
    /// Absolute screen y (with `x`) when no ref is given.
    pub y: Option<f64>,
    pub timeout_ms: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct NotificationsRequest {
    pub app: Option<String>,
    pub text: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DismissNotificationRequest {
    pub index: usize,
    pub app: Option<String>,
    pub expected_app: Option<String>,
    pub expected_title: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DismissAllNotificationsRequest {
    pub app: Option<String>,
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
            let mut data =
                commands::permissions::execute_with_report(args, adapter, &report)?;
            if let Some(map) = data.as_object_mut() {
                map.insert(
                    "platform".into(),
                    json!(std::env::consts::OS),
                );
            }
            Ok(data)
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
            check_timeout(request.timeout_ms, "snapshot")?;
            let forced = request.force_electron_a11y.unwrap_or(false);
            let first = commands::snapshot::execute(
                snapshot_args(&request, forced)?,
                adapter,
                &context()?,
            )?;
            if !snapshot_needs_forced_retry(&first, &request) {
                return Ok(first);
            }
            match commands::snapshot::execute(snapshot_args(&request, true)?, adapter, &context()?)
            {
                Ok(mut retry)
                    if retry.get("ref_count").and_then(Value::as_u64).unwrap_or(0) > 0 =>
                {
                    if let Some(object) = retry.as_object_mut() {
                        object.insert("auto_forced_a11y".into(), json!(true));
                    }
                    Ok(retry)
                }
                _ => Ok(first),
            }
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
            let run = |adapter: &dyn PlatformAdapter, ref_id: &str| -> Result<Value, AppError> {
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
                    ref_id: ref_id.to_string(),
                    timeout_ms: request.timeout_ms,
                };
                commands::ref_action_command::execute(args, action, adapter, &context()?)
            };
            with_stale_ref_retry(&request.ref_id, adapter, run)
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
            let run = |adapter: &dyn PlatformAdapter, ref_id: &str| -> Result<Value, AppError> {
                let args = commands::type_text::TypeArgs {
                    ref_id: ref_id.to_string(),
                    text: request.text.clone(),
                    timeout_ms: request.timeout_ms,
                    interval_ms: request.interval_ms,
                };
                commands::type_text::execute(args, adapter, &context()?)
            };
            with_stale_ref_retry(&request.ref_id, adapter, run)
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
            let run = |adapter: &dyn PlatformAdapter, ref_id: &str| -> Result<Value, AppError> {
                let args = commands::set_value::SetValueArgs {
                    ref_id: ref_id.to_string(),
                    value: request.value.clone(),
                    timeout_ms: request.timeout_ms,
                };
                commands::set_value::execute(args, adapter, &context()?)
            };
            with_stale_ref_retry(&request.ref_id, adapter, run)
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
            let run = |adapter: &dyn PlatformAdapter, ref_id: &str| -> Result<Value, AppError> {
                let args = commands::scroll::ScrollArgs {
                    ref_id: ref_id.to_string(),
                    direction: direction.clone(),
                    amount: request.amount.unwrap_or(3),
                    timeout_ms: request.timeout_ms,
                };
                commands::scroll::execute(args, adapter, &context()?)
            };
            with_stale_ref_retry(&request.ref_id, adapter, run)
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
            // Focus-steal is the operation itself: grant it the narrowest
            // policy that allows it (no cursor movement).
            commands::focus_window::execute(args, adapter, InteractionPolicy::focus_fallback())
        }),
    )
    .await
}

/// Run a semantic form action on one ref: select an option, check/uncheck,
/// clear, toggle, expand/collapse, or move focus. Returns the shared
/// `computer_action` envelope (same postcondition pipeline as click).
pub async fn form_action(request: FormActionRequest) -> Result<Value, String> {
    dispatch_async(
        "computer_action",
        "form_action",
        Box::new(move |adapter| {
            let run = |adapter: &dyn PlatformAdapter, ref_id: &str| -> Result<Value, AppError> {
                let action = match request.action.as_str() {
                    "select" => {
                        let value = request.value.clone().ok_or_else(|| {
                            AppError::invalid_input_with_suggestion(
                                "action select butuh value",
                                "Sertakan `value` (nilai opsi yang dipilih) untuk action select.",
                            )
                        })?;
                        Action::Select(value)
                    }
                    "check" => Action::Check,
                    "uncheck" => Action::Uncheck,
                    "clear" => Action::Clear,
                    "toggle" => Action::Toggle,
                    "expand" => Action::Expand,
                    "collapse" => Action::Collapse,
                    "focus" => Action::SetFocus,
                    other => {
                        return Err(AppError::invalid_input_with_suggestion(
                            format!(
                                "aksi form tidak dikenal: {other} \
                                 (pakai select | check | uncheck | clear | toggle | expand | collapse | focus)"
                            ),
                            "Pakai salah satu aksi form yang didukung.",
                        ))
                    }
                };
                let args = commands::helpers::RefArgs {
                    ref_id: ref_id.to_string(),
                    timeout_ms: request.timeout_ms,
                };
                commands::ref_action_command::execute(args, action, adapter, &context()?)
            };
            with_stale_ref_retry(&request.ref_id, adapter, run)
        }),
    )
    .await
}

/// Launch an app (or attach to a running instance). `activate` opts into
/// bringing it forward, which needs the focus-steal policy.
pub async fn launch(request: LaunchRequest) -> Result<Value, String> {
    dispatch_async(
        "computer_launch",
        "launch",
        Box::new(move |adapter| {
            check_timeout(request.timeout_ms, "launch")?;
            let activate = request.activate.unwrap_or(false);
            let args = commands::launch::LaunchArgs {
                app: request.app,
                options: LaunchOptions {
                    args: request.args,
                    env: request.env.unwrap_or_default(),
                    cwd: request.cwd.map(PathBuf::from),
                    timeout_ms: request.timeout_ms.unwrap_or(DEFAULT_LAUNCH_TIMEOUT_MS),
                    attach_if_running: request.attach_if_running.unwrap_or(true),
                    activate,
                    cdp_port: request.cdp_port,
                },
            };
            let policy = if activate {
                InteractionPolicy::focus_fallback()
            } else {
                InteractionPolicy::headless()
            };
            commands::launch::execute(args, adapter, policy)
        }),
    )
    .await
}

/// Close one app (graceful by default; `force` terminates and discards
/// unsaved work). Returns the shared `computer_action` envelope.
pub async fn close_app(request: CloseAppRequest) -> Result<Value, String> {
    dispatch_async(
        "computer_action",
        "close_app",
        Box::new(move |adapter| {
            let args = commands::close_app::CloseAppArgs {
                app: request.app,
                window_id: request.window_id,
                force: request.force.unwrap_or(false),
                policy: InteractionPolicy::headless(),
            };
            commands::close_app::execute(args, adapter)
        }),
    )
    .await
}

/// Wait for a desktop condition (sleep, element, window, text, menu,
/// notification, surface, or event) with one bounded timeout.
pub async fn wait(request: WaitRequest) -> Result<Value, String> {
    dispatch_async(
        "computer_wait",
        "wait",
        Box::new(move |adapter| {
            check_timeout(request.timeout_ms, "wait")?;
            let surface = commands::wait_surface::SurfaceWait::from_flags(
                request.menu.unwrap_or(false),
                request.menu_closed.unwrap_or(false),
                request.notification.unwrap_or(false),
                request.surface.as_deref(),
            )?;
            let args = commands::wait::WaitArgs {
                mode: commands::wait::WaitModeArgs {
                    ms: request.ms,
                    element: request.element,
                    window: request.window,
                    text: request.text,
                    surface,
                    event: request.event,
                    window_id: request.window_id,
                },
                predicate: commands::wait::WaitPredicateArgs {
                    predicate: request.predicate,
                    value: request.value,
                    action: request.action,
                    count: request.count,
                },
                timeout_ms: request.timeout_ms.unwrap_or(DEFAULT_WAIT_TIMEOUT_MS),
                app: request.app,
            };
            args.validate_mode()?;
            commands::wait::execute(args, adapter, &context()?)
        }),
    )
    .await
}

/// Parse the window op from a request, refusing a malformed one with the
/// repair contract instead of guessing coordinates.
fn parse_window_op(request: &WindowOpRequest) -> Result<WindowOp, AppError> {
    let require = |value: Option<f64>, what: &str, op: &str| {
        value.ok_or_else(|| {
            AppError::invalid_input_with_suggestion(
                format!("op {op} butuh {what}"),
                format!("Sertakan `{what}` untuk op {op}."),
            )
        })
    };
    match request.op.as_str() {
        "minimize" => Ok(WindowOp::Minimize),
        "maximize" => Ok(WindowOp::Maximize),
        "restore" => Ok(WindowOp::Restore),
        "move" => Ok(WindowOp::Move {
            x: require(request.x, "x", "move")?,
            y: require(request.y, "y", "move")?,
        }),
        "resize" => Ok(WindowOp::Resize {
            width: require(request.width, "width", "resize")?,
            height: require(request.height, "height", "resize")?,
        }),
        other => Err(AppError::invalid_input_with_suggestion(
            format!("op jendela tidak dikenal: {other}"),
            "Pakai minimize | maximize | restore | move | resize.",
        )),
    }
}

/// Run an operation on one window (or the frontmost one). `move`/`resize`
/// change geometry; `minimize`/`maximize`/`restore` change the window order,
/// so they run under the focus-steal-capable policy the user approved.
pub async fn window_op(request: WindowOpRequest) -> Result<Value, String> {
    let op = match parse_window_op(&request) {
        Ok(op) => op,
        Err(error) => return Ok(err_envelope("computer_action", "window_op", &error)),
    };
    dispatch_async(
        "computer_action",
        "window_op",
        Box::new(move |adapter| {
            let args = commands::helpers::AppArgs {
                app: request.app,
                window_id: request.window_id,
            };
            commands::window_op::execute(
                args,
                op,
                adapter,
                InteractionPolicy::focus_fallback(),
            )
        }),
    )
    .await
}

/// The displays attached to this machine (id, bounds, primary flag, scale) —
/// what a window placement is expressed in.
pub async fn list_displays(_request: DisplaysRequest) -> Result<Value, String> {
    dispatch_async(
        "computer_displays",
        "list_displays",
        Box::new(|adapter| {
            let displays = commands::list_displays::execute(adapter)?;
            Ok(json!({ "displays": displays }))
        }),
    )
    .await
}

/// The user's visible notifications (optionally filtered by app/text).
pub async fn list_notifications(request: NotificationsRequest) -> Result<Value, String> {
    dispatch_async(
        "computer_notifications",
        "list_notifications",
        Box::new(move |adapter| {
            let args = commands::list_notifications::ListNotificationsArgs {
                app: request.app,
                text: request.text,
                limit: request.limit,
            };
            commands::list_notifications::execute(args, adapter, &context_headed()?)
        }),
    )
    .await
}

/// Dismiss one notification by index (an identity guard refuses a mismatch).
pub async fn dismiss_notification(request: DismissNotificationRequest) -> Result<Value, String> {
    dispatch_async(
        "computer_notifications",
        "dismiss_notification",
        Box::new(move |adapter| {
            let args = commands::dismiss_notification::DismissNotificationArgs {
                index: request.index,
                app: request.app,
                expected_app: request.expected_app,
                expected_title: request.expected_title,
            };
            commands::dismiss_notification::execute(args, adapter, &context_headed()?)
        }),
    )
    .await
}

/// Dismiss every visible notification (optionally one app's).
pub async fn dismiss_all_notifications(
    request: DismissAllNotificationsRequest,
) -> Result<Value, String> {
    dispatch_async(
        "computer_notifications",
        "dismiss_all_notifications",
        Box::new(move |adapter| {
            let args = commands::dismiss_all_notifications::DismissAllNotificationsArgs {
                app: request.app,
            };
            commands::dismiss_all_notifications::execute(args, adapter, &context_headed()?)
        }),
    )
    .await
}

/// Move the pointer over one ref (or an absolute screen point) so hover-only
/// UI — tooltips, menus that open on hover — appears before the next action.
/// Needs the headed policy: it moves the cursor.
pub async fn hover(request: HoverRequest) -> Result<Value, String> {
    dispatch_async(
        "computer_action",
        "hover",
        Box::new(move |adapter| {
            let xy = match (request.x, request.y) {
                (Some(x), Some(y)) => Some((x, y)),
                (None, None) => None,
                _ => {
                    return Err(AppError::invalid_input_with_suggestion(
                        "hover dengan koordinat butuh x dan y",
                        "Sertakan `x` dan `y` bersama, atau pakai `refId`.",
                    ))
                }
            };
            let args = commands::hover::HoverArgs {
                ref_id: request.ref_id,
                xy,
                duration_ms: None,
                timeout_ms: request.timeout_ms,
            };
            commands::hover::execute(args, adapter, &context_headed()?)
        }),
    )
    .await
}

/// Find elements matching identity/state filters. Returns actionable refs
/// without taking a whole tree.
pub async fn find(request: FindRequest) -> Result<Value, String> {
    dispatch_async(
        "computer_find",
        "find",
        Box::new(move |adapter| {
            check_timeout(request.timeout_ms, "find")?;
            let surface = parse_surface(request.surface.as_deref())?;
            let states = request
                .states
                .unwrap_or_default()
                .iter()
                .map(|raw| commands::find::parse_state_flag(raw))
                .collect::<Result<Vec<_>, _>>()?;
            let args = commands::find::FindArgs {
                app: request.app,
                window_id: request.window_id,
                root: request.root,
                surface,
                filter: commands::find::FindFilterArgs {
                    role: request.role,
                    name: request.name,
                    description: request.description,
                    native_id: request.native_id,
                    value: request.value,
                    text: request.text,
                    exact: request.exact.unwrap_or(false),
                },
                states,
                selection: commands::find::FindSelectionArgs {
                    count: request.count.unwrap_or(false),
                    first: request.first.unwrap_or(false),
                    last: request.last.unwrap_or(false),
                    nth: request.nth,
                    limit: request.limit,
                },
                timeout_ms: request.timeout_ms,
            };
            commands::find::execute(args, adapter, &context()?)
        }),
    )
    .await
}

/// Read the system clipboard. Text (default), file URLs, or an image written
/// to a PNG file (`out`, or the lane's private temp/session path). A missing
/// payload answers `{type, found: false}` rather than an error. Read is free
/// in the core: it never delivers input to another app.
pub async fn clipboard_get(request: ClipboardGetRequest) -> Result<Value, String> {
    dispatch_async(
        "computer_clipboard",
        "clipboard_get",
        Box::new(move |adapter| {
            let format = parse_clipboard_format(request.format.as_deref())?;
            let args = commands::clipboard_get::ClipboardGetArgs {
                format: Some(format),
                out: request.out.map(PathBuf::from),
            };
            commands::clipboard_get::execute(args, adapter, &context()?)
        }),
    )
    .await
}

/// Replace the system clipboard with text, a PNG image file, or file URLs
/// (precedence: fileUrls > image > text). A clipboard write needs the headed
/// policy — the core grants `Effect::ClipboardWrite` only when focus steal and
/// cursor move are both allowed. The tool layer is confirmation-gated, so the
/// user has approved the replacement before this op runs.
pub async fn clipboard_set(request: ClipboardSetRequest) -> Result<Value, String> {
    dispatch_async(
        "computer_clipboard",
        "clipboard_set",
        Box::new(move |adapter| {
            let args = commands::clipboard_set::ClipboardSetArgs {
                text: request.text,
                image: request.image.map(PathBuf::from),
                file_urls: request.file_urls,
            };
            commands::clipboard_set::execute(args, adapter, InteractionPolicy::headed())
        }),
    )
    .await
}

/// Empty the system clipboard (headed policy, same as a write).
pub async fn clipboard_clear(_request: ClipboardClearRequest) -> Result<Value, String> {
    dispatch_async(
        "computer_clipboard",
        "clipboard_clear",
        Box::new(move |adapter| {
            commands::clipboard_clear::execute(adapter, InteractionPolicy::headed())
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
    fn parse_window_op_requires_coordinates_per_op() {
        let base = |op: &str| WindowOpRequest {
            app: None,
            window_id: None,
            op: op.to_string(),
            x: None,
            y: None,
            width: None,
            height: None,
        };
        assert!(matches!(parse_window_op(&base("minimize")).unwrap(), WindowOp::Minimize));
        assert!(matches!(parse_window_op(&base("maximize")).unwrap(), WindowOp::Maximize));
        assert!(matches!(parse_window_op(&base("restore")).unwrap(), WindowOp::Restore));
        assert!(parse_window_op(&base("move")).is_err(), "move needs x/y");
        assert!(parse_window_op(&base("resize")).is_err(), "resize needs width/height");
        assert_eq!(parse_window_op(&base("nope")).unwrap_err().code(), "INVALID_ARGS");
        let moved = WindowOpRequest { x: Some(10.0), y: Some(20.0), ..base("move") };
        assert!(matches!(parse_window_op(&moved).unwrap(), WindowOp::Move { .. }));
        let resized = WindowOpRequest { width: Some(800.0), height: Some(600.0), ..base("resize") };
        assert!(matches!(parse_window_op(&resized).unwrap(), WindowOp::Resize { .. }));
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
    fn parse_surface_accepts_cli_serde_and_js_spellings() {
        assert_eq!(parse_surface(None).unwrap(), SnapshotSurface::Window);
        assert_eq!(parse_surface(Some("")).unwrap(), SnapshotSurface::Window);
        for raw in ["system-tray", "system_tray", "systemTray", "SystemTray"] {
            assert_eq!(parse_surface(Some(raw)).unwrap(), SnapshotSurface::SystemTray, "{raw}");
        }
        assert_eq!(parse_surface(Some("menubar")).unwrap(), SnapshotSurface::Menubar);
        assert_eq!(parse_surface(Some("menu")).unwrap(), SnapshotSurface::Menu);
        let err = parse_surface(Some("nope")).unwrap_err();
        assert_eq!(err.code(), "INVALID_ARGS");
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

    #[test]
    fn parse_clipboard_format_accepts_cli_serde_and_js_spellings() {
        assert_eq!(parse_clipboard_format(None).unwrap(), ClipboardFormat::Text);
        assert_eq!(parse_clipboard_format(Some("")).unwrap(), ClipboardFormat::Text);
        assert_eq!(parse_clipboard_format(Some("auto")).unwrap(), ClipboardFormat::Auto);
        for raw in ["text", "plain_text", "plaintext", "Text"] {
            assert_eq!(parse_clipboard_format(Some(raw)).unwrap(), ClipboardFormat::Text, "{raw}");
        }
        for raw in ["image", "png"] {
            assert_eq!(parse_clipboard_format(Some(raw)).unwrap(), ClipboardFormat::Image, "{raw}");
        }
        for raw in ["file-urls", "file_urls", "fileUrls", "fileurls"] {
            assert_eq!(parse_clipboard_format(Some(raw)).unwrap(), ClipboardFormat::FileUrls, "{raw}");
        }
        let err = parse_clipboard_format(Some("nope")).unwrap_err();
        assert_eq!(err.code(), "INVALID_ARGS");
    }

    #[test]
    fn oversized_timeouts_are_refused_before_any_work() {
        assert!(check_timeout(Some(MAX_OP_TIMEOUT_MS), "wait").is_ok());
        assert!(check_timeout(Some(MAX_OP_TIMEOUT_MS + 1), "wait").is_err());
        assert!(check_timeout(None, "wait").is_ok());
    }

    #[test]
    fn empty_snapshot_retries_once_with_forced_a11y() {
        let empty = json!({ "ref_count": 0, "snapshot_id": "s1" });
        let filled = json!({ "ref_count": 4, "snapshot_id": "s2" });
        let request = SnapshotRequest::default();
        assert!(snapshot_needs_forced_retry(&empty, &request));
        assert!(!snapshot_needs_forced_retry(&filled, &request));

        let already_forced = SnapshotRequest {
            force_electron_a11y: Some(true),
            ..request.clone()
        };
        assert!(!snapshot_needs_forced_retry(&empty, &already_forced));

        let delta = SnapshotRequest {
            since: Some("s1".into()),
            ..request
        };
        assert!(!snapshot_needs_forced_retry(&empty, &delta));
    }

    #[test]
    fn stale_ref_relocation_accepts_only_one_unique_ref() {
        let one = json!({
            "matches": [{ "ref_id": "@snew:e3", "role": "button", "name": "Send" }],
            "total_matches": 1,
            "truncated": false,
        });
        assert_eq!(
            unique_ref_from_find_response(&one).as_deref(),
            Some("@snew:e3")
        );

        let ambiguous = json!({
            "matches": [
                { "ref_id": "@snew:e3", "role": "button", "name": "Send" },
                { "ref_id": "@snew:e4", "role": "button", "name": "Send" },
            ],
            "total_matches": 2,
            "truncated": false,
        });
        assert_eq!(unique_ref_from_find_response(&ambiguous), None);

        let missing = json!({
            "matches": [{ "ref_id": null, "role": "text", "name": "Body" }],
            "total_matches": 1,
            "truncated": false,
        });
        assert_eq!(unique_ref_from_find_response(&missing), None);

        assert_eq!(
            unique_ref_from_find_response(&json!({ "count": 1 })),
            None
        );
    }
}
