//! Computer-use agent tools for the `builtin.computer` agent.
//!
//! Twenty-four tools over the same `logic::computer` ops a panel would call:
//! observe (`computer_snapshot`, `computer_find`, `computer_list_apps`,
//! `computer_list_windows`, `computer_list_displays`, `computer_status`,
//! `computer_wait`, `computer_list_notifications`), app lifecycle
//! (`computer_launch`, `computer_close_app`), act (`computer_click`,
//! `computer_type`, `computer_set_value`, `computer_form_action`,
//! `computer_key`, `computer_scroll`, `computer_focus_window`,
//! `computer_window`, `computer_hover`), notifications
//! (`computer_dismiss_notification`, `computer_dismiss_all_notifications`),
//! and clipboard (`computer_clipboard_get`, `computer_clipboard_set`,
//! `computer_clipboard_clear`), with the agent-desktop error contract — codes
//! like `STALE_REF`/`PERM_DENIED`/`APP_UNRESPONSIVE` ride the envelope with
//! their suggestion and recovery hint so the model can repair (re-snapshot on
//! a stale ref, surface the Accessibility grant on a denied one).
//!
//! ## Confirmation
//!
//! Every tool that touches the user's desktop beyond reading declares
//! `requires_confirmation = true` AND maps to `AgentCapability::Confirmation`
//! in [`definition`], so the chat path asks before the call and the
//! supervisor's `enforce_confirmation_policy` cannot dispatch it unapproved.
//! Reads (snapshot, find, lists, status, wait) are free — they never deliver
//! input.
//!
//! ## Device scope
//!
//! The tools carry NO identity: controlling the desktop is machine-scoped
//! state, not per-user data. The toolset exists wherever the lane compiles
//! and `supported()` answers true (feature `computer`, desktop only).

use crate::logic::computer::{self, supported};
use kawai_agent_contract::{
    AgentCapability, AgentCapabilities, AgentContext, AgentDefinition, ConfirmationPrompt,
};
use kawai_tools::{terr, ToolError, ToolSet};
use serde_json::{json, Value};

pub const ID: &str = "builtin.computer";

pub const SNAPSHOT_TOOL: &str = "computer_snapshot";
pub const FIND_TOOL: &str = "computer_find";
pub const CLICK_TOOL: &str = "computer_click";
pub const TYPE_TOOL: &str = "computer_type";
pub const SET_VALUE_TOOL: &str = "computer_set_value";
pub const FORM_ACTION_TOOL: &str = "computer_form_action";
pub const KEY_TOOL: &str = "computer_key";
pub const SCROLL_TOOL: &str = "computer_scroll";
pub const LIST_APPS_TOOL: &str = "computer_list_apps";
pub const LIST_WINDOWS_TOOL: &str = "computer_list_windows";
pub const LAUNCH_TOOL: &str = "computer_launch";
pub const CLOSE_APP_TOOL: &str = "computer_close_app";
pub const FOCUS_WINDOW_TOOL: &str = "computer_focus_window";
pub const WAIT_TOOL: &str = "computer_wait";
pub const STATUS_TOOL: &str = "computer_status";
pub const CLIPBOARD_GET_TOOL: &str = "computer_clipboard_get";
pub const CLIPBOARD_SET_TOOL: &str = "computer_clipboard_set";
pub const CLIPBOARD_CLEAR_TOOL: &str = "computer_clipboard_clear";
pub const WINDOW_TOOL: &str = "computer_window";
pub const LIST_DISPLAYS_TOOL: &str = "computer_list_displays";
pub const HOVER_TOOL: &str = "computer_hover";
pub const LIST_NOTIFICATIONS_TOOL: &str = "computer_list_notifications";
pub const DISMISS_NOTIFICATION_TOOL: &str = "computer_dismiss_notification";
pub const DISMISS_ALL_NOTIFICATIONS_TOOL: &str = "computer_dismiss_all_notifications";

const READ_ENVELOPE_NOTE: &str = "Envelope: flat `computer_*` object — `ok:false` carries the agent-desktop error `code` (STALE_REF, PERM_DENIED, APP_UNRESPONSIVE, …) plus `suggestion`/`recovery`; follow them.";

const LOOP_RULES: &str = "Loop: snapshot → act on ONE ref → observe the result with a fresh snapshot. Refs are snapshot-qualified (`@s8f3k2p9:e8`) and die with their snapshot. A ref action transparently re-identifies and retries ONCE on STALE_REF (success marks the envelope `auto_retried: true`); if STALE_REF still comes back, take a NEW snapshot and never reuse the old ref. On AMBIGUOUS_TARGET take a new snapshot too. Pass `app` to snapshot to scope the tree and keep it small; use `interactiveOnly: true` (default) when looking for something to act on. An empty snapshot of a Chromium/Electron app retries once with renderer accessibility forced.";

fn encode(value: &Value) -> Result<String, ToolError> {
    serde_json::to_string(value).map_err(|e| terr(format!("encode result: {e}")))
}

fn object_schema(properties: Value, required: &[&str]) -> Value {
    let mut schema = json!({ "type": "object", "properties": properties });
    if !required.is_empty() {
        schema["required"] = json!(required);
    }
    schema
}

// ── AgentTool impls ─────────────────────────────────────────────────────────
//
// One macro body: each tool is a thin adapter over the same-named
// `logic::computer` op — the envelope IS the op's flat `kind`-tagged value.

macro_rules! computer_tool {
    ($tool:ty, $name:ident, $kind:literal, $args:ty, description = $desc:expr, parameters = $params:expr, confirm = $confirm:expr, op = $op:expr) => {
        impl kawai_tools::AgentTool for $tool {
            const NAME: &'static str = $name;
            type Args = $args;
            type Output = String;
            type Error = ToolError;

            fn description(&self) -> String {
                $desc
            }

            fn parameters(&self) -> Value {
                $params
            }

            fn requires_confirmation(&self) -> bool {
                $confirm
            }

            async fn call(&self, arguments: Self::Args) -> Result<Self::Output, Self::Error> {
                // The op answers its envelope; only a lane-level failure
                // (worker join) becomes a synthetic INTERNAL envelope.
                match ($op)(arguments).await {
                    Ok(envelope) => encode(&envelope),
                    Err(message) => encode(&json!({
                        "kind": $kind,
                        "ok": false,
                        "command": $name,
                        "code": "INTERNAL",
                        "message": message,
                    })),
                }
            }
        }
    };
}

