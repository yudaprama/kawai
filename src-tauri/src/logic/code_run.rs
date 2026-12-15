//! The coding loop — `builtin.coder`'s engine on the Coding page: ONE open
//! agent loop over the coder's toolset.
//!
//! The supervisor's plan-then-execute shape cannot write code: a step's
//! arguments are fixed before any tool has run, `code_edit` refuses a file
//! this run has not read (`enforce_seen_lines`), and no round exists where
//! the model sees a result and decides the next move. This module is the
//! loop the Coding page runs instead — the same open shape as the upstream
//! oh-my-pi agent loop (`agent-loop.ts::runLoopBody`): model → tool call →
//! result → repeat, until the model answers in prose or a limit stops it.
//!
//! Every piece is an existing seam:
//! - the model call is the shared one-shot [`remote_llm::reason`] seam
//!   (cloud pool first, on-device engine as the last candidate);
//! - the tool protocol is [`kawai_agent::parse_tool_call`]'s taught ```tool
//!   fence (one call per round; a malformed call costs one repair round);
//! - the tools are `code_tools::code_toolset` — the SAME workspace-bound set
//!   the supervisor dispatches, so the path jail, the shared `EditStore`
//!   (read → edit provenance + undo pre-images) and every envelope the view
//!   registry renders stay one implementation.
//!
//! Bounds: rounds, wall clock, a per-round model timeout, and a bounded
//! transcript (older tool results are elided first — the loop's compaction).
//! Limits have two presets: a cloud pool gets a large window, an on-device
//! model a small one instead of overflowing mid-run.

use std::collections::{BTreeSet, VecDeque};
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::time::{Duration, Instant};

use futures_util::Stream;
use kawai_tools::{ToolDefinition, ToolSet};
use serde::Serialize;
use tokio::sync::mpsc::UnboundedSender;
use tokio_util::sync::CancellationToken;

use crate::logic::code;

/// Agent Observability role for every loop round (the grouping key in the UI).
pub const AGENT_ROLE: &str = "kawai-coder";

/// Cap on the tool output carried by a `toolResult` event (the UI card). The
/// model-facing cap is per-limit (`result_chars`); this one only bounds the
/// wire payload.
pub const EVENT_OUTPUT_CHARS: usize = 16_000;

/// Cap on one tool's description inside the system prompt.
const DESCRIPTION_MAX_CHARS: usize = 1_400;

/// System-prompt tail: the protocol the model must follow.
const PROTOCOL: &str = "\
## Calling tools
You have the tools listed below. To call one, reply with ONLY a fenced block:

```tool
{\"tool\": \"<name>\", \"args\": { ... }}
```

Rules:
- ONE tool call per reply. The result arrives as \"STEPS SO FAR\"; then decide the next move.
- `args` must match the tool's argument schema. A malformed call costs a round — read the error and fix the call.
- Every file you edit must have been read in this conversation first.
- This loop has no shell: never claim you ran a build or a test you did not run.
- When the goal is finished (or cannot proceed), reply with a short final answer in prose and NO fenced block. That ends the run.";

/// Per-run placeholders for the transcript header.
const GOAL_HEADER: &str = "GOAL:\n";
const STEPS_HEADER: &str = "\n\nSTEPS SO FAR (oldest first; results may be elided):\n";

/// Per-run limits. `for_tier` picks the preset: a cloud pool has a large
/// context, the on-device engine's window is a few thousand tokens, so a
/// local-only run gets a smaller transcript and fewer rounds instead of
/// overflowing the window mid-loop.
#[derive(Debug, Clone, Copy)]
pub struct LoopLimits {
    pub max_rounds: usize,
    pub budget: Duration,
    pub round_timeout: Duration,
    /// Total characters of the goal + rendered steps fed each round.
    pub transcript_chars: usize,
    /// Characters kept per tool result fed back to the model.
    pub result_chars: usize,
}

impl LoopLimits {
    /// Cloud pool configured (`remote == true`) → the roomy preset.
    pub fn for_tier(remote: bool) -> Self {
        if remote {
            Self {
                max_rounds: 24,
                budget: Duration::from_secs(20 * 60),
                round_timeout: Duration::from_secs(240),
                transcript_chars: 96_000,
                result_chars: 12_000,
            }
        } else {
            Self {
                max_rounds: 8,
                budget: Duration::from_secs(10 * 60),
                round_timeout: Duration::from_secs(600),
                transcript_chars: 14_000,
                result_chars: 2_500,
            }
        }
    }

}

