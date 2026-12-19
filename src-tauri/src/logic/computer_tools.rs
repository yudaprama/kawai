//! Computer-use agent tools for the `builtin.computer` agent.
//!
//! Ten tools over the same `logic::computer` ops a future panel would call:
//! observe (`computer_snapshot`, `computer_list_apps`, `computer_list_windows`,
//! `computer_status`), act (`computer_click`, `computer_type`,
//! `computer_set_value`, `computer_key`, `computer_scroll`, and
//! `computer_focus_window`), with the agent-desktop error contract — codes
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
//! Reads (snapshot, lists, status) are free — they never deliver input.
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
pub const CLICK_TOOL: &str = "computer_click";
pub const TYPE_TOOL: &str = "computer_type";
pub const SET_VALUE_TOOL: &str = "computer_set_value";
pub const KEY_TOOL: &str = "computer_key";
pub const SCROLL_TOOL: &str = "computer_scroll";
pub const LIST_APPS_TOOL: &str = "computer_list_apps";
pub const LIST_WINDOWS_TOOL: &str = "computer_list_windows";
pub const FOCUS_WINDOW_TOOL: &str = "computer_focus_window";
pub const STATUS_TOOL: &str = "computer_status";

const READ_ENVELOPE_NOTE: &str = "Envelope: flat `computer_*` object — `ok:false` carries the agent-desktop error `code` (STALE_REF, PERM_DENIED, APP_UNRESPONSIVE, …) plus `suggestion`/`recovery`; follow them.";

const LOOP_RULES: &str = "Loop: snapshot → act on ONE ref → observe the result with a fresh snapshot. Refs are snapshot-qualified (`@s8f3k2p9:e8`) and die with their snapshot: on STALE_REF or AMBIGUOUS_TARGET take a NEW snapshot and never reuse the old ref. Pass `app` to snapshot to scope the tree and keep it small; use `interactiveOnly: true` (default) when looking for something to act on.";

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
            "timeoutMs": { "type": "integer", "description": "Raise the settle budget for slow apps (a cold Chromium can need 10-25 s)." }
        }),
        &[]
    ),
    confirm = false,
    op = computer::snapshot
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
    set.add_tool(ClickTool);
    set.add_tool(TypeTool);
    set.add_tool(SetValueTool);
    set.add_tool(KeyTool);
    set.add_tool(ScrollTool);
    set.add_tool(ListAppsTool);
    set.add_tool(ListWindowsTool);
    set.add_tool(FocusWindowTool);
    set.add_tool(StatusTool);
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
            | CLICK_TOOL
            | TYPE_TOOL
            | SET_VALUE_TOOL
            | KEY_TOOL
            | SCROLL_TOOL
            | LIST_APPS_TOOL
            | LIST_WINDOWS_TOOL
            | FOCUS_WINDOW_TOOL
            | STATUS_TOOL
    )
}

/// The mutating set — everything that delivers input to the user's desktop.
fn is_mutating(tool: &str) -> bool {
    matches!(
        tool,
        CLICK_TOOL | TYPE_TOOL | SET_VALUE_TOOL | KEY_TOOL | SCROLL_TOOL | FOCUS_WINDOW_TOOL
    )
}

// ── Confirmation prompts ────────────────────────────────────────────────────