/// Observe: the accessibility tree of one app (or the frontmost target) as
/// JSON, every actionable element carrying a snapshot-qualified ref.
pub struct SnapshotTool;
computer_tool!(
    SnapshotTool,
    SNAPSHOT_TOOL,
    "computer_snapshot",
    computer::SnapshotRequest,
    description = "Take an accessibility-tree snapshot of one desktop app (or the frontmost target) as JSON. \
Every actionable element carries a snapshot-qualified ref (`@<snapshotId>:eN`) that the \
computer_click / computer_type / computer_set_value / computer_scroll tools consume. \
"
        .to_owned()
        + LOOP_RULES
        + READ_ENVELOPE_NOTE,
    parameters = object_schema(
        json!({
            "app": { "type": "string", "description": "Scope the snapshot to one app by name or pid (recommended — keeps the tree small). Omit for the frontmost target." },
            "windowId": { "type": "string", "description": "Snapshot one window of the app (id from computer_list_windows) instead of the app's frontmost window." },
            "interactiveOnly": { "type": "boolean", "description": "Only elements you can act on. Default true." },
            "compact": { "type": "boolean", "description": "Compact tree (no bounds, shorter roles) for dense apps." },
            "maxDepth": { "type": "integer", "description": "Limit the tree depth; map first with a small depth, then drill in with rootRef." },
            "rootRef": { "type": "string", "description": "Snapshot only the subtree under one ref from a previous snapshot." },
            "surface": { "type": "string", "description": "Surface to snapshot: window (default) | focused | menu | menubar | sheet | popover | alert | desktop | taskbar | system_tray | quick_settings | notification_center | toolbar | dock | spotlight | menu_bar_extras | system_tray_overflow | start_menu | action_center." },
            "skeleton": { "type": "boolean", "description": "Bounded topology skeleton (depth ≤ 3) for mapping a large app first; drill into a ref afterwards." },
            "includeBounds": { "type": "boolean", "description": "Include element bounds in the tree. Off by default." },
            "forceElectronA11y": { "type": "boolean", "description": "Assume Chromium renderer accessibility is already forced." },
            "since": { "type": "string", "description": "Return only what changed since this snapshot id of the same target." },
            "timeoutMs": { "type": "integer", "description": "Raise the settle budget for slow apps (a cold Chromium can need 10-25 s)." }
        }),
        &[]
    ),
    confirm = false,
    op = computer::snapshot
);

/// Observe: find elements by identity/state without taking a whole tree.
pub struct FindTool;
computer_tool!(
    FindTool,
    FIND_TOOL,
    "computer_find",
    computer::FindRequest,
    description = "Find elements matching identity and/or state filters and return actionable refs without taking a whole tree. \
Use this when you know what you are looking for (role/name/text/states); use computer_snapshot to understand an unknown UI. \
Result shaping: at most one of `count`, `first`, `last`, `nth`, or `limit`; default returns up to 50 matches. \
"
        .to_owned()
        + LOOP_RULES
        + READ_ENVELOPE_NOTE,
    parameters = object_schema(
        json!({
            "app": { "type": "string", "description": "Scope the search to one app by name or pid." },
            "windowId": { "type": "string", "description": "Scope to one window of the app." },
            "root": { "type": "string", "description": "Search only the subtree under one ref from a previous snapshot." },
            "surface": { "type": "string", "description": "Surface to search (window default; same names as computer_snapshot `surface`)." },
            "role": { "type": "string", "description": "Role filter, e.g. button, textfield, checkbox, menuitem." },
            "name": { "type": "string", "description": "Accessible name (label/title) filter." },
            "description": { "type": "string", "description": "Accessible description filter." },
            "nativeId": { "type": "string", "description": "Native identifier filter (DOM id, AX identifier)." },
            "value": { "type": "string", "description": "Value filter (e.g. current field text)." },
            "text": { "type": "string", "description": "Match text contained anywhere in the element." },
            "exact": { "type": "boolean", "description": "Require exact string matches instead of normalized substring matches. Default false." },
            "states": { "type": "array", "items": { "type": "string" }, "description": "State filters, e.g. [\"enabled\", \"checked=true\", \"focused=false\"]." },
            "count": { "type": "boolean", "description": "Return only the match count (mutually exclusive with the other shaping modes)." },
            "first": { "type": "boolean", "description": "Return only the first match." },
            "last": { "type": "boolean", "description": "Return only the last match." },
            "nth": { "type": "integer", "description": "Return only the nth match (0-based)." },
            "limit": { "type": "integer", "description": "Return at most this many matches (0 = all)." },
            "timeoutMs": { "type": "integer", "description": "Search budget in ms." }
        }),
        &[]
    ),
    confirm = false,
    op = computer::find
);

/// Observe: wait for a desktop condition (sleep, element, window, text, menu,
/// notification, surface, or event).
pub struct WaitTool;
computer_tool!(
    WaitTool,
    WAIT_TOOL,
    "computer_wait",
    computer::WaitRequest,
    description = "Wait for one desktop condition, bounded by `timeoutMs` (default 30000). Pick exactly ONE mode: \
`ms` sleep; `element` (+ optional predicate exists|enabled|visible|actionable|value, `value`, `action`); \
`window` (title contains text); `text` (+ optional `count`); `menu`, `menuClosed`, or `notification`; \
`surface` (any|popover|sheet|alert|menu); or `event` (window-opened|window-closed|app-launched|app-terminated|focus-changed|surface-appeared|surface-dismissed). \
Use it after an action that triggers async UI instead of blind polling. \
"
        .to_owned()
        + READ_ENVELOPE_NOTE,
    parameters = object_schema(
        json!({
            "app": { "type": "string", "description": "App scope for element/window/text/menu/surface/notification/event waits." },
            "windowId": { "type": "string", "description": "Window scope for text/menu/surface waits, or window filter for events." },
            "ms": { "type": "integer", "description": "Sleep mode: wait this many milliseconds." },
            "element": { "type": "string", "description": "Element mode: ref from a live snapshot to wait on." },
            "predicate": { "type": "string", "description": "Element predicate: exists | enabled | visible | actionable | value." },
            "value": { "type": "string", "description": "Expected value for the `value` predicate." },
            "action": { "type": "string", "description": "Action the element is expected to become actionable for (with predicate actionable)." },
            "window": { "type": "string", "description": "Window mode: wait for a window whose title contains this text." },
            "text": { "type": "string", "description": "Text mode: wait for this text to appear." },
            "count": { "type": "integer", "description": "Text mode: expected occurrence count." },
            "menu": { "type": "boolean", "description": "Wait for a menu to be open." },
            "menuClosed": { "type": "boolean", "description": "Wait for a menu to close." },
            "notification": { "type": "boolean", "description": "Wait for a new notification." },
            "surface": { "type": "string", "description": "Surface mode: any | popover | sheet | alert | menu." },
            "event": { "type": "string", "description": "Event mode: window-opened | window-closed | app-launched | app-terminated | focus-changed | surface-appeared | surface-dismissed." },
            "timeoutMs": { "type": "integer", "description": "Wait budget in ms (default 30000, max 80000)." }
        }),
        &[]
    ),
    confirm = false,
    op = computer::wait
);

/// Act: click / double-click / right-click one ref.
pub struct ClickTool;
computer_tool!(
    ClickTool,
    CLICK_TOOL,
    "computer_action",
    computer::ClickRequest,
    description = "Click one ref from a live computer_snapshot. `action`: \"click\" (default), \"double\", or \"right\". \
Headless by default — no pointer move, no focus steal. One click per call; observe afterwards with a new snapshot. \
"
        .to_owned()
        + LOOP_RULES
        + READ_ENVELOPE_NOTE,
    parameters = object_schema(
        json!({
            "refId": { "type": "string", "description": "Snapshot-qualified ref, e.g. @s8f3k2p9:e8." },
            "action": { "type": "string", "description": "click (default) | double | right." },
            "timeoutMs": { "type": "integer", "description": "Post-action wait budget in ms." }
        }),
        &["refId"]
    ),
    confirm = true,
    op = computer::click
);

/// Act: type text into one ref (a field, a search box, an editor).
pub struct TypeTool;
computer_tool!(
    TypeTool,
    TYPE_TOOL,
    "computer_action",
    computer::TypeRequest,
    description = "Type text into one ref from a live computer_snapshot (a field, a search box, an editor). \
Up to 10 000 characters; `intervalMs` types one keystroke unit per interval for apps that \
ignore pasted text. Verify the value with a fresh snapshot afterwards. \
"
        .to_owned()
        + LOOP_RULES
        + READ_ENVELOPE_NOTE,
    parameters = object_schema(
        json!({
            "refId": { "type": "string", "description": "Snapshot-qualified ref of the field." },
            "text": { "type": "string", "description": "The text to type, ≤ 10 000 chars." },
            "intervalMs": { "type": "integer", "description": "Optional keystroke interval (1-2000 ms) for keystroke-driven apps." },
            "timeoutMs": { "type": "integer", "description": "Post-action wait budget in ms." }
        }),
        &["refId", "text"]
    ),
    confirm = true,
    op = computer::type_text
);