/// `code_run` stream events. Terminal: `finished` / `error` — the same
/// contract as every other streaming op (`LocalChatEvent`, `VideoEvent`).
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum CodeRunEvent {
    /// The run opened. `tier` names which preset is in force: `"cloud"` when
    /// a remote pool is configured, `"device"` otherwise.
    Started {
        goal: String,
        max_rounds: usize,
        tier: String,
    },
    /// One model round began (1-based).
    Round { index: usize, max_rounds: usize },
    /// The model called one tool (the run dispatches it next).
    ToolCall {
        id: String,
        tool: String,
        args: String,
    },
    /// The tool finished. `ok` is the tool's own success flag; an error is
    /// still fed back to the model as content (error-as-reply), never fatal.
    ToolResult {
        id: String,
        tool: String,
        ok: bool,
        elapsed_ms: u64,
        output: String,
    },
    /// The model's final answer — the run ends right after this.
    Answer { text: String },
    /// Terminal success. `stop_reason`: `answered` | `maxRounds` |
    /// `timeBudget` | `cancelled`.
    Finished {
        stop_reason: String,
        rounds: usize,
        tool_calls: usize,
        files: Vec<String>,
        elapsed_ms: u64,
    },
    /// Terminal failure (no model reachable, model call failed).
    Error { message: String },
}

/// The loop's only model seam: one stateless completion per round. The
/// production impl is [`RemoteCodeModel`]; tests script the replies.
pub trait CodeModel: Send + Sync {
    fn complete<'a>(
        &'a self,
        system: &'a str,
        task: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send + 'a>>;
}

/// The shared one-shot reason seam, bound to this run's user + conversation
/// for Agent Observability. Cloud pool first, on-device engine as the last
/// candidate; whole-pool exhaustion waits out the cooldown once.
pub struct RemoteCodeModel {
    user_id: String,
    conversation_id: Option<String>,
}

impl RemoteCodeModel {
    pub fn new(user_id: &str, conversation_id: Option<String>) -> Self {
        Self {
            user_id: user_id.to_string(),
            conversation_id,
        }
    }
}

impl CodeModel for RemoteCodeModel {
    fn complete<'a>(
        &'a self,
        system: &'a str,
        task: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send + 'a>> {
        let user_id = self.user_id.clone();
        let conversation_id = self.conversation_id.clone();
        Box::pin(async move {
            remote_llm::reason::reason_in_recovered(
                system,
                task,
                AGENT_ROLE,
                conversation_id,
                Some(user_id),
            )
            .await
            .map_err(|e| e.to_string())
        })
    }
}

/// One tool round as the model sees it next time.
#[derive(Debug, Clone)]
struct StepRecord {
    /// `Some(tool)` for a dispatched call, `None` for a malformed call that
    /// was answered with the parser's error.
    tool: Option<String>,
    args: String,
    result: String,
}

impl StepRecord {
    fn render_full(&self, index: usize, result_chars: usize) -> String {
        match &self.tool {
            Some(tool) => {
                let mut args = self.args.clone();
                cap_chars(&mut args, 600);
                format!(
                    "### step {index} · {tool}\nargs: {args}\nresult:\n{}\n",
                    cap_text(&self.result, result_chars)
                )
            }
            None => format!("### step {index} · (malformed call)\n{}\n", self.result),
        }
    }

    fn render_brief(&self, index: usize) -> String {
        match &self.tool {
            Some(tool) => {
                let mut args = self.args.clone();
                cap_chars(&mut args, 120);
                format!(
                    "### step {index} · {tool}({args}) → result elided ({} chars)",
                    self.result.chars().count()
                )
            }
            None => format!("### step {index} · (malformed call)"),
        }
    }
}

/// What one run leaves behind. `answer` is the model's closing prose;
/// `error` is set only when the run failed (no `Finished` follows an `Error`).
#[derive(Debug, Default)]
struct LoopOutcome {
    stop_reason: &'static str,
    rounds: usize,
    tool_calls: usize,
    files: Vec<String>,
    answer: Option<String>,
    error: Option<String>,
}