/// The pre-dispatch prompt for a mutating tool call. Indonesian, quoting the
/// actual target so the user can judge the blast radius in one glance.
pub fn confirmation(tool: &str, args: &Value) -> Option<ConfirmationPrompt> {
    if !is_mutating(tool) {
        return None;
    }
    let target = args
        .get("refId")
        .and_then(Value::as_str)
        .map(|r| format!("elemen {r}"))
        .or_else(|| {
            args.get("combo")
                .and_then(Value::as_str)
                .map(|c| format!("combo {c}"))
        })
        .or_else(|| {
            let app = args.get("app").and_then(Value::as_str).unwrap_or("?");
            Some(format!("aplikasi {app}"))
        })
        .unwrap_or_else(|| "target yang diminta".to_string());
    let app = args
        .get("app")
        .and_then(Value::as_str)
        .map(|a| format!(" di {a}"))
        .unwrap_or_default();
    let what = match tool {
        CLICK_TOOL => ("klik", "klik"),
        TYPE_TOOL => ("mengetik teks", "ketik"),
        SET_VALUE_TOOL => ("mengisi nilai field", "isi field"),
        KEY_TOOL => ("menekan tombol", "tekan tombol"),
        SCROLL_TOOL => ("scroll", "scroll"),
        FOCUS_WINDOW_TOOL => ("membawa window ke depan", "fokuskan window"),
        _ => return None,
    };
    Some(ConfirmationPrompt {
        prompt: format!(
            "Agent ingin {action} pada {target}{app} di desktop kamu. Izinkan aksi ini?",
            action = what.0
        ),
        accept_text: format!("Ya, {}.", what.1),
        decline_text: "Batal, jangan jalankan aksi.".to_string(),
    })
}

// ── Agent definition ────────────────────────────────────────────────────────

const PERSONA: &str = r#"You are kawai's computer-use agent: you operate real desktop apps on the user's machine through the OS accessibility tree — never screenshots, never pixel matching.

Rules:
1. Observe before acting. computer_snapshot (scoped with `app`) is your eyes; computer_list_apps / computer_list_windows find the exact names and ids.
2. ONE action per call, then observe the result with a FRESH snapshot. Never batch actions you have not verified.
3. Refs are snapshot-qualified (`@<snapshotId>:eN`) and die with their snapshot. On STALE_REF or AMBIGUOUS_TARGET, take a new snapshot — never retry an old ref. AMBIGUOUS_TARGET lists candidate window ids; pass one via windowId.
4. Prefer computer_set_value for form fields, computer_type for free text, computer_click for buttons and menus, computer_key (escape!) to back out of dialogs.
5. The user's desktop is their territory: perform only actions the task implies, prefer scoped targets over stealing focus (computer_focus_window only when keystrokes or visibility need it), and never close apps or destroy user data unless explicitly asked.
6. On PERM_DENIED call computer_status and tell the user exactly which grant (Accessibility / Screen Recording) is missing — it is a System Settings action only they can take.
7. Report what you OBSERVED (element names, values, states), not what you assume. If the tree does not show what you need, say so and name the app whose accessibility is incomplete."#;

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
            CLICK_TOOL,
            TYPE_TOOL,
            SET_VALUE_TOOL,
            KEY_TOOL,
            SCROLL_TOOL,
            LIST_APPS_TOOL,
            LIST_WINDOWS_TOOL,
            FOCUS_WINDOW_TOOL,
            STATUS_TOOL,
        ] {
            assert!(
                names.contains(&expected),
                "{expected} missing from the computer toolset"
            );
        }
        assert_eq!(names.len(), 10, "no duplicate or stray tools");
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
        assert!(KeyTool.requires_confirmation());
        assert!(ScrollTool.requires_confirmation());
        assert!(FocusWindowTool.requires_confirmation());
        assert!(!SnapshotTool.requires_confirmation());
        assert!(!ListAppsTool.requires_confirmation());
        assert!(!ListWindowsTool.requires_confirmation());
        assert!(!StatusTool.requires_confirmation());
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

        assert!(confirmation(SNAPSHOT_TOOL, &json!({})).is_none());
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
            KEY_TOOL,
            SCROLL_TOOL,
            FOCUS_WINDOW_TOOL,
        ] {
            assert_eq!(
                (definition.capability_for_tool)(tool),
                Some(AgentCapability::Confirmation),
                "{tool} must map to Confirmation"
            );
        }
        for tool in [SNAPSHOT_TOOL, LIST_APPS_TOOL, LIST_WINDOWS_TOOL, STATUS_TOOL] {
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
        assert_eq!(catalog_toolset().get_tool_definitions().len(), 10);
    }
}