/// Act: replace a field's value in one ref — the fast path for forms.
pub struct SetValueTool;
computer_tool!(
    SetValueTool,
    SET_VALUE_TOOL,
    "computer_action",
    computer::SetValueRequest,
    description = "Replace a field's value in one ref from a live computer_snapshot — the fast path for forms \
(preferred over typing long text). Verify the value with a fresh snapshot afterwards. \
"
        .to_owned()
        + LOOP_RULES
        + READ_ENVELOPE_NOTE,
    parameters = object_schema(
        json!({
            "refId": { "type": "string", "description": "Snapshot-qualified ref of the field." },
            "value": { "type": "string", "description": "The new value." },
            "timeoutMs": { "type": "integer", "description": "Post-action wait budget in ms." }
        }),
        &["refId", "value"]
    ),
    confirm = true,
    op = computer::set_value
);

/// Act: a semantic form action on one ref (select, check/uncheck, clear,
/// toggle, expand/collapse, focus).
pub struct FormActionTool;
computer_tool!(
    FormActionTool,
    FORM_ACTION_TOOL,
    "computer_action",
    computer::FormActionRequest,
    description = "Run a semantic form action on one ref from a live computer_snapshot: \
`select` (pick an option — requires `value`), `check`, `uncheck`, `clear`, `toggle`, `expand`, `collapse`, or `focus`. \
Prefer this over computer_click for checkboxes, switches, selects and disclosure triangles. One action per call; verify with a fresh snapshot afterwards. \
"
        .to_owned()
        + LOOP_RULES
        + READ_ENVELOPE_NOTE,
    parameters = object_schema(
        json!({
            "refId": { "type": "string", "description": "Snapshot-qualified ref of the element." },
            "action": { "type": "string", "enum": ["select", "check", "uncheck", "clear", "toggle", "expand", "collapse", "focus"], "description": "select | check | uncheck | clear | toggle | expand | collapse | focus." },
            "value": { "type": "string", "description": "Required for `select`: the option value to pick." },
            "timeoutMs": { "type": "integer", "description": "Post-action wait budget in ms." }
        }),
        &["refId", "action"]
    ),
    confirm = true,
    op = computer::form_action
);

/// Act: press a key combo (`cmd+s`, `ctrl+shift+t`, `escape`, …).
pub struct KeyTool;
computer_tool!(
    KeyTool,
    KEY_TOOL,
    "computer_action",
    computer::KeyRequest,
    description = "Press a key combo (`cmd+s`, `ctrl+shift+t`, `escape`, `enter`, `cmd+shift+p`) on the frontmost \
app, or name `app` / `windowId` to target a background app. Use escape to back out of menus and \
dialogs. One combo per call; observe afterwards. \
"
        .to_owned()
        + READ_ENVELOPE_NOTE,
    parameters = object_schema(
        json!({
            "combo": { "type": "string", "description": "The combo, e.g. cmd+s, ctrl+alt+delete, escape, enter, tab." },
            "app": { "type": "string", "description": "Target app by name or pid instead of the frontmost app." },
            "windowId": { "type": "string", "description": "Target one window (id from computer_list_windows)." }
        }),
        &["combo"]
    ),
    confirm = true,
    op = computer::key
);

/// Act: scroll inside one ref (a pane, a list, a page).
pub struct ScrollTool;
computer_tool!(
    ScrollTool,
    SCROLL_TOOL,
    "computer_action",
    computer::ScrollRequest,
    description = "Scroll inside one ref (a pane, a list, a page) from a live computer_snapshot. \
`direction` up|down|left|right, `amount` wheel clicks (default 3). \
"
        .to_owned()
        + LOOP_RULES
        + READ_ENVELOPE_NOTE,
    parameters = object_schema(
        json!({
            "refId": { "type": "string", "description": "Snapshot-qualified ref of the scrollable element." },
            "direction": { "type": "string", "description": "up | down | left | right." },
            "amount": { "type": "integer", "description": "Wheel clicks; default 3." },
            "timeoutMs": { "type": "integer", "description": "Post-action wait budget in ms." }
        }),
        &["refId", "direction"]
    ),
    confirm = true,
    op = computer::scroll
);

/// Observe: running apps the accessibility tree can address.
pub struct ListAppsTool;
computer_tool!(
    ListAppsTool,
    LIST_APPS_TOOL,
    "computer_apps",
    computer::AppsRequest,
    description = "List the running apps the accessibility tree can address (names + pids), optionally filtering \
by `app`. Call this before the first snapshot to learn the exact app names. \
"
        .to_owned()
        + READ_ENVELOPE_NOTE,
    parameters = object_schema(
        json!({
            "app": { "type": "string", "description": "Only apps matching this name or alias." },
            "timeoutMs": { "type": "integer", "description": "Inventory budget in ms." }
        }),
        &[]
    ),
    confirm = false,
    op = computer::list_apps
);

/// Observe: windows of one app (or all apps).
pub struct ListWindowsTool;
computer_tool!(
    ListWindowsTool,
    LIST_WINDOWS_TOOL,
    "computer_windows",
    computer::WindowsRequest,
    description = "List windows (ids, titles, bounds, state) of one `app` or of all apps. Use the ids for \
snapshot `windowId` and computer_focus_window. \
"
        .to_owned()
        + READ_ENVELOPE_NOTE,
    parameters = object_schema(
        json!({
            "app": { "type": "string", "description": "Only this app's windows." },
            "timeoutMs": { "type": "integer", "description": "Inventory budget in ms." }
        }),
        &[]
    ),
    confirm = false,
    op = computer::list_windows
);

/// Act: launch an app (or attach to a running instance).
pub struct LaunchTool;
computer_tool!(
    LaunchTool,
    LAUNCH_TOOL,
    "computer_launch",
    computer::LaunchRequest,
    description = "Launch a desktop app by name, alias, bundle id or pid, or attach to a running instance. \
Off by default `activate` is false — the launch stays headless and returns the launched pid/window facts; set `activate: true` only when the app must come to the front. \
After launching, use computer_wait (window/event) then computer_snapshot. \
"
        .to_owned()
        + LOOP_RULES
        + READ_ENVELOPE_NOTE,
    parameters = object_schema(
        json!({
            "app": { "type": "string", "description": "App name, alias, bundle id or pid to launch or attach to." },
            "args": { "type": "array", "items": { "type": "string" }, "description": "Command-line arguments passed to the launched app (order preserved)." },
            "env": { "type": "object", "additionalProperties": { "type": "string" }, "description": "Environment variables for the launched process." },
            "cwd": { "type": "string", "description": "Working directory for the launched process." },
            "attachIfRunning": { "type": "boolean", "description": "Attach to an already-running instance instead of failing. Default true." },
            "activate": { "type": "boolean", "description": "Bring the app to the front (steals focus). Default false." },
            "cdpPort": { "type": "integer", "description": "Expose the app's DevTools endpoint on this port (0 picks a free port)." },
            "timeoutMs": { "type": "integer", "description": "Upper bound in ms for the whole launch (default 30000)." }
        }),
        &["app"]
    ),
    confirm = true,
    op = computer::launch
);