/// Workspace paths a code tool's envelope touched: `code_edit` lists them in
/// `files[].path`; `code_write` names its target in `path`. Anything else
/// (reads, searches, foreign envelopes) contributes nothing.
fn touched_files(envelope: &str) -> Vec<String> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(envelope) else {
        return Vec::new();
    };
    match value.get("kind").and_then(|k| k.as_str()) {
        Some("code_write") => value
            .get("path")
            .and_then(|p| p.as_str())
            .filter(|p| !p.is_empty())
            .map(|p| vec![p.to_string()])
            .unwrap_or_default(),
        Some("code_edit") => value
            .get("files")
            .and_then(|f| f.as_array())
            .map(|files| {
                files
                    .iter()
                    .filter_map(|f| f.get("path").and_then(|p| p.as_str()))
                    .filter(|p| !p.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// Cap `text` to `max` characters, ending with `…` when cut. Never splits a
/// multi-byte character.
fn cap_text(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn cap_chars(text: &mut String, max: usize) {
    if text.chars().count() > max {
        *text = cap_text(text, max);
    }
}

/// Render the model-facing task for one round: the goal plus the transcript,
/// newest steps kept in full and older ones elided to one line first so the
/// total stays inside `limits.transcript_chars`.
fn render_task(goal: &str, steps: &[StepRecord], limits: &LoopLimits) -> String {
    let overhead = GOAL_HEADER.chars().count() + goal.chars().count() + STEPS_HEADER.chars().count();
    let budget = limits.transcript_chars.saturating_sub(overhead);
    let mut rendered: Vec<String> = vec![String::new(); steps.len()];
    let mut used = 0usize;
    for i in (0..steps.len()).rev() {
        let full = steps[i].render_full(i + 1, limits.result_chars);
        let len = full.chars().count();
        if used + len <= budget {
            rendered[i] = full;
            used += len;
            continue;
        }
        let brief = steps[i].render_brief(i + 1);
        used += brief.chars().count();
        rendered[i] = brief;
    }
    format!("{GOAL_HEADER}{goal}{STEPS_HEADER}{}", rendered.join("\n"))
}

/// The stable system prompt for one run: the coder persona, the workspace
/// fact, the tool-call protocol and the tool manifest. Stable across every
/// round of the run, so the prompt prefix is cache-friendly.
fn render_system(root: &Path, definitions: &[ToolDefinition]) -> String {
    let persona = code_tools::agent::definition().persona.trim();
    let mut out = String::new();
    out.push_str(persona);
    out.push_str("\n\n## Workspace\nThe project root is `");
    out.push_str(&root.display().to_string());
    out.push_str(
        "`. Every `path` you pass to a tool is relative to it (or absolute inside it); \
         anything outside is refused.\n\n",
    );
    out.push_str(PROTOCOL);
    out.push_str("\n\n## Tools\n");
    for def in definitions {
        let schema = serde_json::to_string(&def.parameters).unwrap_or_else(|_| "{}".to_string());
        out.push_str(&format!(
            "\n### {}\n{}\nArguments schema: {schema}\n",
            def.name,
            cap_text(&def.description, DESCRIPTION_MAX_CHARS)
        ));
    }
    out
}

/// Run the open loop, reporting through `tx`. Returns the terminal outcome;
/// the caller emits `Finished`/`Error` from it.
#[allow(clippy::too_many_arguments)]
async fn run_loop<M: CodeModel>(
    model: &M,
    toolset: &ToolSet,
    system: &str,
    goal: &str,
    limits: LoopLimits,
    token: &CancellationToken,
    tx: &UnboundedSender<CodeRunEvent>,
) -> LoopOutcome {
    let started = Instant::now();
    let mut steps: VecDeque<StepRecord> = VecDeque::new();
    let mut files: BTreeSet<String> = BTreeSet::new();
    let mut rounds = 0usize;
    let mut tool_calls = 0usize;

    let stop_reason: &'static str = loop {
        if token.is_cancelled() {
            break "cancelled";
        }
        if rounds >= limits.max_rounds {
            break "maxRounds";
        }
        if started.elapsed() >= limits.budget {
            break "timeBudget";
        }
        rounds += 1;
        let _ = tx.send(CodeRunEvent::Round {
            index: rounds,
            max_rounds: limits.max_rounds,
        });
        let task = render_task(goal, steps.make_contiguous(), &limits);
        let reply = match tokio::time::timeout(limits.round_timeout, model.complete(system, &task))
            .await
        {
            Err(_) => {
                return LoopOutcome {
                    stop_reason: "timeBudget",
                    rounds,
                    tool_calls,
                    files: files.into_iter().collect(),
                    answer: None,
                    error: Some(format!(
                        "the model call timed out after {}s",
                        limits.round_timeout.as_secs()
                    )),
                };
            }
            Ok(Err(message)) => {
                return LoopOutcome {
                    stop_reason: "modelError",
                    rounds,
                    tool_calls,
                    files: files.into_iter().collect(),
                    answer: None,
                    error: Some(message),
                };
            }
            Ok(Ok(text)) => text,
        };

        match kawai_agent::parse_tool_call(&reply) {
            None => {
                let text = kawai_agent::strip_markers(&reply).trim().to_string();
                let _ = tx.send(CodeRunEvent::Answer { text: text.clone() });
                return LoopOutcome {
                    stop_reason: "answered",
                    rounds,
                    tool_calls,
                    files: files.into_iter().collect(),
                    answer: Some(text),
                    error: None,
                };
            }
            Some(Err(detail)) => {
                // One repair round: the parser's message is fed back as
                // content so the model can fix the call.
                steps.push_back(StepRecord {
                    tool: None,
                    args: String::new(),
                    result: format!(
                        "your tool block could not be parsed: {detail}. Reply again with one \
                         valid ```tool block, or a final answer in prose."
                    ),
                });
            }
            Some(Ok((tool, args))) => {
                tool_calls += 1;
                let id = format!("call-{tool_calls}");
                let args_text = args.to_string();
                let _ = tx.send(CodeRunEvent::ToolCall {
                    id: id.clone(),
                    tool: tool.clone(),
                    args: args_text.clone(),
                });
                let before = Instant::now();
                let result = toolset.execute(&tool, args_text.clone()).await;
                let elapsed_ms = before.elapsed().as_millis() as u64;
                let ok = result.is_success();
                let body = kawai_agent::tool_result_body(&result);
                for path in touched_files(&body) {
                    files.insert(path);
                }
                tracing::info!(
                    component = "code_run",
                    round = rounds,
                    tool = %tool,
                    ok,
                    elapsed_ms,
                    "tool call"
                );
                let _ = tx.send(CodeRunEvent::ToolResult {
                    id,
                    tool: tool.clone(),
                    ok,
                    elapsed_ms,
                    output: cap_text(&body, EVENT_OUTPUT_CHARS),
                });
                steps.push_back(StepRecord {
                    tool: Some(tool),
                    args: args_text,
                    result: body,
                });
            }
        }
    };

    LoopOutcome {
        stop_reason,
        rounds,
        tool_calls,
        files: files.into_iter().collect(),
        answer: None,
        error: None,
    }
}

/// Stream one coding run: resolve the active workspace at this edge, build
/// the coder toolset, and drive the loop. `max_rounds` overrides the tier's
/// default cap. `token` is `cancel_stream`'s knob — the stream is dropped on
/// cancel and the loop task aborts with it.
pub fn run_stream(
    user_id: &str,
    goal: String,
    max_rounds: Option<usize>,
    token: CancellationToken,
) -> impl Stream<Item = CodeRunEvent> {
    let user_id = user_id.to_string();
    async_stream::stream! {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<CodeRunEvent>();
        struct AbortOnDrop(tokio::task::JoinHandle<()>);
        impl Drop for AbortOnDrop {
            fn drop(&mut self) {
                self.0.abort();
            }
        }
        let worker = {
            let tx = tx.clone();
            tokio::spawn(async move {
                run_stream_inner(&user_id, &goal, max_rounds, &token, &tx).await;
            })
        };
        drop(tx);
        let mut _abort = AbortOnDrop(worker);
        while let Some(event) = rx.recv().await {
            yield event;
        }
    }
}

async fn run_stream_inner(
    user_id: &str,
    goal: &str,
    max_rounds: Option<usize>,
    token: &CancellationToken,
    tx: &UnboundedSender<CodeRunEvent>,
) {
    let goal = goal.trim().to_string();
    if goal.is_empty() {
        let _ = tx.send(CodeRunEvent::Error {
            message: "goal is required".to_string(),
        });
        return;
    }
    let Some(root) = code::active_workspace_root(user_id).await else {
        let _ = tx.send(CodeRunEvent::Error {
            message: "no workspace picked — pick a project folder in the Coding tab first"
                .to_string(),
        });
        return;
    };
    let workspace = match code_tools::CodeWorkspace::shared(root.clone().into()) {
        Ok(workspace) => workspace,
        Err(message) => {
            let _ = tx.send(CodeRunEvent::Error { message });
            return;
        }
    };
    let toolset = code_tools::code_toolset(workspace);
    let remote = remote_llm::RemoteLlm::from_env().is_some();
    let mut limits = LoopLimits::for_tier(remote);
    if let Some(cap) = max_rounds {
        limits.max_rounds = cap.clamp(1, 64);
    }
    let system = render_system(Path::new(&root), toolset.get_tool_definitions());
    let _ = tx.send(CodeRunEvent::Started {
        goal: goal.clone(),
        max_rounds: limits.max_rounds,
        tier: if remote { "cloud" } else { "device" }.to_string(),
    });
    let model = RemoteCodeModel::new(user_id, None);
    let started = Instant::now();
    let outcome = run_loop(&model, &toolset, &system, &goal, limits, token, tx).await;
    let elapsed_ms = started.elapsed().as_millis() as u64;
    match outcome.error {
        Some(message) => {
            tracing::warn!(
                component = "code_run",
                rounds = outcome.rounds,
                tool_calls = outcome.tool_calls,
                error = %message,
                "run failed"
            );
            let _ = tx.send(CodeRunEvent::Error { message });
        }
        None => {
            tracing::info!(
                component = "code_run",
                stop_reason = outcome.stop_reason,
                rounds = outcome.rounds,
                tool_calls = outcome.tool_calls,
                files = outcome.files.len(),
                answer_chars = outcome.answer.as_ref().map(|a| a.chars().count()).unwrap_or(0),
                elapsed_ms,
                "run finished"
            );
            let _ = tx.send(CodeRunEvent::Finished {
                stop_reason: outcome.stop_reason.to_string(),
                rounds: outcome.rounds,
                tool_calls: outcome.tool_calls,
                files: outcome.files,
                elapsed_ms,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Scripted model: pops one reply per round and records every task it saw.
    struct ScriptedModel {
        replies: Mutex<VecDeque<Result<String, String>>>,
        tasks: Mutex<Vec<String>>,
    }

    impl ScriptedModel {
        fn new(replies: Vec<Result<String, String>>) -> Self {
            Self {
                replies: Mutex::new(replies.into()),
                tasks: Mutex::new(Vec::new()),
            }
        }

        fn tasks(&self) -> Vec<String> {
            self.tasks.lock().unwrap().clone()
        }
    }

    impl CodeModel for ScriptedModel {
        fn complete<'a>(
            &'a self,
            _system: &'a str,
            task: &'a str,
        ) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send + 'a>> {
            self.tasks.lock().unwrap().push(task.to_string());
            let reply = self.replies.lock().unwrap().pop_front().unwrap_or_else(|| {
                Err("script exhausted: the loop asked for more rounds than scripted".to_string())
            });
            Box::pin(async move { reply })
        }
    }

    fn fence(tool: &str, args: serde_json::Value) -> String {
        format!(
            "```tool\n{}\n```",
            serde_json::json!({ "tool": tool, "args": args })
        )
    }

    fn limits() -> LoopLimits {
        let mut l = LoopLimits::for_tier(true);
        l.max_rounds = 6;
        l
    }

    fn workspace() -> (tempfile::TempDir, ToolSet) {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("hello.txt"), "hello world\n").unwrap();
        let ws = code_tools::CodeWorkspace::new(dir.path().to_path_buf()).expect("workspace");
        (dir, code_tools::code_toolset(ws))
    }

    async fn drain(
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<CodeRunEvent>,
    ) -> Vec<CodeRunEvent> {
        let mut events = Vec::new();
        while let Ok(event) = rx.try_recv() {
            events.push(event);
        }
        events
    }

    #[tokio::test]
    async fn prose_reply_answers_and_ends_the_run() {
        let (_dir, toolset) = workspace();
        let model = ScriptedModel::new(vec![Ok("All done — nothing to change.".into())]);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let outcome = run_loop(
            &model,
            &toolset,
            "system",
            "say hi",
            limits(),
            &CancellationToken::new(),
            &tx,
        )
        .await;
        assert_eq!(outcome.stop_reason, "answered");
        assert_eq!(outcome.rounds, 1);
        assert_eq!(outcome.answer.as_deref(), Some("All done — nothing to change."));
        let events = drain(&mut rx).await;
        assert!(events.iter().any(|e| matches!(e, CodeRunEvent::Answer { .. })));
        assert!(events.iter().any(|e| matches!(e, CodeRunEvent::Round { index: 1, .. })));
    }

    #[tokio::test]
    async fn tool_call_dispatches_and_result_reaches_the_next_round() {
        let (_dir, toolset) = workspace();
        let model = ScriptedModel::new(vec![
            Ok(fence("code_glob", serde_json::json!({ "pattern": "*.txt" }))),
            Ok("Found hello.txt.".into()),
        ]);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let outcome = run_loop(
            &model,
            &toolset,
            "system",
            "find text files",
            limits(),
            &CancellationToken::new(),
            &tx,
        )
        .await;
        assert_eq!(outcome.stop_reason, "answered");
        assert_eq!(outcome.rounds, 2);
        assert_eq!(outcome.tool_calls, 1);
        // The second round's task carries the first step's result.
        let tasks = model.tasks();
        assert_eq!(tasks.len(), 2);
        assert!(tasks[1].contains("hello.txt"), "task: {}", tasks[1]);
        assert!(tasks[1].contains("STEPS SO FAR"));
        let events = drain(&mut rx).await;
        assert!(events.iter().any(|e| matches!(
            e,
            CodeRunEvent::ToolCall { tool, .. } if tool == "code_glob"
        )));
        assert!(events.iter().any(|e| matches!(
            e,
            CodeRunEvent::ToolResult { ok: true, tool, .. } if tool == "code_glob"
        )));
    }

    #[tokio::test]
    async fn tool_errors_are_fed_back_not_fatal() {
        let (_dir, toolset) = workspace();
        let model = ScriptedModel::new(vec![
            // A path outside the workspace: the jail refuses it, and that
            // refusal is the next round's content (not a failed run).
            Ok(fence(
                "code_edit",
                serde_json::json!({
                    "path": "../outside.txt",
                    "edits": [{ "old_string": "hello", "new_string": "hi" }]
                }),
            )),
            Ok("That path is outside the workspace.".into()),
        ]);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let outcome = run_loop(
            &model,
            &toolset,
            "system",
            "edit a file outside",
            limits(),
            &CancellationToken::new(),
            &tx,
        )
        .await;
        assert_eq!(outcome.stop_reason, "answered");
        assert!(outcome.files.is_empty(), "a refused edit touched nothing");
        let tasks = model.tasks();
        assert!(tasks[1].contains("ERROR:"), "task: {}", tasks[1]);
        assert!(tasks[1].contains("../outside.txt"), "task: {}", tasks[1]);
        let events = drain(&mut rx).await;
        assert!(events.iter().any(|e| matches!(
            e,
            CodeRunEvent::ToolResult { ok: false, tool, .. } if tool == "code_edit"
        )));
    }

    #[tokio::test]
    async fn write_envelope_reports_touched_files() {
        let (_dir, toolset) = workspace();
        let model = ScriptedModel::new(vec![
            Ok(fence(
                "code_write",
                serde_json::json!({ "path": "new.txt", "content": "new\n" }),
            )),
            Ok("Created new.txt.".into()),
        ]);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let outcome = run_loop(
            &model,
            &toolset,
            "system",
            "create new.txt",
            limits(),
            &CancellationToken::new(),
            &tx,
        )
        .await;
        assert_eq!(outcome.files, vec!["new.txt".to_string()]);
    }

    #[tokio::test]
    async fn malformed_call_costs_a_repair_round() {
        let (_dir, toolset) = workspace();
        let model = ScriptedModel::new(vec![
            Ok("```tool\nnot json at all\n```".into()),
            Ok("Fine — the answer is 42.".into()),
        ]);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let outcome = run_loop(
            &model,
            &toolset,
            "system",
            "answer",
            limits(),
            &CancellationToken::new(),
            &tx,
        )
        .await;
        assert_eq!(outcome.stop_reason, "answered");
        assert_eq!(outcome.rounds, 2);
        assert_eq!(outcome.tool_calls, 0);
        let tasks = model.tasks();
        assert!(tasks[1].contains("could not be parsed"), "task: {}", tasks[1]);
    }

    #[tokio::test]
    async fn round_cap_stops_a_model_that_never_answers() {
        let (_dir, toolset) = workspace();
        let model = ScriptedModel::new(vec![
            Ok(fence("code_glob", serde_json::json!({ "pattern": "*.txt" })));
            10
        ]);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let outcome = run_loop(
            &model,
            &toolset,
            "system",
            "loop forever",
            limits(),
            &CancellationToken::new(),
            &tx,
        )
        .await;
        assert_eq!(outcome.stop_reason, "maxRounds");
        assert_eq!(outcome.rounds, 6);
        assert_eq!(outcome.tool_calls, 6);
    }

    #[tokio::test]
    async fn model_error_is_terminal() {
        let (_dir, toolset) = workspace();
        let model = ScriptedModel::new(vec![Err("no LLM available".into())]);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let outcome = run_loop(
            &model,
            &toolset,
            "system",
            "answer",
            limits(),
            &CancellationToken::new(),
            &tx,
        )
        .await;
        assert_eq!(outcome.error.as_deref(), Some("no LLM available"));
        assert!(outcome.answer.is_none());
    }

    #[tokio::test]
    async fn cancelled_token_stops_before_any_round() {
        let (_dir, toolset) = workspace();
        let model = ScriptedModel::new(vec![Ok("never sent".into())]);
        let token = CancellationToken::new();
        token.cancel();
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let outcome = run_loop(&model, &toolset, "system", "goal", limits(), &token, &tx).await;
        assert_eq!(outcome.stop_reason, "cancelled");
        assert_eq!(outcome.rounds, 0);
        assert!(model.tasks().is_empty());
    }

    #[test]
    fn render_task_elides_old_results_before_new_ones() {
        let step = |i: usize| StepRecord {
            tool: Some("code_read".into()),
            args: format!("{{\"path\":\"f{i}.rs\"}}"),
            result: "x".repeat(500),
        };
        let steps: Vec<StepRecord> = (0..6).map(step).collect();
        let mut l = LoopLimits::for_tier(true);
        l.result_chars = 1_000;
        l.transcript_chars = 2_000;
        let task = render_task("do the thing", &steps, &l);
        assert!(task.contains("result elided"), "task: {task}");
        assert!(task.contains(&format!("### step 6 · code_read")));
        assert!(task.contains(&"x".repeat(100)));
        // Newest kept in full, oldest elided.
        let elided_first = task.find("### step 1 ").unwrap();
        let full_last = task.rfind("### step 6 ").unwrap();
        assert!(elided_first < full_last);
    }

    #[test]
    fn touched_files_reads_both_write_envelopes() {
        let edit = serde_json::json!({
            "kind": "code_edit",
            "files": [{ "path": "a.rs" }, { "path": "b/c.rs" }]
        });
        assert_eq!(
            touched_files(&edit.to_string()),
            vec!["a.rs".to_string(), "b/c.rs".to_string()]
        );
        let write = serde_json::json!({ "kind": "code_write", "path": "new.ts", "stats": {} });
        assert_eq!(touched_files(&write.to_string()), vec!["new.ts".to_string()]);
        assert!(touched_files("{\"kind\":\"code_read\"}").is_empty());
        assert!(touched_files("not json").is_empty());
    }

    #[test]
    fn render_system_carries_persona_workspace_protocol_and_tools() {
        let (_dir, toolset) = workspace();
        let system = render_system(Path::new("/tmp/project"), toolset.get_tool_definitions());
        assert!(system.contains("/tmp/project"));
        assert!(system.contains("```tool"));
        for name in [
            "code_read",
            "code_outline",
            "code_grep",
            "code_glob",
            "code_ast_grep",
            "code_edit",
            "code_write",
        ] {
            assert!(system.contains(&format!("### {name}")), "missing {name}");
        }
    }
}