/// Act: close one app (graceful by default; force terminates).
pub struct CloseAppTool;
computer_tool!(
    CloseAppTool,
    CLOSE_APP_TOOL,
    "computer_action",
    computer::CloseAppRequest,
    description = "Close one app. Graceful by default (the app may show a save dialog — check with computer_wait / computer_snapshot); \
`force: true` terminates and discards unsaved work. Protected system processes are refused. \
"
        .to_owned()
        + READ_ENVELOPE_NOTE,
    parameters = object_schema(
        json!({
            "app": { "type": "string", "description": "The app to close (name, alias, bundle id or pid)." },
            "windowId": { "type": "string", "description": "Close the one instance that owns this window when several run." },
            "force": { "type": "boolean", "description": "Terminate instead of quitting gracefully (discards unsaved work). Default false." }
        }),
        &["app"]
    ),
    confirm = true,
    op = computer::close_app
);

/// Act: bring one window forward. Steals the user's focus — confirmation-gated.
pub struct FocusWindowTool;
computer_tool!(
    FocusWindowTool,
    FOCUS_WINDOW_TOOL,
    "computer_action",
    computer::FocusRequest,
    description = "Bring one window forward (by windowId, app, or title). Steals the user's focus — call it only \
when the task needs the window in front (keystroke targets, screen visibility). \
"
        .to_owned()
        + READ_ENVELOPE_NOTE,
    parameters = object_schema(
        json!({
            "app": { "type": "string", "description": "The app to focus." },
            "windowId": { "type": "string", "description": "One exact window (id from computer_list_windows)." },
            "title": { "type": "string", "description": "Match a window by title." }
        }),
        &[]
    ),
    confirm = true,
    op = computer::focus_window
);

/// Act: minimize / maximize / restore / move / resize one window.
pub struct WindowTool;
computer_tool!(
    WindowTool,
    WINDOW_TOOL,
    "computer_action",
    computer::WindowOpRequest,
    description = "Change one window's state or geometry: `op` = minimize | maximize | restore | move | resize. \
Target it with `app` (and `windowId` when several windows of the app exist). `move` needs `x`/`y` (screen points, \
from computer_list_displays bounds); `resize` needs `width`/`height`. Minimizing or restoring the focused window \
moves the user's focus (approved here). Use it to make two apps visible side by side before moving data between them. \
"
        .to_owned()
        + READ_ENVELOPE_NOTE,
    parameters = object_schema(
        json!({
            "app": { "type": "string", "description": "The window's app (name, alias, bundle id or pid). Omit to target the frontmost window." },
            "windowId": { "type": "string", "description": "One exact window (id from computer_list_windows)." },
            "op": { "type": "string", "enum": ["minimize", "maximize", "restore", "move", "resize"], "description": "minimize | maximize | restore | move | resize." },
            "x": { "type": "number", "description": "move: target left edge in screen points." },
            "y": { "type": "number", "description": "move: target top edge in screen points." },
            "width": { "type": "number", "description": "resize: target width in points." },
            "height": { "type": "number", "description": "resize: target height in points." }
        }),
        &["op"]
    ),
    confirm = true,
    op = computer::window_op
);

/// Observe: the attached displays.
pub struct ListDisplaysTool;
computer_tool!(
    ListDisplaysTool,
    LIST_DISPLAYS_TOOL,
    "computer_displays",
    computer::DisplaysRequest,
    description = "List the displays attached to this machine (id, bounds, primary flag, scale) — the coordinate \
space computer_window move/resize and hover x/y use. \
"
        .to_owned()
        + READ_ENVELOPE_NOTE,
    parameters = object_schema(json!({}), &[]),
    confirm = false,
    op = computer::list_displays
);

/// Act: move the pointer over a ref (or point) to reveal hover-only UI.
pub struct HoverTool;
computer_tool!(
    HoverTool,
    HOVER_TOOL,
    "computer_action",
    computer::HoverRequest,
    description = "Move the pointer over one ref from a live snapshot (or an absolute screen point `x`/`y`) so \
hover-only UI appears — tooltips, menus that open on hover, row actions. Moves the cursor, so it is approved first. \
Follow with a fresh snapshot, then act on what appeared. \
"
        .to_owned()
        + LOOP_RULES
        + READ_ENVELOPE_NOTE,
    parameters = object_schema(
        json!({
            "refId": { "type": "string", "description": "Snapshot-qualified ref to hover." },
            "x": { "type": "number", "description": "Absolute screen x (with `y`) when no ref is given." },
            "y": { "type": "number", "description": "Absolute screen y (with `x`) when no ref is given." },
            "timeoutMs": { "type": "integer", "description": "Resolve budget in ms." }
        }),
        &[]
    ),
    confirm = true,
    op = computer::hover
);

/// Observe: the user's visible notifications.
pub struct ListNotificationsTool;
computer_tool!(
    ListNotificationsTool,
    LIST_NOTIFICATIONS_TOOL,
    "computer_notifications",
    computer::NotificationsRequest,
    description = "List the user's visible notifications (`index`, app, title, body, actions), optionally narrowed \
by `app`/`text`/`limit`. May briefly open Notification Center, which it closes again. Use the `index` with \
computer_dismiss_notification. \
"
        .to_owned()
        + READ_ENVELOPE_NOTE,
    parameters = object_schema(
        json!({
            "app": { "type": "string", "description": "Only this app's notifications." },
            "text": { "type": "string", "description": "Only notifications whose text matches." },
            "limit": { "type": "integer", "description": "At most this many." }
        }),
        &[]
    ),
    confirm = false,
    op = computer::list_notifications
);

/// Act: dismiss one notification.
pub struct DismissNotificationTool;
computer_tool!(
    DismissNotificationTool,
    DISMISS_NOTIFICATION_TOOL,
    "computer_notifications",
    computer::DismissNotificationRequest,
    description = "Dismiss one notification by its `index` from computer_list_notifications. Pass `expectedApp` / \
`expectedTitle` to refuse when the notification at that index changed since the listing (the safe default). \
"
        .to_owned()
        + READ_ENVELOPE_NOTE,
    parameters = object_schema(
        json!({
            "index": { "type": "integer", "description": "The notification index from computer_list_notifications." },
            "app": { "type": "string", "description": "Only consider this app's notifications when resolving the index." },
            "expectedApp": { "type": "string", "description": "Refuse unless the notification is from this app." },
            "expectedTitle": { "type": "string", "description": "Refuse unless the notification has this title." }
        }),
        &["index"]
    ),
    confirm = true,
    op = computer::dismiss_notification
);

/// Act: dismiss every visible notification.
pub struct DismissAllNotificationsTool;
computer_tool!(
    DismissAllNotificationsTool,
    DISMISS_ALL_NOTIFICATIONS_TOOL,
    "computer_notifications",
    computer::DismissAllNotificationsRequest,
    description = "Dismiss ALL visible notifications (optionally only one app's with `app`). This discards the \
user's notifications, so it is approved first; prefer computer_dismiss_notification for one. \
"
        .to_owned()
        + READ_ENVELOPE_NOTE,
    parameters = object_schema(
        json!({
            "app": { "type": "string", "description": "Only dismiss this app's notifications." }
        }),
        &[]
    ),
    confirm = true,
    op = computer::dismiss_all_notifications
);

/// Observe/transfer: read the system clipboard (text, file URLs, or an image).
pub struct ClipboardGetTool;
computer_tool!(
    ClipboardGetTool,
    CLIPBOARD_GET_TOOL,
    "computer_clipboard",
    computer::ClipboardGetRequest,
    description = "Read the system clipboard — the fast way to move data between apps. \
`format` \"text\" (default) returns the text; \"fileUrls\" returns copied file paths; \
\"image\" writes the copied image to a PNG and returns its path and dimensions \
(`out` picks the destination, otherwise a private temp/session path); \"auto\" lets the \
platform choose. Nothing on the clipboard answers `{type, found: false}`. \
The clipboard is the user's data and may hold passwords or private text: report only what \
the task asks for and never paste it into untrusted places. \
"
        .to_owned()
        + READ_ENVELOPE_NOTE,
    parameters = object_schema(
        json!({
            "format": { "type": "string", "enum": ["auto", "text", "image", "fileUrls"], "description": "Clipboard format to read: auto | text (default) | image | fileUrls." },
            "out": { "type": "string", "description": "Where to write an image result (PNG). Omit for the lane's private temp/session path." }
        }),
        &[]
    ),
    confirm = false,
    op = computer::clipboard_get
);

/// Act: replace the system clipboard with text, an image, or file URLs.
pub struct ClipboardSetTool;
computer_tool!(
    ClipboardSetTool,
    CLIPBOARD_SET_TOOL,
    "computer_clipboard",
    computer::ClipboardSetRequest,
    description = "Replace the system clipboard with new content — use it right before computer_key (`cmd+v`) \
to paste into an app. Provide ONE payload: `text` (plain text), `image` (path to a local PNG), \
or `fileUrls` (local file paths copied as file URLs). Precedence when several are set: \
fileUrls > image > text; with none set the clipboard is set to empty text. \
This overwrites whatever the user had on their clipboard — confirmation-gated. \
"
        .to_owned()
        + READ_ENVELOPE_NOTE,
    parameters = object_schema(
        json!({
            "text": { "type": "string", "description": "Plain text to put on the clipboard." },
            "image": { "type": "string", "description": "Path to a local PNG file to put on the clipboard." },
            "fileUrls": { "type": "array", "items": { "type": "string" }, "description": "Local file paths to put on the clipboard as file URLs." }
        }),
        &[]
    ),
    confirm = true,
    op = computer::clipboard_set
);

/// Act: empty the system clipboard.
pub struct ClipboardClearTool;
computer_tool!(
    ClipboardClearTool,
    CLIPBOARD_CLEAR_TOOL,
    "computer_clipboard",
    computer::ClipboardClearRequest,
    description = "Empty the system clipboard. Use it to wipe sensitive content you put there yourself \
or at the user's request — confirmation-gated because it discards whatever the user had copied. \
"
        .to_owned()
        + READ_ENVELOPE_NOTE,
    parameters = object_schema(json!({}), &[]),
    confirm = true,
    op = computer::clipboard_clear
);

/// Observe: the lane's runtime + permission state. Call this first when an
/// action answers `PERM_DENIED` — the Accessibility grant is the usual cause.
pub struct StatusTool;

impl kawai_tools::AgentTool for StatusTool {
    const NAME: &'static str = STATUS_TOOL;
    type Args = ();
    type Output = String;
    type Error = ToolError;

    fn description(&self) -> String {
        "Report the computer lane's runtime + permission state (accessibility, screen recording, \
automation). Call this FIRST when an action answers PERM_DENIED — on macOS the usual cause is \
a missing Accessibility grant, which only the user can give in System Settings. \
"
        .to_owned()
            + READ_ENVELOPE_NOTE
    }

    fn parameters(&self) -> Value {
        object_schema(json!({}), &[])
    }

    async fn call(&self, _arguments: ()) -> Result<Self::Output, Self::Error> {
        match computer::status().await {
            Ok(envelope) => encode(&envelope),
            Err(message) => encode(&json!({
                "kind": "computer_status",
                "ok": false,
                "command": "status",
                "code": "INTERNAL",
                "message": message,
            })),
        }
    }
}

// ── Toolset ─────────────────────────────────────────────────────────────────

fn build() -> ToolSet {
    let mut set = ToolSet::default();
    set.add_tool(SnapshotTool);
    set.add_tool(FindTool);
    set.add_tool(ListAppsTool);
    set.add_tool(ListWindowsTool);
    set.add_tool(StatusTool);
    set.add_tool(WaitTool);
    set.add_tool(LaunchTool);
    set.add_tool(CloseAppTool);
    set.add_tool(ClickTool);
    set.add_tool(TypeTool);
    set.add_tool(SetValueTool);
    set.add_tool(FormActionTool);
    set.add_tool(KeyTool);
    set.add_tool(ScrollTool);
    set.add_tool(FocusWindowTool);
    set.add_tool(WindowTool);
    set.add_tool(ListDisplaysTool);
    set.add_tool(HoverTool);
    set.add_tool(ListNotificationsTool);
    set.add_tool(DismissNotificationTool);
    set.add_tool(DismissAllNotificationsTool);
    set.add_tool(ClipboardGetTool);
    set.add_tool(ClipboardSetTool);
    set.add_tool(ClipboardClearTool);
    set
}

/// The computer tools for one user. The lane is device-scoped, so identity
/// does not gate it — only the runtime does (`supported()`).
pub fn toolset(_user_id: &str) -> Option<ToolSet> {
    if !supported() {
        return None;
    }
    Some(build())
}

/// The toolset for the SHARED planner tool catalog, with stub identity. The
/// catalog is global curation, so the runtime gate must not gate the BUILD.
pub fn catalog_toolset() -> ToolSet {
    build()
}

/// Whether a model-emitted tool name belongs to this lane (the capability /
/// confirmation resolvers and future consumers use it).
pub fn is_tool(tool: &str) -> bool {
    matches!(
        tool,
        SNAPSHOT_TOOL
            | FIND_TOOL
            | CLICK_TOOL
            | TYPE_TOOL
            | SET_VALUE_TOOL
            | FORM_ACTION_TOOL
            | KEY_TOOL
            | SCROLL_TOOL
            | LIST_APPS_TOOL
            | LIST_WINDOWS_TOOL
            | LAUNCH_TOOL
            | CLOSE_APP_TOOL
            | FOCUS_WINDOW_TOOL
            | WINDOW_TOOL
            | LIST_DISPLAYS_TOOL
            | HOVER_TOOL
            | LIST_NOTIFICATIONS_TOOL
            | DISMISS_NOTIFICATION_TOOL
            | DISMISS_ALL_NOTIFICATIONS_TOOL
            | WAIT_TOOL
            | STATUS_TOOL
            | CLIPBOARD_GET_TOOL
            | CLIPBOARD_SET_TOOL
            | CLIPBOARD_CLEAR_TOOL
    )
}

/// The mutating set — everything that delivers input to the user's desktop
/// or changes app lifecycle state.
fn is_mutating(tool: &str) -> bool {
    matches!(
        tool,
        CLICK_TOOL
            | TYPE_TOOL
            | SET_VALUE_TOOL
            | FORM_ACTION_TOOL
            | KEY_TOOL
            | SCROLL_TOOL
            | FOCUS_WINDOW_TOOL
            | LAUNCH_TOOL
            | CLOSE_APP_TOOL
            | CLIPBOARD_SET_TOOL
            | CLIPBOARD_CLEAR_TOOL
            | WINDOW_TOOL
            | HOVER_TOOL
            | DISMISS_NOTIFICATION_TOOL
            | DISMISS_ALL_NOTIFICATIONS_TOOL
    )
}

// ── Confirmation prompts ────────────────────────────────────────────────────

/// The pre-dispatch prompt for a mutating tool call. Indonesian, quoting the
/// actual target so the user can judge the blast radius in one glance.
pub fn confirmation(tool: &str, args: &Value) -> Option<ConfirmationPrompt> {
    if !is_mutating(tool) {
        return None;
    }
    if tool == CLIPBOARD_SET_TOOL {
        let urls = args.get("fileUrls").and_then(Value::as_array);
        let preview = if let Some(urls) = urls.filter(|urls| !urls.is_empty()) {
            let names: Vec<&str> = urls
                .iter()
                .filter_map(Value::as_str)
                .take(3)
                .collect();
            let more = urls.len().saturating_sub(names.len());
            let joined = names.join(", ");
            if more > 0 {
                format!("{} file ({joined} dan {more} lainnya)", urls.len())
            } else {
                format!("{} file ({joined})", urls.len())
            }
        } else if let Some(image) = args.get("image").and_then(Value::as_str) {
            format!("gambar {image}")
        } else if let Some(text) = args.get("text").and_then(Value::as_str) {
            let mut excerpt: String = text.chars().take(60).collect();
            if text.chars().count() > 60 {
                excerpt.push('…');
            }
            format!("teks \"{excerpt}\"")
        } else {
            "teks kosong".to_string()
        };
        return Some(ConfirmationPrompt {
            prompt: format!(
                "Agent ingin menimpa clipboard kamu dengan {preview}. Izinkan aksi ini?"
            ),
            accept_text: "Ya, timpa clipboard.".to_string(),
            decline_text: "Batal, jangan ubah clipboard.".to_string(),
        });
    }
    if tool == CLIPBOARD_CLEAR_TOOL {
        return Some(ConfirmationPrompt {
            prompt: "Agent ingin mengosongkan clipboard kamu. Izinkan aksi ini?".to_string(),
            accept_text: "Ya, kosongkan clipboard.".to_string(),
            decline_text: "Batal, jangan ubah clipboard.".to_string(),
        });
    }
    if tool == WINDOW_TOOL {
        let op = args.get("op").and_then(Value::as_str).unwrap_or("op");
        let target = args
            .get("app")
            .and_then(Value::as_str)
            .map(|a| format!(" jendela {a}"))
            .or_else(|| {
                args.get("windowId")
                    .and_then(Value::as_str)
                    .map(|w| format!(" jendela {w}"))
            })
            .unwrap_or_else(|| " jendela yang aktif".to_string());
        return Some(ConfirmationPrompt {
            prompt: format!(
                "Agent ingin menjalankan `{op}` pada{target} di desktop kamu. Izinkan aksi ini?"
            ),
            accept_text: format!("Ya, jalankan {op}."),
            decline_text: "Batal, jangan ubah jendela.".to_string(),
        });
    }
    if tool == DISMISS_NOTIFICATION_TOOL {
        let index = args.get("index").and_then(Value::as_u64).unwrap_or(0);
        let title = args
            .get("expectedTitle")
            .and_then(Value::as_str)
            .map(|t| format!(" \"{t}\""))
            .unwrap_or_default();
        return Some(ConfirmationPrompt {
            prompt: format!("Agent ingin menutup notifikasi #{index}{title} kamu. Izinkan aksi ini?"),
            accept_text: "Ya, tutup notifikasi.".to_string(),
            decline_text: "Batal, biarkan notifikasi.".to_string(),
        });
    }
    if tool == DISMISS_ALL_NOTIFICATIONS_TOOL {
        let app = args
            .get("app")
            .and_then(Value::as_str)
            .map(|a| format!(" dari {a}"))
            .unwrap_or_default();
        return Some(ConfirmationPrompt {
            prompt: format!("Agent ingin menutup SEMUA notifikasi{app} kamu. Izinkan aksi ini?"),
            accept_text: "Ya, tutup semua notifikasi.".to_string(),
            decline_text: "Batal, biarkan notifikasi.".to_string(),
        });
    }
    let app_arg = args.get("app").and_then(Value::as_str);
    let (target, app_suffix) = if let Some(r) = args.get("refId").and_then(Value::as_str) {
        let value_suffix = if tool == FORM_ACTION_TOOL {
            args.get("value")
                .and_then(Value::as_str)
                .map(|v| format!(" dengan nilai {v}"))
                .unwrap_or_default()
        } else {
            String::new()
        };
        let suffix = app_arg
            .map(|a| format!(" di {a}"))
            .unwrap_or_default();
        (format!("elemen {r}{value_suffix}"), suffix)
    } else if let Some(combo) = args.get("combo").and_then(Value::as_str) {
        let suffix = app_arg
            .map(|a| format!(" di {a}"))
            .unwrap_or_default();
        (format!("combo {combo}"), suffix)
    } else if let (Some(x), Some(y)) = (
        args.get("x").and_then(Value::as_f64),
        args.get("y").and_then(Value::as_f64),
    ) {
        (format!("koordinat {x},{y}"), String::new())
    } else if let Some(app) = app_arg {
        (format!("aplikasi {app}"), String::new())
    } else {
        ("target yang diminta".to_string(), String::new())
    };
    let force = args.get("force").and_then(Value::as_bool).unwrap_or(false);
    let what = match tool {
        CLICK_TOOL => ("klik", "klik"),
        TYPE_TOOL => ("mengetik teks", "ketik"),
        SET_VALUE_TOOL => ("mengisi nilai field", "isi field"),
        FORM_ACTION_TOOL => ("menjalankan aksi form", "jalankan aksi form"),
        KEY_TOOL => ("menekan tombol", "tekan tombol"),
        SCROLL_TOOL => ("scroll", "scroll"),
        HOVER_TOOL => ("menggerakkan kursor ke atas", "arahkan kursor"),
        FOCUS_WINDOW_TOOL => ("membawa window ke depan", "fokuskan window"),
        LAUNCH_TOOL => ("meluncurkan aplikasi", "luncurkan aplikasi"),
        CLOSE_APP_TOOL if force => ("menutup paksa aplikasi", "tutup paksa aplikasi"),
        CLOSE_APP_TOOL => ("menutup aplikasi", "tutup aplikasi"),
        _ => return None,
    };
    Some(ConfirmationPrompt {
        prompt: format!(
            "Agent ingin {action} pada {target}{app_suffix} di desktop kamu. Izinkan aksi ini?",
            action = what.0
        ),
        accept_text: format!("Ya, {}.", what.1),
        decline_text: "Batal, jangan jalankan aksi.".to_string(),
    })
}

// ── Agent definition ────────────────────────────────────────────────────────

const PERSONA: &str = r#"You are kawai's computer-use agent: you operate real desktop apps on the user's machine through the OS accessibility tree — never screenshots, never pixel matching.

Rules:
1. Observe before acting. computer_snapshot (scoped with `app`) is your eyes; computer_find answers a targeted lookup (role/name/text/states) without dumping a tree; computer_list_apps / computer_list_windows find exact names and ids. For a huge app map first with `skeleton: true` / small `maxDepth`, then drill in with `rootRef` or use `find`.
2. ONE action per call, then observe the result. Use a FRESH snapshot (or `find`) to verify; after an action that triggers async UI (loading, opening a window/menu), use computer_wait (window/event/element/text) instead of blind polling. Never batch actions you have not verified.
3. Refs are snapshot-qualified (`@<snapshotId>:eN`) and die with their snapshot. An action op retries once automatically on STALE_REF by re-identifying the element (a successful retry carries `auto_retried: true`); if STALE_REF STILL returns, take a new snapshot — never retry an old ref yourself. For AMBIGUOUS_TARGET take a new snapshot too; it lists candidate window ids, pass one via windowId.
4. Prefer computer_set_value for form fields, computer_type for free text, computer_click for buttons and menus, computer_form_action for checkboxes/switches/selects/disclosures (select needs `value`), and computer_key (escape!) to back out of dialogs.
5. The user's desktop is their territory: perform only actions the task implies, prefer scoped targets over stealing focus (computer_focus_window / `activate` only when keystrokes or visibility need it), and never close apps or destroy user data unless explicitly asked. Launch apps with computer_launch (attach to a running instance by default) and wait for a window before snapshotting them; close with computer_close_app graceful first, `force` only when the task demands it.
6. Clipboard: computer_clipboard_get reads text/file URLs/an image from the user's clipboard (free); computer_clipboard_set and computer_clipboard_clear overwrite it (confirmation-gated). Use set + computer_key (`cmd+v` / `ctrl+v`) to move text between apps when typing is impractical; clear content you placed once it is no longer needed. Clipboard content is the user's private data — never paste secrets or unrelated clipboard text into apps, messages or files.
7. On PERM_DENIED call computer_status and tell the user exactly which grant (Accessibility / Screen Recording) is missing — it is a System Settings action only they can take.
8. Windows: computer_list_windows names them, computer_list_displays gives the screen coordinate space, and computer_window minimizes/maximizes/restores/moves/resizes one. Arrange two apps side by side before moving data between them; minimize only windows the task is done with (it can move the user's focus).
9. Notifications: computer_list_notifications reads them (index + app + title + body), computer_dismiss_notification closes ONE by index with an identity guard, computer_dismiss_all_notifications clears them all. Dismissing discards what the user may not have read yet: do it only when asked, and never dismiss a notification you did not just report.
10. Hover-only UI (tooltips, menus that open on hover, row actions) is reached with computer_hover on a ref or point, then a fresh snapshot.
11. Report what you OBSERVED (element names, values, states), not what you assume. If the tree does not show what you need, say so and name the app whose accessibility is incomplete."#;

/// The definition's own builder — the registry overrides it with the
/// runtime-tool-augmented variant (`agent_registry::computer_tools_for_supervisor`),
/// the same way the generator's is overridden.
fn build_tools(context: &AgentContext<'_>, _remote_configured: bool) -> Option<ToolSet> {
    toolset(context.user_id)
}

/// Return the built-in Computer definition.
pub fn definition() -> AgentDefinition {
    AgentDefinition {
        id: ID,
        name: "Computer",
        description: "Operate the user's desktop apps through the OS accessibility tree: read the UI as structured snapshots, click, type, and verify — headless and ref-based.",
        tools: true,
        enabled: true,
        persona: PERSONA,
        build_tools,
        capabilities: AgentCapabilities {
            cloud_writer: false,
            document_drafter: false,
            needs_confirmation: true,
            knowledge_summary: false,
        },
        capability_for_tool: |tool| {
            if is_mutating(tool) {
                Some(AgentCapability::Confirmation)
            } else {
                None
            }
        },
        confirmation_for_tool: confirmation,
        summary_directive: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kawai_tools::AgentTool;

    #[test]
    fn every_tool_is_registered_and_named_once() {
        let set = build();
        let names: Vec<&str> = set
            .get_tool_definitions()
            .iter()
            .map(|d| d.name.as_str())
            .collect();
        for expected in [
            SNAPSHOT_TOOL,
            FIND_TOOL,
            CLICK_TOOL,
            TYPE_TOOL,
            SET_VALUE_TOOL,
            FORM_ACTION_TOOL,
            KEY_TOOL,
            SCROLL_TOOL,
            LIST_APPS_TOOL,
            LIST_WINDOWS_TOOL,
            LAUNCH_TOOL,
            CLOSE_APP_TOOL,
            FOCUS_WINDOW_TOOL,
            WAIT_TOOL,
            STATUS_TOOL,
            CLIPBOARD_GET_TOOL,
            CLIPBOARD_SET_TOOL,
            CLIPBOARD_CLEAR_TOOL,
            WINDOW_TOOL,
            LIST_DISPLAYS_TOOL,
            HOVER_TOOL,
            LIST_NOTIFICATIONS_TOOL,
            DISMISS_NOTIFICATION_TOOL,
            DISMISS_ALL_NOTIFICATIONS_TOOL,
        ] {
            assert!(
                names.contains(&expected),
                "{expected} missing from the computer toolset"
            );
        }
        assert_eq!(names.len(), 24, "no duplicate or stray tools");
        assert_eq!(
            names.len(),
            names.iter().collect::<std::collections::HashSet<_>>().len()
        );
    }

    #[test]
    fn mutating_tools_require_confirmation_reads_do_not() {
        assert!(ClickTool.requires_confirmation());
        assert!(TypeTool.requires_confirmation());
        assert!(SetValueTool.requires_confirmation());
        assert!(FormActionTool.requires_confirmation());
        assert!(KeyTool.requires_confirmation());
        assert!(ScrollTool.requires_confirmation());
        assert!(FocusWindowTool.requires_confirmation());
        assert!(LaunchTool.requires_confirmation());
        assert!(CloseAppTool.requires_confirmation());
        assert!(ClipboardSetTool.requires_confirmation());
        assert!(ClipboardClearTool.requires_confirmation());
        assert!(WindowTool.requires_confirmation());
        assert!(HoverTool.requires_confirmation());
        assert!(DismissNotificationTool.requires_confirmation());
        assert!(DismissAllNotificationsTool.requires_confirmation());
        assert!(!SnapshotTool.requires_confirmation());
        assert!(!FindTool.requires_confirmation());
        assert!(!ListAppsTool.requires_confirmation());
        assert!(!ListWindowsTool.requires_confirmation());
        assert!(!WaitTool.requires_confirmation());
        assert!(!StatusTool.requires_confirmation());
        assert!(!ClipboardGetTool.requires_confirmation());
        assert!(!ListDisplaysTool.requires_confirmation());
        assert!(!ListNotificationsTool.requires_confirmation());
    }

    #[test]
    fn confirmation_prompts_quote_the_target() {
        let prompt = confirmation(CLICK_TOOL, &json!({ "refId": "@s8f3k2p9:e8" }))
            .expect("click is mutating");
        assert!(prompt.prompt.contains("@s8f3k2p9:e8"), "{}", prompt.prompt);

        let prompt = confirmation(KEY_TOOL, &json!({ "combo": "cmd+s", "app": "Finder" }))
            .expect("key is mutating");
        assert!(prompt.prompt.contains("cmd+s"), "{}", prompt.prompt);
        assert!(prompt.prompt.contains("Finder"), "{}", prompt.prompt);

        let prompt = confirmation(FOCUS_WINDOW_TOOL, &json!({ "app": "Slack" }))
            .expect("focus is mutating");
        assert!(prompt.prompt.contains("Slack"), "{}", prompt.prompt);

        let prompt = confirmation(
            FORM_ACTION_TOOL,
            &json!({ "refId": "@s1:e2", "action": "select", "value": "ID" }),
        )
        .expect("form action is mutating");
        assert!(prompt.prompt.contains("@s1:e2"), "{}", prompt.prompt);
        assert!(prompt.prompt.contains("ID"), "{}", prompt.prompt);

        let prompt = confirmation(LAUNCH_TOOL, &json!({ "app": "Safari" }))
            .expect("launch is mutating");
        assert!(prompt.prompt.contains("Safari"), "{}", prompt.prompt);

        let prompt = confirmation(CLOSE_APP_TOOL, &json!({ "app": "Notes", "force": true }))
            .expect("close is mutating");
        assert!(prompt.prompt.contains("Notes"), "{}", prompt.prompt);
        assert!(prompt.prompt.contains("paksa"), "{}", prompt.prompt);

        let prompt = confirmation(CLIPBOARD_SET_TOOL, &json!({ "text": "hello world" }))
            .expect("clipboard set is mutating");
        assert!(prompt.prompt.contains("hello world"), "{}", prompt.prompt);
        assert!(prompt.prompt.contains("clipboard"), "{}", prompt.prompt);

        let prompt = confirmation(
            CLIPBOARD_SET_TOOL,
            &json!({ "image": "/tmp/shot.png" }),
        )
        .expect("clipboard set is mutating");
        assert!(prompt.prompt.contains("/tmp/shot.png"), "{}", prompt.prompt);

        let prompt = confirmation(
            CLIPBOARD_SET_TOOL,
            &json!({ "fileUrls": ["/tmp/a.pdf", "/tmp/b.pdf"] }),
        )
        .expect("clipboard set is mutating");
        assert!(prompt.prompt.contains("/tmp/a.pdf"), "{}", prompt.prompt);
        assert!(prompt.prompt.contains("/tmp/b.pdf"), "{}", prompt.prompt);

        let prompt = confirmation(CLIPBOARD_CLEAR_TOOL, &json!({}))
            .expect("clipboard clear is mutating");
        assert!(prompt.prompt.contains("clipboard"), "{}", prompt.prompt);

        let prompt = confirmation(WINDOW_TOOL, &json!({ "op": "minimize", "app": "Slack" }))
            .expect("window op is mutating");
        assert!(prompt.prompt.contains("minimize"), "{}", prompt.prompt);
        assert!(prompt.prompt.contains("Slack"), "{}", prompt.prompt);

        let prompt = confirmation(HOVER_TOOL, &json!({ "x": 120.0, "y": 40.0 }))
            .expect("hover moves the cursor");
        assert!(prompt.prompt.contains("120,40"), "{}", prompt.prompt);

        let prompt = confirmation(DISMISS_NOTIFICATION_TOOL, &json!({ "index": 3, "expectedTitle": "Build" }))
            .expect("dismiss is mutating");
        assert!(prompt.prompt.contains("#3"), "{}", prompt.prompt);
        assert!(prompt.prompt.contains("Build"), "{}", prompt.prompt);

        let prompt = confirmation(DISMISS_ALL_NOTIFICATIONS_TOOL, &json!({}))
            .expect("dismiss all is mutating");
        assert!(prompt.prompt.contains("SEMUA"), "{}", prompt.prompt);

        assert!(confirmation(SNAPSHOT_TOOL, &json!({})).is_none());
        assert!(confirmation(FIND_TOOL, &json!({})).is_none());
        assert!(confirmation(WAIT_TOOL, &json!({})).is_none());
        assert!(confirmation(CLIPBOARD_GET_TOOL, &json!({})).is_none());
        assert!(confirmation(LIST_DISPLAYS_TOOL, &json!({})).is_none());
        assert!(confirmation(LIST_NOTIFICATIONS_TOOL, &json!({})).is_none());
        assert!(confirmation("unknown", &json!({})).is_none());
    }

    #[test]
    fn capability_mapping_matches_the_mutating_set() {
        let definition = definition();
        assert_eq!(definition.id, ID);
        assert!(definition.capabilities.needs_confirmation);
        for tool in [
            CLICK_TOOL,
            TYPE_TOOL,
            SET_VALUE_TOOL,
            FORM_ACTION_TOOL,
            KEY_TOOL,
            SCROLL_TOOL,
            FOCUS_WINDOW_TOOL,
            LAUNCH_TOOL,
            CLOSE_APP_TOOL,
            CLIPBOARD_SET_TOOL,
            CLIPBOARD_CLEAR_TOOL,
            WINDOW_TOOL,
            HOVER_TOOL,
            DISMISS_NOTIFICATION_TOOL,
            DISMISS_ALL_NOTIFICATIONS_TOOL,
        ] {
            assert_eq!(
                (definition.capability_for_tool)(tool),
                Some(AgentCapability::Confirmation),
                "{tool} must map to Confirmation"
            );
        }
        for tool in [
            SNAPSHOT_TOOL,
            FIND_TOOL,
            LIST_APPS_TOOL,
            LIST_WINDOWS_TOOL,
            WAIT_TOOL,
            STATUS_TOOL,
            CLIPBOARD_GET_TOOL,
            LIST_DISPLAYS_TOOL,
            LIST_NOTIFICATIONS_TOOL,
        ] {
            assert_eq!((definition.capability_for_tool)(tool), None);
        }
    }

    #[test]
    fn schemas_carry_required_fields() {
        let click = ClickTool.parameters();
        assert_eq!(click["required"], json!(["refId"]));
        let key = KeyTool.parameters();
        assert_eq!(key["required"], json!(["combo"]));
        assert!(SnapshotTool.parameters()["properties"]["app"].is_object());
        assert!(SnapshotTool.parameters()["properties"]["surface"].is_object());
        assert!(SnapshotTool.parameters()["properties"]["skeleton"].is_object());
        let launch = LaunchTool.parameters();
        assert_eq!(launch["required"], json!(["app"]));
        let close = CloseAppTool.parameters();
        assert_eq!(close["required"], json!(["app"]));
        let form = FormActionTool.parameters();
        assert_eq!(form["required"], json!(["refId", "action"]));
        assert!(form["properties"]["action"]["enum"].is_array());
        assert!(FindTool.parameters()["properties"]["states"].is_object());
        assert!(WaitTool.parameters()["properties"]["timeoutMs"].is_object());
        assert!(ClipboardGetTool.parameters()["properties"]["format"]["enum"].is_array());
        assert!(ClipboardSetTool.parameters()["properties"]["fileUrls"].is_object());
        assert!(ClipboardClearTool.parameters()["properties"].is_object());
        let window = WindowTool.parameters();
        assert_eq!(window["required"], json!(["op"]));
        assert!(window["properties"]["op"]["enum"].is_array());
        assert!(window["properties"]["windowId"].is_object());
        assert!(ListDisplaysTool.parameters()["properties"].is_object());
        assert!(HoverTool.parameters()["properties"]["refId"].is_object());
        assert!(ListNotificationsTool.parameters()["properties"]["limit"].is_object());
        let dismiss = DismissNotificationTool.parameters();
        assert_eq!(dismiss["required"], json!(["index"]));
        assert!(dismiss["properties"]["expectedTitle"].is_object());
        assert!(DismissAllNotificationsTool.parameters()["properties"]["app"].is_object());
    }

    #[tokio::test]
    async fn status_tool_answers_an_envelope_with_permission_state() {
        if !supported() {
            return; // lane off in this build — the gate test above covers it
        }
        let body = StatusTool
            .call(())
            .await
            .expect("status never errors — the envelope carries failures");
        let parsed: Value = serde_json::from_str(&body).expect("status body is JSON");
        // The JSON paths the status card renders (tool-renderers/computer.tsx).
        assert_eq!(parsed["kind"], "computer_status");
        assert_eq!(parsed["ok"], true);
        assert_eq!(parsed["supported"], true);
        for key in ["accessibility", "screenRecording", "automation"] {
            assert!(
                parsed[key]["state"].is_string(),
                "{key} must carry a permission state for the status card"
            );
        }
        assert!(parsed["platform"].is_string());
        assert!(parsed["session"].as_str().unwrap_or("").starts_with("kawai-"));
    }

    #[test]
    fn toolset_follows_the_runtime_gate() {
        // Same predicate the ops read — None where the lane is off, and on a
        // desktop build the full set builds.
        let set = toolset("someone@test.local");
        if supported() {
            assert!(set.is_some());
        } else {
            assert!(set.is_none());
        }
        // The catalog build never gates on runtime state.
        assert_eq!(catalog_toolset().get_tool_definitions().len(), 24);
    }
}
